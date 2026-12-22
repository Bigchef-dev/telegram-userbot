//! Charge utile `config_payload` d'une étape d'envoi (rappels et campagnes de sondage).
//!
//! Le format JSON est celui du legacy (`send`, `text`, `replyToOption`, `chatId`,
//! `pollMessageId`, `messageLink`, `entities`, …). Les champs inconnus sont conservés tels
//! quels pour ne rien perdre d'une charge utile écrite par une autre commande.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::domain::Entity;
use crate::error::CoreError;

fn default_true() -> bool {
    true
}

/// Charge utile d'une étape `SEND_MESSAGE`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowPayload {
    #[serde(default)]
    pub send: bool,
    #[serde(default)]
    pub text: String,
    #[serde(default = "default_true")]
    pub reply_to_option: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_message_id: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_message_id: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_for: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_link: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<Entity>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for WorkflowPayload {
    fn default() -> Self {
        Self {
            send: false,
            text: String::new(),
            reply_to_option: true,
            chat_id: None,
            poll_message_id: None,
            scheduled_message_id: None,
            scheduled_for: None,
            message_link: None,
            entities: Vec::new(),
            extra: Map::new(),
        }
    }
}

impl WorkflowPayload {
    /// Charge utile d'un nouveau rappel lié à une option.
    pub fn for_reminder(
        chat_id: crate::domain::ChatId,
        poll_message_id: crate::domain::MessageId,
    ) -> Self {
        Self {
            chat_id: Some(chat_id.0.to_string()),
            poll_message_id: Some(poll_message_id.0),
            ..Self::default()
        }
    }

    /// Analyse la colonne `config_payload` d'une étape.
    pub fn parse(config_payload: &str) -> Result<Self, CoreError> {
        serde_json::from_str(config_payload)
            .map_err(|error| CoreError::Serialization(error.to_string()))
    }

    /// Sérialise la charge utile pour la base.
    pub fn to_json(&self) -> Result<String, CoreError> {
        serde_json::to_string(self).map_err(|error| CoreError::Serialization(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_legacy_payload_and_keeps_unknown_fields() {
        let payload = WorkflowPayload::parse(
            r#"{"send":true,"text":"Bonjour","question":"Q ?","pollId":123}"#,
        )
        .unwrap();
        assert!(payload.send);
        assert_eq!(payload.text, "Bonjour");
        assert!(payload.reply_to_option);
        assert_eq!(payload.extra["question"], "Q ?");
        let serialized = payload.to_json().unwrap();
        assert!(serialized.contains("\"question\":\"Q ?\""));
        assert!(serialized.contains("\"replyToOption\":true"));
    }

    #[test]
    fn defaults_match_legacy_shape() {
        let payload = WorkflowPayload::parse("{}").unwrap();
        assert_eq!(
            payload.to_json().unwrap(),
            r#"{"send":false,"text":"","replyToOption":true}"#
        );
        assert!(WorkflowPayload::parse("pas du json").is_err());
    }
}
