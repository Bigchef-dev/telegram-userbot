//! Ordonnanceurs périodiques : exécution des tâches dues et synchro des votants.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::watch;

use crate::error::CoreError;
use crate::services::execution::ExecutionService;
use crate::services::poll_sync::{PollSyncService, SyncTotals};

/// Compteurs d'un tick d'exécution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExecutionTick {
    /// Tâches traitées (envoi effectué, annulé, replanifié ou échoué).
    pub processed: u32,
    /// Tâches dont le traitement a renvoyé une erreur (journalisée).
    pub failed: u32,
}

impl ExecutionTick {
    pub fn changed(&self) -> bool {
        self.processed > 0 || self.failed > 0
    }
}

/// Libère le verrou de non-réentrance même si le tick est annulé en cours de route.
struct BusyGuard<'a>(&'a AtomicBool);

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn begin(running: &AtomicBool) -> Option<BusyGuard<'_>> {
    if running.swap(true, Ordering::SeqCst) {
        return None;
    }
    Some(BusyGuard(running))
}

/// Exécute les tâches d'envoi dues (`PENDING` échues et `PROCESSING` abandonnées).
pub struct ExecutionScheduler {
    execution: Arc<ExecutionService>,
    running: AtomicBool,
}

impl ExecutionScheduler {
    pub fn new(execution: Arc<ExecutionService>) -> Self {
        Self {
            execution,
            running: AtomicBool::new(false),
        }
    }

    /// Traite les tâches dues. Un tick déjà en cours est ignoré (compteurs à zéro).
    pub async fn tick(&self) -> Result<ExecutionTick, CoreError> {
        let Some(_guard) = begin(&self.running) else {
            tracing::debug!(
                event = "execution.tick_skipped",
                reason = "already_running",
                "execution.tick_skipped"
            );
            return Ok(ExecutionTick::default());
        };
        let ids = self.execution.find_due_task_ids().await?;
        let mut tick = ExecutionTick::default();
        for id in ids {
            match self.execution.execute(&id).await {
                Ok(()) => tick.processed += 1,
                Err(error) => {
                    tick.failed += 1;
                    tracing::warn!(
                        event = "execution.tick_failed",
                        taskId = %id,
                        err = %error,
                        "execution.tick_failed"
                    );
                }
            }
        }
        Ok(tick)
    }
}

/// Synchronise les votants des rappels d'option actifs.
pub struct PollSyncScheduler {
    sync: Arc<PollSyncService>,
    running: AtomicBool,
}

impl PollSyncScheduler {
    pub fn new(sync: Arc<PollSyncService>) -> Self {
        Self {
            sync,
            running: AtomicBool::new(false),
        }
    }

    /// Lance un passage de synchro, ignoré si un passage est déjà en cours.
    pub async fn tick(&self) -> Result<SyncTotals, CoreError> {
        let Some(_guard) = begin(&self.running) else {
            tracing::debug!(
                event = "poll.sync_tick_skipped",
                reason = "already_running",
                "poll.sync_tick_skipped"
            );
            return Ok(SyncTotals::default());
        };
        self.sync.sync_all().await
    }
}

