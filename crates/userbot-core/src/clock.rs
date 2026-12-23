//! Horloge injectable : les services lisent l'heure via `Clock` au lieu de
//! `TimestampMillis::now()`, ce qui rend les tests temporels déterministes.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use crate::time::TimestampMillis;

/// Source d'heure injectable.
pub trait ClockSource: Send + Sync {
    fn now(&self) -> TimestampMillis;
}

impl ClockSource for AtomicI64 {
    fn now(&self) -> TimestampMillis {
        TimestampMillis(self.load(Ordering::SeqCst))
    }
}

struct SystemClock;

impl ClockSource for SystemClock {
    fn now(&self) -> TimestampMillis {
        TimestampMillis::now()
    }
}

/// Horloge partagée par les services.
///
/// `Clock::system()` suit l'heure réelle ; `Clock::fixed(at)` donne une horloge manuelle
/// que les tests pilotent avec `set`/`advance` (les clones partagent le même état).
#[derive(Clone)]
pub struct Clock {
    source: Arc<dyn ClockSource>,
    manual: Option<Arc<AtomicI64>>,
}

impl Clock {
    pub fn system() -> Self {
        Self {
            source: Arc::new(SystemClock),
            manual: None,
        }
    }

    /// Horloge figée sur `at`, modifiable par `set`/`advance`.
    pub fn fixed(at: TimestampMillis) -> Self {
        let value = Arc::new(AtomicI64::new(at.0));
        Self {
            source: value.clone(),
            manual: Some(value),
        }
    }

    pub fn now(&self) -> TimestampMillis {
        self.source.now()
    }

    /// Vrai pour une horloge manuelle (`fixed`).
    pub fn is_manual(&self) -> bool {
        self.manual.is_some()
    }

    /// Règle une horloge manuelle. Sans effet (retourne `false`) sur une horloge système.
    pub fn set(&self, at: TimestampMillis) -> bool {
        let Some(manual) = &self.manual else {
            return false;
        };
        manual.store(at.0, Ordering::SeqCst);
        true
    }

    /// Avance une horloge manuelle. Retourne la nouvelle heure, ou `None` sur horloge
    /// système.
    pub fn advance(&self, by: Duration) -> Option<TimestampMillis> {
        let manual = self.manual.as_ref()?;
        let millis = i64::try_from(by.as_millis()).unwrap_or(i64::MAX);
        Some(TimestampMillis(
            manual.fetch_add(millis, Ordering::SeqCst) + millis,
        ))
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::system()
    }
}

impl std::fmt::Debug for Clock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Clock")
            .field("manual", &self.is_manual())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_clock_is_shared_between_clones() {
        let clock = Clock::fixed(TimestampMillis(1_000));
        let clone = clock.clone();
        assert!(clock.is_manual());
        assert_eq!(clock.now(), TimestampMillis(1_000));

        assert!(clone.advance(Duration::from_millis(250)).is_some());
        assert_eq!(clock.now(), TimestampMillis(1_250));

        // Deux horloges manuelles sont indépendantes.
        let other = Clock::fixed(TimestampMillis(5_000));
        assert!(other.set(TimestampMillis(6_000)));
        assert_eq!(other.now(), TimestampMillis(6_000));
        assert_eq!(clock.now(), TimestampMillis(1_250));
    }

    #[test]
    fn system_clock_cannot_be_modified() {
        let clock = Clock::system();
        assert!(!clock.is_manual());
        assert!(!clock.set(TimestampMillis(0)));
        assert!(clock.advance(Duration::from_secs(1)).is_none());
        let before = TimestampMillis::now();
        let now = clock.now();
        assert!(now >= before);
    }
}
