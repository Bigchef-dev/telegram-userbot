use crate::domain::TelegramError;

/// Erreurs remontées par le cœur (`userbot-core`).
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("erreur d'E/S : {0}")]
    Io(#[from] std::io::Error),
    #[error("erreur de sérialisation : {0}")]
    Serialization(String),
    #[error("session teleproto invalide : {0}")]
    InvalidSession(String),
    #[error("erreur du stockage de session : {0}")]
    SessionStore(String),
    #[error(transparent)]
    Telegram(#[from] TelegramError),
}
