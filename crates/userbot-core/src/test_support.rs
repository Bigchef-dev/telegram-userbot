#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Helpers de test partagés par les tests unitaires du crate.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use sqlx::SqlitePool;
use tokio::sync::broadcast;

use crate::db::{connect, run_migrations};
use crate::domain::{
    ChatAudience, ChatId, IncomingMessage, MessageId, OptionBytes, PollSnapshot, PollVoters,
    Profile, SendFileRequest, SendMessageRequest, SentMessage, TelegramContact, TelegramError,
    TelegramUserId,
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
    poll_voters_error: Mutex<Option<TelegramError>>,
    audience: Mutex<ChatAudience>,
    profile: Mutex<Option<Profile>>,
    contacts: Mutex<Vec<TelegramContact>>,
    bios: Mutex<HashMap<i64, String>>,
    common_chats: Mutex<HashMap<i64, Vec<String>>>,
    bio_error: Mutex<Option<TelegramError>>,
    common_chats_error: Mutex<Option<TelegramError>>,
    link: Mutex<Option<String>>,
    sent_messages: Mutex<Vec<SendMessageRequest>>,
    sent_files: Mutex<Vec<SendFileRequest>>,
    send_errors: Mutex<VecDeque<TelegramError>>,
    send_attempts: AtomicUsize,
    send_gate: Mutex<Option<Arc<tokio::sync::Notify>>>,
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
            poll_voters_error: Mutex::new(None),
            audience: Mutex::new(ChatAudience {
                members: HashMap::new(),
                complete: true,
                total: Some(0),
            }),
            profile: Mutex::new(None),
            contacts: Mutex::new(Vec::new()),
            bios: Mutex::new(HashMap::new()),
            common_chats: Mutex::new(HashMap::new()),
            bio_error: Mutex::new(None),
            common_chats_error: Mutex::new(None),
            link: Mutex::new(None),
            sent_messages: Mutex::new(Vec::new()),
            sent_files: Mutex::new(Vec::new()),
            send_errors: Mutex::new(VecDeque::new()),
            send_attempts: AtomicUsize::new(0),
            send_gate: Mutex::new(None),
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

    /// Fait échouer `get_poll_voters` / `get_poll_voters_all` avec cette erreur.
    pub fn with_poll_voters_error(self, error: TelegramError) -> Self {
        *self.poll_voters_error.lock().unwrap() = Some(error);
        self
    }

    pub fn with_self_id(self, self_id: TelegramUserId) -> Self {
        Self {
            self_id: Some(self_id),
            ..self
        }
    }

    pub fn with_contacts(self, contacts: Vec<TelegramContact>) -> Self {
        *self.contacts.lock().unwrap() = contacts;
        self
    }

    pub fn with_bio(self, user_id: i64, bio: &str) -> Self {
        self.bios.lock().unwrap().insert(user_id, bio.to_owned());
        self
    }

    pub fn with_common_chats(self, user_id: i64, titles: &[&str]) -> Self {
        self.common_chats.lock().unwrap().insert(
            user_id,
            titles.iter().map(|title| (*title).to_owned()).collect(),
        );
        self
    }

    pub fn with_bio_error(self, error: TelegramError) -> Self {
        *self.bio_error.lock().unwrap() = Some(error);
        self
    }

    pub fn with_common_chats_error(self, error: TelegramError) -> Self {
        *self.common_chats_error.lock().unwrap() = Some(error);
        self
    }

    pub fn with_profile(self, profile: Profile) -> Self {
        *self.profile.lock().unwrap() = Some(profile);
        self
    }

    /// Remplace les votants renvoyés par `get_poll_voters` (`None` = indisponibles).
    pub fn set_poll_voters(&self, voters: Option<PollVoters>) {
        *self.poll_voters.lock().unwrap() = voters;
    }

    /// Remplace l'erreur renvoyée par `get_poll_voters` (`None` = pas d'erreur).
    pub fn set_poll_voters_error(&self, error: Option<TelegramError>) {
        *self.poll_voters_error.lock().unwrap() = error;
    }

    /// Ajoute des erreurs d'envoi à la file (consommées dans l'ordre).
    pub fn push_send_errors(&self, errors: Vec<TelegramError>) {
        self.send_errors.lock().unwrap().extend(errors);
    }

    /// Remplace le sondage renvoyé par `get_poll_message`.
    pub fn set_poll(&self, poll: Option<PollSnapshot>) {
        *self.poll.lock().unwrap() = poll;
    }

    /// Bloque chaque `send_message` jusqu'à `Notify::notify_one` (tests de concurrence).
    pub fn with_send_gate(self, gate: Arc<tokio::sync::Notify>) -> Self {
        self.set_send_gate(Some(gate));
        self
    }

    /// Installe ou retire la porte bloquante des envois.
    pub fn set_send_gate(&self, gate: Option<Arc<tokio::sync::Notify>>) {
        *self.send_gate.lock().unwrap() = gate;
    }

    /// Nombre d'appels à `send_message`, tentatives en échec comprises.
    pub fn send_attempts(&self) -> usize {
        self.send_attempts.load(Ordering::SeqCst)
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
        self.send_attempts.fetch_add(1, Ordering::SeqCst);
        let gate = self.send_gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            gate.notified().await;
        }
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
        if let Some(error) = self.poll_voters_error.lock().unwrap().clone() {
            return Err(error);
        }
        Ok(self.poll_voters.lock().unwrap().clone())
    }

    async fn get_poll_voters_all(
        &self,
        _chat_id: ChatId,
        _message_id: MessageId,
        _options: &[OptionBytes],
    ) -> Result<Option<PollVoters>, TelegramError> {
        if let Some(error) = self.poll_voters_error.lock().unwrap().clone() {
            return Err(error);
        }
        Ok(self.poll_voters.lock().unwrap().clone())
    }

    async fn get_chat_audience(&self, _chat_id: ChatId) -> Result<ChatAudience, TelegramError> {
        Ok(self.audience.lock().unwrap().clone())
    }

    async fn get_contacts(&self) -> Result<Vec<TelegramContact>, TelegramError> {
        Ok(self.contacts.lock().unwrap().clone())
    }

    async fn get_user_full(
        &self,
        user_id: TelegramUserId,
    ) -> Result<Option<String>, TelegramError> {
        if let Some(error) = self.bio_error.lock().unwrap().clone() {
            return Err(error);
        }
        Ok(self.bios.lock().unwrap().get(&user_id.0).cloned())
    }

    async fn get_common_chats(
        &self,
        user_id: TelegramUserId,
        limit: usize,
    ) -> Result<Vec<String>, TelegramError> {
        if let Some(error) = self.common_chats_error.lock().unwrap().clone() {
            return Err(error);
        }
        let mut titles = self
            .common_chats
            .lock()
            .unwrap()
            .get(&user_id.0)
            .cloned()
            .unwrap_or_default();
        titles.truncate(limit);
        Ok(titles)
    }

    async fn build_message_link(&self, _chat_id: ChatId, _message_id: MessageId) -> Option<String> {
        self.link.lock().unwrap().clone()
    }
}
