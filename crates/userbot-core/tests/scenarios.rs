#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Scénarios d'intégration in-process : commandes, synchro des votants, ordonnanceur
//! d'exécution et faux Telegram, sans réseau ni sleep réel (horloge manuelle).

use std::sync::Arc;

use sqlx::Row as _;
use userbot_core::clock::Clock;
use userbot_core::commands::{
    CommandContext, CommandReply, CommandService, HelpCommandHandler, ReminderCommandHandler,
    UncibleCommandHandler,
};
use userbot_core::db::repos;
use userbot_core::domain::status::{delivery, subscription, task, trigger_type};
use userbot_core::domain::{
    ChatId, MessageId, OptionBytes, PollOptionSnapshot, PollSnapshot, PollVoters, Profile,
    ReplyRef, TelegramError, TelegramUserId,
};
use userbot_core::schedule::ScheduleClock;
use userbot_core::services::{
    ExecutionScheduler, PollSyncScheduler, PollSyncService, ReminderService, SyncTotals,
};
use userbot_core::test_support::{FakeTelegramGateway, TestDb};
use userbot_core::time::TimestampMillis;

const OPERATOR: TelegramUserId = TelegramUserId(42);
const CHAT_ID: ChatId = ChatId(-100_123);
const POLL_MESSAGE_ID: MessageId = MessageId(100);
const EXT_REF: &str = "777:MA==";

fn t0() -> TimestampMillis {
    TimestampMillis::parse_rfc3339("2026-12-23T10:00:00Z").unwrap()
}

fn at(value: &str) -> TimestampMillis {
    TimestampMillis::parse_rfc3339(value).unwrap()
}

fn poll_snapshot() -> PollSnapshot {
    PollSnapshot {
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
    }
}

type Voter<'a> = (i64, Option<&'a str>, Option<&'a str>);

