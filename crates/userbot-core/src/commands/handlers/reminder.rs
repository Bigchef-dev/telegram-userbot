//! Commande `.rappel` : sélection, liste, configuration, envoi et planification.

use std::sync::Arc;

use async_trait::async_trait;

use crate::commands::handler::{CommandContext, CommandHandler};
use crate::commands::parser::{CommandName, ParsedCommand};
use crate::commands::reply::CommandReply;
use crate::error::CoreError;
use crate::schedule::ScheduleError;
use crate::services::ReminderService;
use crate::services::reminder::reply_text_entities;

/// Nombre d'utilisateurs listés par `.rappel users`.
pub const USERS_LIMIT: i64 = 20;

/// Aide affichée pour une syntaxe non reconnue.
pub const RAPPEL_USAGE: &str = "Usage:
.rappel [en réponse à une option]
.rappel list | .rappel users | .rappel select <n> | .rappel status | .rappel forget | .rappel delete
.rappel msg <message> | .rappel send
.rappel planifier <quand> — ex. demain 9h, 24/12 18h30, 18h30, 2026-12-24T18:00Z
.rappel set <EN_ATTENTE|SCHEDULED|EN_COURS|FERME>";

/// Réponse quand une date est reconnue sans heure (`.rappel planifier demain`).
pub const MISSING_TIME_TEXT: &str = "Précisez l’heure (ex. : demain 9h, 24/12 18h30).";

/// Réponse quand `.rappel set` est utilisé sans état.
pub const SET_USAGE: &str = "Usage: .rappel set <état>
États : EN_ATTENTE, SCHEDULED, EN_COURS, FERME";

/// Réponse après l'enregistrement du message du rappel.
pub const MESSAGE_SAVED_TEXT: &str = "Message du rappel enregistré.";

/// Handler de `.rappel`.
pub struct ReminderCommandHandler {
    reminders: Arc<ReminderService>,
}

impl ReminderCommandHandler {
    pub fn new(reminders: Arc<ReminderService>) -> Self {
        Self { reminders }
    }
}

/// Retire le mot-clé et les espaces qui le suivent des arguments bruts.
fn after_keyword<'a>(raw_args: &'a str, keyword: &str) -> &'a str {
    let rest = raw_args.strip_prefix(keyword).unwrap_or(raw_args);
    rest.trim_start()
}

