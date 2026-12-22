use crate::config::ConfigError;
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
    #[error("session déjà utilisée par un autre processus : {0}")]
    SessionLocked(String),
    /// Erreur métier attendue, dont le message est affichable à l'opérateur.
    #[error("{0}")]
    NotFound(String),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("erreur base de données : {0}")]
    Database(#[from] sqlx::Error),
    #[error("migration impossible : {0}")]
    Migration(String),
    #[error("initialisation des logs impossible : {0}")]
    Logging(String),
    #[error(transparent)]
    Telegram(#[from] TelegramError),
}