fn voters(entries: &[Voter<'_>]) -> PollVoters {
    PollVoters {
        voters: entries
            .iter()
            .map(|(id, username, display_name)| {
                (
                    TelegramUserId(*id),
                    Profile {
                        display_name: display_name.map(ToOwned::to_owned),
                        username: username.map(ToOwned::to_owned),
                    },
                )
            })
            .collect(),
        pages: 1,
    }
}

struct Harness {
    db: TestDb,
    gateway: Arc<FakeTelegramGateway>,
    clock: Clock,
    reminders: Arc<ReminderService>,
    commands: CommandService,
    sync_scheduler: Arc<PollSyncScheduler>,
    execution_scheduler: Arc<ExecutionScheduler>,
}

async fn harness() -> Harness {
    let db = TestDb::new().await;
    let gateway = Arc::new(
        FakeTelegramGateway::new()
            .with_poll(poll_snapshot())
            .with_self_id(OPERATOR),
    );
    let clock = Clock::fixed(t0());
    let reminders = Arc::new(ReminderService::new(
        db.pool.clone(),
        gateway.clone(),
        clock.clone(),
        ScheduleClock::default(),
    ));
    let poll_sync = Arc::new(PollSyncService::new(
        db.pool.clone(),
        gateway.clone(),
        clock.clone(),
    ));
    let sync_scheduler = Arc::new(PollSyncScheduler::new(poll_sync));
    let execution_scheduler = Arc::new(ExecutionScheduler::new(Arc::clone(reminders.execution())));
    let commands = CommandService::new(vec![
        Arc::new(HelpCommandHandler),
        Arc::new(ReminderCommandHandler::new(Arc::clone(&reminders))),
        Arc::new(UncibleCommandHandler::new(Arc::clone(&reminders))),
    ]);
    Harness {
        db,
        gateway,
        clock,
        reminders,
        commands,
        sync_scheduler,
        execution_scheduler,
    }
}

impl Harness {
    fn context(&self, raw: &str, reply: Option<ReplyRef>) -> CommandContext {
        CommandContext {
            user_id: OPERATOR,
            chat_id: CHAT_ID,
            message_id: MessageId(200),
            reply,
            entities: Vec::new(),
            raw_text: raw.to_owned(),
        }
    }

    fn option_reply(&self) -> ReplyRef {
        ReplyRef {
            message_id: Some(POLL_MESSAGE_ID),
            poll_option: Some(OptionBytes::from_base64("MA==").unwrap()),
        }
    }

    async fn command(&self, raw: &str) -> CommandReply {
        self.commands.dispatch(raw, &self.context(raw, None)).await
    }

    async fn command_replying(&self, raw: &str, reply: ReplyRef) -> CommandReply {
        self.commands
            .dispatch(raw, &self.context(raw, Some(reply)))
            .await
    }

    async fn workflow_id(&self) -> String {
        repos::find_trigger(&self.db.pool, trigger_type::POLL_OPTION, EXT_REF)
            .await
            .unwrap()
            .unwrap()
            .workflow_id
    }

    async fn trigger_id(&self) -> String {
        repos::find_trigger(&self.db.pool, trigger_type::POLL_OPTION, EXT_REF)
            .await
            .unwrap()
            .unwrap()
            .id
    }

    async fn deliveries(&self) -> Vec<userbot_core::db::models::DeliveryRow> {
        repos::list_deliveries_by_trigger(&self.db.pool, &self.trigger_id().await)
            .await
            .unwrap()
    }

    async fn task_states(&self) -> Vec<(String, i32)> {
        let rows = sqlx::query(
            "SELECT t.status AS status, t.attempts AS attempts FROM execution_tasks t JOIN deliveries d ON d.id = t.delivery_id WHERE d.trigger_id = ? ORDER BY t.run_at, d.user_id",
        )
        .bind(self.trigger_id().await)
        .fetch_all(&self.db.pool)
        .await
        .unwrap();
        rows.iter()
            .map(|row| {
                (
                    row.get::<String, _>("status"),
                    row.get::<i32, _>("attempts"),
                )
            })
            .collect()
    }

    /// Sélectionne le rappel de l'option, synchronise les votants et définit le message.
    async fn setup_reminder(&self, entries: &[Voter<'_>]) {
        self.gateway.set_poll_voters(Some(voters(entries)));
        let reply = self.command_replying(".rappel", self.option_reply()).await;
        assert_eq!(reply.text, "Rappel sélectionné : Oui");
        let totals = self.sync_scheduler.tick().await.unwrap();
        assert_eq!(totals.added, u32::try_from(entries.len()).unwrap());
        let reply = self.command(".rappel msg Bonjour").await;
        assert_eq!(reply.text, "Message du rappel enregistré.");
    }

    async fn cleanup(self) {
        self.db.cleanup().await;
    }
}

const THREE_VOTERS: [Voter<'static>; 3] = [
    (43, Some("u43"), None),
    (44, Some("u44"), None),
    (45, Some("u45"), None),
];

#[tokio::test]
async fn s1_full_reminder_flow() {
    let h = harness().await;
    h.setup_reminder(&THREE_VOTERS).await;

    let reply = h.command(".rappel send").await;
    assert_eq!(reply.text, "Rappel en cours d’envoi.");

    let sent = h.gateway.sent_messages();
    assert_eq!(sent.len(), 3);
    let mut chat_ids: Vec<i64> = sent.iter().map(|request| request.chat_id.0).collect();
    chat_ids.sort_unstable();
    assert_eq!(chat_ids, vec![43, 44, 45]);
    assert!(sent.iter().all(|request| request.text == "Bonjour"));

    let deliveries = h.deliveries().await;
    assert_eq!(deliveries.len(), 3);
    assert!(
        deliveries
            .iter()
            .all(|delivery| delivery.status == delivery::DONE)
    );
    assert!(
        h.task_states()
            .await
            .iter()
            .all(|(status, attempts)| status == task::COMPLETED && *attempts == 1)
    );

    let status = h.command(".rappel status").await;
    assert!(
        status.text.contains("Envois des utilisateurs (3) :"),
        "{}",
        status.text
    );
    assert!(status.text.contains("@u43 — DONE ("), "{}", status.text);
    // `.rappel users` suit le pointeur `current_reminder_ref` (parité legacy) : seuls les
    // utilisateurs ayant eux-mêmes sélectionné un rappel affichent ce rappel.
    let users = h.command(".rappel users").await;
    assert!(
        users.text.contains("@u43 — aucun rappel — aucun envoi"),
        "{}",
        users.text
    );
    assert!(!users.text.contains("@operator"), "{}", users.text);
    h.cleanup().await;
}

#[tokio::test]
async fn s2_scheduled_reminder_fires_at_due_time() {
    let h = harness().await;
    h.setup_reminder(&THREE_VOTERS).await;

    // T0 = 10:00Z (11:00 à Paris) → « 18h » = 17:00Z le même jour.
    let reply = h.command(".rappel planifier 18h").await;
    assert_eq!(
        reply.text,
        "Rappel planifié pour 3 destinataire(s) le 23/12/2026 à 18h00 (UTC+01:00) — 17:00 UTC."
    );

    let deliveries = h.deliveries().await;
    assert_eq!(deliveries.len(), 3);
    assert!(
        deliveries
            .iter()
            .all(|delivery| delivery.status == delivery::SCHEDULED)
    );
    assert!(deliveries.iter().all(|delivery| delivery.sent_at.is_none()));

    // Avant l'échéance : rien ne part.
    let tick = h.execution_scheduler.tick().await.unwrap();
    assert_eq!(tick.processed, 0);
    assert!(h.gateway.sent_messages().is_empty());

    // À l'échéance : les trois envois partent.
    h.clock.set(at("2026-12-23T17:00:00Z"));
    let tick = h.execution_scheduler.tick().await.unwrap();
    assert_eq!(tick.processed, 3);
    assert_eq!(h.gateway.sent_messages().len(), 3);

    let deliveries = h.deliveries().await;
    assert!(
        deliveries
            .iter()
            .all(|delivery| delivery.status == delivery::DONE)
    );
    assert!(
        deliveries
            .iter()
            .all(|delivery| delivery.sent_at == Some(at("2026-12-23T17:00:00Z")))
    );

    // Rien de plus au tick suivant (pas de double envoi).
    let tick = h.execution_scheduler.tick().await.unwrap();
    assert_eq!(tick.processed, 0);
    assert_eq!(h.gateway.sent_messages().len(), 3);

    let status = h.command(".rappel status").await;
    assert!(
        status.text.contains("Prochain envoi : aucun"),
        "{}",
        status.text
    );
    assert!(
        status
            .text
            .contains("Dernier envoi : DONE (2026-12-23T17:00:00.000Z)"),
        "{}",
        status.text
    );
    h.cleanup().await;
}

#[tokio::test]
async fn s3_invalid_schedule_dates_are_rejected() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None)]).await;

    // Date passée explicite → erreur générique de commande.
    let reply = h.command(".rappel planifier 01/01/2020 9h").await;
    assert_eq!(reply.text, userbot_core::commands::COMMAND_ERROR_TEXT);
    // Moins d'une minute dans le futur (horloge figée à 10:00Z).
    let error = h
        .reminders
        .plan(OPERATOR, TimestampMillis(t0().0 + 30_000))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("au moins 1 minute"));

    // Aucune tâche ni envoi créés.
    assert!(h.deliveries().await.is_empty());
    assert!(h.task_states().await.is_empty());
    assert!(
        h.command(".rappel status")
            .await
            .text
            .contains("Prochain envoi : aucun")
    );
    h.cleanup().await;
}

