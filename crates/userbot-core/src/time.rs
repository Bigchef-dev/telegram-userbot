use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Horodatage en millisecondes UTC, format identique aux colonnes `DATETIME` Prisma
/// (entiers JavaScript `Date.getTime()` stockés dans SQLite).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct TimestampMillis(pub i64);

impl TimestampMillis {
    pub const EPOCH: Self = Self(0);

    pub fn now() -> Self {
        Self::from_system_time(SystemTime::now())
    }

    pub fn from_system_time(time: SystemTime) -> Self {
        match time.duration_since(UNIX_EPOCH) {
            Ok(duration) => Self(duration.as_millis() as i64),
            Err(error) => {
                let duration = error.duration();
                let millis = duration.as_millis() as i64;
                let remainder_nanos = duration.subsec_nanos() % 1_000_000;
                if remainder_nanos == 0 {
                    Self(-millis)
                } else {
                    Self(-millis - 1)
                }
            }
        }
    }

    pub fn as_i64(self) -> i64 {
        self.0
    }

    pub fn checked_add(self, duration: Duration) -> Option<Self> {
        let delta = i64::try_from(duration.as_millis()).ok()?;
        self.0.checked_add(delta).map(Self)
    }

    /// Formatage RFC 3339 (`YYYY-MM-DDTHH:MM:SS.mmmZ`), sans dépendance externe.
    pub fn to_rfc3339(self) -> String {
        let millis_of_second = self.0.rem_euclid(1000);
        let total_seconds = self.0.div_euclid(1000);
        let days = total_seconds.div_euclid(86_400);
        let seconds_of_day = total_seconds.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let hour = seconds_of_day / 3600;
        let minute = (seconds_of_day % 3600) / 60;
        let second = seconds_of_day % 60;
        format!(
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis_of_second:03}Z"
        )
    }
}

/// Conversion jours depuis l'époque grégorienne vers `(année, mois, jour)`.
/// Algorithme de Howard Hinnant, valable pour toutes les dates proches de l'époque.
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_timestamps() {
        assert_eq!(TimestampMillis(0).to_rfc3339(), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            TimestampMillis(1_700_000_000_000).to_rfc3339(),
            "2023-11-14T22:13:20.000Z"
        );
        assert_eq!(
            TimestampMillis(1_792_710_317_916).to_rfc3339(),
            "2026-10-22T23:05:17.916Z"
        );
        assert_eq!(
            TimestampMillis(-1_000).to_rfc3339(),
            "1969-12-31T23:59:59.000Z"
        );
    }

    #[test]
    fn converts_system_time_and_adds_duration() {
        let time = UNIX_EPOCH + Duration::from_millis(1_792_710_317_916);
        assert_eq!(
            TimestampMillis::from_system_time(time),
            TimestampMillis(1_792_710_317_916)
        );
        assert_eq!(
            TimestampMillis(1_000).checked_add(Duration::from_millis(250)),
            Some(TimestampMillis(1_250))
        );
    }
}
