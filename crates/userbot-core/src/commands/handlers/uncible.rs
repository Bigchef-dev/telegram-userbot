//! Commande `.uncible` : désinscription de l'utilisateur du rappel d'une option.

use std::sync::Arc;

use async_trait::async_trait;

use crate::commands::handler::{CommandContext, CommandHandler};
use crate::commands::parser::{CommandName, ParsedCommand};
use crate::commands::reply::CommandReply;
use crate::error::CoreError;
use crate::services::ReminderService;

/// Réponse quand la commande ne répond pas à une option de sondage.
pub const UNCIBLE_USAGE: &str = "Usage: répondez au message de l’option avec .uncible";

/// Handler de `.uncible`.
pub struct UncibleCommandHandler {
    reminders: Arc<ReminderService>,
}

impl UncibleCommandHandler {
    pub fn new(reminders: Arc<ReminderService>) -> Self {
        Self { reminders }
    }
}

#[async_trait]
impl CommandHandler for UncibleCommandHandler {
    fn command(&self) -> CommandName {
        CommandName::Uncible
    }

    async fn execute(
        &self,
        _command: &ParsedCommand,
        context: &CommandContext,
    ) -> Result<CommandReply, CoreError> {
        let replies_to_option = context
            .reply
            .as_ref()
            .and_then(|reply| reply.poll_option.as_ref())
            .is_some();
        if !replies_to_option {
            return Ok(CommandReply::text(UNCIBLE_USAGE));
        }
        let message = self
            .reminders
            .remove_from_reply(context.user_id, context)
            .await?;
        Ok(CommandReply::text(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandService;
    use crate::domain::{
        ChatId, MessageId, OptionBytes, PollOptionSnapshot, PollSnapshot, ReplyRef, TelegramUserId,
    };
    use crate::services::ReminderService;
    use crate::test_support::{FakeTelegramGateway, TestDb};

    fn context(reply: Option<ReplyRef>) -> CommandContext {
        CommandContext {
            user_id: TelegramUserId(42),
            chat_id: ChatId(-100_123),
            message_id: MessageId(200),
            reply,
            entities: Vec::new(),
            raw_text: String::new(),
        }
    }

    fn service(db: &TestDb) -> CommandService {
        let gateway = Arc::new(FakeTelegramGateway::new().with_poll(PollSnapshot {
            poll_id: 777,
            question: "Question ?".to_owned(),
            options: vec![PollOptionSnapshot {
                option: OptionBytes::from_base64("MA==").unwrap(),
                text: "Oui".to_owned(),
            }],
            public_voters: true,
            closed: false,
            multiple_choice: false,
            quiz: false,
        }));
        let reminders = Arc::new(ReminderService::new(
            db.pool.clone(),
            gateway,
            crate::clock::Clock::system(),
            crate::schedule::ScheduleClock::default(),
        ));
        CommandService::new(vec![Arc::new(UncibleCommandHandler::new(reminders))])
    }

    #[tokio::test]
    async fn replies_usage_without_option_reply() {
        let db = TestDb::new().await;
        let service = service(&db);
        let reply = service.dispatch(".uncible", &context(None)).await;
        assert_eq!(reply.text, UNCIBLE_USAGE);
        let reply = service
            .dispatch(
                ".uncible",
                &context(Some(ReplyRef {
                    message_id: Some(MessageId(100)),
                    poll_option: None,
                })),
            )
            .await;
        assert_eq!(reply.text, UNCIBLE_USAGE);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn removes_reminder_when_replying_to_option() {
        let db = TestDb::new().await;
        let service = service(&db);
        let reply = service
            .dispatch(
                ".uncible",
                &context(Some(ReplyRef {
                    message_id: Some(MessageId(100)),
                    poll_option: Some(OptionBytes::from_base64("MA==").unwrap()),
                })),
            )
            .await;
        assert_eq!(reply.text, "Rappel supprimé : Oui");
        db.cleanup().await;
    }

    #[tokio::test]
    async fn errors_bubble_as_generic_command_failure() {
        let db = TestDb::new().await;
        // Réponse à un message qui n'est pas un sondage : le gateway de test n'en connaît pas.
        let gateway_empty = Arc::new(FakeTelegramGateway::new());
        let reminders = Arc::new(ReminderService::new(
            db.pool.clone(),
            gateway_empty,
            crate::clock::Clock::system(),
            crate::schedule::ScheduleClock::default(),
        ));
        let service = CommandService::new(vec![Arc::new(UncibleCommandHandler::new(reminders))]);
        let reply = service
            .dispatch(
                ".uncible",
                &context(Some(ReplyRef {
                    message_id: Some(MessageId(100)),
                    poll_option: Some(OptionBytes::from_base64("MA==").unwrap()),
                })),
            )
            .await;
        assert_eq!(reply.text, crate::commands::COMMAND_ERROR_TEXT);
        db.cleanup().await;
    }
}