#[tokio::test]
async fn s4_periodic_recovery_of_stale_processing_task() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None)]).await;
    h.command(".rappel planifier 18h").await;

    // Échéance atteinte, mais une tâche reste bloquée en PROCESSING (crash simulé).
    let due = at("2026-12-23T17:00:00Z");
    h.clock.set(due);
    let task_id = {
        let row = sqlx::query("SELECT id FROM execution_tasks ORDER BY run_at LIMIT 1")
            .fetch_one(&h.db.pool)
            .await
            .unwrap();
        row.get::<String, _>("id")
    };
    repos::claim_execution_task(
        &h.db.pool,
        &task_id,
        due,
        TimestampMillis(due.0 - 5 * 60 * 1000),
    )
    .await
    .unwrap();

    // Avant STALE_PROCESSING_MS : la tâche n'est pas reprise.
    let tick = h.execution_scheduler.tick().await.unwrap();
    assert_eq!(tick.processed, 0);
    assert!(h.gateway.sent_messages().is_empty());

    // Après 5 minutes : reprise et envoi.
    h.clock.set(TimestampMillis(due.0 + 5 * 60 * 1000 + 1_000));
    let tick = h.execution_scheduler.tick().await.unwrap();
    assert_eq!(tick.processed, 1);
    assert_eq!(h.gateway.sent_messages().len(), 1);
    let task = repos::get_execution_task(&h.db.pool, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status, task::COMPLETED);
    assert_eq!(task.attempts, 2);
    h.cleanup().await;
}