fn is_index(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

#[async_trait]
impl CommandHandler for ReminderCommandHandler {
    fn command(&self) -> CommandName {
        CommandName::Rappel
    }

    async fn execute(
        &self,
        command: &ParsedCommand,
        context: &CommandContext,
    ) -> Result<CommandReply, CoreError> {
        let action = command.args.first().map(String::as_str);
        let args = command.args.get(1..).unwrap_or_default();
        let text = |value: String| CommandReply::text(value);

        match action {
            None => {
                let replies_to_option = context
                    .reply
                    .as_ref()
                    .and_then(|reply| reply.poll_option.as_ref())
                    .is_some();
                if replies_to_option {
                    Ok(text(
                        self.reminders
                            .select_from_reply(context.user_id, context)
                            .await?,
                    ))
                } else {
                    Ok(text(self.reminders.list(context.user_id).await?))
                }
            }
            Some("list") => Ok(text(self.reminders.list(context.user_id).await?)),
            Some("users") => self.reminders.users(USERS_LIMIT).await,
            Some("status") => self.reminders.status(context.user_id).await,
            Some("forget") => Ok(text(self.reminders.forget(context.user_id).await?)),
            Some("delete") => Ok(text(self.reminders.delete(context.user_id).await?)),
            Some("set") => {
                let state = after_keyword(&command.raw_args, "set").trim();
                if state.is_empty() {
                    return Ok(text(SET_USAGE.to_owned()));
                }
                Ok(text(
                    self.reminders
                        .set_option_status(context.user_id, state)
                        .await?,
                ))
            }
            Some("select") if args.first().is_some_and(|value| is_index(value)) => {
                let index: i64 = args
                    .first()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0);
                Ok(text(
                    self.reminders
                        .select_by_index(context.user_id, index)
                        .await?,
                ))
            }
            Some("msg") => {
                let message = after_keyword(&command.raw_args, "msg");
                if message.trim().is_empty() {
                    return Ok(text(RAPPEL_USAGE.to_owned()));
                }
                let entities = reply_text_entities(&context.raw_text, message, &context.entities);
                self.reminders
                    .configure_message(context.user_id, message, entities)
                    .await?;
                Ok(text(MESSAGE_SAVED_TEXT.to_owned()))
            }
            Some("send") if args.is_empty() => {
                Ok(text(self.reminders.send(context.user_id).await?))
            }
            Some("planifier") => {
                let when = after_keyword(&command.raw_args, "planifier").trim();
                if when.is_empty() {
                    return Ok(text(RAPPEL_USAGE.to_owned()));
                }
                match self.reminders.parse_schedule(when) {
                    Ok(run_at) => Ok(text(self.reminders.plan(context.user_id, run_at).await?)),
                    Err(ScheduleError::MissingTime) => Ok(text(MISSING_TIME_TEXT.to_owned())),
                    Err(_) => Ok(text(RAPPEL_USAGE.to_owned())),
                }
            }
            _ => Ok(text(RAPPEL_USAGE.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::COMMAND_ERROR_TEXT;
    use crate::commands::CommandService;
    use crate::commands::handlers::reminder::{MESSAGE_SAVED_TEXT, RAPPEL_USAGE, SET_USAGE};
    use crate::domain::{
        ChatId, Entity, MessageId, OptionBytes, PollOptionSnapshot, PollSnapshot, ReplyRef,
        TelegramUserId,
    };
    use crate::schedule::ScheduleClock;
    use crate::services::payload::WorkflowPayload;
    use crate::services::reminder::NO_CURRENT_REMINDER_TEXT;
    use crate::test_support::{FakeTelegramGateway, TestDb};
    use crate::time::TimestampMillis;

    const CHAT_ID: ChatId = ChatId(-100_123);

    fn service(db: &TestDb, gateway: Arc<FakeTelegramGateway>) -> CommandService {
        let reminders = Arc::new(ReminderService::new(
            db.pool.clone(),
            gateway,
            crate::clock::Clock::system(),
            ScheduleClock::default(),
        ));
        CommandService::new(vec![Arc::new(ReminderCommandHandler::new(reminders))])
    }

    fn gateway() -> Arc<FakeTelegramGateway> {
        Arc::new(FakeTelegramGateway::new().with_poll(PollSnapshot {
            poll_id: 777,
            question: "Question ?".to_owned(),
            options: vec![
                PollOptionSnapshot {
                    option: OptionBytes::from_base64("MA==").unwrap(),
                    text: "Oui".to_owned(),
                },
                PollOptionSnapshot {
                    option: OptionBytes::from_base64("MQ==").unwrap(),
                    text: "Non".to_owned(),
                },
            ],
            public_voters: true,
            closed: false,
            multiple_choice: false,
            quiz: false,
        }))
    }

    fn option_reply() -> ReplyRef {
        ReplyRef {
            message_id: Some(MessageId(100)),
            poll_option: Some(OptionBytes::from_base64("MA==").unwrap()),
        }
    }

    fn context(raw_text: &str, reply: Option<ReplyRef>) -> CommandContext {
        CommandContext {
            user_id: TelegramUserId(42),
            chat_id: CHAT_ID,
            message_id: MessageId(200),
            reply,
            entities: Vec::new(),
            raw_text: raw_text.to_owned(),
        }
    }

    #[tokio::test]
    async fn invalid_syntax_returns_usage() {
        let db = TestDb::new().await;
        let service = service(&db, gateway());
        for text in [
            ".rappel inconnu",
            ".rappel select abc",
            ".rappel select",
            ".rappel planifier",
            ".rappel planifier 2026-01-01 extra",
            ".rappel planifier demain 25h",
            ".rappel msg",
            ".rappel send extra",
        ] {
            let reply = service.dispatch(text, &context(text, None)).await;
            assert_eq!(reply.text, RAPPEL_USAGE, "{text}");
        }
        db.cleanup().await;
    }

    #[tokio::test]
    async fn set_without_state_returns_help() {
        let db = TestDb::new().await;
        let service = service(&db, gateway());
        let text = ".rappel set";
        assert_eq!(
            service.dispatch(text, &context(text, None)).await.text,
            SET_USAGE
        );
        db.cleanup().await;
    }

    #[tokio::test]
    async fn empty_state_messages() {
        let db = TestDb::new().await;
        let service = service(&db, gateway());
        for (text, expected) in [
            (".rappel", "Aucun rappel configuré."),
            (".rappel list", "Aucun rappel configuré."),
            (".rappel status", NO_CURRENT_REMINDER_TEXT),
            (".rappel users", "Aucun utilisateur enregistré."),
            (".rappel forget", "Aucun rappel courant à oublier."),
            (".rappel delete", "Aucun rappel courant à supprimer."),
        ] {
            let reply = service.dispatch(text, &context(text, None)).await;
            assert_eq!(reply.text, expected, "{text}");
        }
        db.cleanup().await;
    }

    #[tokio::test]
    async fn selects_reminder_from_reply_then_lists_selects_and_sets_status() {
        let db = TestDb::new().await;
        let service = service(&db, gateway());

        let reply = service
            .dispatch(".rappel", &context(".rappel", Some(option_reply())))
            .await;
        assert_eq!(reply.text, "Rappel sélectionné : Oui");

        let reply = service
            .dispatch(".rappel list", &context(".rappel list", None))
            .await;
        assert_eq!(reply.text, "→ 1. Rappel - Oui");

        let reply = service
            .dispatch(".rappel select 1", &context(".rappel select 1", None))
            .await;
        assert_eq!(reply.text, "Rappel courant : Rappel - Oui");

        let reply = service
            .dispatch(
                ".rappel set en_cours",
                &context(".rappel set en_cours", None),
            )
            .await;
        assert!(reply.text.starts_with(
            "État de l'option : EN_ATTENTE → EN_COURS\nRappel courant : Rappel - Oui"
        ));

        let reply = service
            .dispatch(".rappel status", &context(".rappel status", None))
            .await;
        assert!(reply.text.contains("Rappel courant : Rappel - Oui"));
        db.cleanup().await;
    }

    #[tokio::test]
    async fn msg_stores_text_and_sliced_entities() {
        let db = TestDb::new().await;
        let service = service(&db, gateway());
        service
            .dispatch(".rappel", &context(".rappel", Some(option_reply())))
            .await;

        let text = ".rappel msg Bonjour";
        let mut ctx = context(text, None);
        ctx.entities = vec![Entity::new("MessageEntityBold", 12, 7)];
        let reply = service.dispatch(text, &ctx).await;
        assert_eq!(reply.text, MESSAGE_SAVED_TEXT);

        let triggers = crate::db::repos::list_active_triggers_with_workflow(
            &db.pool,
            crate::domain::status::trigger_type::POLL_OPTION,
        )
        .await
        .unwrap();
        assert_eq!(triggers.len(), 1);
        let steps = crate::db::repos::list_steps_by_workflow(&db.pool, &triggers[0].1.id)
            .await
            .unwrap();
        let payload = WorkflowPayload::parse(&steps[0].config_payload).unwrap();
        assert_eq!(payload.text, "Bonjour");
        assert_eq!(payload.entities.len(), 1);
        assert_eq!(payload.entities[0].class_name, "MessageEntityBold");
        assert_eq!(payload.entities[0].offset, 0);
        assert_eq!(payload.entities[0].length, 7);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn send_without_message_fails_with_generic_error() {
        let db = TestDb::new().await;
        let service = service(&db, gateway());
        service
            .dispatch(".rappel", &context(".rappel", Some(option_reply())))
            .await;
        let reply = service
            .dispatch(".rappel send", &context(".rappel send", None))
            .await;
        assert_eq!(reply.text, COMMAND_ERROR_TEXT);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn planifier_requires_an_explicit_hour() {
        let db = TestDb::new().await;
        let service = service(&db, gateway());
        service
            .dispatch(".rappel", &context(".rappel", Some(option_reply())))
            .await;
        for text in [".rappel planifier demain", ".rappel planifier 24/12"] {
            let reply = service.dispatch(text, &context(text, None)).await;
            assert_eq!(reply.text, MISSING_TIME_TEXT, "{text}");
        }
        db.cleanup().await;
    }

    #[tokio::test]
    async fn planifier_accepts_iso_and_simple_formats() {
        let db = TestDb::new().await;
        let service = service(&db, gateway());
        service
            .dispatch(".rappel", &context(".rappel", Some(option_reply())))
            .await;
        service
            .dispatch(".rappel msg Bonjour", &context(".rappel msg Bonjour", None))
            .await;

        let run_at = TimestampMillis(TimestampMillis::now().0 + 3_600_000);
        let text = format!(".rappel planifier {}", run_at.to_rfc3339());
        let reply = service.dispatch(&text, &context(&text, None)).await;
        assert_eq!(
            reply.text,
            format!(
                "Rappel planifié pour 1 destinataire(s) {}.",
                ScheduleClock::default().describe(run_at)
            )
        );

        // Saisie naturelle : « demain 9h » est toujours au moins à 1 minute dans le futur.
        let text = ".rappel planifier demain 9h";
        let reply = service.dispatch(text, &context(text, None)).await;
        assert!(
            reply
                .text
                .starts_with("Rappel planifié pour 1 destinataire(s) le "),
            "{}",
            reply.text
        );
        assert!(reply.text.contains("UTC"), "{}", reply.text);
        db.cleanup().await;
    }
}
