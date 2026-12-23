use async_trait::async_trait;
use tokio::sync::broadcast;

use crate::domain::{
    ChatAudience, ChatId, IncomingMessage, MessageId, OptionBytes, PollSnapshot, PollVoters,
    Profile, SendFileRequest, SendMessageRequest, SentMessage, TelegramContact, TelegramError,
    TelegramUserId,
};

#[async_trait]
pub trait TelegramGateway: Send + Sync + 'static {
    fn incoming(&self) -> broadcast::Receiver<IncomingMessage>;

    async fn connect(&self) -> Result<(), TelegramError>;
    async fn disconnect(&self) -> Result<(), TelegramError>;
    async fn is_authorized(&self) -> Result<bool, TelegramError>;
    async fn self_id(&self) -> Result<Option<TelegramUserId>, TelegramError>;

    async fn get_me(&self) -> Result<Profile, TelegramError>;
    async fn get_profile(&self, user: TelegramUserId) -> Result<Option<Profile>, TelegramError>;

    async fn send_message(&self, request: SendMessageRequest)
    -> Result<SentMessage, TelegramError>;
    async fn send_file(&self, request: SendFileRequest) -> Result<SentMessage, TelegramError>;

    async fn get_poll_message(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
    ) -> Result<Option<PollSnapshot>, TelegramError>;
    async fn get_poll_voters(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
        option: OptionBytes,
    ) -> Result<Option<PollVoters>, TelegramError>;
    async fn get_poll_voters_all(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
        options: &[OptionBytes],
    ) -> Result<Option<PollVoters>, TelegramError>;
    async fn get_chat_audience(&self, chat_id: ChatId) -> Result<ChatAudience, TelegramError>;
    /// Carnet d'adresses du compte (contacts enregistrés, profils fournis par Telegram).
    async fn get_contacts(&self) -> Result<Vec<TelegramContact>, TelegramError>;
    /// Bio (`UserFull.about`) d'un utilisateur, si sa confidentialité l'autorise.
    async fn get_user_full(&self, user_id: TelegramUserId)
    -> Result<Option<String>, TelegramError>;
    /// Titres des chats en commun avec un utilisateur (limités à `limit`), l'opérateur
    /// n'étant jamais inclus.
    async fn get_common_chats(
        &self,
        user_id: TelegramUserId,
        limit: usize,
    ) -> Result<Vec<String>, TelegramError>;
    async fn build_message_link(&self, chat_id: ChatId, message_id: MessageId) -> Option<String>;
}
