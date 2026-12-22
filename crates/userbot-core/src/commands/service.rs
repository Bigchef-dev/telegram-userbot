//! Registre et répartition des commandes.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use crate::commands::handler::{CommandContext, CommandHandler};
use crate::commands::handlers::HelpCommandHandler;
use crate::commands::parser::{CommandName, parse};
use crate::commands::reply::{CommandReply, REPLY_TEXT_LIMIT, truncate_reply};

/// Réponse aux messages qui ne correspondent à aucune commande prise en charge.
pub const UNKNOWN_COMMAND_TEXT: &str = "Commande inconnue. Utilisez .help";
/// Réponse générique si un handler échoue (les détails sont journalisés).
pub const COMMAND_ERROR_TEXT: &str = "Une erreur est survenue lors du traitement de la commande.";

/// Assemble les handlers et distribue chaque message `.commande`.
#[derive(Default)]
pub struct CommandService {
    handlers: HashMap<CommandName, Arc<dyn CommandHandler>>,
}

impl CommandService {
    /// Construit le service à partir d'une liste de handlers.
    pub fn new(handlers: Vec<Arc<dyn CommandHandler>>) -> Self {
        let mut map = HashMap::new();
        for handler in handlers {
            map.insert(handler.command(), handler);
        }
        Self { handlers: map }
    }

    /// Service avec les commandes implémentées en Rust (`.help` pour l'instant).
    pub fn with_defaults() -> Self {
        Self::new(vec![Arc::new(HelpCommandHandler)])
    }

    /// Enregistre (ou remplace) un handler.
    pub fn with_handler(mut self, handler: Arc<dyn CommandHandler>) -> Self {
        self.handlers.insert(handler.command(), handler);
        self
    }

    /// Retourne le handler d'une commande, s'il est implémenté.
    pub fn handler(&self, name: CommandName) -> Option<&Arc<dyn CommandHandler>> {
        self.handlers.get(&name)
    }