#[tokio::test]
async fn s5_retries_with_backoff_without_blocking_other_recipients() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None), (44, Some("u44"), None)])
        .await;

    // Seul le premier destinataire échoue (erreur transitoire).
    h.gateway
        .push_send_errors(vec![TelegramError::Unavailable("panne".into())]);
    let reply = h.command(".rappel send").await;
    assert_eq!(reply.text, "Rappel en cours d’envoi.");
    assert_eq!(h.gateway.sent_messages().len(), 1);

    let failed = repos::find_subscription(&h.db.pool, 43, &h.workflow_id().await)
        .await
        .unwrap()
        .unwrap();
    let delivery_43 = repos::latest_delivery_for_subscription(&h.db.pool, &failed.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(delivery_43.status, delivery::PENDING);
    assert_eq!(delivery_43.attempts, 1);
    assert!(delivery_43.last_error.unwrap().contains("panne"));

    // Tick avant l'échéance du backoff (15 s) : rien.
    assert_eq!(h.execution_scheduler.tick().await.unwrap().processed, 0);

    // Deux échecs supplémentaires : 15 s puis 30 s, puis FAILED.
    h.gateway.push_send_errors(vec![
        TelegramError::Unavailable("panne".into()),
        TelegramError::Unavailable("panne".into()),
    ]);
    h.clock.set(TimestampMillis(t0().0 + 15_000));
    assert_eq!(h.execution_scheduler.tick().await.unwrap().processed, 1);
    h.clock.set(TimestampMillis(t0().0 + 45_000));
    assert_eq!(h.execution_scheduler.tick().await.unwrap().processed, 1);

    let delivery_43 = repos::latest_delivery_for_subscription(&h.db.pool, &failed.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(delivery_43.status, delivery::FAILED);
    assert_eq!(delivery_43.attempts, 3);

    // L'autre destinataire est resté en succès.
    let ok = repos::find_subscription(&h.db.pool, 44, &h.workflow_id().await)
        .await
        .unwrap()
        .unwrap();
    let delivery_44 = repos::latest_delivery_for_subscription(&h.db.pool, &ok.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(delivery_44.status, delivery::DONE);
    assert_eq!(h.gateway.sent_messages().len(), 1);
    h.cleanup().await;
}

#[tokio::test]
async fn s6_flood_wait_reschedules_without_consuming_attempt() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None)]).await;
    h.gateway
        .push_send_errors(vec![TelegramError::FloodWait { seconds: 7 }]);

    h.command(".rappel send").await;
    let delivery = h.deliveries().await.remove(0);
    assert_eq!(delivery.status, delivery::PENDING);
    assert_eq!(delivery.attempts, 0);
    assert_eq!(
        delivery.last_error.as_deref(),
        Some("Flood wait Telegram : 7 s")
    );

    assert_eq!(h.execution_scheduler.tick().await.unwrap().processed, 0);
    h.clock.set(TimestampMillis(t0().0 + 7_000));
    assert_eq!(h.execution_scheduler.tick().await.unwrap().processed, 1);
    assert_eq!(h.gateway.sent_messages().len(), 1);
    assert_eq!(h.deliveries().await[0].status, delivery::DONE);
    h.cleanup().await;
}

