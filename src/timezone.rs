use chrono::{DateTime, Duration, LocalResult, NaiveDateTime, Offset, TimeZone};
use chrono_tz::Tz;
use serde::Serialize;
use std::str::FromStr;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ResolvedLocalDateTime {
    pub requested_local: String,
    pub resolved_local: String,
    pub timezone_id: String,
    pub instant: String,
    pub resolution: LocalTimeResolution,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalTimeResolution {
    Exact,
    AmbiguousFirstOccurrence,
    GapShiftedForward,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimezoneError {
    SystemTimezoneUnavailable(String),
    InvalidTimezone(String),
    UnresolvableLocalTime(String),
}

impl std::fmt::Display for TimezoneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SystemTimezoneUnavailable(message) => {
                write!(f, "Cannot reliably determine the system IANA timezone: {message}")
            }
            Self::InvalidTimezone(value) => write!(f, "Unknown IANA timezone: {value}"),
            Self::UnresolvableLocalTime(value) => {
                write!(f, "Cannot resolve local date-time: {value}")
            }
        }
    }
}

impl std::error::Error for TimezoneError {}

pub fn detect_system_timezone() -> Result<String, TimezoneError> {
    let value = iana_time_zone::get_timezone()
        .map_err(|error| TimezoneError::SystemTimezoneUnavailable(error.to_string()))?;
    parse_timezone(&value)?;
    Ok(value)
}

pub fn parse_timezone(value: &str) -> Result<Tz, TimezoneError> {
    Tz::from_str(value).map_err(|_| TimezoneError::InvalidTimezone(value.to_owned()))
}

pub fn resolve_local_datetime(
    timezone_id: &str,
    local: NaiveDateTime,
) -> Result<ResolvedLocalDateTime, TimezoneError> {
    let timezone = parse_timezone(timezone_id)?;
    let requested_local = local.format("%Y-%m-%dT%H:%M:%S%.f").to_string();

    let (resolved, resolution) = match timezone.from_local_datetime(&local) {
        LocalResult::Single(value) => (value, LocalTimeResolution::Exact),
        LocalResult::Ambiguous(first, second) => {
            let first = if first.timestamp() <= second.timestamp() {
                first
            } else {
                second
            };
            (first, LocalTimeResolution::AmbiguousFirstOccurrence)
        }
        LocalResult::None => {
            let before = find_valid_local(&timezone, local, -1, &requested_local)?;
            let after = find_valid_local(&timezone, local, 1, &requested_local)?;
            let gap_seconds = after.offset().fix().local_minus_utc()
                - before.offset().fix().local_minus_utc();
            if gap_seconds <= 0 {
                return Err(TimezoneError::UnresolvableLocalTime(requested_local));
            }
            let shifted = local
                .checked_add_signed(Duration::seconds(i64::from(gap_seconds)))
                .ok_or_else(|| TimezoneError::UnresolvableLocalTime(requested_local.clone()))?;
            let value = match timezone.from_local_datetime(&shifted) {
                LocalResult::Single(value) => value,
                LocalResult::Ambiguous(first, second) => {
                    if first.timestamp() <= second.timestamp() {
                        first
                    } else {
                        second
                    }
                }
                LocalResult::None => {
                    return Err(TimezoneError::UnresolvableLocalTime(requested_local));
                }
            };
            (value, LocalTimeResolution::GapShiftedForward)
        }
    };

    Ok(ResolvedLocalDateTime {
        requested_local,
        resolved_local: resolved
            .naive_local()
            .format("%Y-%m-%dT%H:%M:%S%.f")
            .to_string(),
        timezone_id: timezone_id.to_owned(),
        instant: resolved.to_rfc3339(),
        resolution,
    })
}

fn find_valid_local(
    timezone: &Tz,
    local: NaiveDateTime,
    direction: i64,
    original: &str,
) -> Result<DateTime<Tz>, TimezoneError> {
    for minute in 1..=24 * 60 {
        let candidate = local
            .checked_add_signed(Duration::minutes(minute * direction))
            .ok_or_else(|| TimezoneError::UnresolvableLocalTime(original.to_owned()))?;
        match timezone.from_local_datetime(&candidate) {
            LocalResult::Single(value) => return Ok(value),
            LocalResult::Ambiguous(first, second) => {
                return Ok(if first.timestamp() <= second.timestamp() {
                    first
                } else {
                    second
                });
            }
            LocalResult::None => {}
        }
    }
    Err(TimezoneError::UnresolvableLocalTime(original.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn local(value: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    #[test]
    fn detects_a_valid_system_iana_timezone() {
        let timezone = detect_system_timezone().unwrap();
        parse_timezone(&timezone).unwrap();
    }

    #[test]
    fn resolves_normal_local_time_without_adjustment() {
        let result = resolve_local_datetime("Europe/Berlin", local("2027-02-15T12:30:00"))
            .unwrap();
        assert_eq!(result.resolution, LocalTimeResolution::Exact);
        assert_eq!(result.resolved_local, "2027-02-15T12:30:00");
        assert_eq!(result.instant, "2027-02-15T12:30:00+01:00");
    }

    #[test]
    fn shifts_nonexistent_dst_time_by_the_exact_gap() {
        let result = resolve_local_datetime("Europe/Berlin", local("2027-03-28T02:30:00"))
            .unwrap();
        assert_eq!(result.resolution, LocalTimeResolution::GapShiftedForward);
        assert_eq!(result.resolved_local, "2027-03-28T03:30:00");
        assert_eq!(result.instant, "2027-03-28T03:30:00+02:00");
    }

    #[test]
    fn chooses_first_occurrence_of_ambiguous_dst_time() {
        let result = resolve_local_datetime("Europe/Berlin", local("2027-10-31T02:30:00"))
            .unwrap();
        assert_eq!(
            result.resolution,
            LocalTimeResolution::AmbiguousFirstOccurrence
        );
        assert_eq!(result.instant, "2027-10-31T02:30:00+02:00");
    }

    #[test]
    fn supports_non_hour_dst_gaps() {
        let result = resolve_local_datetime("Australia/Lord_Howe", local("2027-10-03T02:15:00"))
            .unwrap();
        assert_eq!(result.resolution, LocalTimeResolution::GapShiftedForward);
        assert_eq!(result.resolved_local, "2027-10-03T02:45:00");
    }

    #[test]
    fn rejects_unknown_timezone_instead_of_guessing() {
        assert!(matches!(
            parse_timezone("Not/A_Timezone"),
            Err(TimezoneError::InvalidTimezone(_))
        ));
    }
}
