#![allow(dead_code)]
//! Helpers de test partagés par les tests unitaires du crate.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};

use async_trait::async_trait;
use sqlx::SqlitePool;
use tokio::sync::broadcast;

use crate::db::{connect, run_migrations};
use crate::domain::{
    ChatAudience, ChatId, IncomingMessage, MessageId, OptionBytes, PollSnapshot, PollVoters,
    Profile, SendFileRequest, SendMessageRequest, SentMessage, TelegramError, TelegramUserId,
};
use crate::telegram::TelegramGateway;

/// Base SQLite temporaire migrée, supprimée au `cleanup`.
pub struct TestDb {
    pub pool: SqlitePool,
    path: PathBuf,
}

impl TestDb {
    pub async fn new() -> Self {
        let path = std::env::temp_dir().join(format!("userbot-test-{}.db", uuid::Uuid::new_v4()));
        let pool = connect(&path).await.unwrap();
        run_migrations(&pool).await.unwrap();
        Self { pool, path }
    }

    pub async fn cleanup(self) {
        self.pool.close().await;
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_extension("db-wal"));
        let _ = std::fs::remove_file(self.path.with_extension("db-shm"));
    }
}

/// `TelegramGateway` en mémoire, configurable pour les tests de services.
pub struct FakeTelegramGateway {
    events: broadcast::Sender<IncomingMessage>,
    self_id: Option<TelegramUserId>,
    poll: Mutex<Option<PollSnapshot>>,
    poll_voters: Mutex<Option<PollVoters>>,
    audience: Mutex<ChatAudience>,
    profile: Mutex<Option<Profile>>,
    link: Mutex<Option<String>>,
    sent_messages: Mutex<Vec<SendMessageRequest>>,
    sent_files: Mutex<Vec<SendFileRequest>>,
    send_errors: Mutex<VecDeque<TelegramError>>,
    next_message_id: AtomicI32,
}

impl FakeTelegramGateway {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(8);
        Self {
            events,
            self_id: None,
            poll: Mutex::new(None),
            poll_voters: Mutex::new(None),
            audience: Mutex::new(ChatAudience {
                members: HashMap::new(),
                complete: true,
                total: Some(0),
            }),
            profile: Mutex::new(None),
            link: Mutex::new(None),
            sent_messages: Mutex::new(Vec::new()),
            sent_files: Mutex::new(Vec::new()),
            send_errors: Mutex::new(VecDeque::new()),
            next_message_id: AtomicI32::new(1),
        }
    }

    pub fn with_poll(self, poll: PollSnapshot) -> Self {
        *self.poll.lock().unwrap() = Some(poll);
        self
    }

    pub fn with_poll_voters(self, voters: PollVoters) -> Self {
        *self.poll_voters.lock().unwrap() = Some(voters);
        self
    }

    pub fn with_self_id(self, self_id: TelegramUserId) -> Self {
        Self {
            self_id: Some(self_id),
            ..self
        }
    }

    pub fn with_profile(self, profile: Profile) -> Self {
        *self.profile.lock().unwrap() = Some(profile);
        self
    }

    /// Fait échouer les prochains envois dans l'ordre fourni.
    pub fn with_send_errors(self, errors: Vec<TelegramError>) -> Self {
        self.send_errors.lock().unwrap().extend(errors);
        self
    }

    pub fn sent_messages(&self) -> Vec<SendMessageRequest> {
        self.sent_messages.lock().unwrap().clone()
    }
}

impl Default for FakeTelegramGateway {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl TelegramGateway for FakeTelegramGateway {
    fn incoming(&self) -> broadcast::Receiver<IncomingMessage> {
        self.events.subscribe()
    }

    async fn connect(&self) -> Result<(), TelegramError> {
        Ok(())
    }

    async fn disconnect(&self) -> Result<(), TelegramError> {
        Ok(())
    }

    async fn is_authorized(&self) -> Result<bool, TelegramError> {
        Ok(self.self_id.is_some())
    }

    async fn self_id(&self) -> Result<Option<TelegramUserId>, TelegramError> {
        Ok(self.self_id)
    }

    async fn get_me(&self) -> Result<Profile, TelegramError> {
        Ok(self.profile.lock().unwrap().clone().unwrap_or_default())
    }

    async fn get_profile(&self, _user: TelegramUserId) -> Result<Option<Profile>, TelegramError> {
        Ok(self.profile.lock().unwrap().clone())
    }

    async fn send_message(
        &self,
        request: SendMessageRequest,
    ) -> Result<SentMessage, TelegramError> {
        if let Some(error) = self.send_errors.lock().unwrap().pop_front() {
            return Err(error);
        }
        self.sent_messages.lock().unwrap().push(request);
        let id = self.next_message_id.fetch_add(1, Ordering::SeqCst);
        Ok(SentMessage { id: MessageId(id) })
    }

    async fn send_file(&self, request: SendFileRequest) -> Result<SentMessage, TelegramError> {
        self.sent_files.lock().unwrap().push(request);
        let id = self.next_message_id.fetch_add(1, Ordering::SeqCst);
        Ok(SentMessage { id: MessageId(id) })
    }

    async fn get_poll_message(
        &self,
        _chat_id: ChatId,
        _message_id: MessageId,
    ) -> Result<Option<PollSnapshot>, TelegramError> {
        Ok(self.poll.lock().unwrap().clone())
    }

    async fn get_poll_voters(
        &self,
        _chat_id: ChatId,
        _message_id: MessageId,
        _option: OptionBytes,
    ) -> Result<Option<PollVoters>, TelegramError> {
        Ok(self.poll_voters.lock().unwrap().clone())
    }

    async fn get_poll_voters_all(
        &self,
        _chat_id: ChatId,
        _message_id: MessageId,
        _options: &[OptionBytes],
    ) -> Result<Option<PollVoters>, TelegramError> {
        Ok(self.poll_voters.lock().unwrap().clone())
    }

    async fn get_chat_audience(&self, _chat_id: ChatId) -> Result<ChatAudience, TelegramError> {
        Ok(self.audience.lock().unwrap().clone())
    }

    async fn build_message_link(&self, _chat_id: ChatId, _message_id: MessageId) -> Option<String> {
        self.link.lock().unwrap().clone()
    }
}
