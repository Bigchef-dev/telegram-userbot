//! Services métier (audience, rappels, campagnes, exécution).

pub mod audience;
pub mod execution;
pub mod payload;
pub mod poll_sync;
pub mod reminder;
pub mod scheduler;

pub use audience::{
    EnsureSubscriberOptions, PollAudienceService, Recipient, SubscriberOutcome, SyncResult,
};
pub use execution::{ExecutionService, RetryPolicy, send_with_retry};
pub use payload::WorkflowPayload;
pub use poll_sync::{PollSyncService, SyncTotals};
pub use reminder::{ReminderService, ReminderTarget};
pub use scheduler::{ExecutionScheduler, ExecutionTick, PollSyncScheduler, run_periodic};
