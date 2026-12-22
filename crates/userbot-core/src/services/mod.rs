//! Services métier (audience, rappels, campagnes, exécution).

pub mod audience;
pub mod reminder;

pub use audience::PollAudienceService;
pub use reminder::{ReminderService, ReminderTarget};