#[tokio::test]
async fn s7_permanent_telegram_error_fails_immediately() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None)]).await;
    h.gateway
        .push_send_errors(vec![TelegramError::UserDeactivated]);

    h.command(".rappel send").await;
    let delivery = h.deliveries().await.remove(0);
    assert_eq!(delivery.status, delivery::FAILED);
    assert_eq!(delivery.attempts, 1);
    assert_eq!(delivery.last_error.as_deref(), Some("user_deactivated"));
    assert_eq!(h.gateway.send_attempts(), 1);
    assert_eq!(h.task_states().await, vec![(task::FAILED.to_owned(), 1)]);
    h.cleanup().await;
}

#[tokio::test]
async fn s8_uncible_opt_out_survives_sync_and_blocks_send() {
    let h = harness().await;
    let workflow = {
        h.setup_reminder(&[(43, Some("u43"), None), (44, Some("u44"), None)])
            .await;
        h.workflow_id().await
    };

    // L'utilisateur 44 se désinscrit en répondant à l'option.
    let message = h
        .reminders
        .remove_from_reply(
            TelegramUserId(44),
            &h.context(".uncible", Some(h.option_reply())),
        )
        .await
        .unwrap();
    assert_eq!(message, "Rappel supprimé : Oui");

    // La synchro ne réactive pas un OPT_OUT, même s'il a voté.
    let totals = h.sync_scheduler.tick().await.unwrap();
    assert_eq!(totals, SyncTotals::default());
    let subscription_44 = repos::find_subscription(&h.db.pool, 44, &workflow)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(subscription_44.status, subscription::OPT_OUT);

    // `.rappel send` n'envoie qu'à 43 (42 = opérateur, 44 = désinscrit).
    h.command(".rappel send").await;
    let sent = h.gateway.sent_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].chat_id.0, 43);
    h.cleanup().await;
}

#[tokio::test]
async fn s9_non_voter_is_unsubscribed_and_reactivated_on_return() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None), (44, Some("u44"), None)])
        .await;
    h.command(".rappel send").await;
    let workflow = h.workflow_id().await;
    let subscription_44 = repos::find_subscription(&h.db.pool, 44, &workflow)
        .await
        .unwrap()
        .unwrap();

    // 44 ne vote plus : retiré, dernier envoi DONE → DONE_UNSUBSCRIBED.
    h.gateway
        .set_poll_voters(Some(voters(&[(43, Some("u43"), None)])));
    let totals = h.sync_scheduler.tick().await.unwrap();
    assert_eq!(totals.removed, 1);
    let subscription = repos::find_subscription(&h.db.pool, 44, &workflow)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(subscription.status, subscription::UNSUBSCRIBED);
    let last = repos::latest_delivery_for_subscription(&h.db.pool, &subscription_44.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(last.status, delivery::DONE_UNSUBSCRIBED);

    // 44 revote : réactivé.
    h.gateway.set_poll_voters(Some(voters(&[
        (43, Some("u43"), None),
        (44, Some("u44"), None),
    ])));
    let totals = h.sync_scheduler.tick().await.unwrap();
    assert_eq!(totals.reactivated, 1);
    let subscription = repos::find_subscription(&h.db.pool, 44, &workflow)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(subscription.status, subscription::ACTIVE);
    h.cleanup().await;
}

