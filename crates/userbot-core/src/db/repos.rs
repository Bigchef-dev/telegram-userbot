use sqlx::SqlitePool;

use crate::db::models::{
    CampaignRunRow, DeliveryRow, ExecutionTaskRow, SubscriptionRow, TriggerRow, UserRow,
    WorkflowRow, WorkflowStepRow,
};
use crate::error::CoreError;
use crate::time::TimestampMillis;

// ---------------------------------------------------------------------------
// users
// ---------------------------------------------------------------------------

pub async fn get_user(pool: &SqlitePool, id_telegram: i64) -> Result<Option<UserRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM users WHERE id_telegram = ?")
        .bind(id_telegram)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(UserRow::from_row).transpose()
}

pub async fn insert_user(
    pool: &SqlitePool,
    id_telegram: i64,
    now: TimestampMillis,
) -> Result<UserRow, CoreError> {
    sqlx::query("INSERT INTO users (id_telegram, created_at, updated_at) VALUES (?, ?, ?)")
        .bind(id_telegram)
        .bind(now.0)
        .bind(now.0)
        .execute(pool)
        .await?;
    get_user(pool, id_telegram)
        .await?
        .ok_or_else(|| CoreError::Database(sqlx::Error::RowNotFound))
}

pub async fn update_user_profile(
    pool: &SqlitePool,
    id_telegram: i64,
    username: Option<&str>,
    display_name: Option<&str>,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query(
        "UPDATE users SET username = ?, display_name = ?, updated_at = ? WHERE id_telegram = ?",
    )
    .bind(username)
    .bind(display_name)
    .bind(now.0)
    .bind(id_telegram)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn update_current_reminder_ref(
    pool: &SqlitePool,
    id_telegram: i64,
    ext_ref: Option<&str>,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query("UPDATE users SET current_reminder_ref = ?, updated_at = ? WHERE id_telegram = ?")
        .bind(ext_ref)
        .bind(now.0)
        .bind(id_telegram)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn update_current_poll_ref(
    pool: &SqlitePool,
    id_telegram: i64,
    ext_ref: Option<&str>,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query("UPDATE users SET current_poll_ref = ?, updated_at = ? WHERE id_telegram = ?")
        .bind(ext_ref)
        .bind(now.0)
        .bind(id_telegram)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn update_last_immediate_send_at(
    pool: &SqlitePool,
    id_telegram: i64,
    at: TimestampMillis,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query(
        "UPDATE users SET last_immediate_send_at = ?, updated_at = ? WHERE id_telegram = ?",
    )
    .bind(at.0)
    .bind(now.0)
    .bind(id_telegram)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// workflows
// ---------------------------------------------------------------------------

pub async fn insert_workflow(
    pool: &SqlitePool,
    id: &str,
    nom: &str,
    is_active: bool,
) -> Result<(), CoreError> {
    sqlx::query("INSERT INTO workflows (id, nom, is_active) VALUES (?, ?, ?)")
        .bind(id)
        .bind(nom)
        .bind(is_active)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_workflow(pool: &SqlitePool, id: &str) -> Result<Option<WorkflowRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM workflows WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(WorkflowRow::from_row).transpose()
}

pub async fn list_workflows(pool: &SqlitePool) -> Result<Vec<WorkflowRow>, CoreError> {
    let rows = sqlx::query("SELECT * FROM workflows ORDER BY id")
        .fetch_all(pool)
        .await?;
    rows.iter().map(WorkflowRow::from_row).collect()
}

// ---------------------------------------------------------------------------
// triggers
// ---------------------------------------------------------------------------

pub async fn insert_trigger(pool: &SqlitePool, trigger: &TriggerRow) -> Result<(), CoreError> {
    sqlx::query(
        "INSERT INTO triggers (id, workflow_id, trigger_type, ext_ref, is_active, status) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&trigger.id)
    .bind(&trigger.workflow_id)
    .bind(&trigger.trigger_type)
    .bind(&trigger.ext_ref)
    .bind(trigger.is_active)
    .bind(&trigger.status)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_trigger(pool: &SqlitePool, id: &str) -> Result<Option<TriggerRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM triggers WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(TriggerRow::from_row).transpose()
}

pub async fn find_trigger(
    pool: &SqlitePool,
    trigger_type: &str,
    ext_ref: &str,
) -> Result<Option<TriggerRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM triggers WHERE trigger_type = ? AND ext_ref = ?")
        .bind(trigger_type)
        .bind(ext_ref)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(TriggerRow::from_row).transpose()
}

pub async fn update_trigger_status(
    pool: &SqlitePool,
    id: &str,
    status: &str,
) -> Result<(), CoreError> {
    sqlx::query("UPDATE triggers SET status = ? WHERE id = ?")
        .bind(status)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn list_triggers_by_workflow(
    pool: &SqlitePool,
    workflow_id: &str,
) -> Result<Vec<TriggerRow>, CoreError> {
    let rows = sqlx::query("SELECT * FROM triggers WHERE workflow_id = ? ORDER BY id")
        .bind(workflow_id)
        .fetch_all(pool)
        .await?;
    rows.iter().map(TriggerRow::from_row).collect()
}

// ---------------------------------------------------------------------------
// workflow_steps
// ---------------------------------------------------------------------------

pub async fn insert_workflow_step(
    pool: &SqlitePool,
    step: &WorkflowStepRow,
) -> Result<(), CoreError> {
    sqlx::query(
        "INSERT INTO workflow_steps (id, workflow_id, step_order, action_type, config_payload) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&step.id)
    .bind(&step.workflow_id)
    .bind(step.step_order)
    .bind(&step.action_type)
    .bind(&step.config_payload)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_workflow_step(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<WorkflowStepRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM workflow_steps WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(WorkflowStepRow::from_row).transpose()
}

pub async fn list_steps_by_workflow(
    pool: &SqlitePool,
    workflow_id: &str,
) -> Result<Vec<WorkflowStepRow>, CoreError> {
    let rows =
        sqlx::query("SELECT * FROM workflow_steps WHERE workflow_id = ? ORDER BY step_order")
            .bind(workflow_id)
            .fetch_all(pool)
            .await?;
    rows.iter().map(WorkflowStepRow::from_row).collect()
}

// ---------------------------------------------------------------------------
// subscriptions
// ---------------------------------------------------------------------------

pub async fn insert_subscription(
    pool: &SqlitePool,
    subscription: &SubscriptionRow,
) -> Result<(), CoreError> {
    sqlx::query(
        "INSERT INTO subscriptions (id, user_id, workflow_id, status, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&subscription.id)
    .bind(subscription.user_id)
    .bind(&subscription.workflow_id)
    .bind(&subscription.status)
    .bind(subscription.created_at.0)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_subscription(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<SubscriptionRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM subscriptions WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(SubscriptionRow::from_row).transpose()
}

pub async fn find_subscription(
    pool: &SqlitePool,
    user_id: i64,
    workflow_id: &str,
) -> Result<Option<SubscriptionRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM subscriptions WHERE user_id = ? AND workflow_id = ?")
        .bind(user_id)
        .bind(workflow_id)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(SubscriptionRow::from_row).transpose()
}

pub async fn update_subscription_status(
    pool: &SqlitePool,
    id: &str,
    status: &str,
) -> Result<(), CoreError> {
    sqlx::query("UPDATE subscriptions SET status = ? WHERE id = ?")
        .bind(status)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// deliveries
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub async fn insert_delivery(pool: &SqlitePool, delivery: &DeliveryRow) -> Result<(), CoreError> {
    sqlx::query(
        "INSERT INTO deliveries (id, user_id, trigger_id, subscription_id, step_id, mode, status, chat_id, run_id, external_message_id, scheduled_for, sent_at, attempts, last_error, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&delivery.id)
    .bind(delivery.user_id)
    .bind(&delivery.trigger_id)
    .bind(&delivery.subscription_id)
    .bind(&delivery.step_id)
    .bind(&delivery.mode)
    .bind(&delivery.status)
    .bind(delivery.chat_id.as_deref())
    .bind(delivery.run_id.as_deref())
    .bind(delivery.external_message_id.as_deref())
    .bind(delivery.scheduled_for.map(TimestampMillis::as_i64))
    .bind(delivery.sent_at.map(TimestampMillis::as_i64))
    .bind(delivery.attempts)
    .bind(delivery.last_error.as_deref())
    .bind(delivery.created_at.0)
    .bind(delivery.updated_at.0)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_delivery(pool: &SqlitePool, id: &str) -> Result<Option<DeliveryRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM deliveries WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(DeliveryRow::from_row).transpose()
}

pub async fn update_delivery_status(
    pool: &SqlitePool,
    id: &str,
    status: &str,
    attempts: i32,
    last_error: Option<&str>,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query(
        "UPDATE deliveries SET status = ?, attempts = ?, last_error = ?, updated_at = ? WHERE id = ?",
    )
    .bind(status)
    .bind(attempts)
    .bind(last_error)
    .bind(now.0)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn mark_delivery_done(
    pool: &SqlitePool,
    id: &str,
    sent_at: TimestampMillis,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query(
        "UPDATE deliveries SET status = 'DONE', sent_at = ?, last_error = NULL, updated_at = ? WHERE id = ?",
    )
    .bind(sent_at.0)
    .bind(now.0)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list_deliveries_by_trigger(
    pool: &SqlitePool,
    trigger_id: &str,
) -> Result<Vec<DeliveryRow>, CoreError> {
    let rows = sqlx::query("SELECT * FROM deliveries WHERE trigger_id = ? ORDER BY created_at, id")
        .bind(trigger_id)
        .fetch_all(pool)
        .await?;
    rows.iter().map(DeliveryRow::from_row).collect()
}

// ---------------------------------------------------------------------------
// campaign_runs
// ---------------------------------------------------------------------------

pub async fn insert_campaign_run(pool: &SqlitePool, run: &CampaignRunRow) -> Result<(), CoreError> {
    sqlx::query(
        "INSERT INTO campaign_runs (id, workflow_id, trigger_id, status, started_at, finished_at, target_count, sent_count, failed_count, cancelled_count, operator_id, message_text, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&run.id)
    .bind(&run.workflow_id)
    .bind(&run.trigger_id)
    .bind(&run.status)
    .bind(run.started_at.0)
    .bind(run.finished_at.map(TimestampMillis::as_i64))
    .bind(run.target_count)
    .bind(run.sent_count)
    .bind(run.failed_count)
    .bind(run.cancelled_count)
    .bind(run.operator_id)
    .bind(run.message_text.as_deref())
    .bind(run.created_at.0)
    .bind(run.updated_at.0)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_campaign_run(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<CampaignRunRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM campaign_runs WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(CampaignRunRow::from_row).transpose()
}

pub async fn update_campaign_run_counters(
    pool: &SqlitePool,
    id: &str,
    sent_count: i32,
    failed_count: i32,
    cancelled_count: i32,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query(
        "UPDATE campaign_runs SET sent_count = ?, failed_count = ?, cancelled_count = ?, updated_at = ? WHERE id = ?",
    )
    .bind(sent_count)
    .bind(failed_count)
    .bind(cancelled_count)
    .bind(now.0)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn finish_campaign_run(
    pool: &SqlitePool,
    id: &str,
    status: &str,
    finished_at: TimestampMillis,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query(
        "UPDATE campaign_runs SET status = ?, finished_at = ?, updated_at = ? WHERE id = ?",
    )
    .bind(status)
    .bind(finished_at.0)
    .bind(now.0)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// execution_tasks
// ---------------------------------------------------------------------------

pub async fn insert_execution_task(
    pool: &SqlitePool,
    task: &ExecutionTaskRow,
) -> Result<(), CoreError> {
    sqlx::query(
        "INSERT INTO execution_tasks (id, subscription_id, step_id, run_at, status, attempts, external_id, delivery_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&task.id)
    .bind(&task.subscription_id)
    .bind(&task.step_id)
    .bind(task.run_at.0)
    .bind(&task.status)
    .bind(task.attempts)
    .bind(task.external_id.as_deref())
    .bind(task.delivery_id.as_deref())
    .bind(task.created_at.0)
    .bind(task.updated_at.0)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_execution_task(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<ExecutionTaskRow>, CoreError> {
    let row = sqlx::query("SELECT * FROM execution_tasks WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(ExecutionTaskRow::from_row).transpose()
}

pub async fn update_execution_task_status(
    pool: &SqlitePool,
    id: &str,
    status: &str,
    attempts: i32,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query("UPDATE execution_tasks SET status = ?, attempts = ?, updated_at = ? WHERE id = ?")
        .bind(status)
        .bind(attempts)
        .bind(now.0)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn list_due_execution_tasks(
    pool: &SqlitePool,
    now: TimestampMillis,
    limit: i64,
) -> Result<Vec<ExecutionTaskRow>, CoreError> {
    let rows = sqlx::query(
        "SELECT * FROM execution_tasks WHERE status = 'PENDING' AND run_at <= ? ORDER BY run_at, id LIMIT ?",
    )
    .bind(now.0)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    rows.iter().map(ExecutionTaskRow::from_row).collect()
}

// ---------------------------------------------------------------------------
// annulation d'envois actifs
// ---------------------------------------------------------------------------

pub async fn list_active_deliveries_for_subscription(
    pool: &SqlitePool,
    subscription_id: &str,
) -> Result<Vec<DeliveryRow>, CoreError> {
    let rows = sqlx::query(
        "SELECT * FROM deliveries WHERE subscription_id = ? AND status IN ('PENDING', 'SCHEDULED', 'SENDING') ORDER BY created_at, id",
    )
    .bind(subscription_id)
    .fetch_all(pool)
    .await?;
    rows.iter().map(DeliveryRow::from_row).collect()
}

/// Passe les envois listés en `status` et annule leurs tâches d'exécution.
///
/// Retourne le nombre d'envois effectivement passés dans ce statut (ceux encore actifs).
pub async fn cancel_deliveries_and_tasks(
    pool: &SqlitePool,
    delivery_ids: &[String],
    status: &str,
    now: TimestampMillis,
) -> Result<u64, CoreError> {
    if delivery_ids.is_empty() {
        return Ok(0);
    }
    let mut transaction = pool.begin().await?;
    let mut cancelled = 0_u64;
    for id in delivery_ids {
        let result = sqlx::query(
            "UPDATE deliveries SET status = ?, updated_at = ? WHERE id = ? AND status IN ('PENDING', 'SCHEDULED', 'SENDING')",
        )
        .bind(status)
        .bind(now.0)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
        cancelled += result.rows_affected();
        sqlx::query(
            "UPDATE execution_tasks SET status = 'CANCELLED', updated_at = ? WHERE delivery_id = ?",
        )
        .bind(now.0)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{connect, run_migrations};

    fn temp_db_path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("userbot-repo-{}.db", uuid::Uuid::new_v4()))
    }

    async fn test_pool() -> (sqlx::SqlitePool, std::path::PathBuf) {
        let path = temp_db_path();
        let pool = connect(&path).await.unwrap();
        run_migrations(&pool).await.unwrap();
        (pool, path)
    }

    #[tokio::test]
    async fn stores_timestamps_as_integer_millis_and_updates_updated_at() {
        let (pool, path) = test_pool().await;
        let t0 = TimestampMillis(1_792_710_317_916);
        let t1 = TimestampMillis(1_792_710_400_000);

        insert_workflow(&pool, "wf-1", "Rappel - option", true)
            .await
            .unwrap();
        insert_workflow_step(
            &pool,
            &WorkflowStepRow {
                id: "step-1".into(),
                workflow_id: "wf-1".into(),
                step_order: 1,
                action_type: "SEND_MESSAGE".into(),
                config_payload: r#"{"text":"bonjour"}"#.into(),
            },
        )
        .await
        .unwrap();
        insert_trigger(
            &pool,
            &TriggerRow {
                id: "trig-1".into(),
                workflow_id: "wf-1".into(),
                trigger_type: "POLL_OPTION".into(),
                ext_ref: "777:MA==".into(),
                is_active: true,
                status: "EN_ATTENTE".into(),
            },
        )
        .await
        .unwrap();
        insert_user(&pool, 42, t0).await.unwrap();
        insert_subscription(
            &pool,
            &SubscriptionRow {
                id: "sub-1".into(),
                user_id: 42,
                workflow_id: "wf-1".into(),
                status: "ACTIVE".into(),
                created_at: t0,
            },
        )
        .await
        .unwrap();
        insert_delivery(
            &pool,
            &DeliveryRow {
                id: "del-1".into(),
                user_id: 42,
                trigger_id: "trig-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                mode: "IMMEDIATE".into(),
                status: "PENDING".into(),
                chat_id: None,
                run_id: None,
                external_message_id: None,
                scheduled_for: Some(t0),
                sent_at: None,
                attempts: 0,
                last_error: None,
                created_at: t0,
                updated_at: t0,
            },
        )
        .await
        .unwrap();
        insert_execution_task(
            &pool,
            &ExecutionTaskRow {
                id: "task-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                run_at: t0,
                status: "PENDING".into(),
                attempts: 0,
                external_id: None,
                delivery_id: Some("del-1".into()),
                created_at: t0,
                updated_at: t0,
            },
        )
        .await
        .unwrap();

        let created_at_type: String =
            sqlx::query_scalar("SELECT typeof(created_at) FROM users WHERE id_telegram = 42")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(created_at_type, "integer");

        let user = get_user(&pool, 42).await.unwrap().unwrap();
        assert_eq!(user.created_at, t0);
        assert_eq!(user.updated_at, t0);

        update_user_profile(&pool, 42, Some("alice"), Some("Alice"), t1)
            .await
            .unwrap();
        let user = get_user(&pool, 42).await.unwrap().unwrap();
        assert_eq!(user.username.as_deref(), Some("alice"));
        assert_eq!(user.created_at, t0);
        assert_eq!(user.updated_at, t1);

        update_delivery_status(&pool, "del-1", "FAILED", 1, Some("erreur"), t1)
            .await
            .unwrap();
        let delivery = get_delivery(&pool, "del-1").await.unwrap().unwrap();
        assert_eq!(delivery.status, "FAILED");
        assert_eq!(delivery.attempts, 1);
        assert_eq!(delivery.last_error.as_deref(), Some("erreur"));
        assert_eq!(delivery.updated_at, t1);
        assert_eq!(delivery.created_at, t0);

        mark_delivery_done(&pool, "del-1", t1, t1).await.unwrap();
        let delivery = get_delivery(&pool, "del-1").await.unwrap().unwrap();
        assert_eq!(delivery.status, "DONE");
        assert_eq!(delivery.sent_at, Some(t1));

        let due = list_due_execution_tasks(&pool, t0, 10).await.unwrap();
        assert_eq!(due.len(), 1);
        let not_due = list_due_execution_tasks(&pool, TimestampMillis(t0.0 - 1), 10)
            .await
            .unwrap();
        assert!(not_due.is_empty());

        update_execution_task_status(&pool, "task-1", "PROCESSING", 1, t1)
            .await
            .unwrap();
        let task = get_execution_task(&pool, "task-1").await.unwrap().unwrap();
        assert_eq!(task.status, "PROCESSING");
        assert_eq!(task.updated_at, t1);

        pool.close().await;
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn persists_entity_payload_with_user_id_as_string() {
        let (pool, path) = test_pool().await;
        let payload = r#"{"text":"Cible","entities":[{"className":"MessageEntityMentionName","offset":0,"length":5,"userId":"796436879"}]}"#;
        insert_workflow(&pool, "wf-1", "Rappel", true)
            .await
            .unwrap();
        insert_workflow_step(
            &pool,
            &WorkflowStepRow {
                id: "step-1".into(),
                workflow_id: "wf-1".into(),
                step_order: 1,
                action_type: "SEND_MESSAGE".into(),
                config_payload: payload.into(),
            },
        )
        .await
        .unwrap();
        let step = get_workflow_step(&pool, "step-1").await.unwrap().unwrap();
        let json = step.payload_json().unwrap();
        assert_eq!(json["entities"][0]["className"], "MessageEntityMentionName");
        assert_eq!(json["entities"][0]["userId"], "796436879");
        pool.close().await;
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn campaign_run_counters_and_completion() {
        let (pool, path) = test_pool().await;
        let t0 = TimestampMillis(1_792_710_317_916);
        let t1 = TimestampMillis(1_792_710_400_000);
        insert_workflow(&pool, "wf-1", "Relance", true)
            .await
            .unwrap();
        insert_trigger(
            &pool,
            &TriggerRow {
                id: "trig-1".into(),
                workflow_id: "wf-1".into(),
                trigger_type: "POLL".into(),
                ext_ref: "777".into(),
                is_active: true,
                status: "EN_COURS".into(),
            },
        )
        .await
        .unwrap();
        insert_campaign_run(
            &pool,
            &CampaignRunRow {
                id: "run-1".into(),
                workflow_id: "wf-1".into(),
                trigger_id: "trig-1".into(),
                status: "RUNNING".into(),
                started_at: t0,
                finished_at: None,
                target_count: 2,
                sent_count: 0,
                failed_count: 0,
                cancelled_count: 0,
                operator_id: Some(42),
                message_text: Some("Message".into()),
                created_at: t0,
                updated_at: t0,
            },
        )
        .await
        .unwrap();
        update_campaign_run_counters(&pool, "run-1", 1, 1, 0, t1)
            .await
            .unwrap();
        finish_campaign_run(&pool, "run-1", "COMPLETED", t1, t1)
            .await
            .unwrap();
        let run = get_campaign_run(&pool, "run-1").await.unwrap().unwrap();
        assert_eq!(run.sent_count, 1);
        assert_eq!(run.failed_count, 1);
        assert_eq!(run.status, "COMPLETED");
        assert_eq!(run.finished_at, Some(t1));
        pool.close().await;
        let _ = std::fs::remove_file(&path);
    }
}
