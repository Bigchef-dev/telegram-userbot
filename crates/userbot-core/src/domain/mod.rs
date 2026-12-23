pub mod status;

use std::collections::HashMap;
use std::path::PathBuf;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Identifiant Telegram d'un utilisateur (positif).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TelegramUserId(pub i64);

/// Identifiant de chat au format Bot API / base (`-100...` pour un canal ou supergroupe).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChatId(pub i64);

/// Identifiant de message dans un chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MessageId(pub i32);

/// Octets bruts d'une option de sondage (base64 en base, ex. `MA==` pour `0`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OptionBytes(pub Vec<u8>);

impl OptionBytes {
    pub fn to_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.0)
    }

    pub fn from_base64(value: &str) -> Result<Self, TelegramError> {
        base64::engine::general_purpose::STANDARD
            .decode(value.trim().as_bytes())
            .map(Self)
            .map_err(|err| TelegramError::InvalidInput(format!("option base64 invalide : {err}")))
    }
}

/// Entité de formatage stockée au format compatible avec l'existant
/// (`{ "className": "MessageEntityBold", "offset": 0, "length": 4 }`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    #[serde(rename = "className")]
    pub class_name: String,
    pub offset: i32,
    pub length: i32,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

impl Entity {
    pub fn new(class_name: impl Into<String>, offset: i32, length: i32) -> Self {
        Self {
            class_name: class_name.into(),
            offset,
            length,
            extra: serde_json::Map::new(),
        }
    }

    pub fn with_extra(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.extra.insert(key.into(), value.into());
        self
    }

    pub fn string_field(&self, key: &str) -> Option<&str> {
        self.extra.get(key).and_then(Value::as_str)
    }

    pub fn integer_field(&self, key: &str) -> Option<i64> {
        match self.extra.get(key) {
            Some(Value::Number(number)) => number.as_i64(),
            Some(Value::String(text)) => text.parse::<i64>().ok(),
            _ => None,
        }
    }
}

/// Référence vers le message répondu (et éventuellement l'option de sondage).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyRef {
    pub message_id: Option<MessageId>,
    pub poll_option: Option<OptionBytes>,
}

/// Message reçu du flux Telegram (sortant ou entrant).
#[derive(Clone, Debug)]
pub struct IncomingMessage {
    pub chat_id: ChatId,
    pub sender_id: TelegramUserId,
    pub message_id: MessageId,
    pub outgoing: bool,
    pub raw_text: String,
    pub entities: Vec<Entity>,
    pub reply: Option<ReplyRef>,
}

/// Profil affichable d'un utilisateur Telegram.
/// Contact du carnet d'adresses Telegram (ou utilisateur issu d'une audience).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TelegramContact {
    pub user_id: TelegramUserId,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub username: Option<String>,
    /// Numéro tel que fourni par Telegram (souvent international sans `+`).
    pub phone: Option<String>,
}

