//! Interprétation des dates saisies par l'opérateur (`.rappel planifier`).
//!
//! Les saisies locales (« demain 9h », « 24/12 18h30 », « 18h ») sont résolues dans le
//! fuseau IANA configuré (`SCHEDULE_TIMEZONE`, `Europe/Paris` par défaut) avec les règles
//! d'heure d'été de la base tzdb embarquée par `jiff`. L'ISO RFC 3339 reste accepté tel
//! quel ; une ISO sans fuseau est interprétée dans le fuseau configuré.
//!
//! Heure inexistante (passage à l'heure d'été, ex. `29/03/2026 02h30` à Paris) : décalée
//! vers l'heure suivante (`03h30`) ; heure ambiguë (passage à l'heure d'hiver) : première
//! occurrence retenue.

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp, ZonedDateTime};

use crate::time::TimestampMillis;

/// Fuseau par défaut de l'opérateur (heure de Paris, changements d'heure inclus).
pub const DEFAULT_TIME_ZONE: &str = "Europe/Paris";

/// Écart minimal accepté par `.rappel planifier` (comme le service).
const MIN_LEAD_MS: i64 = 60_000;

/// Erreurs d'interprétation d'une date saisie.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ScheduleError {
    #[error("format de date non reconnu")]
    Format,
    #[error("heure manquante")]
    MissingTime,
    #[error("fuseau horaire inconnu : {0}")]
    UnknownZone(String),
}

/// Horloge de planification : fuseau IANA + interprétation des saisies.
#[derive(Clone, Debug)]
pub struct ScheduleClock {
    name: String,
    timezone: TimeZone,
}

impl Default for ScheduleClock {
    fn default() -> Self {
        Self {
            name: DEFAULT_TIME_ZONE.to_owned(),
            timezone: TimeZone::get(DEFAULT_TIME_ZONE).unwrap_or(TimeZone::UTC),
        }
    }
}