    /// Analyse `text` et exécute le handler correspondant.
    ///
    /// La réponse retournée est toujours tronquée aux limites Telegram. Les événements
    /// `command.unknown`, `command.unhandled`, `command.completed` et `command.failed`
    /// sont journalisés comme dans la version NestJS.
    pub async fn dispatch(&self, text: &str, context: &CommandContext) -> CommandReply {
        let started = Instant::now();
        let Some(command) = parse(text) else {
            tracing::warn!(
                event = "command.unknown",
                userId = context.user_id.0,
                text = %text,
                "command.unknown"
            );
            return truncate_reply(CommandReply::text(UNKNOWN_COMMAND_TEXT), REPLY_TEXT_LIMIT);
        };
        let Some(handler) = self.handlers.get(&command.name) else {
            tracing::warn!(
                event = "command.unhandled",
                command = command.name.as_str(),
                userId = context.user_id.0,
                "command.unhandled"
            );
            return truncate_reply(CommandReply::text(UNKNOWN_COMMAND_TEXT), REPLY_TEXT_LIMIT);
        };
        match handler.execute(&command, context).await {
            Ok(reply) => {
                tracing::info!(
                    event = "command.completed",
                    command = command.name.as_str(),
                    userId = context.user_id.0,
                    durationMs = elapsed_ms(started),
                    "command.completed"
                );
                truncate_reply(reply, REPLY_TEXT_LIMIT)
            }
            Err(error) => {
                tracing::error!(
                    event = "command.failed",
                    command = command.name.as_str(),
                    userId = context.user_id.0,
                    durationMs = elapsed_ms(started),
                    err = %error,
                    "command.failed"
                );
                truncate_reply(CommandReply::text(COMMAND_ERROR_TEXT), REPLY_TEXT_LIMIT)
            }
        }
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::handlers::HELP_TEXT;
    use crate::commands::parser::ParsedCommand;
    use crate::commands::reply::TextBuilder;
    use crate::domain::{ChatId, MessageId, TelegramUserId};
    use crate::error::CoreError;

    fn context() -> CommandContext {
        CommandContext {
            user_id: TelegramUserId(42),
            chat_id: ChatId(42),
            message_id: MessageId(7),
            reply: None,
            entities: Vec::new(),
            raw_text: String::new(),
        }
    }

    struct LongReplyHandler;

    #[async_trait::async_trait]
    impl CommandHandler for LongReplyHandler {
        fn command(&self) -> CommandName {
            CommandName::Rappel
        }

        async fn execute(
            &self,
            _command: &ParsedCommand,
            _context: &CommandContext,
        ) -> Result<CommandReply, CoreError> {
            Ok(TextBuilder::new()
                .line("long")
                .link("Début", "https://t.me/a")
                .push("x".repeat(5000))
                .build())
        }
    }

    struct FailingHandler;

    #[async_trait::async_trait]
    impl CommandHandler for FailingHandler {
        fn command(&self) -> CommandName {
            CommandName::Sondage
        }

        async fn execute(
            &self,
            _command: &ParsedCommand,
            _context: &CommandContext,
        ) -> Result<CommandReply, CoreError> {
            Err(CoreError::Serialization("boom".to_owned()))
        }
    }

    #[tokio::test]
    async fn dispatches_help() {
        let service = CommandService::with_defaults();
        let reply = service.dispatch(".help", &context()).await;
        assert_eq!(reply.text, HELP_TEXT);
    }

    #[tokio::test]
    async fn unknown_command_returns_legacy_message() {
        let service = CommandService::with_defaults();
        let reply = service.dispatch(".option 12345 2", &context()).await;
        assert_eq!(reply.text, UNKNOWN_COMMAND_TEXT);
        let reply = service.dispatch("bonjour", &context()).await;
        assert_eq!(reply.text, UNKNOWN_COMMAND_TEXT);
    }

    #[tokio::test]
    async fn recognized_but_unimplemented_command_returns_unknown_message() {
        let service = CommandService::with_defaults();
        for text in [".rappel", ".sondage status", ".uncible"] {
            let reply = service.dispatch(text, &context()).await;
            assert_eq!(reply.text, UNKNOWN_COMMAND_TEXT, "{text}");
        }
    }

    #[tokio::test]
    async fn handler_errors_return_generic_message() {
        let service = CommandService::with_defaults().with_handler(Arc::new(FailingHandler));
        let reply = service.dispatch(".sondage status", &context()).await;
        assert_eq!(reply.text, COMMAND_ERROR_TEXT);
    }

    #[tokio::test]
    async fn replies_are_truncated_to_telegram_limit() {
        let service = CommandService::with_defaults().with_handler(Arc::new(LongReplyHandler));
        let reply = service.dispatch(".rappel", &context()).await;
        assert!(crate::telegram::utf16::utf16_len(&reply.text) <= REPLY_TEXT_LIMIT);
        assert!(reply.text.ends_with('…'));
        assert_eq!(reply.entities.len(), 1);
    }

    #[test]
    fn builds_context_from_incoming_message() {
        use crate::domain::{Entity, IncomingMessage, ReplyRef};
        let message = IncomingMessage {
            chat_id: ChatId(10),
            sender_id: TelegramUserId(20),
            message_id: MessageId(30),
            outgoing: true,
            raw_text: ".help".to_owned(),
            entities: vec![Entity::new("MessageEntityBold", 0, 5)],
            reply: Some(ReplyRef {
                message_id: Some(MessageId(29)),
                poll_option: None,
            }),
        };
        let context = CommandContext::from_message(&message);
        assert_eq!(context.user_id, TelegramUserId(20));
        assert_eq!(context.chat_id, ChatId(10));
        assert_eq!(context.message_id, MessageId(30));
        assert_eq!(context.entities.len(), 1);
        assert_eq!(
            context.reply.as_ref().and_then(|reply| reply.message_id),
            Some(MessageId(29))
        );
    }
}
