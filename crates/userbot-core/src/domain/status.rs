//! Statuts métier stockés en base (chaînes, comme dans le schéma Prisma).

use crate::db::models::DeliveryRow;
use crate::time::TimestampMillis;

/// Statuts d'un envoi (`deliveries.status`).
pub mod delivery {
    pub const PENDING: &str = "PENDING";
    pub const SCHEDULED: &str = "SCHEDULED";
    pub const SENDING: &str = "SENDING";
    pub const DONE: &str = "DONE";
    pub const FAILED: &str = "FAILED";
    pub const CANCELLED: &str = "CANCELLED";
    pub const UNSUBSCRIBED: &str = "UNSUBSCRIBED";
    pub const DONE_UNSUBSCRIBED: &str = "DONE_UNSUBSCRIBED";

    /// Statuts d'un envoi encore actif (annulable).
    pub const ACTIVE: &[&str] = &[PENDING, SCHEDULED, SENDING];
    /// Statuts terminaux d'un envoi.
    pub const TERMINAL: &[&str] = &[DONE, FAILED, CANCELLED, UNSUBSCRIBED, DONE_UNSUBSCRIBED];
}

/// Statuts d'un abonnement (`subscriptions.status`).
pub mod subscription {
    pub const ACTIVE: &str = "ACTIVE";
    pub const OPT_OUT: &str = "OPT_OUT";
    pub const RESPONDED: &str = "RESPONDED";
    pub const UNSUBSCRIBED: &str = "UNSUBSCRIBED";
}

/// Statuts d'une tâche d'exécution (`execution_tasks.status`).
pub mod task {
    pub const PENDING: &str = "PENDING";
    pub const PROCESSING: &str = "PROCESSING";
    pub const COMPLETED: &str = "COMPLETED";
    pub const FAILED: &str = "FAILED";
    pub const CANCELLED: &str = "CANCELLED";
}

/// Modes d'envoi (`deliveries.mode`).
pub mod delivery_mode {
    pub const IMMEDIATE: &str = "IMMEDIATE";
    pub const SCHEDULED: &str = "SCHEDULED";
}

/// Types de déclencheur (`triggers.trigger_type`).
pub mod trigger_type {
    /// Rappel lié à une option de sondage (`ext_ref = <pollId>:<base64(option)>`).
    pub const POLL_OPTION: &str = "POLL_OPTION";
    /// Relance de sondage (`ext_ref = <pollId>`).
    pub const POLL: &str = "POLL";
}

/// Types d'action de `workflow_steps.action_type`.
pub mod action_type {
    pub const SEND_MESSAGE: &str = "SEND_MESSAGE";
}

/// Nombre maximal de tentatives d'envoi avant de passer un envoi en `FAILED`.
pub const MAX_SEND_ATTEMPTS: i32 = 3;

/// Délai avant une nouvelle tentative : `min(15 s × 2^(tentative-1), 15 min)`.
pub fn retry_delay_ms(attempt: i32) -> i64 {
    15_000_i64
        .saturating_mul(1_i64 << (attempt.max(1) - 1).min(16))
        .min(15 * 60 * 1_000)
}

/// Libellé affichable d'un statut d'envoi (`EN_ATTENTE` si inconnu).
pub fn delivery_status_label(status: &str) -> &'static str {
    match status {
        delivery::DONE => "DONE",
        delivery::SCHEDULED => "SCHEDULED",
        delivery::FAILED => "FAILED",
        delivery::CANCELLED => "ANNULÉ",
        delivery::UNSUBSCRIBED => "UNSUBSCRIBED",
        delivery::DONE_UNSUBSCRIBED => "DONE_UNSUBSCRIBED",
        delivery::PENDING | delivery::SENDING => "EN_COURS",
        _ => "EN_ATTENTE",
    }
}

/// Date affichée pour un envoi : `sent_at` si `DONE`, `scheduled_for` si `SCHEDULED`,
/// sinon la dernière mise à jour (ou la création).
pub fn delivery_display_timestamp(delivery: &DeliveryRow) -> TimestampMillis {
    if delivery.status == delivery::DONE
        && let Some(sent_at) = delivery.sent_at
    {
        return sent_at;
    }
    if delivery.status == delivery::SCHEDULED
        && let Some(scheduled_for) = delivery.scheduled_for
    {
        return scheduled_for;
    }
    delivery.updated_at
}

/// Statut d'une option de sondage (`triggers.status`), avec ses alias de saisie.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OptionStatus {
    EnAttente,
    Scheduled,
    EnCours,
    Ferme,
}

impl OptionStatus {
    pub const ALL: [Self; 4] = [Self::EnAttente, Self::Scheduled, Self::EnCours, Self::Ferme];

    /// Analyse la valeur saisie (`.rappel set <état>`), insensible à la casse.
    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_lowercase().as_str() {
            "en_attente" | "attente" | "pending" => Some(Self::EnAttente),
            "scheduled" | "planifie" | "planifié" => Some(Self::Scheduled),
            "en_cours" | "en-cours" | "encours" | "cours" | "running" => Some(Self::EnCours),
            "ferme" | "fermé" | "closed" | "done" => Some(Self::Ferme),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::EnAttente => "EN_ATTENTE",
            Self::Scheduled => "SCHEDULED",
            Self::EnCours => "EN_COURS",
            Self::Ferme => "FERME",
        }
    }

    /// Libellé affichable d'un statut stocké (valeur inconnue → `EN_ATTENTE`).
    pub fn label(value: &str) -> &'static str {
        match value {
            "SCHEDULED" => "SCHEDULED",
            "EN_COURS" => "EN_COURS",
            "FERME" => "FERME",
            _ => "EN_ATTENTE",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_option_status_aliases() {
        assert_eq!(
            OptionStatus::parse("en_attente"),
            Some(OptionStatus::EnAttente)
        );
        assert_eq!(
            OptionStatus::parse("planifié"),
            Some(OptionStatus::Scheduled)
        );
        assert_eq!(
            OptionStatus::parse(" EN_COURS "),
            Some(OptionStatus::EnCours)
        );
        assert_eq!(OptionStatus::parse("closed"), Some(OptionStatus::Ferme));
        assert_eq!(OptionStatus::parse("inconnu"), None);
    }

    #[test]
    fn retry_delay_grows_then_caps() {
        assert_eq!(retry_delay_ms(0), 15_000);
        assert_eq!(retry_delay_ms(1), 15_000);
        assert_eq!(retry_delay_ms(2), 30_000);
        assert_eq!(retry_delay_ms(3), 60_000);
        assert_eq!(retry_delay_ms(10), 15 * 60 * 1000);
        assert_eq!(retry_delay_ms(99), 15 * 60 * 1000);
    }

    #[test]
    fn labels_unknown_status_as_pending() {
        assert_eq!(OptionStatus::label("EN_COURS"), "EN_COURS");
        assert_eq!(OptionStatus::label("bizarre"), "EN_ATTENTE");
        assert_eq!(OptionStatus::EnCours.as_str(), "EN_COURS");
    }
}