#[tokio::test]
async fn s10_delete_removes_everything_and_sync_recreates_nothing() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None)]).await;
    h.command(".rappel send").await;
    let workflow = h.workflow_id().await;

    let reply = h.command(".rappel delete").await;
    assert_eq!(reply.text, "Rappel supprimé définitivement : Rappel - Oui");

    assert!(
        repos::get_workflow(&h.db.pool, &workflow)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        repos::find_trigger(&h.db.pool, trigger_type::POLL_OPTION, EXT_REF)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        repos::list_subscriptions_by_workflow(&h.db.pool, &workflow)
            .await
            .unwrap()
            .is_empty()
    );
    let user = repos::get_user(&h.db.pool, OPERATOR.0)
        .await
        .unwrap()
        .unwrap();
    assert!(user.current_reminder_ref.is_none());

    // La synchro ne ressuscite rien : plus aucun déclencheur actif.
    assert_eq!(
        h.sync_scheduler.tick().await.unwrap(),
        SyncTotals::default()
    );
    assert_eq!(h.gateway.sent_messages().len(), 1);
    h.cleanup().await;
}

#[tokio::test]
async fn s11_concurrent_ticks_send_only_once() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None)]).await;
    h.command(".rappel planifier 18h").await;
    h.clock.set(at("2026-12-23T17:00:00Z"));

    let gate = Arc::new(tokio::sync::Notify::new());
    h.gateway.set_send_gate(Some(gate.clone()));

    let first = {
        let scheduler = Arc::clone(&h.execution_scheduler);
        tokio::spawn(async move { scheduler.tick().await })
    };
    for _ in 0..200 {
        if h.gateway.send_attempts() > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(h.gateway.send_attempts(), 1);

    // Un autre ordonnanceur (redémarrage, autre instance) ne double pas l'envoi.
    let other = ExecutionScheduler::new(Arc::clone(h.reminders.execution()));
    assert_eq!(other.tick().await.unwrap().processed, 0);
    assert_eq!(h.gateway.send_attempts(), 1);

    gate.notify_one();
    let tick = first.await.unwrap().unwrap();
    assert_eq!(tick.processed, 1);
    assert_eq!(h.gateway.sent_messages().len(), 1);
    h.cleanup().await;
}

#[tokio::test]
async fn s12_restart_reclaims_task_after_staleness() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None)]).await;
    h.command(".rappel planifier 18h").await;
    let due = at("2026-12-23T17:00:00Z");
    h.clock.set(due);

    let task_id = {
        let row = sqlx::query("SELECT id FROM execution_tasks LIMIT 1")
            .fetch_one(&h.db.pool)
            .await
            .unwrap();
        row.get::<String, _>("id")
    };
    // L'ancien processus a réclamé la tâche puis est mort.
    repos::claim_execution_task(
        &h.db.pool,
        &task_id,
        due,
        TimestampMillis(due.0 - 5 * 60 * 1000),
    )
    .await
    .unwrap();

    // Nouveau processus : il ne reprend pas une tâche fraîchement réservée.
    let restarted = ExecutionScheduler::new(Arc::clone(h.reminders.execution()));
    assert_eq!(restarted.tick().await.unwrap().processed, 0);
    assert!(h.gateway.sent_messages().is_empty());

    // Après le délai d'abandon, la reprise a lieu une seule fois.
    h.clock.set(TimestampMillis(due.0 + 5 * 60 * 1000 + 1_000));
    assert_eq!(restarted.tick().await.unwrap().processed, 1);
    assert_eq!(h.gateway.sent_messages().len(), 1);
    assert_eq!(restarted.tick().await.unwrap().processed, 0);
    h.cleanup().await;
}

#[tokio::test]
async fn s13_immediate_send_cooldown_blocks_double_click() {
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None)]).await;

    assert_eq!(
        h.command(".rappel send").await.text,
        "Rappel en cours d’envoi."
    );
    let reply = h.command(".rappel send").await;
    assert_eq!(
        reply.text,
        "Anti-spam : patientez encore 5 s avant un nouvel envoi."
    );
    assert_eq!(h.gateway.sent_messages().len(), 1);

    h.clock.advance(std::time::Duration::from_secs(6));
    assert_eq!(
        h.command(".rappel send").await.text,
        "Rappel en cours d’envoi."
    );
    assert_eq!(h.gateway.sent_messages().len(), 2);
    h.cleanup().await;
}

