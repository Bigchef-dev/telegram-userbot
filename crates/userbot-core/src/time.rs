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

    /// Analyse une date RFC 3339 (`2026-01-02T15:04:05Z`) ou une date simple (`2026-01-02`).
    ///
    /// Remplace `new Date(arg)` du legacy pour `.rappel planifier` : sans fuseau, la date est
    /// interprétée en UTC (le legacy utilisait l'heure locale, on documente l'écart).
    pub fn parse_rfc3339(input: &str) -> Option<Self> {
        let value = input.trim();
        let (date_part, time_and_zone) = match value.find(['T', 't', ' ']) {
            Some(index) => (&value[..index], Some(&value[index + 1..])),
            None => (value, None),
        };
        let (year, month, day) = parse_date(date_part)?;
        let (hour, minute, second, millis, offset_seconds) = match time_and_zone {
            Some(rest) => {
                let (time_part, zone) = split_zone(rest);
                let (hour, minute, second, millis) = parse_time(time_part)?;
                (hour, minute, second, millis, parse_zone(zone)?)
            }
            None => (0, 0, 0, 0, 0),
        };
        let days = days_from_civil(year, month, day)?;
        if civil_from_days(days) != (year, month, day) {
            return None;
        }
        let seconds = days
            .checked_mul(86_400)?
            .checked_add(i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second))?
            .checked_sub(i64::from(offset_seconds))?;
        seconds
            .checked_mul(1000)?
            .checked_add(i64::from(millis))
            .map(Self)
    }

    /// Format UTC basique ISO 8601 (`YYYYMMDDTHHMMSSZ`), utilisé par `REV` vCard.
    pub fn to_utc_basic(self) -> String {
        let total_seconds = self.0.div_euclid(1000);
        let days = total_seconds.div_euclid(86_400);
        let seconds_of_day = total_seconds.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let hour = seconds_of_day / 3600;
        let minute = (seconds_of_day % 3600) / 60;
        let second = seconds_of_day % 60;
        format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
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

/// Conversion `(année, mois, jour)` vers les jours depuis l'époque grégorienne.
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = u64::try_from(year - era * 400).ok()?;
    let month_prime = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * u64::from(month_prime) + 2) / 5 + u64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + i64::try_from(day_of_era).ok()? - 719_468)
}

fn parse_digits(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn parse_date(value: &str) -> Option<(i64, u32, u32)> {
    let mut parts = value.split(['-', '/']);
    let year = i64::from(parse_digits(parts.next()?)?);
    let month = parse_digits(parts.next()?)?;
    let day = parse_digits(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((year, month, day))
}

fn parse_time(value: &str) -> Option<(u32, u32, u32, u32)> {
    let (main, fraction) = match value.find(['.', ',']) {
        Some(index) => (&value[..index], Some(&value[index + 1..])),
        None => (value, None),
    };
    let mut parts = main.split(':');
    let hour = parse_digits(parts.next()?)?;
    let minute = parse_digits(parts.next()?)?;
    let second = match parts.next() {
        Some(part) => parse_digits(part)?,
        None => 0,
    };
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut millis = 0_u32;
    if let Some(fraction) = fraction
        && !fraction.is_empty()
        && fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        let padded = format!("{fraction:0<3}");
        millis = parse_digits(&padded[..3])?;
    }
    Some((hour, minute, second.min(59), millis))
}

fn split_zone(value: &str) -> (&str, Option<&str>) {
    match value.find(['Z', 'z', '+', '-']) {
        Some(index) => (&value[..index], Some(&value[index..])),
        None => (value, None),
    }
}

fn parse_zone(zone: Option<&str>) -> Option<i32> {
    let Some(zone) = zone else {
        return Some(0);
    };
    if zone.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let (sign, rest) = match zone.as_bytes().first() {
        Some(b'+') => (1, &zone[1..]),
        Some(b'-') => (-1, &zone[1..]),
        _ => return None,
    };
    let (hours, minutes) = match rest.split_once(':') {
        Some((hours, minutes)) => (parse_digits(hours)?, parse_digits(minutes)?),
        None if rest.len() == 4 => (parse_digits(&rest[..2])?, parse_digits(&rest[2..])?),
        None => (parse_digits(rest)?, 0),
    };
    if hours > 23 || minutes > 59 {
        return None;
    }
    i32::try_from(hours * 3600 + minutes * 60)
        .ok()
        .map(|seconds| sign * seconds)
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
    fn formats_basic_utc_timestamps() {
        assert_eq!(TimestampMillis(0).to_utc_basic(), "19700101T000000Z");
        assert_eq!(
            TimestampMillis(1_700_000_000_000).to_utc_basic(),
            "20231114T221320Z"
        );
        assert_eq!(
            TimestampMillis(1_792_710_317_916).to_utc_basic(),
            "20261022T230517Z"
        );
    }

    #[test]
    fn parses_rfc3339_and_simple_dates() {
        assert_eq!(
            TimestampMillis::parse_rfc3339("2023-11-14T22:13:20Z"),
            Some(TimestampMillis(1_700_000_000_000))
        );
        assert_eq!(
            TimestampMillis::parse_rfc3339("2023-11-14T22:13:20.500Z"),
            Some(TimestampMillis(1_700_000_000_500))
        );
        assert_eq!(
            TimestampMillis::parse_rfc3339("2023-11-15T00:13:20+02:00"),
            Some(TimestampMillis(1_700_000_000_000))
        );
        assert_eq!(
            TimestampMillis::parse_rfc3339("2023-11-14"),
            Some(TimestampMillis(1_699_920_000_000))
        );
        assert_eq!(
            TimestampMillis::parse_rfc3339("2023-11-14T22:13"),
            Some(TimestampMillis(1_699_999_980_000))
        );
        assert_eq!(TimestampMillis::parse_rfc3339("demain"), None);
        assert_eq!(TimestampMillis::parse_rfc3339("2023-02-30"), None);
        assert_eq!(TimestampMillis::parse_rfc3339("2023-11-14T25:00:00Z"), None);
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
