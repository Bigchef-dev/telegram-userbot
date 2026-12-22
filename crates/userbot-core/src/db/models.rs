use serde_json::Value;
use sqlx::Row as _;
use sqlx::sqlite::SqliteRow;

use crate::error::CoreError;
use crate::time::TimestampMillis;

#[derive(Clone, Debug, PartialEq)]
pub struct UserRow {
    pub id_telegram: i64,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub current_reminder_ref: Option<String>,
    pub current_poll_ref: Option<String>,
    pub last_immediate_send_at: Option<TimestampMillis>,
    pub created_at: TimestampMillis,
    pub updated_at: TimestampMillis,
}

impl UserRow {
    pub fn from_row(row: &SqliteRow) -> Result<Self, CoreError> {
        Ok(Self {
            id_telegram: row.try_get("id_telegram")?,
            username: row.try_get("username")?,
            display_name: row.try_get("display_name")?,
            current_reminder_ref: row.try_get("current_reminder_ref")?,
            current_poll_ref: row.try_get("current_poll_ref")?,
            last_immediate_send_at: optional_timestamp(row, "last_immediate_send_at")?,
            created_at: timestamp(row, "created_at")?,
            updated_at: timestamp(row, "updated_at")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowRow {
    pub id: String,
    pub nom: String,
    pub is_active: bool,
}

impl WorkflowRow {
    pub fn from_row(row: &SqliteRow) -> Result<Self, CoreError> {
        Ok(Self {
            id: row.try_get("id")?,
            nom: row.try_get("nom")?,
            is_active: row.try_get("is_active")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerRow {
    pub id: String,
    pub workflow_id: String,
    pub trigger_type: String,
    pub ext_ref: String,
    pub is_active: bool,
    pub status: String,
}

impl TriggerRow {
    pub fn from_row(row: &SqliteRow) -> Result<Self, CoreError> {
        Ok(Self {
            id: row.try_get("id")?,
            workflow_id: row.try_get("workflow_id")?,
            trigger_type: row.try_get("trigger_type")?,
            ext_ref: row.try_get("ext_ref")?,
            is_active: row.try_get("is_active")?,
            status: row.try_get("status")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowStepRow {
    pub id: String,
    pub workflow_id: String,
    pub step_order: i32,
    pub action_type: String,
    pub config_payload: String,
}

impl WorkflowStepRow {
    pub fn from_row(row: &SqliteRow) -> Result<Self, CoreError> {
        Ok(Self {
            id: row.try_get("id")?,
            workflow_id: row.try_get("workflow_id")?,
            step_order: row.try_get("step_order")?,
            action_type: row.try_get("action_type")?,
            config_payload: row.try_get("config_payload")?,
        })
    }

    pub fn payload_json(&self) -> Result<Value, CoreError> {
        serde_json::from_str(&self.config_payload)
            .map_err(|error| CoreError::Serialization(error.to_string()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubscriptionRow {
    pub id: String,
    pub user_id: i64,
    pub workflow_id: String,
    pub status: String,
    pub created_at: TimestampMillis,
}

impl SubscriptionRow {
    pub fn from_row(row: &SqliteRow) -> Result<Self, CoreError> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            workflow_id: row.try_get("workflow_id")?,
            status: row.try_get("status")?,
            created_at: timestamp(row, "created_at")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryRow {
    pub id: String,
    pub user_id: i64,
    pub trigger_id: String,
    pub subscription_id: String,
    pub step_id: String,
    pub mode: String,
    pub status: String,
    pub chat_id: Option<String>,
    pub run_id: Option<String>,
    pub external_message_id: Option<String>,
    pub scheduled_for: Option<TimestampMillis>,
    pub sent_at: Option<TimestampMillis>,
    pub attempts: i32,
    pub last_error: Option<String>,
    pub created_at: TimestampMillis,
    pub updated_at: TimestampMillis,
}

impl DeliveryRow {
    pub fn from_row(row: &SqliteRow) -> Result<Self, CoreError> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            trigger_id: row.try_get("trigger_id")?,
            subscription_id: row.try_get("subscription_id")?,
            step_id: row.try_get("step_id")?,
            mode: row.try_get("mode")?,
            status: row.try_get("status")?,
            chat_id: row.try_get("chat_id")?,
            run_id: row.try_get("run_id")?,
            external_message_id: row.try_get("external_message_id")?,
            scheduled_for: optional_timestamp(row, "scheduled_for")?,
            sent_at: optional_timestamp(row, "sent_at")?,
            attempts: row.try_get("attempts")?,
            last_error: row.try_get("last_error")?,
            created_at: timestamp(row, "created_at")?,
            updated_at: timestamp(row, "updated_at")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CampaignRunRow {
    pub id: String,
    pub workflow_id: String,
    pub trigger_id: String,
    pub status: String,
    pub started_at: TimestampMillis,
    pub finished_at: Option<TimestampMillis>,
    pub target_count: i32,
    pub sent_count: i32,
    pub failed_count: i32,
    pub cancelled_count: i32,
    pub operator_id: Option<i64>,
    pub message_text: Option<String>,
    pub created_at: TimestampMillis,
    pub updated_at: TimestampMillis,
}

impl CampaignRunRow {
    pub fn from_row(row: &SqliteRow) -> Result<Self, CoreError> {
        Ok(Self {
            id: row.try_get("id")?,
            workflow_id: row.try_get("workflow_id")?,
            trigger_id: row.try_get("trigger_id")?,
            status: row.try_get("status")?,
            started_at: timestamp(row, "started_at")?,
            finished_at: optional_timestamp(row, "finished_at")?,
            target_count: row.try_get("target_count")?,
            sent_count: row.try_get("sent_count")?,
            failed_count: row.try_get("failed_count")?,
            cancelled_count: row.try_get("cancelled_count")?,
            operator_id: row.try_get("operator_id")?,
            message_text: row.try_get("message_text")?,
            created_at: timestamp(row, "created_at")?,
            updated_at: timestamp(row, "updated_at")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionTaskRow {
    pub id: String,
    pub subscription_id: String,
    pub step_id: String,
    pub run_at: TimestampMillis,
    pub status: String,
    pub attempts: i32,
    pub external_id: Option<String>,
    pub delivery_id: Option<String>,
    pub created_at: TimestampMillis,
    pub updated_at: TimestampMillis,
}

impl ExecutionTaskRow {
    pub fn from_row(row: &SqliteRow) -> Result<Self, CoreError> {
        Ok(Self {
            id: row.try_get("id")?,
            subscription_id: row.try_get("subscription_id")?,
            step_id: row.try_get("step_id")?,
            run_at: timestamp(row, "run_at")?,
            status: row.try_get("status")?,
            attempts: row.try_get("attempts")?,
            external_id: row.try_get("external_id")?,
            delivery_id: row.try_get("delivery_id")?,
            created_at: timestamp(row, "created_at")?,
            updated_at: timestamp(row, "updated_at")?,
        })
    }
}

pub(crate) fn timestamp(row: &SqliteRow, column: &str) -> Result<TimestampMillis, CoreError> {
    let value: i64 = row.try_get(column)?;
    Ok(TimestampMillis(value))
}

pub(crate) fn optional_timestamp(
    row: &SqliteRow,
    column: &str,
) -> Result<Option<TimestampMillis>, CoreError> {
    let value: Option<i64> = row.try_get(column)?;
    Ok(value.map(TimestampMillis))
}
