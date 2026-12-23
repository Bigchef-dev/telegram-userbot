//! Exécution des tâches d'envoi : réservation atomique, envoi, reprise et échec définitif.

use std::sync::Arc;
use std::time::Duration;

use sqlx::SqlitePool;

use crate::clock::Clock;
use crate::db::repos;
use crate::domain::status::{
    MAX_SEND_ATTEMPTS, action_type, delivery, delivery_mode, retry_delay_ms, task,
};
use crate::domain::{ChatId, Entity, MessageId, SendMessageRequest, SentMessage, TelegramError};
use crate::error::CoreError;
use crate::services::payload::WorkflowPayload;
use crate::telegram::TelegramGateway;
use crate::telegram::utf16::utf16_len;
use crate::time::TimestampMillis;

/// Une tâche `PROCESSING` plus ancienne que ce délai est considérée abandonnée.
pub const STALE_PROCESSING_MS: i64 = 5 * 60 * 1000;
/// Libellé du lien ajouté quand la charge utile fournit `messageLink`.
pub const SURVEY_LINK_LABEL: &str = "Répondre au sondage";

/// Politique de reprise pour les envois hors file d'exécution (avis d'attente).
#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    pub max_attempts: i32,
    pub base_delay_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: MAX_SEND_ATTEMPTS,
            base_delay_ms: 15_000,
        }
    }
}