/// Boucle périodique : tick immédiat, puis toutes les `interval`, jusqu'à `shutdown == true`.
///
/// Les ticks sont séquentiels : un tick ne peut jamais en chevaucher un autre.
pub async fn run_periodic<F, Fut>(
    interval: Duration,
    mut shutdown: watch::Receiver<bool>,
    mut tick: F,
) where
    F: FnMut() -> Fut,
    Fut: Future<Output = ()>,
{
    loop {
        tick().await;
        tokio::select! {
            _ = tokio::time::sleep(interval) => {}
            result = shutdown.changed() => {
                if result.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
        if *shutdown.borrow() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    use crate::clock::Clock;
    use crate::db::models::{
        DeliveryRow, ExecutionTaskRow, SubscriptionRow, TriggerRow, WorkflowStepRow,
    };
    use crate::db::repos::{
        self, insert_delivery, insert_execution_task, insert_subscription, insert_trigger,
        insert_user, insert_workflow, insert_workflow_step,
    };
    use crate::domain::status::{delivery, subscription, task, trigger_type};
    use crate::domain::{PollVoters, Profile, TelegramUserId};
    use crate::test_support::{FakeTelegramGateway, TestDb};
    use crate::time::TimestampMillis;

    const T0: TimestampMillis = TimestampMillis(1_792_710_317_916);

    struct Fixture {
        db: TestDb,
        delivery_id: String,
        task_id: String,
    }

    async fn seed(run_at: TimestampMillis) -> Fixture {
        let db = TestDb::new().await;
        insert_workflow(&db.pool, "wf-1", "Rappel - Oui", true)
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
                status: "EN_COURS".into(),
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
                config_payload: r#"{"send":true,"text":"Bonjour"}"#.into(),
            },
        )
        .await
        .unwrap();
        insert_user(&db.pool, 42, T0).await.unwrap();
        insert_subscription(
            &db.pool,
            &SubscriptionRow {
                id: "sub-1".into(),
                user_id: 42,
                workflow_id: "wf-1".into(),
                status: subscription::ACTIVE.into(),
                created_at: T0,
            },
        )
        .await
        .unwrap();
        insert_delivery(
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
                scheduled_for: Some(run_at),
                sent_at: None,
                attempts: 0,
                last_error: None,
                created_at: T0,
                updated_at: T0,
            },
        )
        .await
        .unwrap();
        insert_execution_task(
            &db.pool,
            &ExecutionTaskRow {
                id: "task-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                run_at,
                status: task::PENDING.into(),
                attempts: 0,
                external_id: None,
                delivery_id: Some("del-1".into()),
                created_at: T0,
                updated_at: T0,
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

    fn scheduler(
        db: &TestDb,
        gateway: Arc<dyn crate::telegram::TelegramGateway>,
    ) -> Arc<ExecutionScheduler> {
        Arc::new(ExecutionScheduler::new(Arc::new(ExecutionService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(T0),
        ))))
    }

    #[tokio::test]
    async fn tick_processes_due_tasks_only() {
        let fixture = seed(T0).await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let execution_scheduler = scheduler(&fixture.db, gateway.clone());

        let tick = execution_scheduler.tick().await.unwrap();
        assert_eq!(
            tick,
            ExecutionTick {
                processed: 1,
                failed: 0
            }
        );
        assert_eq!(gateway.sent_messages().len(), 1);
        let delivery = repos::get_delivery(&fixture.db.pool, &fixture.delivery_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::DONE);

        // Plus rien à traiter au tick suivant.
        let again = execution_scheduler.tick().await.unwrap();
        assert_eq!(again, ExecutionTick::default());
        assert_eq!(gateway.sent_messages().len(), 1);
        fixture.db.cleanup().await;

        // Une tâche planifiée dans le futur n'est pas exécutée avant l'échéance.
        let fixture = seed(TimestampMillis(T0.0 + 60_000)).await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let execution_scheduler = scheduler(&fixture.db, gateway.clone());
        assert_eq!(
            execution_scheduler.tick().await.unwrap(),
            ExecutionTick::default()
        );
        assert!(gateway.sent_messages().is_empty());
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn tick_recovers_stale_processing_task() {
        let fixture = seed(T0).await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let execution_scheduler = scheduler(&fixture.db, gateway.clone());
        // Tâche « crashée » en PROCESSING depuis plus de 5 minutes.
        repos::update_execution_task_status(
            &fixture.db.pool,
            &fixture.task_id,
            task::PROCESSING,
            1,
            TimestampMillis(T0.0 - 6 * 60 * 1000),
        )
        .await
        .unwrap();

        let tick = execution_scheduler.tick().await.unwrap();
        assert_eq!(tick.processed, 1);
        assert_eq!(gateway.sent_messages().len(), 1);
        let task = repos::get_execution_task(&fixture.db.pool, &fixture.task_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::COMPLETED);
        // Tentative du run interrompu (1) + nouvelle réservation (1).
        assert_eq!(task.attempts, 2);
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn execution_tick_is_not_reentrant() {
        let fixture = seed(T0).await;
        let gate = Arc::new(tokio::sync::Notify::new());
        let gateway = Arc::new(FakeTelegramGateway::new().with_send_gate(gate.clone()));
        let execution_scheduler = scheduler(&fixture.db, gateway.clone());

        let first = {
            let scheduler = Arc::clone(&execution_scheduler);
            tokio::spawn(async move { scheduler.tick().await })
        };
        for _ in 0..100 {
            if gateway.send_attempts() > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(gateway.send_attempts(), 1);

        // Pendant que le premier tick est bloqué, un second tick est ignoré.
        let second = execution_scheduler.tick().await.unwrap();
        assert_eq!(second, ExecutionTick::default());
        assert_eq!(gateway.send_attempts(), 1);

        gate.notify_one();
        let first = first.await.unwrap().unwrap();
        assert_eq!(
            first,
            ExecutionTick {
                processed: 1,
                failed: 0
            }
        );
        assert_eq!(gateway.send_attempts(), 1);
        fixture.db.cleanup().await;
    }

    #[tokio::test]
    async fn poll_sync_tick_reports_totals() {
        let db = TestDb::new().await;
        insert_workflow(&db.pool, "wf-1", "Rappel - Oui", true)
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
                config_payload: r#"{"send":false,"text":"","replyToOption":true,"chatId":"-100123","pollMessageId":100}"#.into(),
            },
        )
        .await
        .unwrap();
        let voters = PollVoters {
            voters: [(
                TelegramUserId(7),
                Profile {
                    display_name: None,
                    username: Some("u7".into()),
                },
            )]
            .into_iter()
            .collect(),
            pages: 1,
        };
        let gateway = Arc::new(
            FakeTelegramGateway::new()
                .with_self_id(TelegramUserId(999))
                .with_poll_voters(voters),
        );
        let scheduler = PollSyncScheduler::new(Arc::new(PollSyncService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(T0),
        )));
        let totals = scheduler.tick().await.unwrap();
        assert_eq!(totals.added, 1);
        assert_eq!(scheduler.tick().await.unwrap(), SyncTotals::default());
        db.cleanup().await;
    }

    #[tokio::test(start_paused = true)]
    async fn run_periodic_ticks_immediately_then_on_interval_and_stops() {
        let counter = Arc::new(AtomicUsize::new(0));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let handle = {
            let counter = Arc::clone(&counter);
            tokio::spawn(run_periodic(
                Duration::from_secs(10),
                shutdown_rx,
                move || {
                    let counter = Arc::clone(&counter);
                    async move {
                        counter.fetch_add(1, Ordering::SeqCst);
                    }
                },
            ))
        };

        tokio::task::yield_now().await;
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        tokio::time::advance(Duration::from_secs(9)).await;
        tokio::task::yield_now().await;
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        tokio::time::advance(Duration::from_secs(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(counter.load(Ordering::SeqCst), 2);

        shutdown_tx.send(true).unwrap();
        handle.await.unwrap();
        assert_eq!(counter.load(Ordering::SeqCst), 2);
    }
}