#[tokio::test]
async fn s14_telegram_unretrievable_ids_and_account_limits() {
    let h = harness().await;
    let reply = h.command_replying(".rappel", h.option_reply()).await;
    assert_eq!(reply.text, "Rappel sélectionné : Oui");
    let workflow = h.workflow_id().await;

    // Sondage anonyme : votants indisponibles → aucune écriture.
    h.gateway.set_poll_voters(None);
    assert_eq!(
        h.sync_scheduler.tick().await.unwrap(),
        SyncTotals::default()
    );
    assert_eq!(
        repos::list_subscriptions_by_workflow(&h.db.pool, &workflow)
            .await
            .unwrap()
            .len(),
        1,
        "seul l'opérateur est abonné"
    );

    // Limites de compte : non admin, canal privé/quitté, chat non supergroupe, sondage supprimé.
    for error in [
        TelegramError::AdminRequired,
        TelegramError::ChannelPrivate,
        TelegramError::UnsupportedChat,
        TelegramError::MessageNotFound,
    ] {
        h.gateway.set_poll_voters_error(Some(error.clone()));
        assert_eq!(
            h.sync_scheduler.tick().await.unwrap(),
            SyncTotals::default(),
            "{error:?}"
        );
        assert_eq!(
            repos::list_subscriptions_by_workflow(&h.db.pool, &workflow)
                .await
                .unwrap()
                .len(),
            1,
            "{error:?}"
        );
    }

    // Erreur transitoire : comptée en échec, rien d'écrit.
    h.gateway
        .set_poll_voters_error(Some(TelegramError::Unavailable("réseau".into())));
    assert_eq!(h.sync_scheduler.tick().await.unwrap().failed, 1);
    h.gateway.set_poll_voters_error(None);

    // Profil vide (compte supprimé) : abonné listé sous `#id`.
    h.gateway.set_poll_voters(Some(voters(&[(50, None, None)])));
    assert_eq!(h.sync_scheduler.tick().await.unwrap().added, 1);
    let status = h.command(".rappel status").await;
    assert!(status.text.contains("#50 — EN_ATTENTE"), "{}", status.text);
    h.cleanup().await;

    // Envoi : erreurs permanentes → FAILED immédiat avec code normalisé.
    for (error, code) in [
        (TelegramError::WriteForbidden, "write_forbidden"),
        (TelegramError::ChatForbidden, "chat_forbidden"),
        (TelegramError::PeerInvalid, "peer_invalid"),
        (TelegramError::UserDeactivated, "user_deactivated"),
    ] {
        let h = harness().await;
        h.setup_reminder(&[(43, Some("u43"), None)]).await;
        h.gateway.push_send_errors(vec![error.clone()]);
        h.command(".rappel send").await;
        let delivery = h.deliveries().await.remove(0);
        assert_eq!(delivery.status, delivery::FAILED, "{code}");
        assert_eq!(delivery.last_error.as_deref(), Some(code), "{code}");
        assert_eq!(h.gateway.send_attempts(), 1, "{code}");
        h.cleanup().await;
    }
}

#[tokio::test]
async fn s15_live_scheduling_guards_against_regression() {
    // Verrou de non-régression explicite : le scénario S2 (planifié → déclenché) est le
    // cas signalé comme cassé avant l'ordonnanceur. Sans tick, rien ne part ; avec tick à
    // l'échéance, tout part. Ce test échoue si l'ordonnanceur disparaît.
    let h = harness().await;
    h.setup_reminder(&[(43, Some("u43"), None), (44, Some("u44"), None)])
        .await;
    h.command(".rappel planifier 18h").await;
    h.clock.set(at("2026-12-23T17:00:00Z"));
    let tick = h.execution_scheduler.tick().await.unwrap();
    assert_eq!(tick.processed, 2);
    assert_eq!(h.gateway.sent_messages().len(), 2);
    h.cleanup().await;
}