impl TelegramContact {
    pub fn new(user_id: TelegramUserId) -> Self {
        Self {
            user_id,
            first_name: None,
            last_name: None,
            username: None,
            phone: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub display_name: Option<String>,
    pub username: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PollOptionSnapshot {
    pub option: OptionBytes,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct PollSnapshot {
    pub poll_id: i64,
    pub question: String,
    pub options: Vec<PollOptionSnapshot>,
    pub public_voters: bool,
    pub closed: bool,
    pub multiple_choice: bool,
    pub quiz: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PollVoters {
    pub voters: HashMap<TelegramUserId, Profile>,
    pub pages: u32,
}

#[derive(Clone, Debug)]
pub struct ChatAudienceMember {
    pub user_id: TelegramUserId,
    pub profile: Profile,
}

#[derive(Clone, Debug)]
pub struct ChatAudience {
    pub members: HashMap<TelegramUserId, ChatAudienceMember>,
    pub complete: bool,
    pub total: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct SendMessageRequest {
    pub chat_id: ChatId,
    pub text: String,
    pub entities: Vec<Entity>,
    pub reply_to: Option<MessageId>,
    pub link_preview: bool,
}

#[derive(Clone, Debug)]
pub struct SendFileRequest {
    pub chat_id: ChatId,
    pub path: PathBuf,
    pub caption: Option<String>,
    pub reply_to: Option<MessageId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SentMessage {
    pub id: MessageId,
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum TelegramError {
    #[error("client Telegram non connecté")]
    Disconnected,
    #[error("client Telegram non autorisé")]
    NotAuthorized,
    #[error("Telegram limite les requêtes : réessayez dans {seconds} s")]
    FloodWait { seconds: u32 },
    #[error("droits d'administrateur requis")]
    AdminRequired,
    #[error("groupe/canal privé ou inaccessible")]
    ChannelPrivate,
    #[error("le chat n'est pas un supergroupe ou un canal")]
    UnsupportedChat,
    #[error("écriture refusée (confidentialité ou permissions du chat)")]
    WriteForbidden,
    #[error("chat interdit ou banni")]
    ChatForbidden,
    #[error("compte utilisateur désactivé")]
    UserDeactivated,
    #[error("identifiant de destinataire invalide")]
    PeerInvalid,
    #[error("message ou sondage introuvable")]
    MessageNotFound,
    #[error("entrée invalide : {0}")]
    InvalidInput(String),
    #[error("erreur Telegram : {0}")]
    Unavailable(String),
}

impl TelegramError {
    /// Vrai si une nouvelle tentative peut réussir plus tard (réseau, flood, indispo).
    ///
    /// Les erreurs de compte, de droits ou d'identifiant sont définitives : inutile de
    /// réessayer, l'envoi doit passer `FAILED` immédiatement.
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::FloodWait { .. } | Self::Unavailable(_) | Self::Disconnected
        )
    }

    /// Code stable (journalisé et stocké dans `deliveries.last_error`).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Disconnected => "disconnected",
            Self::NotAuthorized => "not_authorized",
            Self::FloodWait { .. } => "flood_wait",
            Self::AdminRequired => "admin_required",
            Self::ChannelPrivate => "channel_private",
            Self::UnsupportedChat => "unsupported_chat",
            Self::WriteForbidden => "write_forbidden",
            Self::ChatForbidden => "chat_forbidden",
            Self::UserDeactivated => "user_deactivated",
            Self::PeerInvalid => "peer_invalid",
            Self::MessageNotFound => "message_not_found",
            Self::InvalidInput(_) => "invalid_input",
            Self::Unavailable(_) => "unavailable",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_telegram_errors_as_transient_or_permanent() {
        for transient in [
            TelegramError::FloodWait { seconds: 3 },
            TelegramError::Unavailable("réseau".into()),
            TelegramError::Disconnected,
        ] {
            assert!(transient.is_transient(), "{transient:?}");
        }
        for permanent in [
            TelegramError::NotAuthorized,
            TelegramError::AdminRequired,
            TelegramError::ChannelPrivate,
            TelegramError::UnsupportedChat,
            TelegramError::WriteForbidden,
            TelegramError::ChatForbidden,
            TelegramError::UserDeactivated,
            TelegramError::PeerInvalid,
            TelegramError::MessageNotFound,
            TelegramError::InvalidInput("option".into()),
        ] {
            assert!(!permanent.is_transient(), "{permanent:?}");
        }
    }

    #[test]
    fn exposes_stable_error_codes() {
        assert_eq!(TelegramError::Disconnected.code(), "disconnected");
        assert_eq!(TelegramError::NotAuthorized.code(), "not_authorized");
        assert_eq!(TelegramError::FloodWait { seconds: 1 }.code(), "flood_wait");
        assert_eq!(TelegramError::AdminRequired.code(), "admin_required");
        assert_eq!(TelegramError::ChannelPrivate.code(), "channel_private");
        assert_eq!(TelegramError::UnsupportedChat.code(), "unsupported_chat");
        assert_eq!(TelegramError::WriteForbidden.code(), "write_forbidden");
        assert_eq!(TelegramError::ChatForbidden.code(), "chat_forbidden");
        assert_eq!(TelegramError::UserDeactivated.code(), "user_deactivated");
        assert_eq!(TelegramError::PeerInvalid.code(), "peer_invalid");
        assert_eq!(TelegramError::MessageNotFound.code(), "message_not_found");
        assert_eq!(
            TelegramError::InvalidInput("x".into()).code(),
            "invalid_input"
        );
        assert_eq!(TelegramError::Unavailable("x".into()).code(), "unavailable");
    }
}
