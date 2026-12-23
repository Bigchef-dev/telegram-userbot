use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use grammers_client::message::InputMessage;
use grammers_client::peer::Peer;
use grammers_client::sender::{ConnectionParams, NoRetries, SenderPool, UpdatesConfiguration};
use grammers_client::tl;
use grammers_client::update::Update;
use grammers_client::{Client, InvocationError};
use grammers_session::Session as _;
use grammers_session::types::{PeerId, PeerInfo, PeerKind, PeerRef};
use tokio::sync::{RwLock, broadcast};

use crate::domain::{
    ChatAudience, ChatAudienceMember, ChatId, IncomingMessage, MessageId, OptionBytes,
    PollOptionSnapshot, PollSnapshot, PollVoters, Profile, ReplyRef, SendFileRequest,
    SendMessageRequest, SentMessage, TelegramContact, TelegramError, TelegramUserId,
};
use crate::telegram::entities::{entities_from_grammers, entities_to_grammers};
use crate::telegram::gateway::TelegramGateway;
use crate::telegram::session::PersistentSession;

const CHANNEL_MARKER: i64 = 1_000_000_000_000;

pub fn peer_id_from_chat_id(chat_id: ChatId) -> Result<PeerId, TelegramError> {
    if chat_id.0 <= -CHANNEL_MARKER {
        let bare = -chat_id.0 - CHANNEL_MARKER;
        PeerId::channel(bare).ok_or_else(|| {
            TelegramError::InvalidInput(format!("identifiant de canal invalide : {bare}"))
        })
    } else if chat_id.0 < 0 {
        PeerId::chat(-chat_id.0).ok_or_else(|| {
            TelegramError::InvalidInput(format!("identifiant de chat invalide : {}", chat_id.0))
        })
    } else {
        PeerId::user(chat_id.0).ok_or_else(|| {
            TelegramError::InvalidInput(format!("identifiant utilisateur invalide : {}", chat_id.0))
        })
    }
}

pub fn chat_id_from_peer_id(peer_id: PeerId) -> ChatId {
    let bare = peer_id.bare_id().unwrap_or_default();
    match peer_id.kind() {
        PeerKind::User => ChatId(bare),
        PeerKind::Chat => ChatId(-bare),
        PeerKind::Channel => ChatId(-(CHANNEL_MARKER + bare)),
    }
}

fn map_invocation_error(error: InvocationError) -> TelegramError {
    match error {
        InvocationError::Rpc(rpc) => {
            if rpc.is("FLOOD_WAIT") || rpc.is("FLOOD_PREMIUM_WAIT") {
                TelegramError::FloodWait {
                    seconds: rpc.value.unwrap_or(1),
                }
            } else if rpc.is("CHAT_ADMIN_REQUIRED") {
                TelegramError::AdminRequired
            } else if rpc.is("CHANNEL_PRIVATE") || rpc.is("CHANNEL_INVALID") {
                TelegramError::ChannelPrivate
            } else if rpc.is("CHAT_WRITE_FORBIDDEN")
                || rpc.is("USER_PRIVACY_RESTRICTED")
                || rpc.is("CHAT_SEND_PLAIN_FORBIDDEN")
                || rpc.is("CHAT_RESTRICTED")
                || rpc.is("CHAT_SEND_MEDIA_FORBIDDEN")
                || rpc.is("USER_IS_BLOCKED")
            {
                TelegramError::WriteForbidden
            } else if rpc.is("CHAT_FORBIDDEN")
                || rpc.is("CHANNEL_BANNED")
                || rpc.is("CHAT_ID_INVALID")
            {
                TelegramError::ChatForbidden
            } else if rpc.is("USER_DEACTIVATED_BAN")
                || rpc.is("USER_DEACTIVATED")
                || rpc.is("INPUT_USER_DEACTIVATED")
            {
                TelegramError::UserDeactivated
            } else if rpc.is("PEER_ID_INVALID")
                || rpc.is("USER_ID_INVALID")
                || rpc.is("INPUT_PEER_INVALID")
            {
                TelegramError::PeerInvalid
            } else if rpc.is("MSG_ID_INVALID")
                || rpc.is("MESSAGE_ID_INVALID")
                || rpc.is("POLL_ID_INVALID")
            {
                TelegramError::MessageNotFound
            } else if rpc.is("AUTH_KEY_UNREGISTERED")
                || rpc.is("AUTH_KEY_INVALID")
                || rpc.is("SESSION_REVOKED")
            {
                TelegramError::NotAuthorized
            } else {
                TelegramError::Unavailable(format!("{} (code {})", rpc.name, rpc.code))
            }
        }
        other => TelegramError::Unavailable(other.to_string()),
    }
}

