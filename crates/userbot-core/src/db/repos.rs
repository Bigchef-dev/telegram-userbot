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

// ---------------------------------------------------------------------------
// Pointeurs et abonnements (`.rappel`, services)
// ---------------------------------------------------------------------------

/// Crée l'utilisateur s'il n'existe pas et met à jour les champs fournis (non nuls).
pub async fn upsert_user(
    pool: &SqlitePool,
    id_telegram: i64,
    username: Option<&str>,
    display_name: Option<&str>,
    current_reminder_ref: Option<&str>,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query(
        "INSERT INTO users (id_telegram, username, display_name, current_reminder_ref, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?) \
         ON CONFLICT(id_telegram) DO UPDATE SET \
           username = COALESCE(excluded.username, users.username), \
           display_name = COALESCE(excluded.display_name, users.display_name), \
           current_reminder_ref = COALESCE(excluded.current_reminder_ref, users.current_reminder_ref), \
           updated_at = excluded.updated_at",
    )
    .bind(id_telegram)
    .bind(username)
    .bind(display_name)
    .bind(current_reminder_ref)
    .bind(now.0)
    .bind(now.0)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list_users(pool: &SqlitePool, limit: i64) -> Result<Vec<UserRow>, CoreError> {
    let rows = sqlx::query("SELECT * FROM users ORDER BY id_telegram ASC LIMIT ?")
        .bind(limit)
        .fetch_all(pool)
        .await?;
    rows.iter().map(UserRow::from_row).collect()
}

pub async fn list_subscriptions_by_workflow(
    pool: &SqlitePool,
    workflow_id: &str,
) -> Result<Vec<SubscriptionRow>, CoreError> {
    let rows =
        sqlx::query("SELECT * FROM subscriptions WHERE workflow_id = ? ORDER BY created_at, id")
            .bind(workflow_id)
            .fetch_all(pool)
            .await?;
    rows.iter().map(SubscriptionRow::from_row).collect()
}

pub async fn list_subscriptions_by_user(
    pool: &SqlitePool,
    user_id: i64,
) -> Result<Vec<SubscriptionRow>, CoreError> {
    let rows = sqlx::query("SELECT * FROM subscriptions WHERE user_id = ? ORDER BY created_at, id")
        .bind(user_id)
        .fetch_all(pool)
        .await?;
    rows.iter().map(SubscriptionRow::from_row).collect()
}

pub async fn update_trigger_is_active(
    pool: &SqlitePool,
    id: &str,
    is_active: bool,
) -> Result<(), CoreError> {
    sqlx::query("UPDATE triggers SET is_active = ? WHERE id = ?")
        .bind(is_active)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn update_workflow_step_payload(
    pool: &SqlitePool,
    id: &str,
    config_payload: &str,
) -> Result<(), CoreError> {
    sqlx::query("UPDATE workflow_steps SET config_payload = ? WHERE id = ?")
        .bind(config_payload)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Déclencheurs actifs d'un type, triés par nom de workflow croissant.
pub async fn list_active_triggers_with_workflow(
    pool: &SqlitePool,
    trigger_type: &str,
) -> Result<Vec<(TriggerRow, WorkflowRow)>, CoreError> {
    let rows = sqlx::query("SELECT * FROM triggers WHERE trigger_type = ? AND is_active = 1")
        .bind(trigger_type)
        .fetch_all(pool)
        .await?;
    let mut result = Vec::with_capacity(rows.len());
    for row in &rows {
        let trigger = TriggerRow::from_row(row)?;
        let Some(workflow) = get_workflow(pool, &trigger.workflow_id).await? else {
            continue;
        };
        result.push((trigger, workflow));
    }
    result.sort_by(|left, right| {
        left.1
            .nom
            .cmp(&right.1.nom)
            .then_with(|| left.0.id.cmp(&right.0.id))
    });
    Ok(result)
}

/// Dernier envoi d'un déclencheur par date de création, parmi `statuses`.
pub async fn latest_delivery_by_created(
    pool: &SqlitePool,
    trigger_id: &str,
    statuses: &[&str],
) -> Result<Option<DeliveryRow>, CoreError> {
    latest_delivery(
        pool,
        "SELECT * FROM deliveries WHERE trigger_id = ? ORDER BY created_at DESC, id DESC",
        trigger_id,
        statuses,
    )
    .await
}

/// Dernier envoi d'un déclencheur par date de mise à jour, parmi `statuses`.
pub async fn latest_delivery_by_updated(
    pool: &SqlitePool,
    trigger_id: &str,
    statuses: &[&str],
) -> Result<Option<DeliveryRow>, CoreError> {
    latest_delivery(
        pool,
        "SELECT * FROM deliveries WHERE trigger_id = ? ORDER BY updated_at DESC, id DESC",
        trigger_id,
        statuses,
    )
    .await
}

/// Premier envoi (selon le tri de `sql`) dont le statut figure dans `statuses`.
async fn latest_delivery(
    pool: &SqlitePool,
    sql: &'static str,
    trigger_id: &str,
    statuses: &[&str],
) -> Result<Option<DeliveryRow>, CoreError> {
    let rows = sqlx::query(sql).bind(trigger_id).fetch_all(pool).await?;
    for row in &rows {
        let delivery = DeliveryRow::from_row(row)?;
        if statuses.contains(&delivery.status.as_str()) {
            return Ok(Some(delivery));
        }
    }
    Ok(None)
}

/// Dernier envoi d'un abonnement (toutes statuts), par date de création.
pub async fn latest_delivery_for_subscription(
    pool: &SqlitePool,
    subscription_id: &str,
) -> Result<Option<DeliveryRow>, CoreError> {
    let row = sqlx::query(
        "SELECT * FROM deliveries WHERE subscription_id = ? ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(subscription_id)
    .fetch_optional(pool)
    .await?;
    row.as_ref().map(DeliveryRow::from_row).transpose()
}

/// Abonnements ayant déjà reçu au moins un envoi pour un déclencheur.
pub async fn list_delivered_subscription_ids(
    pool: &SqlitePool,
    trigger_id: &str,
) -> Result<Vec<String>, CoreError> {
    let rows = sqlx::query(
        "SELECT DISTINCT subscription_id FROM deliveries WHERE trigger_id = ? ORDER BY subscription_id",
    )
    .bind(trigger_id)
    .fetch_all(pool)
    .await?;
    let mut ids = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: String = sqlx::Row::try_get(row, "subscription_id")?;
        ids.push(id);
    }
    Ok(ids)
}

/// Crée un workflow de rappel avec son déclencheur et son étape d'envoi.
pub async fn create_reminder_workflow(
    pool: &SqlitePool,
    workflow_id: &str,
    nom: &str,
    trigger_id: &str,
    ext_ref: &str,
    step: &WorkflowStepRow,
) -> Result<(), CoreError> {
    let mut transaction = pool.begin().await?;
    sqlx::query("INSERT INTO workflows (id, nom, is_active) VALUES (?, ?, 1)")
        .bind(workflow_id)
        .bind(nom)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "INSERT INTO triggers (id, workflow_id, trigger_type, ext_ref, is_active, status) VALUES (?, ?, ?, ?, 1, ?)",
    )
    .bind(trigger_id)
    .bind(workflow_id)
    .bind(crate::domain::status::trigger_type::POLL_OPTION)
    .bind(ext_ref)
    .bind(crate::domain::status::OptionStatus::EnAttente.as_str())
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "INSERT INTO workflow_steps (id, workflow_id, step_order, action_type, config_payload) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&step.id)
    .bind(workflow_id)
    .bind(step.step_order)
    .bind(&step.action_type)
    .bind(&step.config_payload)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(())
}

/// Enregistre un ensemble d'envois + tâches, la charge utile de l'étape et, pour un envoi
/// immédiat, l'horodatage anti-spam de l'utilisateur dans une même transaction.
pub async fn stage_deliveries(
    pool: &SqlitePool,
    pairs: &[(DeliveryRow, ExecutionTaskRow)],
    step: Option<(&str, &str)>,
    immediate_send: Option<(i64, TimestampMillis)>,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    let mut transaction = pool.begin().await?;
    for (delivery, task) in pairs {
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
        .execute(&mut *transaction)
        .await?;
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
        .execute(&mut *transaction)
        .await?;
    }
    if let Some((step_id, payload)) = step {
        sqlx::query("UPDATE workflow_steps SET config_payload = ? WHERE id = ?")
            .bind(payload)
            .bind(step_id)
            .execute(&mut *transaction)
            .await?;
    }
    if let Some((user_id, at)) = immediate_send {
        sqlx::query(
            "UPDATE users SET last_immediate_send_at = ?, updated_at = ? WHERE id_telegram = ?",
        )
        .bind(at.0)
        .bind(now.0)
        .bind(user_id)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// Efface les pointeurs `current_reminder_ref` et `current_poll_ref` égaux à `ext_ref`.
pub async fn clear_pointers_for_ref(
    pool: &SqlitePool,
    ext_ref: &str,
    now: TimestampMillis,
) -> Result<u64, CoreError> {
    let mut transaction = pool.begin().await?;
    let mut cleared = 0;
    cleared += sqlx::query(
        "UPDATE users SET current_reminder_ref = NULL, updated_at = ? WHERE current_reminder_ref = ?",
    )
    .bind(now.0)
    .bind(ext_ref)
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    cleared += sqlx::query(
        "UPDATE users SET current_poll_ref = NULL, updated_at = ? WHERE current_poll_ref = ?",
    )
    .bind(now.0)
    .bind(ext_ref)
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    transaction.commit().await?;
    Ok(cleared)
}

/// Supprime définitivement un workflow et tout ce qui en dépend.
pub async fn delete_workflow_data(pool: &SqlitePool, workflow_id: &str) -> Result<(), CoreError> {
    let mut transaction = pool.begin().await?;
    sqlx::query(
        "DELETE FROM execution_tasks WHERE subscription_id IN (SELECT id FROM subscriptions WHERE workflow_id = ?)",
    )
    .bind(workflow_id)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "DELETE FROM deliveries WHERE subscription_id IN (SELECT id FROM subscriptions WHERE workflow_id = ?)",
    )
    .bind(workflow_id)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("DELETE FROM subscriptions WHERE workflow_id = ?")
        .bind(workflow_id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("DELETE FROM workflows WHERE id = ?")
        .bind(workflow_id)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Exécution des tâches
// ---------------------------------------------------------------------------

/// Tâches à traiter : `PENDING` échues ou `PROCESSING` abandonnées.
pub async fn list_due_task_ids(
    pool: &SqlitePool,
    now: TimestampMillis,
    stale_before: TimestampMillis,
    limit: i64,
) -> Result<Vec<String>, CoreError> {
    let rows = sqlx::query(
        "SELECT id FROM execution_tasks WHERE (status = 'PENDING' AND run_at <= ?) OR (status = 'PROCESSING' AND updated_at < ?) ORDER BY run_at ASC, id ASC LIMIT ?",
    )
    .bind(now.0)
    .bind(stale_before.0)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    let mut ids = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: String = sqlx::Row::try_get(row, "id")?;
        ids.push(id);
    }
    Ok(ids)
}

/// Issue d'une tentative de réservation de tâche.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimOutcome {
    /// Tâche `PENDING` réservée.
    Claimed,
    /// Tâche `PROCESSING` abandonnée (plus vieille que `stale_before`) reprise.
    ReclaimedStale,
    /// Tâche déjà réservée ou inexistante : rien à faire.
    NotClaimed,
}

/// Réserve une tâche (`PROCESSING`, +1 tentative).
///
/// La reprise d'une tâche abandonnée est signalée par `ClaimOutcome::ReclaimedStale` :
/// sa livraison peut être restée en `SENDING`, ce que l'exécution doit tolérer.
pub async fn claim_execution_task(
    pool: &SqlitePool,
    id: &str,
    now: TimestampMillis,
    stale_before: TimestampMillis,
) -> Result<ClaimOutcome, CoreError> {
    let fresh = sqlx::query(
        "UPDATE execution_tasks SET status = 'PROCESSING', attempts = attempts + 1, updated_at = ? WHERE id = ? AND status = 'PENDING'",
    )
    .bind(now.0)
    .bind(id)
    .execute(pool)
    .await?;
    if fresh.rows_affected() > 0 {
        return Ok(ClaimOutcome::Claimed);
    }
    let stale = sqlx::query(
        "UPDATE execution_tasks SET status = 'PROCESSING', attempts = attempts + 1, updated_at = ? WHERE id = ? AND status = 'PROCESSING' AND updated_at < ?",
    )
    .bind(now.0)
    .bind(id)
    .bind(stale_before.0)
    .execute(pool)
    .await?;
    if stale.rows_affected() > 0 {
        return Ok(ClaimOutcome::ReclaimedStale);
    }
    Ok(ClaimOutcome::NotClaimed)
}

/// Passe un envoi en `SENDING` s'il est encore `PENDING` ou `SCHEDULED`.
///
/// Avec `allow_sending`, un envoi resté en `SENDING` (tâche abandonnée reprise) est
/// également accepté : sans cela une reprise après crash finirait annulée.
pub async fn start_delivery_sending(
    pool: &SqlitePool,
    delivery_id: &str,
    attempts: i32,
    now: TimestampMillis,
    allow_sending: bool,
) -> Result<bool, CoreError> {
    let sql = if allow_sending {
        "UPDATE deliveries SET status = 'SENDING', attempts = ?, updated_at = ? WHERE id = ? AND status IN ('PENDING', 'SCHEDULED', 'SENDING')"
    } else {
        "UPDATE deliveries SET status = 'SENDING', attempts = ?, updated_at = ? WHERE id = ? AND status IN ('PENDING', 'SCHEDULED')"
    };
    let result = sqlx::query(sql)
        .bind(attempts)
        .bind(now.0)
        .bind(delivery_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn mark_delivery_done_with_attempts(
    pool: &SqlitePool,
    id: &str,
    attempts: i32,
    sent_at: TimestampMillis,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    sqlx::query(
        "UPDATE deliveries SET status = 'DONE', attempts = ?, sent_at = ?, last_error = NULL, updated_at = ? WHERE id = ?",
    )
    .bind(attempts)
    .bind(sent_at.0)
    .bind(now.0)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Replanifie une tâche (`status`, `run_at`, `attempts`) et met à jour son envoi.
#[allow(clippy::too_many_arguments)]
pub async fn reschedule_task_and_delivery(
    pool: &SqlitePool,
    task_id: &str,
    run_at: TimestampMillis,
    task_attempts: i32,
    delivery_id: &str,
    delivery_status: &str,
    delivery_attempts: i32,
    last_error: Option<&str>,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    let mut transaction = pool.begin().await?;
    sqlx::query(
        "UPDATE execution_tasks SET status = 'PENDING', run_at = ?, attempts = ?, updated_at = ? WHERE id = ?",
    )
    .bind(run_at.0)
    .bind(task_attempts)
    .bind(now.0)
    .bind(task_id)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "UPDATE deliveries SET status = ?, attempts = ?, last_error = ?, updated_at = ? WHERE id = ?",
    )
    .bind(delivery_status)
    .bind(delivery_attempts)
    .bind(last_error)
    .bind(now.0)
    .bind(delivery_id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(())
}

/// Termine une tâche et son envoi avec un statut d'échec ou d'annulation.
#[allow(clippy::too_many_arguments)]
pub async fn finish_task_and_delivery(
    pool: &SqlitePool,
    task_id: &str,
    task_status: &str,
    delivery_id: &str,
    delivery_status: &str,
    delivery_attempts: i32,
    last_error: Option<&str>,
    now: TimestampMillis,
) -> Result<(), CoreError> {
    let mut transaction = pool.begin().await?;
    sqlx::query("UPDATE execution_tasks SET status = ?, updated_at = ? WHERE id = ?")
        .bind(task_status)
        .bind(now.0)
        .bind(task_id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "UPDATE deliveries SET status = ?, attempts = ?, last_error = ?, updated_at = ? WHERE id = ?",
    )
    .bind(delivery_status)
    .bind(delivery_attempts)
    .bind(last_error)
    .bind(now.0)
    .bind(delivery_id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(())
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
    async fn seed_runtime_rows(pool: &SqlitePool) {
        let t0 = TimestampMillis(1_792_710_317_916);
        insert_workflow(pool, "wf-1", "Rappel - Oui", true)
            .await
            .unwrap();
        insert_trigger(
            pool,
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
        insert_workflow_step(
            pool,
            &WorkflowStepRow {
                id: "step-1".into(),
                workflow_id: "wf-1".into(),
                step_order: 1,
                action_type: "SEND_MESSAGE".into(),
                config_payload: "{}".into(),
            },
        )
        .await
        .unwrap();
        insert_user(pool, 42, t0).await.unwrap();
        insert_subscription(
            pool,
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
            pool,
            &DeliveryRow {
                id: "del-1".into(),
                user_id: 42,
                trigger_id: "trig-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                mode: "IMMEDIATE".into(),
                status: "PENDING".into(),
                chat_id: Some("42".into()),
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
            pool,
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
    }

    #[tokio::test]
    async fn claim_and_task_delivery_transitions_are_conditional() {
        let (pool, path) = test_pool().await;
        seed_runtime_rows(&pool).await;
        let now = TimestampMillis(1_792_710_317_916);
        let stale = TimestampMillis(now.0 - 5 * 60 * 1000);

        // Réclamation atomique : un seul gagnant tant que la tâche est fraîche.
        assert_eq!(
            claim_execution_task(&pool, "task-1", now, stale)
                .await
                .unwrap(),
            ClaimOutcome::Claimed
        );
        assert_eq!(
            claim_execution_task(&pool, "task-1", now, stale)
                .await
                .unwrap(),
            ClaimOutcome::NotClaimed
        );
        let task = get_execution_task(&pool, "task-1").await.unwrap().unwrap();
        assert_eq!(task.status, "PROCESSING");
        assert_eq!(task.attempts, 1);

        // Tâche PROCESSING périmée : réclamable à nouveau.
        let later = TimestampMillis(now.0 + 6 * 60 * 1000);
        let stale_later = TimestampMillis(later.0 - 5 * 60 * 1000);
        assert_eq!(
            claim_execution_task(&pool, "task-1", later, stale_later)
                .await
                .unwrap(),
            ClaimOutcome::ReclaimedStale
        );
        assert_eq!(
            get_execution_task(&pool, "task-1")
                .await
                .unwrap()
                .unwrap()
                .attempts,
            2
        );

        // list_due_task_ids : la tâche PROCESSING fraîche n'est pas due.
        assert!(
            list_due_task_ids(&pool, now, stale, 10)
                .await
                .unwrap()
                .is_empty()
        );
        // Une tâche PENDING échue est due, avec tri et limite.
        update_execution_task_status(&pool, "task-1", "PENDING", 2, now)
            .await
            .unwrap();
        assert_eq!(
            list_due_task_ids(&pool, now, stale, 10).await.unwrap(),
            vec!["task-1".to_owned()]
        );
        assert!(
            list_due_task_ids(&pool, TimestampMillis(now.0 - 1), stale, 10)
                .await
                .unwrap()
                .is_empty()
        );

        // start_delivery_sending : une seule transition PENDING → SENDING.
        assert!(
            start_delivery_sending(&pool, "del-1", 1, now, false)
                .await
                .unwrap()
        );
        assert!(
            !start_delivery_sending(&pool, "del-1", 1, now, false)
                .await
                .unwrap()
        );
        // Reprise d'une tâche abandonnée : un envoi resté SENDING est accepté.
        assert!(
            start_delivery_sending(&pool, "del-1", 2, now, true)
                .await
                .unwrap()
        );
        assert_eq!(
            get_delivery(&pool, "del-1").await.unwrap().unwrap().status,
            "SENDING"
        );

        // Replanification (FloodWait / backoff) puis échec définitif.
        reschedule_task_and_delivery(
            &pool,
            "task-1",
            later,
            1,
            "del-1",
            "PENDING",
            1,
            Some("flood_wait"),
            now,
        )
        .await
        .unwrap();
        let task = get_execution_task(&pool, "task-1").await.unwrap().unwrap();
        assert_eq!(task.status, "PENDING");
        assert_eq!(task.run_at, later);
        assert_eq!(task.attempts, 1);
        let delivery = get_delivery(&pool, "del-1").await.unwrap().unwrap();
        assert_eq!(delivery.status, "PENDING");
        assert_eq!(delivery.last_error.as_deref(), Some("flood_wait"));

        finish_task_and_delivery(
            &pool,
            "task-1",
            "FAILED",
            "del-1",
            "FAILED",
            3,
            Some("user_deactivated"),
            later,
        )
        .await
        .unwrap();
        assert_eq!(
            get_execution_task(&pool, "task-1")
                .await
                .unwrap()
                .unwrap()
                .status,
            "FAILED"
        );
        let delivery = get_delivery(&pool, "del-1").await.unwrap().unwrap();
        assert_eq!(delivery.status, "FAILED");
        assert_eq!(delivery.attempts, 3);
        assert_eq!(delivery.last_error.as_deref(), Some("user_deactivated"));

        pool.close().await;
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn stage_deliveries_clears_pointers_and_deletes_workflow_data() {
        let (pool, path) = test_pool().await;
        seed_runtime_rows(&pool).await;
        let now = TimestampMillis(1_792_710_317_916);
        insert_user(&pool, 43, now).await.unwrap();
        update_current_reminder_ref(&pool, 42, Some("777:MA=="), now)
            .await
            .unwrap();
        update_current_poll_ref(&pool, 43, Some("777:MA=="), now)
            .await
            .unwrap();

        let delivery = DeliveryRow {
            id: "del-staged".into(),
            user_id: 43,
            trigger_id: "trig-1".into(),
            subscription_id: "sub-1".into(),
            step_id: "step-1".into(),
            mode: "SCHEDULED".into(),
            status: "SCHEDULED".into(),
            chat_id: Some("43".into()),
            run_id: None,
            external_message_id: None,
            scheduled_for: Some(now),
            sent_at: None,
            attempts: 0,
            last_error: None,
            created_at: now,
            updated_at: now,
        };
        let task = ExecutionTaskRow {
            id: "task-staged".into(),
            subscription_id: "sub-1".into(),
            step_id: "step-1".into(),
            run_at: now,
            status: "PENDING".into(),
            attempts: 0,
            external_id: None,
            delivery_id: Some("del-staged".into()),
            created_at: now,
            updated_at: now,
        };
        stage_deliveries(
            &pool,
            &[(delivery, task)],
            Some(("step-1", r#"{"send":true}"#)),
            Some((42, now)),
            now,
        )
        .await
        .unwrap();
        assert_eq!(
            get_workflow_step(&pool, "step-1")
                .await
                .unwrap()
                .unwrap()
                .config_payload,
            r#"{"send":true}"#
        );
        assert_eq!(
            get_user(&pool, 42)
                .await
                .unwrap()
                .unwrap()
                .last_immediate_send_at,
            Some(now)
        );
        assert_eq!(
            get_delivery(&pool, "del-staged")
                .await
                .unwrap()
                .unwrap()
                .status,
            "SCHEDULED"
        );

        // Les deux pointeurs pointant sur ext_ref sont effacés.
        assert_eq!(
            clear_pointers_for_ref(&pool, "777:MA==", now)
                .await
                .unwrap(),
            2
        );
        assert!(
            get_user(&pool, 42)
                .await
                .unwrap()
                .unwrap()
                .current_reminder_ref
                .is_none()
        );
        assert!(
            get_user(&pool, 43)
                .await
                .unwrap()
                .unwrap()
                .current_poll_ref
                .is_none()
        );
        assert_eq!(
            clear_pointers_for_ref(&pool, "777:MA==", now)
                .await
                .unwrap(),
            0
        );

        // Suppression complète.
        delete_workflow_data(&pool, "wf-1").await.unwrap();
        assert!(get_workflow(&pool, "wf-1").await.unwrap().is_none());
        assert!(get_trigger(&pool, "trig-1").await.unwrap().is_none());
        assert!(get_delivery(&pool, "del-1").await.unwrap().is_none());
        assert!(get_execution_task(&pool, "task-1").await.unwrap().is_none());
        assert!(get_user(&pool, 42).await.unwrap().is_some());

        pool.close().await;
        let _ = std::fs::remove_file(&path);
    }
}
