//! Service des rappels liés aux options de sondage.

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::commands::CommandContext;
use crate::db::repos;
use crate::domain::status::trigger_type;
use crate::domain::{ChatId, MessageId, TelegramUserId};
use crate::error::CoreError;
use crate::services::audience::PollAudienceService;
use crate::telegram::TelegramGateway;
use crate::time::TimestampMillis;

/// Cible d'un rappel résolue depuis une réponse à une option de sondage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReminderTarget {
    /// Référence externe `<pollId>:<base64(option)>`.
    pub ext_ref: String,
    /// Texte de l'option sélectionnée.
    pub option_text: String,
    /// Chat contenant le sondage.
    pub chat_id: ChatId,
    /// Identifiant du message du sondage.
    pub poll_message_id: MessageId,
}

pub struct ReminderService {
    pool: SqlitePool,
    telegram: Arc<dyn TelegramGateway>,
    audience: Arc<PollAudienceService>,
}

impl ReminderService {
    pub fn new(pool: SqlitePool, telegram: Arc<dyn TelegramGateway>) -> Self {
        let audience = Arc::new(PollAudienceService::new(pool.clone()));
        Self {
            pool,
            telegram,
            audience,
        }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn telegram(&self) -> &Arc<dyn TelegramGateway> {
        &self.telegram
    }

    pub fn audience(&self) -> &Arc<PollAudienceService> {
        &self.audience
    }

    /// Résout le sondage et l'option depuis le message répondu par la commande.
    pub async fn resolve_from_reply(
        &self,
        context: &CommandContext,
    ) -> Result<ReminderTarget, CoreError> {
        let reply = context
            .reply
            .as_ref()
            .ok_or_else(|| not_found("Répondez à une option de sondage avec .rappel."))?;
        let poll_option = reply
            .poll_option
            .as_ref()
            .ok_or_else(|| not_found("Répondez à une option de sondage avec .rappel."))?;
        let poll_message_id = reply
            .message_id
            .ok_or_else(|| not_found("Message du sondage introuvable."))?;

        let snapshot = self
            .telegram
            .get_poll_message(context.chat_id, poll_message_id)
            .await?
            .ok_or_else(|| not_found("Le message parent n’est pas un sondage."))?;

        let selected = snapshot
            .options
            .iter()
            .find(|option| &option.option == poll_option)
            .ok_or_else(|| not_found("Option de sondage introuvable."))?;

        Ok(ReminderTarget {
            ext_ref: format!("{}:{}", snapshot.poll_id, selected.option.to_base64()),
            option_text: selected.text.clone(),
            chat_id: context.chat_id,
            poll_message_id,
        })
    }

    /// Désinscrit l'utilisateur du rappel de l'option répondue (`.uncible`).
    ///
    /// Annule ses envois actifs, passe l'abonnement en `OPT_OUT` et efface son pointeur
    /// `current_reminder_ref` s'il pointait sur ce rappel. Le déclencheur global n'est pas
    /// désactivé (même comportement que la version NestJS).
    pub async fn remove_from_reply(
        &self,
        user_id: TelegramUserId,
        context: &CommandContext,
    ) -> Result<String, CoreError> {
        let target = self.resolve_from_reply(context).await?;

        if let Some(trigger) =
            repos::find_trigger(&self.pool, trigger_type::POLL_OPTION, &target.ext_ref).await?
        {
            self.audience
                .mark_opt_out(user_id, &trigger.workflow_id)
                .await?;
            tracing::info!(
                event = "reminder.opt_out",
                userId = user_id.0,
                workflowId = %trigger.workflow_id,
                extRef = %target.ext_ref,
                "reminder.opt_out"
            );
        }

        if let Some(user) = repos::get_user(&self.pool, user_id.0).await?
            && user.current_reminder_ref.as_deref() == Some(target.ext_ref.as_str())
        {
            repos::update_current_reminder_ref(&self.pool, user_id.0, None, TimestampMillis::now())
                .await?;
        }

        Ok(format!("Rappel supprimé : {}", target.option_text))
    }
}

fn not_found(message: &str) -> CoreError {
    CoreError::NotFound(message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandContext;
    use crate::db::models::{
        DeliveryRow, ExecutionTaskRow, SubscriptionRow, TriggerRow, WorkflowStepRow,
    };
    use crate::db::repos::{
        insert_delivery, insert_execution_task, insert_subscription, insert_trigger, insert_user,
        insert_workflow, insert_workflow_step,
    };
    use crate::domain::status::{delivery, subscription, task};
    use crate::domain::{
        Entity, MessageId, OptionBytes, PollOptionSnapshot, PollSnapshot, ReplyRef, TelegramUserId,
    };
    use crate::telegram::TelegramGateway;
    use crate::test_support::{FakeTelegramGateway, TestDb};

    const POLL_ID: i64 = 777;
    const CHAT_ID: ChatId = ChatId(-100_123);
    const POLL_MESSAGE_ID: MessageId = MessageId(100);

    fn option(value: &str) -> OptionBytes {
        OptionBytes::from_base64(value).unwrap()
    }

    fn poll_snapshot() -> PollSnapshot {
        PollSnapshot {
            poll_id: POLL_ID,
            question: "Question ?".to_owned(),
            options: vec![
                PollOptionSnapshot {
                    option: option("MA=="),
                    text: "Oui".to_owned(),
                },
                PollOptionSnapshot {
                    option: option("MQ=="),
                    text: "Non".to_owned(),
                },
            ],
            public_voters: true,
            closed: false,
            multiple_choice: false,
            quiz: false,
        }
    }

    fn context_with_option(option_base64: &str) -> CommandContext {
        CommandContext {
            user_id: TelegramUserId(42),
            chat_id: CHAT_ID,
            message_id: MessageId(200),
            reply: Some(ReplyRef {
                message_id: Some(POLL_MESSAGE_ID),
                poll_option: Some(option(option_base64)),
            }),
            entities: Vec::<Entity>::new(),
        }
    }

    async fn seed(tag: &str) -> TestDb {
        let db = TestDb::new().await;
        let now = TimestampMillis::now();
        insert_workflow(&db.pool, "wf-1", &format!("Rappel - Oui {tag}"), true)
            .await
            .unwrap();
        insert_trigger(
            &db.pool,
            &TriggerRow {
                id: "trig-1".into(),
                workflow_id: "wf-1".into(),
                trigger_type: trigger_type::POLL_OPTION.into(),
                ext_ref: "777:MA==".into(),
                is_active: true,
                status: "EN_ATTENTE".into(),
            },
        )
        .await
        .unwrap();
        insert_workflow_step(
            &db.pool,
            &WorkflowStepRow {
                id: "step-1".into(),
                workflow_id: "wf-1".into(),
                step_order: 1,
                action_type: "SEND_MESSAGE".into(),
                config_payload: r#"{"send":false,"text":"","replyToOption":true}"#.into(),
            },
        )
        .await
        .unwrap();
        insert_user(&db.pool, 42, now).await.unwrap();
        repos::update_current_reminder_ref(&db.pool, 42, Some("777:MA=="), now)
            .await
            .unwrap();
        insert_subscription(
            &db.pool,
            &SubscriptionRow {
                id: "sub-1".into(),
                user_id: 42,
                workflow_id: "wf-1".into(),
                status: subscription::ACTIVE.into(),
                created_at: now,
            },
        )
        .await
        .unwrap();

        // Un envoi encore actif et un envoi déjà terminé.
        insert_delivery(
            &db.pool,
            &DeliveryRow {
                id: "del-active".into(),
                user_id: 42,
                trigger_id: "trig-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                mode: "IMMEDIATE".into(),
                status: delivery::PENDING.into(),
                chat_id: Some("42".into()),
                run_id: None,
                external_message_id: None,
                scheduled_for: Some(now),
                sent_at: None,
                attempts: 0,
                last_error: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        insert_delivery(
            &db.pool,
            &DeliveryRow {
                id: "del-done".into(),
                user_id: 42,
                trigger_id: "trig-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                mode: "IMMEDIATE".into(),
                status: delivery::DONE.into(),
                chat_id: Some("42".into()),
                run_id: None,
                external_message_id: None,
                scheduled_for: Some(now),
                sent_at: Some(now),
                attempts: 1,
                last_error: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        insert_execution_task(
            &db.pool,
            &ExecutionTaskRow {
                id: "task-active".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                run_at: now,
                status: task::PENDING.into(),
                attempts: 0,
                external_id: None,
                delivery_id: Some("del-active".into()),
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        db
    }

    fn service(db: &TestDb, gateway: Arc<dyn TelegramGateway>) -> ReminderService {
        ReminderService::new(db.pool.clone(), gateway)
    }

    #[tokio::test]
    async fn resolves_target_from_reply() {
        let db = seed("resolve").await;
        let gateway = Arc::new(FakeTelegramGateway::new().with_poll(poll_snapshot()));
        let service = service(&db, gateway);
        let target = service
            .resolve_from_reply(&context_with_option("MA=="))
            .await
            .unwrap();
        assert_eq!(target.ext_ref, "777:MA==");
        assert_eq!(target.option_text, "Oui");
        assert_eq!(target.chat_id, CHAT_ID);
        assert_eq!(target.poll_message_id, POLL_MESSAGE_ID);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn rejects_missing_or_unknown_option() {
        let db = seed("notfound").await;
        let gateway = Arc::new(FakeTelegramGateway::new().with_poll(poll_snapshot()));
        let service = service(&db, gateway);

        let no_reply = CommandContext {
            reply: None,
            ..context_with_option("MA==")
        };
        assert!(matches!(
            service.resolve_from_reply(&no_reply).await,
            Err(CoreError::NotFound(message)) if message.contains("Répondez à une option")
        ));

        let unknown = context_with_option("Mg==");
        assert!(matches!(
            service.resolve_from_reply(&unknown).await,
            Err(CoreError::NotFound(message)) if message.contains("Option de sondage introuvable")
        ));
        db.cleanup().await;
    }

    #[tokio::test]
    async fn rejects_reply_target_that_is_not_a_poll() {
        let db = seed("notpoll").await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let service = service(&db, gateway);
        assert!(matches!(
            service
                .resolve_from_reply(&context_with_option("MA=="))
                .await,
            Err(CoreError::NotFound(message)) if message.contains("n’est pas un sondage")
        ));
        db.cleanup().await;
    }

    #[tokio::test]
    async fn uncible_opts_out_and_cancels_active_deliveries() {
        let db = seed("uncible").await;
        let gateway = Arc::new(FakeTelegramGateway::new().with_poll(poll_snapshot()));
        let service = service(&db, gateway);

        let message = service
            .remove_from_reply(TelegramUserId(42), &context_with_option("MA=="))
            .await
            .unwrap();
        assert_eq!(message, "Rappel supprimé : Oui");

        let subscription = repos::find_subscription(&db.pool, 42, "wf-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(subscription.status, subscription::OPT_OUT);

        let active = repos::get_delivery(&db.pool, "del-active")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active.status, delivery::CANCELLED);
        let done = repos::get_delivery(&db.pool, "del-done")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.status, delivery::DONE);
        let active_task = repos::get_execution_task(&db.pool, "task-active")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active_task.status, task::CANCELLED);

        let user = repos::get_user(&db.pool, 42).await.unwrap().unwrap();
        assert!(user.current_reminder_ref.is_none());
        // Le déclencheur global n'est pas désactivé.
        let trigger = repos::get_trigger(&db.pool, "trig-1")
            .await
            .unwrap()
            .unwrap();
        assert!(trigger.is_active);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn uncible_without_known_trigger_still_clears_pointer() {
        let db = seed("notrigger").await;
        // Autre option que celle du déclencheur seedé.
        let gateway = Arc::new(FakeTelegramGateway::new().with_poll(poll_snapshot()));
        let service = service(&db, gateway);
        let message = service
            .remove_from_reply(TelegramUserId(42), &context_with_option("MQ=="))
            .await
            .unwrap();
        assert_eq!(message, "Rappel supprimé : Non");
        // L'abonnement n'a pas été touché (pas de déclencheur correspondant).
        let subscription = repos::find_subscription(&db.pool, 42, "wf-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(subscription.status, subscription::ACTIVE);
        // Le pointeur pointait sur MA== : il reste inchangé.
        let user = repos::get_user(&db.pool, 42).await.unwrap().unwrap();
        assert_eq!(user.current_reminder_ref.as_deref(), Some("777:MA=="));
        db.cleanup().await;
    }
}