fn map_session_error(error: impl std::fmt::Display) -> TelegramError {
    TelegramError::Unavailable(format!("session : {error}"))
}

fn as_channel(peer: &Peer) -> Option<&tl::types::Channel> {
    match peer {
        Peer::Channel(channel) => Some(&channel.raw),
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Channel(channel) => Some(channel),
            _ => None,
        },
        _ => None,
    }
}

fn profile_from_parts(
    first_name: Option<&str>,
    last_name: Option<&str>,
    username: Option<&str>,
) -> Profile {
    let joined = [first_name, last_name]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = joined.trim().to_owned();
    let display_name = if trimmed.is_empty() {
        username.map(ToOwned::to_owned)
    } else {
        Some(trimmed)
    };
    Profile {
        display_name,
        username: username.map(ToOwned::to_owned),
    }
}

fn profile_from_raw_user(user: &tl::types::User) -> Profile {
    profile_from_parts(
        user.first_name.as_deref(),
        user.last_name.as_deref(),
        user.username.as_deref(),
    )
}

fn profile_from_user(user: &grammers_client::peer::User) -> Profile {
    profile_from_parts(user.first_name(), user.last_name(), user.username())
}

fn reply_ref_from_header(header: tl::enums::MessageReplyHeader) -> Option<ReplyRef> {
    match header {
        tl::enums::MessageReplyHeader::Header(header) => {
            let poll_option = header.poll_option.map(OptionBytes);
            let message_id = header.reply_to_msg_id.map(MessageId);
            if poll_option.is_some() || message_id.is_some() {
                Some(ReplyRef {
                    message_id,
                    poll_option,
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn poll_snapshot_from_message(message: &grammers_client::message::Message) -> Option<PollSnapshot> {
    let raw = match &message.raw {
        tl::enums::Message::Message(message) => message,
        _ => return None,
    };
    let media = match raw.media.as_ref()? {
        tl::enums::MessageMedia::Poll(poll) => poll,
        _ => return None,
    };
    let tl::enums::Poll::Poll(poll) = &media.poll;
    let question = match &poll.question {
        tl::enums::TextWithEntities::Entities(text) => text.text.clone(),
    };
    let options = poll
        .answers
        .iter()
        .filter_map(|answer| match answer {
            tl::enums::PollAnswer::Answer(answer) => {
                let text = match &answer.text {
                    tl::enums::TextWithEntities::Entities(text) => text.text.clone(),
                };
                Some(PollOptionSnapshot {
                    option: OptionBytes(answer.option.clone()),
                    text,
                })
            }
            _ => None,
        })
        .collect();
    Some(PollSnapshot {
        poll_id: poll.id,
        question,
        options,
        public_voters: poll.public_voters,
        closed: poll.closed,
        multiple_choice: poll.multiple_choice,
        quiz: poll.quiz,
    })
}

fn self_id_from_peer(peer_id: PeerId, self_id: Option<TelegramUserId>) -> TelegramUserId {
    match peer_id.bare_id() {
        Some(bare) => TelegramUserId(bare),
        None => self_id.unwrap_or(TelegramUserId(0)),
    }
}

async fn run_update_loop(
    mut stream: grammers_client::client::UpdateStream,
    tx: broadcast::Sender<IncomingMessage>,
    session: Arc<PersistentSession>,
    self_id: Arc<RwLock<Option<TelegramUserId>>>,
) {
    loop {
        match stream.next().await {
            Ok(Update::NewMessage(message)) => {
                let peer_id = message.peer_id();
                let chat_id = chat_id_from_peer_id(peer_id);
                let current_self = *self_id.read().await;
                let sender_id = message
                    .sender_id()
                    .map(|id| self_id_from_peer(id, current_self))
                    .unwrap_or(TelegramUserId(0));
                let incoming = IncomingMessage {
                    chat_id,
                    sender_id,
                    message_id: MessageId(message.id()),
                    outgoing: message.outgoing(),
                    raw_text: message.text().to_owned(),
                    entities: entities_from_grammers(message.fmt_entities()),
                    reply: message.reply_header().and_then(reply_ref_from_header),
                };
                if let Some(peer) = message.peer() {
                    let _ = session.cache_peer(PeerInfo::from(peer)).await;
                }
                let _ = tx.send(incoming);
            }
            Ok(_) => {}
            Err(error) => {
                let flood_wait = match &error {
                    InvocationError::Rpc(rpc) if rpc.is("FLOOD_WAIT") => {
                        rpc.value.unwrap_or(1).max(1) as u64
                    }
                    _ => 0,
                };
                tracing::warn!(%error, "erreur du flux d'updates");
                if flood_wait > 0 {
                    tokio::time::sleep(Duration::from_secs(flood_wait)).await;
                } else {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        }
    }
}

/// Implémentation MTProto `grammers` du port `TelegramGateway`.
pub struct GrammersGateway {
    client: Client,
    session: Arc<PersistentSession>,
    self_id: Arc<RwLock<Option<TelegramUserId>>>,
    events_tx: broadcast::Sender<IncomingMessage>,
}

impl GrammersGateway {
    pub async fn connect(
        api_id: i32,
        session: Arc<PersistentSession>,
    ) -> Result<Self, TelegramError> {
        let params = ConnectionParams {
            retry_policy: Box::new(NoRetries),
            ..Default::default()
        };
        let pool = SenderPool::with_configuration(session.clone(), api_id, params);
        let client = Client::new(pool.handle);
        tokio::spawn(pool.runner.run());

        let self_id = Arc::new(RwLock::new(None));
        if matches!(client.is_authorized().await, Ok(true))
            && let Ok(me) = client.get_me().await
        {
            if let Some(bare) = me.id().bare_id() {
                *self_id.write().await = Some(TelegramUserId(bare));
            }
            let _ = session.cache_peer(PeerInfo::from(&me.raw)).await;
        }

        let stream = client
            .stream_updates(pool.updates, UpdatesConfiguration::default())
            .await
            .map_err(|error| TelegramError::Unavailable(format!("flux d'updates : {error}")))?;
        let (events_tx, _) = broadcast::channel(128);
        let update_tx = events_tx.clone();
        let update_session = Arc::clone(&session);
        let update_self_id = Arc::clone(&self_id);
        tokio::spawn(run_update_loop(
            stream,
            update_tx,
            update_session,
            update_self_id,
        ));

        Ok(Self {
            client,
            session,
            self_id,
            events_tx,
        })
    }

    pub fn raw_client(&self) -> &Client {
        &self.client
    }

    pub fn session(&self) -> &Arc<PersistentSession> {
        &self.session
    }

    async fn resolve_peer_ref(&self, chat_id: ChatId) -> Result<PeerRef, TelegramError> {
        let peer_id = peer_id_from_chat_id(chat_id)?;
        if let Some(peer_ref) = self
            .session
            .peer_ref(peer_id)
            .await
            .map_err(map_session_error)?
        {
            return Ok(peer_ref);
        }

        let mut dialogs = self.client.iter_dialogs();
        let mut infos = Vec::new();
        let mut found = None;
        while let Some(dialog) = dialogs.next().await.map_err(map_invocation_error)? {
            let peer = dialog.peer();
            let info = PeerInfo::from(peer);
            infos.push(info);
            if peer.id() == peer_id {
                found = Some(dialog.peer_ref());
                break;
            }
        }
        if !infos.is_empty() {
            self.session
                .cache_peers(infos)
                .await
                .map_err(map_session_error)?;
        }
        if let Some(peer_ref) = found {
            return Ok(peer_ref);
        }
        if let Some(peer_ref) = self
            .session
            .peer_ref(peer_id)
            .await
            .map_err(map_session_error)?
        {
            return Ok(peer_ref);
        }
        Ok(peer_id.to_ambient_ref())
    }

    async fn collect_poll_voters(
        &self,
        peer_ref: PeerRef,
        message_id: MessageId,
        option: &OptionBytes,
    ) -> Result<Option<(HashMap<TelegramUserId, Profile>, u32)>, TelegramError> {
        let input_peer: tl::enums::InputPeer = peer_ref.into();
        let mut offset: Option<String> = None;
        let mut voters: HashMap<TelegramUserId, Profile> = HashMap::new();
        let mut complete = false;
        let mut pages = 0u32;

        for _ in 0..50 {
            pages = pages.saturating_add(1);
            let request = tl::functions::messages::GetPollVotes {
                peer: input_peer.clone(),
                id: message_id.0,
                option: Some(option.0.clone()),
                offset: offset.clone(),
                limit: 100,
            };
            let response = self
                .client
                .invoke(&request)
                .await
                .map_err(map_invocation_error)?;
            let tl::enums::messages::VotesList::List(list) = response;

            let mut profiles = HashMap::new();
            let mut infos = Vec::with_capacity(list.users.len());
            for user in &list.users {
                if let tl::enums::User::User(raw_user) = user {
                    profiles.insert(raw_user.id, profile_from_raw_user(raw_user));
                }
                infos.push(PeerInfo::from(user));
            }
            if !infos.is_empty() {
                self.session
                    .cache_peers(infos)
                    .await
                    .map_err(map_session_error)?;
            }

            for vote in list.votes {
                let peer = vote.peer();
                if let tl::enums::Peer::User(peer_user) = peer {
                    let profile = profiles
                        .get(&peer_user.user_id)
                        .cloned()
                        .unwrap_or_default();
                    voters.insert(TelegramUserId(peer_user.user_id), profile);
                }
            }

            match list.next_offset {
                Some(next) => offset = Some(next),
                None => {
                    complete = true;
                    break;
                }
            }
        }

        Ok(complete.then_some((voters, pages)))
    }
}

#[async_trait]
impl TelegramGateway for GrammersGateway {
    fn incoming(&self) -> broadcast::Receiver<IncomingMessage> {
        self.events_tx.subscribe()
    }

    async fn connect(&self) -> Result<(), TelegramError> {
        Ok(())
    }

    async fn disconnect(&self) -> Result<(), TelegramError> {
        self.client.disconnect();
        Ok(())
    }

    async fn is_authorized(&self) -> Result<bool, TelegramError> {
        self.client
            .is_authorized()
            .await
            .map_err(map_invocation_error)
    }

    async fn self_id(&self) -> Result<Option<TelegramUserId>, TelegramError> {
        if let Some(id) = *self.self_id.read().await {
            return Ok(Some(id));
        }
        let me = self.client.get_me().await.map_err(map_invocation_error)?;
        let bare = me
            .id()
            .bare_id()
            .ok_or_else(|| TelegramError::Unavailable("identifiant self absent".into()))?;
        let id = TelegramUserId(bare);
        *self.self_id.write().await = Some(id);
        let _ = self.session.cache_peer(PeerInfo::from(&me.raw)).await;
        Ok(Some(id))
    }

    async fn get_me(&self) -> Result<Profile, TelegramError> {
        let me = self.client.get_me().await.map_err(map_invocation_error)?;
        Ok(profile_from_user(&me))
    }

    async fn get_profile(&self, user: TelegramUserId) -> Result<Option<Profile>, TelegramError> {
        if self.self_id().await?.map(|id| id.0) == Some(user.0) {
            return Ok(Some(self.get_me().await?));
        }
        let peer_id = PeerId::user(user.0).ok_or_else(|| {
            TelegramError::InvalidInput(format!("utilisateur invalide : {}", user.0))
        })?;
        let Some(peer_ref) = self
            .session
            .peer_ref(peer_id)
            .await
            .map_err(map_session_error)?
        else {
            return Ok(None);
        };
        match self.client.resolve_peer(peer_ref).await {
            Ok(Peer::User(found)) => Ok(Some(profile_from_user(&found))),
            Ok(_) => Ok(None),
            Err(error) => match map_invocation_error(error) {
                TelegramError::FloodWait { seconds } => Err(TelegramError::FloodWait { seconds }),
                _ => Ok(None),
            },
        }
    }

    async fn send_message(
        &self,
        request: SendMessageRequest,
    ) -> Result<SentMessage, TelegramError> {
        let peer_ref = self.resolve_peer_ref(request.chat_id).await?;
        let entities = entities_to_grammers(&request.entities);
        let input = InputMessage::new()
            .text(request.text)
            .fmt_entities(entities)
            .reply_to(request.reply_to.map(|id| id.0))
            .link_preview(request.link_preview);
        let sent = self
            .client
            .send_message(peer_ref, input)
            .await
            .map_err(map_invocation_error)?;
        Ok(SentMessage {
            id: MessageId(sent.id()),
        })
    }

    async fn send_file(&self, request: SendFileRequest) -> Result<SentMessage, TelegramError> {
        let peer_ref = self.resolve_peer_ref(request.chat_id).await?;
        let uploaded = self
            .client
            .upload_file(&request.path)
            .await
            .map_err(|error| TelegramError::Unavailable(format!("upload fichier : {error}")))?;
        let input = InputMessage::new()
            .file(uploaded)
            .text(request.caption.unwrap_or_default())
            .reply_to(request.reply_to.map(|id| id.0));
        let sent = self
            .client
            .send_message(peer_ref, input)
            .await
            .map_err(map_invocation_error)?;
        Ok(SentMessage {
            id: MessageId(sent.id()),
        })
    }

    async fn get_poll_message(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
    ) -> Result<Option<PollSnapshot>, TelegramError> {
        let peer_ref = self.resolve_peer_ref(chat_id).await?;
        let messages = self
            .client
            .get_messages_by_id(peer_ref, &[message_id.0])
            .await
            .map_err(map_invocation_error)?;
        let Some(message) = messages.into_iter().next().flatten() else {
            return Ok(None);
        };
        Ok(poll_snapshot_from_message(&message))
    }

    async fn get_poll_voters(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
        option: OptionBytes,
    ) -> Result<Option<PollVoters>, TelegramError> {
        let Some(snapshot) = self.get_poll_message(chat_id, message_id).await? else {
            return Ok(None);
        };
        if !snapshot.public_voters {
            return Ok(None);
        }
        let peer_ref = self.resolve_peer_ref(chat_id).await?;
        Ok(self
            .collect_poll_voters(peer_ref, message_id, &option)
            .await?
            .map(|(voters, pages)| PollVoters { voters, pages }))
    }

    async fn get_poll_voters_all(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
        options: &[OptionBytes],
    ) -> Result<Option<PollVoters>, TelegramError> {
        let Some(snapshot) = self.get_poll_message(chat_id, message_id).await? else {
            return Ok(None);
        };
        if !snapshot.public_voters {
            return Ok(None);
        }
        let peer_ref = self.resolve_peer_ref(chat_id).await?;
        let mut union: HashMap<TelegramUserId, Profile> = HashMap::new();
        let mut total_pages = 0u32;
        for option in options {
            match self
                .collect_poll_voters(peer_ref, message_id, option)
                .await?
            {
                Some((voters, pages)) => {
                    union.extend(voters);
                    total_pages = total_pages.saturating_add(pages);
                }
                None => return Ok(None),
            }
        }
        Ok(Some(PollVoters {
            voters: union,
            pages: total_pages,
        }))
    }

    async fn get_chat_audience(&self, chat_id: ChatId) -> Result<ChatAudience, TelegramError> {
        let peer_ref = self.resolve_peer_ref(chat_id).await?;
        let peer = self
            .client
            .resolve_peer(peer_ref)
            .await
            .map_err(map_invocation_error)?;
        let channel = match as_channel(&peer) {
            Some(channel) => channel,
            None => return Err(TelegramError::UnsupportedChat),
        };
        if channel.left {
            return Err(TelegramError::ChannelPrivate);
        }

        let self_id = self.self_id().await?;
        let mut participants = self.client.iter_participants(peer_ref);
        let total = participants.total().await.map_err(map_invocation_error)?;
        let mut members = HashMap::new();
        let mut received = 0usize;
        let mut infos = Vec::new();

        while let Some(participant) = participants.next().await.map_err(map_invocation_error)? {
            received += 1;
            let user = &participant.user;
            infos.push(PeerInfo::from(user));
            if user.is_bot() || user.deleted() {
                continue;
            }
            let Some(bare) = user.id().bare_id() else {
                continue;
            };
            if self_id.is_some_and(|id| id.0 == bare) {
                continue;
            }
            let user_id = TelegramUserId(bare);
            members.insert(
                user_id,
                ChatAudienceMember {
                    user_id,
                    profile: profile_from_user(user),
                },
            );
        }
        if !infos.is_empty() {
            self.session
                .cache_peers(infos)
                .await
                .map_err(map_session_error)?;
        }

        Ok(ChatAudience {
            members,
            complete: received >= total,
            total: u32::try_from(total).ok(),
        })
    }

    async fn get_contacts(&self) -> Result<Vec<TelegramContact>, TelegramError> {
        let response = self
            .client
            .invoke(&tl::functions::contacts::GetContacts { hash: 0 })
            .await
            .map_err(map_invocation_error)?;
        let tl::enums::contacts::Contacts::Contacts(list) = response else {
            return Ok(Vec::new());
        };

        let mut profiles: HashMap<i64, TelegramContact> = HashMap::new();
        let mut infos = Vec::with_capacity(list.users.len());
        for user in &list.users {
            if let tl::enums::User::User(raw) = user {
                profiles.insert(
                    raw.id,
                    TelegramContact {
                        user_id: TelegramUserId(raw.id),
                        first_name: raw.first_name.clone(),
                        last_name: raw.last_name.clone(),
                        username: raw.username.clone(),
                        phone: raw.phone.clone(),
                    },
                );
            }
            infos.push(PeerInfo::from(user));
        }
        if !infos.is_empty() {
            self.session
                .cache_peers(infos)
                .await
                .map_err(map_session_error)?;
        }

        let mut contacts = Vec::with_capacity(list.contacts.len());
        for entry in list.contacts {
            let tl::enums::Contact::Contact(contact) = entry;
            contacts.push(
                profiles
                    .get(&contact.user_id)
                    .cloned()
                    .unwrap_or_else(|| TelegramContact::new(TelegramUserId(contact.user_id))),
            );
        }
        Ok(contacts)
    }

    async fn get_user_full(
        &self,
        user_id: TelegramUserId,
    ) -> Result<Option<String>, TelegramError> {
        let peer_ref = self.resolve_peer_ref(ChatId(user_id.0)).await?;
        let input_user: tl::enums::InputUser = (&peer_ref).into();
        let response = self
            .client
            .invoke(&tl::functions::users::GetFullUser { id: input_user })
            .await
            .map_err(map_invocation_error)?;
        let tl::enums::users::UserFull::Full(payload) = response;
        let tl::enums::UserFull::Full(full) = payload.full_user;
        Ok(full
            .about
            .map(|about| about.trim().to_owned())
            .filter(|about| !about.is_empty()))
    }

    async fn get_common_chats(
        &self,
        user_id: TelegramUserId,
        limit: usize,
    ) -> Result<Vec<String>, TelegramError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let peer_ref = self.resolve_peer_ref(ChatId(user_id.0)).await?;
        let input_user: tl::enums::InputUser = (&peer_ref).into();

        let mut titles: Vec<String> = Vec::new();
        let mut seen_titles: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut max_id: i64 = 0;
        for _ in 0..10 {
            let remaining = limit.saturating_sub(titles.len());
            if remaining == 0 {
                break;
            }
            let want = i32::try_from(remaining).unwrap_or(i32::MAX).min(100);
            let response = self
                .client
                .invoke(&tl::functions::messages::GetCommonChats {
                    user_id: input_user.clone(),
                    max_id,
                    limit: want,
                })
                .await
                .map_err(map_invocation_error)?;
            let chats = match response {
                tl::enums::messages::Chats::Chats(list) => list.chats,
                tl::enums::messages::Chats::Slice(slice) => slice.chats,
            };
            if chats.is_empty() {
                break;
            }
            let page_last_id = chats.last().map(|chat| chat.id()).unwrap_or(max_id);
            for chat in chats {
                let title = match &chat {
                    tl::enums::Chat::Chat(raw) => Some(raw.title.as_str()),
                    tl::enums::Chat::Channel(raw) => Some(raw.title.as_str()),
                    _ => None,
                };
                if let Some(title) = title {
                    let title = title.trim();
                    if !title.is_empty() && seen_titles.insert(title.to_owned()) {
                        titles.push(title.to_owned());
                    }
                }
                if titles.len() >= limit {
                    break;
                }
            }
            if page_last_id <= max_id {
                break;
            }
            max_id = page_last_id;
        }
        Ok(titles)
    }

    async fn build_message_link(&self, chat_id: ChatId, message_id: MessageId) -> Option<String> {
        let peer_ref = self.resolve_peer_ref(chat_id).await.ok()?;
        let peer = self.client.resolve_peer(peer_ref).await.ok()?;
        let channel = as_channel(&peer)?;
        if let Some(username) = channel.username.as_deref().filter(|name| !name.is_empty()) {
            Some(format!("https://t.me/{username}/{}", message_id.0))
        } else {
            Some(format!("https://t.me/c/{}/{}", channel.id, message_id.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use grammers_client::sender::RpcError;

    fn rpc(message: &str) -> InvocationError {
        InvocationError::Rpc(RpcError::from(tl::types::RpcError {
            error_code: 400,
            error_message: message.to_owned(),
        }))
    }

    #[test]
    fn maps_rpc_errors_to_typed_variants() {
        assert!(matches!(
            map_invocation_error(rpc("FLOOD_WAIT_31")),
            TelegramError::FloodWait { seconds: 31 }
        ));
        assert!(matches!(
            map_invocation_error(rpc("CHAT_ADMIN_REQUIRED")),
            TelegramError::AdminRequired
        ));
        assert!(matches!(
            map_invocation_error(rpc("CHANNEL_PRIVATE")),
            TelegramError::ChannelPrivate
        ));
        assert!(matches!(
            map_invocation_error(rpc("CHANNEL_INVALID")),
            TelegramError::ChannelPrivate
        ));
        for name in [
            "CHAT_WRITE_FORBIDDEN",
            "USER_PRIVACY_RESTRICTED",
            "CHAT_SEND_PLAIN_FORBIDDEN",
            "CHAT_RESTRICTED",
            "USER_IS_BLOCKED",
        ] {
            assert!(
                matches!(
                    map_invocation_error(rpc(name)),
                    TelegramError::WriteForbidden
                ),
                "{name}"
            );
        }
        for name in ["CHAT_FORBIDDEN", "CHANNEL_BANNED", "CHAT_ID_INVALID"] {
            assert!(
                matches!(
                    map_invocation_error(rpc(name)),
                    TelegramError::ChatForbidden
                ),
                "{name}"
            );
        }
        for name in [
            "USER_DEACTIVATED_BAN",
            "USER_DEACTIVATED",
            "INPUT_USER_DEACTIVATED",
        ] {
            assert!(
                matches!(
                    map_invocation_error(rpc(name)),
                    TelegramError::UserDeactivated
                ),
                "{name}"
            );
        }
        for name in ["PEER_ID_INVALID", "USER_ID_INVALID", "INPUT_PEER_INVALID"] {
            assert!(
                matches!(map_invocation_error(rpc(name)), TelegramError::PeerInvalid),
                "{name}"
            );
        }
        for name in ["MSG_ID_INVALID", "MESSAGE_ID_INVALID", "POLL_ID_INVALID"] {
            assert!(
                matches!(
                    map_invocation_error(rpc(name)),
                    TelegramError::MessageNotFound
                ),
                "{name}"
            );
        }
        for name in [
            "AUTH_KEY_UNREGISTERED",
            "AUTH_KEY_INVALID",
            "SESSION_REVOKED",
        ] {
            assert!(
                matches!(
                    map_invocation_error(rpc(name)),
                    TelegramError::NotAuthorized
                ),
                "{name}"
            );
        }
        assert!(matches!(
            map_invocation_error(rpc("SOMETHING_ELSE")),
            TelegramError::Unavailable(_)
        ));
    }
}
