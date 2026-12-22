//! Contrat commun aux handlers de commande.

use async_trait::async_trait;

use crate::commands::parser::{CommandName, ParsedCommand};
use crate::commands::reply::CommandReply;
use crate::domain::{ChatId, Entity, IncomingMessage, MessageId, ReplyRef, TelegramUserId};
use crate::error::CoreError;

/// Contexte du message qui a déclenché la commande.
#[derive(Clone, Debug)]
pub struct CommandContext {
    /// Auteur du message (l'opérateur, puisque seuls les messages sortants déclenchent).
    pub user_id: TelegramUserId,
    /// Chat dans lequel la réponse doit être envoyée.
    pub chat_id: ChatId,
    /// Message de commande, utilisé pour répondre en reply.
    pub message_id: MessageId,
    /// Message auquel la commande répond (option de sondage, message de sondage, etc.).
    pub reply: Option<ReplyRef>,
    /// Entités du message de commande (conservées par `.rappel msg` par exemple).
    pub entities: Vec<Entity>,
    /// Texte brut du message de commande, utilisé pour découper ses entités.
    pub raw_text: String,
}

impl CommandContext {
    /// Construit le contexte depuis un message entrant du flux Telegram.
    pub fn from_message(message: &IncomingMessage) -> Self {
        Self {
            user_id: message.sender_id,
            chat_id: message.chat_id,
            message_id: message.message_id,
            reply: message.reply.clone(),
            entities: message.entities.clone(),
            raw_text: message.raw_text.clone(),
        }
    }
}

/// Traitement d'une commande.
#[async_trait]
pub trait CommandHandler: Send + Sync {
    /// Nom de commande pris en charge.
    fn command(&self) -> CommandName;

    /// Exécute la commande et retourne la réponse à envoyer.
    async fn execute(
        &self,
        command: &ParsedCommand,
        context: &CommandContext,
    ) -> Result<CommandReply, CoreError>;
}