impl ScheduleClock {
    /// Charge un fuseau IANA par son nom (`Europe/Paris`, `UTC`, …).
    pub fn named(name: &str) -> Result<Self, ScheduleError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(ScheduleError::UnknownZone(name.to_owned()));
        }
        let timezone =
            TimeZone::get(trimmed).map_err(|_| ScheduleError::UnknownZone(trimmed.to_owned()))?;
        Ok(Self {
            name: if trimmed.eq_ignore_ascii_case("utc") {
                "UTC".to_owned()
            } else {
                trimmed.to_owned()
            },
            timezone,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn timezone(&self) -> &TimeZone {
        &self.timezone
    }

    /// Interprète une saisie utilisateur par rapport à `now`.
    pub fn parse(
        &self,
        input: &str,
        now: TimestampMillis,
    ) -> Result<TimestampMillis, ScheduleError> {
        let normalized = input.split_whitespace().collect::<Vec<_>>().join(" ");
        if normalized.is_empty() {
            return Err(ScheduleError::Format);
        }
        let lower = normalized.to_lowercase();
        let now_zoned = self.to_zoned(now);
        let today = now_zoned.date();

        if let Some(result) = self.parse_keyword(&lower, today) {
            return result;
        }

        let tokens: Vec<&str> = normalized.split(' ').collect();
        let first = tokens[0];

        if looks_like_iso_date(first) || contains_iso_datetime(&normalized) {
            if tokens.len() == 1 && !contains_iso_datetime(&normalized) {
                return Err(ScheduleError::MissingTime);
            }
            if tokens.len() > 2 {
                return Err(ScheduleError::Format);
            }
            return self.parse_iso(&normalized);
        }

        if is_french_date(first) {
            let (date, explicit_year) = parse_french_date(first, today.year())?;
            let Some(time) = tokens.get(1) else {
                return Err(ScheduleError::MissingTime);
            };
            if tokens.len() > 2 {
                return Err(ScheduleError::Format);
            }
            let (hour, minute) = parse_time(time).ok_or(ScheduleError::Format)?;
            let mut zoned = self.resolve_local(date, hour, minute)?;
            if !explicit_year && zoned.timestamp().as_millisecond() <= now.0 {
                // `24/12` sans année : prochaine occurrence l'année suivante.
                let next_year = next_year_date(date)?;
                zoned = self.resolve_local(next_year, hour, minute)?;
            }
            return Ok(TimestampMillis(zoned.timestamp().as_millisecond()));
        }

        if tokens.len() == 1
            && let Some((hour, minute)) = parse_time(first)
        {
            let today_candidate = self.resolve_local(today, hour, minute);
            let candidate = match today_candidate {
                Ok(zoned)
                    if zoned.timestamp().as_millisecond() >= now.0.saturating_add(MIN_LEAD_MS) =>
                {
                    zoned
                }
                _ => {
                    let tomorrow = today.tomorrow().map_err(|_| ScheduleError::Format)?;
                    self.resolve_local(tomorrow, hour, minute)?
                }
            };
            return Ok(TimestampMillis(candidate.timestamp().as_millisecond()));
        }

        Err(ScheduleError::Format)
    }

    /// Décrit un instant dans le fuseau configuré, ex.
    /// `le 24/12/2026 à 18h00 (UTC+01:00) — 17:00 UTC`.
    pub fn describe(&self, timestamp: TimestampMillis) -> String {
        let zoned = self.to_zoned(timestamp);
        let utc = Timestamp::from_millisecond(timestamp.0)
            .map(|instant| instant.to_zoned_datetime(TimeZone::UTC))
            .unwrap_or(zoned.clone());
        format!(
            "le {:02}/{:02}/{:04} à {:02}h{:02} ({}) — {:02}:{:02} UTC",
            zoned.day(),
            zoned.month(),
            zoned.year(),
            zoned.hour(),
            zoned.minute(),
            format_offset(zoned.offset().seconds()),
            utc.hour(),
            utc.minute(),
        )
    }

    fn to_zoned(&self, timestamp: TimestampMillis) -> ZonedDateTime {
        Timestamp::from_millisecond(timestamp.0)
            .unwrap_or(Timestamp::UNIX_EPOCH)
            .to_zoned_datetime(self.timezone.clone())
    }

    fn parse_keyword(
        &self,
        lower: &str,
        today: Date,
    ) -> Option<Result<TimestampMillis, ScheduleError>> {
        const KEYWORDS: [(&str, i64); 7] = [
            ("après-demain", 2),
            ("apres-demain", 2),
            ("après demain", 2),
            ("apres demain", 2),
            ("aujourd'hui", 0),
            ("aujourdhui", 0),
            ("demain", 1),
        ];
        for (keyword, offset) in KEYWORDS {
            let Some(rest) = lower.strip_prefix(keyword) else {
                continue;
            };
            if rest.is_empty() {
                return Some(Err(ScheduleError::MissingTime));
            }
            if !rest.starts_with(' ') {
                continue;
            }
            let time = rest.trim();
            let Some((hour, minute)) = parse_time(time) else {
                return Some(Err(ScheduleError::Format));
            };
            let date = match today.checked_add(Span::new().days(offset)) {
                Ok(date) => date,
                Err(_) => return Some(Err(ScheduleError::Format)),
            };
            return Some(
                self.resolve_local(date, hour, minute)
                    .map(|zoned| TimestampMillis(zoned.timestamp().as_millisecond())),
            );
        }
        None
    }

    fn parse_iso(&self, value: &str) -> Result<TimestampMillis, ScheduleError> {
        let Some((date_part, time_part)) = value.split_once(['T', 't', ' ']) else {
            return Err(ScheduleError::MissingTime);
        };
        if has_zone_suffix(time_part) {
            return TimestampMillis::parse_rfc3339(value).ok_or(ScheduleError::Format);
        }
        let (year, month, day) = parse_iso_date(date_part).ok_or(ScheduleError::Format)?;
        let (hour, minute, second, millis) =
            parse_iso_time(time_part).ok_or(ScheduleError::Format)?;
        let date = Date::new(year, month, day).map_err(|_| ScheduleError::Format)?;
        let datetime = DateTime::new(
            date.year(),
            date.month(),
            date.day(),
            hour,
            minute,
            second,
            millis * 1_000_000,
        )
        .map_err(|_| ScheduleError::Format)?;
        self.resolve(datetime)
            .map(|zoned| TimestampMillis(zoned.timestamp().as_millisecond()))
    }

    fn resolve_local(
        &self,
        date: Date,
        hour: i8,
        minute: i8,
    ) -> Result<ZonedDateTime, ScheduleError> {
        let datetime = DateTime::new(date.year(), date.month(), date.day(), hour, minute, 0, 0)
            .map_err(|_| ScheduleError::Format)?;
        self.resolve(datetime)
    }

    fn resolve(&self, datetime: DateTime) -> Result<ZonedDateTime, ScheduleError> {
        datetime
            .to_zoned_datetime(self.timezone.clone())
            .map_err(|_| ScheduleError::Format)
    }
}

/// `UTC`, `UTC+01:00`, `UTC-04:00`…
fn format_offset(seconds: i32) -> String {
    if seconds == 0 {
        return "UTC".to_owned();
    }
    let sign = if seconds < 0 { '-' } else { '+' };
    let absolute = seconds.unsigned_abs();
    format!(
        "UTC{sign}{:02}:{:02}",
        absolute / 3600,
        (absolute % 3600) / 60
    )
}

fn contains_iso_datetime(value: &str) -> bool {
    value.contains(['T', 't'])
}

fn looks_like_iso_date(token: &str) -> bool {
    let mut parts = token.split(['-', 'T', 't']);
    let Some(year) = parts.next() else {
        return false;
    };
    year.len() == 4 && year.bytes().all(|byte| byte.is_ascii_digit())
}

fn parse_iso_date(value: &str) -> Option<(i16, i8, i8)> {
    let mut parts = value.split('-');
    let year = parse_number(parts.next()?, 4, 4)?;
    let month = parse_number(parts.next()?, 1, 2)?;
    let day = parse_number(parts.next()?, 1, 2)?;
    if parts.next().is_some() {
        return None;
    }
    Some((
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
    ))
}

fn has_zone_suffix(time_part: &str) -> bool {
    time_part.ends_with(['z', 'Z'])
        || time_part.contains('+')
        || time_part
            .trim_start_matches(|character: char| character.is_ascii_digit() || character == ':')
            .contains('-')
}

fn parse_iso_time(value: &str) -> Option<(i8, i8, i8, i32)> {
    let (main, fraction) = match value.find(['.', ',']) {
        Some(index) => (&value[..index], Some(&value[index + 1..])),
        None => (value, None),
    };
    let mut parts = main.split(':');
    let hour = parse_number(parts.next()?, 1, 2)?;
    let minute = parse_number(parts.next()?, 1, 2)?;
    let second = match parts.next() {
        Some(part) => parse_number(part, 1, 2)?,
        None => 0,
    };
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut millis = 0_i32;
    if let Some(fraction) = fraction {
        if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let padded = format!("{fraction:0<3}");
        millis = i32::try_from(parse_number(&padded[..3], 3, 3)?).ok()?;
    }
    Some((
        i8::try_from(hour).ok()?,
        i8::try_from(minute).ok()?,
        i8::try_from(second).ok()?,
        millis,
    ))
}

/// Nombre composé uniquement de chiffres, dans la plage de longueur donnée.
fn parse_number(value: &str, min_len: usize, max_len: usize) -> Option<u32> {
    if value.len() < min_len
        || value.len() > max_len
        || !value.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    value.parse().ok()
}

fn is_french_date(token: &str) -> bool {
    let mut parts = token.split(['/', '-']);
    let Some(day) = parts.next() else {
        return false;
    };
    if day.is_empty() || day.len() > 2 || !day.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    parts.next().is_some()
}

fn parse_french_date(token: &str, current_year: i16) -> Result<(Date, bool), ScheduleError> {
    let mut parts = token.split(['/', '-']);
    let day = parse_number(parts.next().ok_or(ScheduleError::Format)?, 1, 2)
        .ok_or(ScheduleError::Format)?;
    let month = parse_number(parts.next().ok_or(ScheduleError::Format)?, 1, 2)
        .ok_or(ScheduleError::Format)?;
    let year = match parts.next() {
        Some(part) => {
            let value = parse_number(part, 2, 4).ok_or(ScheduleError::Format)?;
            let value = if value < 100 { 2000 + value } else { value };
            i16::try_from(value).map_err(|_| ScheduleError::Format)?
        }
        None => current_year,
    };
    if parts.next().is_some() {
        return Err(ScheduleError::Format);
    }
    let date = Date::new(
        year,
        i8::try_from(month).map_err(|_| ScheduleError::Format)?,
        i8::try_from(day).map_err(|_| ScheduleError::Format)?,
    )
    .map_err(|_| ScheduleError::Format)?;
    let explicit_year = token.matches(['/', '-']).count() == 2;
    Ok((date, explicit_year))
}

fn next_year_date(date: Date) -> Result<Date, ScheduleError> {
    Date::new(date.year() + 1, date.month(), date.day()).map_err(|_| ScheduleError::Format)
}

/// Heure locale simple : `18h`, `18h30`, `18:30`, `9h`.
fn parse_time(value: &str) -> Option<(i8, i8)> {
    let value = value.trim();
    let (hour, minute) = if let Some((hours, minutes)) = value.split_once(['h', 'H']) {
        let hour = parse_number(hours, 1, 2)?;
        let minute = if minutes.is_empty() {
            0
        } else {
            parse_number(minutes, 1, 2)?
        };
        (hour, minute)
    } else if let Some((hours, minutes)) = value.split_once(':') {
        (parse_number(hours, 1, 2)?, parse_number(minutes, 2, 2)?)
    } else {
        return None;
    };
    if hour > 23 || minute > 59 {
        return None;
    }
    Some((i8::try_from(hour).ok()?, i8::try_from(minute).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> ScheduleClock {
        ScheduleClock::default()
    }

    fn instant(value: &str) -> TimestampMillis {
        TimestampMillis::parse_rfc3339(value).unwrap()
    }

    #[test]
    fn parses_named_time_zones() {
        let paris = ScheduleClock::named("Europe/Paris").unwrap();
        assert_eq!(paris.name(), "Europe/Paris");
        let utc = ScheduleClock::named("UTC").unwrap();
        assert_eq!(utc.name(), "UTC");
        assert!(matches!(
            ScheduleClock::named("Mars/Olympus"),
            Err(ScheduleError::UnknownZone(name)) if name == "Mars/Olympus"
        ));
        assert!(matches!(
            ScheduleClock::named("  "),
            Err(ScheduleError::UnknownZone(_))
        ));
        assert_eq!(clock().name(), DEFAULT_TIME_ZONE);
    }

    #[test]
    fn parses_time_only_rolls_to_tomorrow_when_passed() {
        // Hiver : Paris = UTC+1. Il est 11h00 à Paris (10:00Z).
        let now = instant("2026-12-23T10:00:00Z");
        assert_eq!(
            clock().parse("18h", now).unwrap(),
            instant("2026-12-23T17:00:00Z")
        );
        assert_eq!(
            clock().parse("18h30", now).unwrap(),
            instant("2026-12-23T17:30:00Z")
        );
        assert_eq!(
            clock().parse("18:30", now).unwrap(),
            instant("2026-12-23T17:30:00Z")
        );
        // 9h est déjà passé aujourd'hui → demain.
        assert_eq!(
            clock().parse("9h", now).unwrap(),
            instant("2026-12-24T08:00:00Z")
        );
        // 10h = dans moins d'une minute → demain.
        assert_eq!(
            clock().parse("11h", now).unwrap(),
            instant("2026-12-24T10:00:00Z")
        );
    }

    #[test]
    fn parses_french_keywords() {
        let now = instant("2026-12-23T10:00:00Z");
        assert_eq!(
            clock().parse("demain 9h", now).unwrap(),
            instant("2026-12-24T08:00:00Z")
        );
        assert_eq!(
            clock().parse("Demain 18h30", now).unwrap(),
            instant("2026-12-24T17:30:00Z")
        );
        assert_eq!(
            clock().parse("après-demain 10h", now).unwrap(),
            instant("2026-12-25T09:00:00Z")
        );
        assert_eq!(
            clock().parse("apres demain 10h", now).unwrap(),
            instant("2026-12-25T09:00:00Z")
        );
        assert_eq!(
            clock().parse("aujourd'hui 18h", now).unwrap(),
            instant("2026-12-23T17:00:00Z")
        );
        assert_eq!(
            clock().parse("demain", now),
            Err(ScheduleError::MissingTime)
        );
        assert_eq!(clock().parse("demain 25h", now), Err(ScheduleError::Format));
        assert_eq!(clock().parse("demain2h", now), Err(ScheduleError::Format));
    }

    #[test]
    fn parses_french_dates_and_rolls_year_when_missing() {
        let now = instant("2026-12-23T10:00:00Z");
        assert_eq!(
            clock().parse("24/12 18h30", now).unwrap(),
            instant("2026-12-24T17:30:00Z")
        );
        assert_eq!(
            clock().parse("24/12/2026 18:30", now).unwrap(),
            instant("2026-12-24T17:30:00Z")
        );
        assert_eq!(
            clock().parse("24-12 18h", now).unwrap(),
            instant("2026-12-24T17:00:00Z")
        );
        // Sans année, une date déjà passée vise l'année suivante.
        assert_eq!(
            clock().parse("05/01 9h", now).unwrap(),
            instant("2027-01-05T08:00:00Z")
        );
        // Avec année explicite, la date reste dans le passé (refusée par le service).
        assert_eq!(
            clock().parse("05/01/2026 9h", now).unwrap(),
            instant("2026-01-05T08:00:00Z")
        );
        assert_eq!(clock().parse("24/12", now), Err(ScheduleError::MissingTime));
        assert_eq!(clock().parse("32/12 18h", now), Err(ScheduleError::Format));
    }

    #[test]
    fn follows_daylight_saving_transitions() {
        let now = instant("2026-07-14T10:00:00Z");
        // Été : Paris = UTC+2.
        assert_eq!(
            clock().parse("15/07 18h", now).unwrap(),
            instant("2026-07-15T16:00:00Z")
        );
        assert_eq!(
            clock().parse("18h", now).unwrap(),
            instant("2026-07-14T16:00:00Z")
        );
        // 29/03/2026 02h30 n'existe pas à Paris (passage à 03h00) : décalée vers 03h30.
        assert_eq!(
            clock()
                .parse("29/03/2026 02h30", instant("2026-03-28T10:00:00Z"))
                .unwrap(),
            instant("2026-03-29T01:30:00Z")
        );
        // 25/10/2026 02h30 existe deux fois : on prend la première occurrence (UTC+2).
        assert_eq!(
            clock()
                .parse("25/10/2026 02h30", instant("2026-10-24T10:00:00Z"))
                .unwrap(),
            instant("2026-10-25T00:30:00Z")
        );
    }

    #[test]
    fn parses_iso_without_or_with_zone() {
        let now = instant("2026-12-23T10:00:00Z");
        assert_eq!(
            clock().parse("2026-12-24T18:00:00Z", now).unwrap(),
            instant("2026-12-24T18:00:00Z")
        );
        // ISO sans fuseau : interprétée dans le fuseau configuré (Paris, UTC+1).
        assert_eq!(
            clock().parse("2026-12-24T18:00", now).unwrap(),
            instant("2026-12-24T17:00:00Z")
        );
        assert_eq!(
            clock().parse("2026-12-24 18:00:30", now).unwrap(),
            instant("2026-12-24T17:00:30Z")
        );
        assert_eq!(
            clock().parse("2026-12-24T18:00:00+02:00", now).unwrap(),
            instant("2026-12-24T16:00:00Z")
        );
        assert_eq!(
            clock().parse("2026-12-24", now),
            Err(ScheduleError::MissingTime)
        );
        assert_eq!(
            clock().parse("2026-02-30T10:00", now),
            Err(ScheduleError::Format)
        );
    }

    #[test]
    fn utc_clock_keeps_naive_iso_in_utc() {
        let utc = ScheduleClock::named("UTC").unwrap();
        let now = instant("2026-12-23T10:00:00Z");
        assert_eq!(
            utc.parse("2026-12-24T18:00", now).unwrap(),
            instant("2026-12-24T18:00:00Z")
        );
        assert_eq!(
            utc.parse("18h", now).unwrap(),
            instant("2026-12-23T18:00:00Z")
        );
    }

    #[test]
    fn rejects_unrecognized_inputs() {
        let now = instant("2026-12-23T10:00:00Z");
        for input in [
            "",
            "  ",
            "bientôt",
            "+2h",
            "demain 9h 30",
            "24/12 18h30 extra",
            "25:00",
            "18h60",
        ] {
            assert_eq!(
                clock().parse(input, now),
                Err(ScheduleError::Format),
                "{input:?}"
            );
        }
    }

    #[test]
    fn describes_instants_in_local_and_utc() {
        let winter = instant("2026-12-24T17:00:00Z");
        assert_eq!(
            clock().describe(winter),
            "le 24/12/2026 à 18h00 (UTC+01:00) — 17:00 UTC"
        );
        let summer = instant("2026-07-15T16:00:00Z");
        assert_eq!(
            clock().describe(summer),
            "le 15/07/2026 à 18h00 (UTC+02:00) — 16:00 UTC"
        );
        let utc = ScheduleClock::named("UTC").unwrap();
        assert_eq!(
            utc.describe(winter),
            "le 24/12/2026 à 17h00 (UTC) — 17:00 UTC"
        );
    }
}