/// Envoie un message avec reprise : un flood wait est attendu puis retenté sans consommer
/// de tentative, les autres erreurs suivent un backoff exponentiel.
pub async fn send_with_retry(
    telegram: &dyn TelegramGateway,
    request: SendMessageRequest,
    policy: RetryPolicy,
) -> Result<SentMessage, TelegramError> {
    let max_attempts = policy.max_attempts.max(1);
    let mut failures = 0;
    let mut flood_waits = 0;
    loop {
        match telegram.send_message(request.clone()).await {
            Ok(sent) => return Ok(sent),
            Err(TelegramError::FloodWait { seconds }) => {
                if flood_waits >= max_attempts {
                    return Err(TelegramError::FloodWait { seconds });
                }
                flood_waits += 1;
                tokio::time::sleep(Duration::from_secs(u64::from(seconds.max(1)))).await;
            }
            Err(error) => {
                failures += 1;
                if failures >= max_attempts {
                    return Err(error);
                }
                let delay = policy
                    .base_delay_ms
                    .saturating_mul(1_u64 << (failures - 1).min(10));
                if delay > 0 {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
            }
        }
    }
}

#[derive(Debug)]
enum RunFailure {
    /// Échec définitif : aucune nouvelle tentative (charge utile inutilisable).
    Permanent(&'static str),
    /// Erreur Telegram : nouvelle tentative selon la politique d'envoi.
    Telegram(TelegramError),
}

pub struct ExecutionService {
    pool: SqlitePool,
    telegram: Arc<dyn TelegramGateway>,
    clock: Clock,
}

impl ExecutionService {
    pub fn new(pool: SqlitePool, telegram: Arc<dyn TelegramGateway>, clock: Clock) -> Self {
        Self {
            pool,
            telegram,
            clock,
        }
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn telegram(&self) -> &Arc<dyn TelegramGateway> {
        &self.telegram
    }

    /// Identifiants des tâches à traiter : `PENDING` échues ou `PROCESSING` abandonnées.
    pub async fn find_due_task_ids(&self) -> Result<Vec<String>, CoreError> {
        let now = self.clock.now();
        let stale_before = TimestampMillis(now.0 - STALE_PROCESSING_MS);
        repos::list_due_task_ids(&self.pool, now, stale_before, 50).await
    }

    /// Exécute une tâche si elle est disponible (réservation atomique).
    pub async fn execute(&self, task_id: &str) -> Result<(), CoreError> {
        let now = self.clock.now();
        let stale_before = TimestampMillis(now.0 - STALE_PROCESSING_MS);
        let claim = repos::claim_execution_task(&self.pool, task_id, now, stale_before).await?;
        if claim == repos::ClaimOutcome::NotClaimed {
            tracing::debug!(
                event = "execution.skipped",
                reason = "already_claimed",
                taskId = task_id,
                "execution.skipped"
            );
            return Ok(());
        }
        let reclaimed = claim == repos::ClaimOutcome::ReclaimedStale;

        let Some(task) = repos::get_execution_task(&self.pool, task_id).await? else {
            tracing::debug!(
                event = "execution.skipped",
                reason = "task_deleted",
                taskId = task_id,
                "execution.skipped"
            );
            return Ok(());
        };
        let attempts = task.attempts;

        let Some(delivery_id) = task.delivery_id.clone() else {
            tracing::warn!(
                event = "execution.cancelled",
                reason = "no_delivery",
                taskId = task_id,
                "execution.cancelled"
            );
            repos::update_execution_task_status(
                &self.pool,
                task_id,
                task::CANCELLED,
                attempts,
                self.clock.now(),
            )
            .await?;
            return Ok(());
        };
        let Some(delivery) = repos::get_delivery(&self.pool, &delivery_id).await? else {
            tracing::warn!(
                event = "execution.cancelled",
                reason = "delivery_missing",
                taskId = task_id,
                "execution.cancelled"
            );
            repos::update_execution_task_status(
                &self.pool,
                task_id,
                task::CANCELLED,
                attempts,
                self.clock.now(),
            )
            .await?;
            return Ok(());
        };

        let subscription = repos::get_subscription(&self.pool, &task.subscription_id).await?;
        let subscription_active = subscription.as_ref().is_some_and(|subscription| {
            subscription.status == crate::domain::status::subscription::ACTIVE
        });
        if !subscription_active
            || delivery.status == delivery::CANCELLED
            || delivery.status == delivery::UNSUBSCRIBED
        {
            let status = if delivery.status == delivery::UNSUBSCRIBED {
                delivery::UNSUBSCRIBED
            } else {
                delivery::CANCELLED
            };
            repos::finish_task_and_delivery(
                &self.pool,
                task_id,
                task::CANCELLED,
                &delivery_id,
                status,
                delivery.attempts,
                delivery.last_error.as_deref(),
                self.clock.now(),
            )
            .await?;
            return Ok(());
        }

        let started_at = self.clock.now();
        if !repos::start_delivery_sending(&self.pool, &delivery_id, attempts, started_at, reclaimed)
            .await?
        {
            tracing::debug!(
                event = "execution.skipped",
                reason = "delivery_cancelled",
                taskId = task_id,
                deliveryId = %delivery_id,
                "execution.skipped"
            );
            repos::update_execution_task_status(
                &self.pool,
                task_id,
                task::CANCELLED,
                attempts,
                self.clock.now(),
            )
            .await?;
            return Ok(());
        }

        let step = repos::get_workflow_step(&self.pool, &task.step_id).await?;
        let result = match step {
            Some(step) => {
                self.run(&step.action_type, &step.config_payload, &delivery)
                    .await
            }
            None => Err(RunFailure::Permanent("missing_step")),
        };

        let now = self.clock.now();
        match result {
            Ok(()) => {
                repos::mark_delivery_done_with_attempts(
                    &self.pool,
                    &delivery_id,
                    attempts,
                    now,
                    now,
                )
                .await?;
                repos::update_execution_task_status(
                    &self.pool,
                    task_id,
                    task::COMPLETED,
                    attempts,
                    now,
                )
                .await?;
                tracing::info!(
                    event = "execution.done",
                    taskId = task_id,
                    deliveryId = %delivery_id,
                    attempts = attempts,
                    "execution.done"
                );
            }
            Err(RunFailure::Permanent(reason)) => {
                tracing::error!(
                    event = "execution.failed",
                    taskId = task_id,
                    deliveryId = %delivery_id,
                    attempt = attempts,
                    reason = reason,
                    "execution.failed"
                );
                repos::finish_task_and_delivery(
                    &self.pool,
                    task_id,
                    task::FAILED,
                    &delivery_id,
                    delivery::FAILED,
                    attempts,
                    Some(reason),
                    now,
                )
                .await?;
            }
            Err(RunFailure::Telegram(TelegramError::FloodWait { seconds })) => {
                let run_at = TimestampMillis(now.0 + i64::from(seconds.max(1)) * 1000);
                let delivery_status = if delivery.mode == delivery_mode::SCHEDULED {
                    delivery::SCHEDULED
                } else {
                    delivery::PENDING
                };
                repos::reschedule_task_and_delivery(
                    &self.pool,
                    task_id,
                    run_at,
                    (attempts - 1).max(0),
                    &delivery_id,
                    delivery_status,
                    (attempts - 1).max(0),
                    Some(&format!("Flood wait Telegram : {seconds} s")),
                    now,
                )
                .await?;
                tracing::warn!(
                    event = "execution.flood_wait",
                    taskId = task_id,
                    deliveryId = %delivery_id,
                    seconds = seconds,
                    runAt = %run_at.to_rfc3339(),
                    "execution.flood_wait"
                );
            }
            Err(RunFailure::Telegram(error)) => {
                // Erreur permanente (compte désactivé, écriture refusée, pair invalide…) :
                // inutile de réessayer, `last_error` reçoit le code stable.
                let transient = error.is_transient();
                let message = if transient {
                    error.to_string()
                } else {
                    error.code().to_owned()
                };
                let will_retry = transient && attempts < MAX_SEND_ATTEMPTS;
                tracing::error!(
                    event = "execution.failed",
                    taskId = task_id,
                    deliveryId = %delivery_id,
                    attempt = attempts,
                    maxAttempts = MAX_SEND_ATTEMPTS,
                    willRetry = will_retry,
                    code = error.code(),
                    err = %error,
                    "execution.failed"
                );
                if will_retry {
                    let run_at = TimestampMillis(now.0 + retry_delay_ms(attempts));
                    repos::reschedule_task_and_delivery(
                        &self.pool,
                        task_id,
                        run_at,
                        attempts,
                        &delivery_id,
                        delivery::PENDING,
                        attempts,
                        Some(&message),
                        now,
                    )
                    .await?;
                } else {
                    repos::finish_task_and_delivery(
                        &self.pool,
                        task_id,
                        task::FAILED,
                        &delivery_id,
                        delivery::FAILED,
                        attempts,
                        Some(&message),
                        now,
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    async fn run(
        &self,
        action: &str,
        config_payload: &str,
        delivery: &crate::db::models::DeliveryRow,
    ) -> Result<(), RunFailure> {
        if action != action_type::SEND_MESSAGE {
            tracing::warn!(
                event = "execution.unsupported_action",
                actionType = action,
                "execution.unsupported_action"
            );
            return Err(RunFailure::Permanent("unsupported_action"));
        }
        let payload = WorkflowPayload::parse(config_payload).unwrap_or_default();
        let chat_id = delivery.chat_id.clone().or_else(|| payload.chat_id.clone());
        let Some(chat_id) = chat_id else {
            tracing::warn!(
                event = "execution.incomplete_payload",
                reason = "missing_chat",
                "execution.incomplete_payload"
            );
            return Err(RunFailure::Permanent("incomplete_payload"));
        };
        let Ok(chat_id_value) = chat_id.parse::<i64>() else {
            tracing::warn!(
                event = "execution.incomplete_payload",
                reason = "invalid_chat",
                chatId = %chat_id,
                "execution.incomplete_payload"
            );
            return Err(RunFailure::Permanent("incomplete_payload"));
        };
        if !payload.send || payload.text.is_empty() {
            tracing::warn!(
                event = "execution.incomplete_payload",
                reason = "missing_text_or_send",
                "execution.incomplete_payload"
            );
            return Err(RunFailure::Permanent("incomplete_payload"));
        }

        // DM : `chat_id` est le destinataire ; message de groupe : réponse au sondage.
        let reply_to = if payload.chat_id.as_deref() == Some(chat_id.as_str()) {
            payload.poll_message_id.map(MessageId)
        } else {
            None
        };
        let (text, entities) = build_message(&payload);
        let request = SendMessageRequest {
            chat_id: ChatId(chat_id_value),
            text,
            entities,
            reply_to,
            link_preview: true,
        };
        self.telegram
            .send_message(request)
            .await
            .map_err(RunFailure::Telegram)?;
        Ok(())
    }
}

/// Texte et entités réellement envoyés : ajoute le lien vers le sondage s'il est fourni
/// et absent du texte.
pub fn build_message(payload: &WorkflowPayload) -> (String, Vec<Entity>) {
    let text = payload.text.clone();
    let Some(link) = payload.message_link.as_deref() else {
        return (text, payload.entities.clone());
    };
    if text.contains(link) {
        return (text, payload.entities.clone());
    }
    let separator = if text.is_empty() { "" } else { "\n\n" };
    let offset = utf16_len(&text) + utf16_len(separator);
    let length = utf16_len(SURVEY_LINK_LABEL);
    let mut entities = payload.entities.clone();
    entities.push(
        Entity::new(
            "MessageEntityTextUrl",
            i32::try_from(offset).unwrap_or(i32::MAX),
            i32::try_from(length).unwrap_or(i32::MAX),
        )
        .with_extra("url", link.to_owned()),
    );
    (format!("{text}{separator}{SURVEY_LINK_LABEL}"), entities)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::{
        DeliveryRow, ExecutionTaskRow, SubscriptionRow, TriggerRow, WorkflowStepRow,
    };
    use crate::db::repos;
    use crate::domain::status::{delivery, subscription, task, trigger_type};
    use crate::domain::{ChatId, TelegramError};
    use crate::test_support::{FakeTelegramGateway, TestDb};

    const T0: TimestampMillis = TimestampMillis(1_792_710_317_916);

    struct Fixture {
        db: TestDb,
        delivery_id: String,
        task_id: String,
    }

    async fn seed(action_type: &str, payload: &str) -> Fixture {
        let db = TestDb::new().await;
        let now = T0;
        repos::insert_workflow(&db.pool, "wf-1", "Rappel - Oui", true)
            .await
            .unwrap();
        repos::insert_trigger(
            &db.pool,
            &TriggerRow {
                id: "trig-1".into(),
                workflow_id: "wf-1".into(),
                trigger_type: trigger_type::POLL_OPTION.into(),
                ext_ref: "777:MA==".into(),
                is_active: true,
                status: "EN_COURS".into(),
            },
        )
        .await
        .unwrap();
        repos::insert_workflow_step(
            &db.pool,
            &WorkflowStepRow {
                id: "step-1".into(),
                workflow_id: "wf-1".into(),
                step_order: 1,
                action_type: action_type.into(),
                config_payload: payload.into(),
            },
        )
        .await
        .unwrap();
        repos::insert_user(&db.pool, 42, now).await.unwrap();
        repos::insert_subscription(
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
        repos::insert_delivery(
            &db.pool,
            &DeliveryRow {
                id: "del-1".into(),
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
        repos::insert_execution_task(
            &db.pool,
            &ExecutionTaskRow {
                id: "task-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                run_at: now,
                status: task::PENDING.into(),
                attempts: 0,
                external_id: None,
                delivery_id: Some("del-1".into()),
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        Fixture {
            db,
            delivery_id: "del-1".into(),
            task_id: "task-1".into(),
        }
    }

    fn service(db: &TestDb, gateway: Arc<dyn TelegramGateway>) -> ExecutionService {
        ExecutionService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(TimestampMillis(1_792_710_317_916)),
        )
    }

    #[tokio::test]
    async fn sends_message_and_marks_delivery_done() {
        let fixture = seed(
            "SEND_MESSAGE",
            r#"{"send":true,"text":"Bonjour","replyToOption":true}"#,
        )
        .await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let execution = service(&fixture.db, gateway.clone());
        execution.execute(&fixture.task_id).await.unwrap();

        let sent = gateway.sent_messages();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].chat_id, ChatId(42));
        assert_eq!(sent[0].text, "Bonjour");
        assert_eq!(sent[0].reply_to, None);

        let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::DONE);
        assert_eq!(delivery.attempts, 1);
        assert!(delivery.sent_at.is_some());
        let task = repos::get_execution_task(&fixture.db.pool, &fixture.task_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::COMPLETED);
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn replies_to_poll_for_group_messages() {
        let fixture = seed(
            "SEND_MESSAGE",
            r#"{"send":true,"text":"Bonjour","chatId":"-100123","pollMessageId":55,"messageLink":"https://t.me/c/1/2"}"#,
        )
        .await;
        // Le rappel part dans le chat de l'option : `chat_id` de l'envoi = chat du sondage.
        repos::insert_delivery(
            &fixture.db.pool,
            &DeliveryRow {
                id: "del-group".into(),
                user_id: 42,
                trigger_id: "trig-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                mode: "IMMEDIATE".into(),
                status: delivery::PENDING.into(),
                chat_id: Some("-100123".into()),
                run_id: None,
                external_message_id: None,
                scheduled_for: None,
                sent_at: None,
                attempts: 0,
                last_error: None,
                created_at: T0,
                updated_at: T0,
            },
        )
        .await
        .unwrap();
        repos::insert_execution_task(
            &fixture.db.pool,
            &ExecutionTaskRow {
                id: "task-group".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                run_at: T0,
                status: task::PENDING.into(),
                attempts: 0,
                external_id: None,
                delivery_id: Some("del-group".into()),
                created_at: T0,
                updated_at: T0,
            },
        )
        .await
        .unwrap();
        let gateway = Arc::new(FakeTelegramGateway::new());
        let execution = service(&fixture.db, gateway.clone());
        execution.execute("task-group").await.unwrap();

        let sent = gateway.sent_messages();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].chat_id, ChatId(-100_123));
        assert_eq!(sent[0].reply_to, Some(MessageId(55)));
        assert_eq!(sent[0].text, "Bonjour\n\nRépondre au sondage");
        let entity = &sent[0].entities[0];
        assert_eq!(entity.class_name, "MessageEntityTextUrl");
        assert_eq!(entity.offset, 9);
        assert_eq!(entity.length, 19);
        assert_eq!(entity.string_field("url"), Some("https://t.me/c/1/2"));
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn fails_permanently_on_unsupported_action() {
        let fixture = seed("AUTRE_ACTION", r#"{"send":true,"text":"Bonjour"}"#).await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let execution = service(&fixture.db, gateway.clone());
        execution.execute(&fixture.task_id).await.unwrap();

        assert!(gateway.sent_messages().is_empty());
        let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::FAILED);
        assert_eq!(delivery.last_error.as_deref(), Some("unsupported_action"));
        let task = repos::get_execution_task(&fixture.db.pool, &fixture.task_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::FAILED);
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn fails_permanently_on_incomplete_payload() {
        let fixture = seed("SEND_MESSAGE", r#"{"send":false,"text":""}"#).await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let execution = service(&fixture.db, gateway.clone());
        execution.execute(&fixture.task_id).await.unwrap();

        let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::FAILED);
        assert_eq!(delivery.last_error.as_deref(), Some("incomplete_payload"));
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn fails_immediately_on_permanent_telegram_error() {
        for (error, code) in [
            (TelegramError::WriteForbidden, "write_forbidden"),
            (TelegramError::UserDeactivated, "user_deactivated"),
            (TelegramError::PeerInvalid, "peer_invalid"),
            (TelegramError::ChatForbidden, "chat_forbidden"),
        ] {
            let fixture = seed("SEND_MESSAGE", r#"{"send":true,"text":"Bonjour"}"#).await;
            let gateway = Arc::new(FakeTelegramGateway::new().with_send_errors(vec![error]));
            let execution = service(&fixture.db, gateway.clone());
            execution.execute(&fixture.task_id).await.unwrap();

            // Aucun retry : la tâche et l'envoi sont terminés dès le premier essai.
            assert_eq!(gateway.send_attempts(), 1, "{code}");
            let task = repos::get_execution_task(&fixture.db.pool, &fixture.task_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(task.status, task::FAILED, "{code}");
            assert_eq!(task.attempts, 1, "{code}");
            let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(delivery.status, delivery::FAILED, "{code}");
            assert_eq!(delivery.last_error.as_deref(), Some(code), "{code}");
            fixture.db.cleanup().await;
        }
    }

    #[tokio::test]
    async fn retries_with_backoff_then_fails_after_max_attempts() {
        let fixture = seed("SEND_MESSAGE", r#"{"send":true,"text":"Bonjour"}"#).await;
        let gateway = Arc::new(FakeTelegramGateway::new().with_send_errors(vec![
            TelegramError::Unavailable("boum".into()),
            TelegramError::Unavailable("boum".into()),
            TelegramError::Unavailable("boum".into()),
        ]));
        let execution = service(&fixture.db, gateway.clone());

        execution.execute(&fixture.task_id).await.unwrap();
        let task = repos::get_execution_task(&fixture.db.pool, &fixture.task_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::PENDING);
        assert_eq!(task.attempts, 1);
        let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::PENDING);
        assert_eq!(delivery.attempts, 1);
        assert!(
            delivery
                .last_error
                .as_deref()
                .is_some_and(|error| error.contains("boum"))
        );

        execution.execute(&fixture.task_id).await.unwrap();
        execution.execute(&fixture.task_id).await.unwrap();
        let task = repos::get_execution_task(&fixture.db.pool, &fixture.task_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::FAILED);
        let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::FAILED);
        assert_eq!(delivery.attempts, MAX_SEND_ATTEMPTS);
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn flood_wait_reschedules_without_consuming_attempt() {
        let fixture = seed("SEND_MESSAGE", r#"{"send":true,"text":"Bonjour"}"#).await;
        let gateway = Arc::new(
            FakeTelegramGateway::new()
                .with_send_errors(vec![TelegramError::FloodWait { seconds: 2 }]),
        );
        let execution = service(&fixture.db, gateway.clone());
        execution.execute(&fixture.task_id).await.unwrap();

        let task = repos::get_execution_task(&fixture.db.pool, &fixture.task_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::PENDING);
        assert_eq!(task.attempts, 0);
        assert!(task.run_at.0 > T0.0);
        let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::PENDING);
        assert_eq!(delivery.attempts, 0);
        assert_eq!(
            delivery.last_error.as_deref(),
            Some("Flood wait Telegram : 2 s")
        );
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn cancels_when_subscription_is_not_active() {
        let fixture = seed("SEND_MESSAGE", r#"{"send":true,"text":"Bonjour"}"#).await;
        repos::update_subscription_status(&fixture.db.pool, "sub-1", subscription::OPT_OUT)
            .await
            .unwrap();
        let gateway = Arc::new(FakeTelegramGateway::new());
        let execution = service(&fixture.db, gateway.clone());
        execution.execute(&fixture.task_id).await.unwrap();

        assert!(gateway.sent_messages().is_empty());
        let task = repos::get_execution_task(&fixture.db.pool, &fixture.task_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::CANCELLED);
        let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::CANCELLED);
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn lists_due_tasks_including_stale_processing() {
        let fixture = seed("SEND_MESSAGE", r#"{"send":true,"text":"Bonjour"}"#).await;
        let execution = service(&fixture.db, Arc::new(FakeTelegramGateway::new()));
        let due = execution.find_due_task_ids().await.unwrap();
        assert_eq!(due, vec!["task-1".to_owned()]);
        fixture.db.cleanup().await;
    }

    #[test]
    fn build_message_keeps_text_when_link_present_or_absent() {
        let mut payload = WorkflowPayload {
            text: "Salut".to_owned(),
            ..WorkflowPayload::default()
        };
        assert_eq!(build_message(&payload), ("Salut".to_owned(), vec![]));

        payload.message_link = Some("https://t.me/c/1/2".to_owned());
        let (text, entities) = build_message(&payload);
        assert_eq!(text, "Salut\n\nRépondre au sondage");
        assert_eq!(entities[0].offset, 7);
        assert_eq!(entities[0].length, 19);

        payload.text = "Voir https://t.me/c/1/2".to_owned();
        let (text, entities) = build_message(&payload);
        assert_eq!(text, "Voir https://t.me/c/1/2");
        assert!(entities.is_empty());
    }

    #[tokio::test]
    async fn send_with_retry_waits_flood_and_retries() {
        let gateway = FakeTelegramGateway::new().with_send_errors(vec![
            TelegramError::FloodWait { seconds: 0 },
            TelegramError::Unavailable("boum".into()),
        ]);
        let request = SendMessageRequest {
            chat_id: ChatId(42),
            text: "Bonjour".to_owned(),
            entities: vec![],
            reply_to: None,
            link_preview: false,
        };
        let policy = RetryPolicy {
            max_attempts: 2,
            base_delay_ms: 0,
        };
        let sent = send_with_retry(&gateway, request.clone(), policy)
            .await
            .unwrap();
        assert_eq!(sent.id.0, 1);
        assert_eq!(gateway.sent_messages().len(), 1);

        let failing = FakeTelegramGateway::new().with_send_errors(vec![
            TelegramError::Unavailable("a".into()),
            TelegramError::Unavailable("b".into()),
        ]);
        let error = send_with_retry(&failing, request, policy)
            .await
            .unwrap_err();
        assert!(matches!(error, TelegramError::Unavailable(message) if message == "b"));
    }
    #[tokio::test]
    async fn cancels_task_without_delivery_and_unsubscribed_delivery() {
        let fixture = seed("SEND_MESSAGE", r#"{"send":true,"text":"Bonjour"}"#).await;
        repos::insert_execution_task(
            &fixture.db.pool,
            &ExecutionTaskRow {
                id: "task-orphan".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                run_at: T0,
                status: task::PENDING.into(),
                attempts: 0,
                external_id: None,
                delivery_id: None,
                created_at: T0,
                updated_at: T0,
            },
        )
        .await
        .unwrap();
        repos::update_delivery_status(
            &fixture.db.pool,
            &fixture.delivery_id,
            delivery::UNSUBSCRIBED,
            0,
            None,
            T0,
        )
        .await
        .unwrap();

        let gateway = Arc::new(FakeTelegramGateway::new());
        let execution = service(&fixture.db, gateway.clone());
        execution.execute("task-orphan").await.unwrap();
        execution.execute(&fixture.task_id).await.unwrap();

        assert!(gateway.sent_messages().is_empty());
        let orphan = repos::get_execution_task(&fixture.db.pool, "task-orphan")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(orphan.status, task::CANCELLED);
        let task = repos::get_execution_task(&fixture.db.pool, &fixture.task_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::CANCELLED);
        let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::UNSUBSCRIBED);
        fixture.db.cleanup().await;
    }
}
