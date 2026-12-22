//! Services métier (audience, rappels, campagnes, exécution).

pub mod audience;
pub mod execution;
pub mod payload;
pub mod reminder;

pub use audience::{EnsureSubscriberOptions, PollAudienceService, Recipient, SubscriberOutcome};
pub use execution::{ExecutionService, RetryPolicy, send_with_retry};
pub use payload::WorkflowPayload;
pub use reminder::{ReminderService, ReminderTarget};
