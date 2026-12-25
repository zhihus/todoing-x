use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveDateTime, Utc, Weekday as ChronoWeekday};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weekday { Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday }

impl Weekday {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "MO" => Some(Self::Monday), "TU" => Some(Self::Tuesday),
            "WE" => Some(Self::Wednesday), "TH" => Some(Self::Thursday),
            "FR" => Some(Self::Friday), "SA" => Some(Self::Saturday),
            "SU" => Some(Self::Sunday), _ => None,
        }
    }

    fn matches(self, date: NaiveDate) -> bool {
        matches!((self, date.weekday()),
            (Self::Monday, ChronoWeekday::Mon) | (Self::Tuesday, ChronoWeekday::Tue)
            | (Self::Wednesday, ChronoWeekday::Wed) | (Self::Thursday, ChronoWeekday::Thu)
            | (Self::Friday, ChronoWeekday::Fri) | (Self::Saturday, ChronoWeekday::Sat)
            | (Self::Sunday, ChronoWeekday::Sun))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frequency {
    Daily,
    Weekly { days: Vec<Weekday> },
    MonthlyDay { day: u32 },
    MonthlyOrdinalWeekday { ordinal: i8, weekday: Weekday },
    Yearly { month: u32, day: u32 },
    Weekdays,
    Weekend,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UntilBoundary { Date(NaiveDate), Instant(DateTime<FixedOffset>) }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecurrenceRule {
    pub frequency: Frequency,
    pub count: Option<u32>,
    pub until: Option<UntilBoundary>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HolidayCalendar {
    pub country_code: String,
    pub subdivision_code: Option<String>,
    pub dataset_version: String,
    pub covered_from: NaiveDate,
    pub covered_through: NaiveDate,
    pub dates: HashSet<NaiveDate>,
}

impl HolidayCalendar {
    fn validate(&self) -> Result<(), RecurrenceError> {
        if !crate::region::is_iso_country_code(&self.country_code)
            || self.dataset_version.trim().is_empty()
            || self.covered_from > self.covered_through
            || self.subdivision_code.as_ref().is_some_and(|code| {
                !crate::region::is_iso_subdivision_code(&self.country_code, code)
            })
            || self.dates.iter().any(|date| {
                *date < self.covered_from || *date > self.covered_through
            })
        {
            return Err(RecurrenceError::InvalidRule(
                "invalid holiday calendar identity, version or coverage".into(),
            ));
        }
        Ok(())
    }

    fn covers(&self, start: NaiveDate, end: NaiveDate) -> bool {
        self.covered_from <= start && self.covered_through >= end
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpandedDates {
    pub dates: Vec<NaiveDate>,
    pub holiday_country_code: Option<String>,
    pub holiday_subdivision_code: Option<String>,
    pub holiday_dataset_version: Option<String>,
}

pub struct ExpansionOptions<'a> {
    pub range_start: NaiveDate,
    pub range_end: NaiveDate,
    pub exdates: &'a HashSet<NaiveDate>,
    pub monthly_missing_day_policy: MonthlyMissingDayPolicy,
    pub leap_day_policy: LeapDayPolicy,
    pub holidays: Option<&'a HolidayCalendar>,
    pub max_results: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonthlyMissingDayPolicy { Ask, LastDay, Skip }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeapDayPolicy { Ask, Skip, February28, March1 }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecurrenceError {
    InvalidRule(String),
    UnsupportedComponent(String),
    InvalidBoundary(String),
    MonthlyMissingDay { year: i32, month: u32, day: u32 },
    LeapDayPolicyRequired { year: i32 },
    HolidayCoverageMissing,
    InvalidWindow,
    ResultLimitExceeded,
}

impl RecurrenceError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRule(_) => "recurrence.invalid_rule",
            Self::UnsupportedComponent(_) => "recurrence.unsupported_component",
            Self::InvalidBoundary(_) => "recurrence.invalid_boundary",
            Self::MonthlyMissingDay { .. } => "recurrence.monthly_missing_day",
            Self::LeapDayPolicyRequired { .. } => "recurrence.leap_day_policy_required",
            Self::HolidayCoverageMissing => "holiday.coverage_missing",
            Self::InvalidWindow => "validation.invalid_interval",
            Self::ResultLimitExceeded => "recurrence.result_limit_exceeded",
        }
    }
}

impl std::fmt::Display for RecurrenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRule(message) | Self::UnsupportedComponent(message) | Self::InvalidBoundary(message) => f.write_str(message),
            Self::MonthlyMissingDay { year, month, day } => write!(f, "day {day} does not exist in {year:04}-{month:02}"),
            Self::LeapDayPolicyRequired { year } => write!(f, "29 February policy is required for {year}"),
            Self::HolidayCoverageMissing => f.write_str("holiday calendar coverage is required for WEEKDAYS"),
            Self::InvalidWindow => f.write_str("recurrence window is invalid"),
            Self::ResultLimitExceeded => f.write_str("recurrence result limit exceeded"),
        }
    }
}
impl std::error::Error for RecurrenceError {}

impl RecurrenceRule {
    /// Parse the constrained Todoing grammar, not the full RFC 5545 grammar.
    pub fn parse(source: &str) -> Result<Self, RecurrenceError> {
        let mut components = source.split(';');
        let frequency_name = components.next().unwrap_or_default().trim().to_ascii_uppercase();
        if frequency_name.is_empty() {
            return Err(RecurrenceError::InvalidRule("recurrence frequency is required".into()));
        }

        let mut fields = HashMap::new();
        for component in components {
            let Some((key, value)) = component.split_once('=') else {
                return Err(unsupported(component));
            };
            let key = key.trim().to_ascii_uppercase();
            let value = value.trim().to_ascii_uppercase();
            if key.is_empty() || value.is_empty() {
                return Err(RecurrenceError::InvalidRule("recurrence component key and value must be non-empty".into()));
            }
            if fields.insert(key.clone(), value).is_some() {
                return Err(RecurrenceError::InvalidRule(format!("duplicate recurrence component: {key}")));
            }
        }

        let count = fields.remove("COUNT").map(|value| {
            let count = value.parse::<u32>().map_err(|_| RecurrenceError::InvalidRule("COUNT must be a positive integer".into()))?;
            if count == 0 { return Err(RecurrenceError::InvalidRule("COUNT must be a positive integer".into())); }
            Ok(count)
        }).transpose()?;

        let until = fields.remove("UNTIL").map(|value| {
            if let Ok(date) = NaiveDate::parse_from_str(&value, "%Y-%m-%d") {
                return Ok(UntilBoundary::Date(date));
            }
            DateTime::parse_from_rfc3339(&value).map(UntilBoundary::Instant).map_err(|_| {
                RecurrenceError::InvalidBoundary("UNTIL must be an ISO date or RFC3339 instant".into())
            })
        }).transpose()?;

        if count.is_some() && until.is_some() {
            return Err(RecurrenceError::InvalidRule("COUNT and UNTIL are mutually exclusive".into()));
        }

        let byday = fields.remove("BYDAY");
        let bymonthday = fields.remove("BYMONTHDAY");
        let bymonth = fields.remove("BYMONTH");

        let frequency = match frequency_name.as_str() {
            "DAILY" => {
                if byday.is_some() || bymonthday.is_some() || bymonth.is_some() {
                    return Err(unsupported("DAILY does not accept BY* components"));
                }
                Frequency::Daily
            }
            "WEEKLY" => {
                if bymonthday.is_some() || bymonth.is_some() {
                    return Err(unsupported("WEEKLY accepts only BYDAY"));
                }
                let value = byday.ok_or_else(|| RecurrenceError::InvalidRule("WEEKLY requires BYDAY".into()))?;
                let mut days = Vec::new();
                for token in value.split(',') {
                    let day = Weekday::parse(token).ok_or_else(|| RecurrenceError::InvalidRule(format!("invalid weekday: {token}")))?;
                    if days.contains(&day) {
                        return Err(RecurrenceError::InvalidRule(format!("duplicate weekday: {token}")));
                    }
                    days.push(day);
                }
                if days.is_empty() { return Err(RecurrenceError::InvalidRule("WEEKLY requires at least one weekday".into())); }
                Frequency::Weekly { days }
            }
            "MONTHLY" => {
                if bymonth.is_some() || byday.is_some() == bymonthday.is_some() {
                    return Err(unsupported("MONTHLY requires exactly one of BYMONTHDAY or ordinal BYDAY"));
                }
                if let Some(value) = bymonthday {
                    let day = parse_number(&value, "BYMONTHDAY")?;
                    if !(1..=31).contains(&day) {
                        return Err(RecurrenceError::InvalidRule("BYMONTHDAY must be between 1 and 31".into()));
                    }
                    Frequency::MonthlyDay { day }
                } else {
                    let value = byday.ok_or_else(|| {
                        RecurrenceError::InvalidRule("MONTHLY requires BYDAY or BYMONTHDAY".into())
                    })?;
                    let (ordinal, weekday) = parse_ordinal_weekday(&value)?;
                    Frequency::MonthlyOrdinalWeekday { ordinal, weekday }
                }
            }
            "YEARLY" => {
                let month = parse_number(&bymonth.ok_or_else(|| RecurrenceError::InvalidRule("YEARLY requires BYMONTH".into()))?, "BYMONTH")?;
                let day = parse_number(&bymonthday.ok_or_else(|| RecurrenceError::InvalidRule("YEARLY requires BYMONTHDAY".into()))?, "BYMONTHDAY")?;
                if byday.is_some() || !(1..=12).contains(&month) || NaiveDate::from_ymd_opt(2000, month, day).is_none() {
                    return Err(RecurrenceError::InvalidRule("YEARLY requires a valid BYMONTH and BYMONTHDAY".into()));
                }
                Frequency::Yearly { month, day }
            }
            "WEEKDAYS" => {
                if byday.is_some() || bymonthday.is_some() || bymonth.is_some() { return Err(unsupported("WEEKDAYS does not accept BY* components")); }
                Frequency::Weekdays
            }
            "WEEKEND" => {
                if byday.is_some() || bymonthday.is_some() || bymonth.is_some() { return Err(unsupported("WEEKEND does not accept BY* components")); }
                Frequency::Weekend
            }
            _ => return Err(RecurrenceError::InvalidRule("unknown recurrence frequency".into())),
        };

        if !fields.is_empty() {
            let mut keys: Vec<_> = fields.into_keys().collect();
            keys.sort();
            return Err(unsupported(&format!("unsupported recurrence component: {}", keys.join(", "))));
        }
        Ok(Self { frequency, count, until })
    }
}

fn unsupported(message: &str) -> RecurrenceError {
    RecurrenceError::UnsupportedComponent(message.into())
}

fn parse_number(value: &str, name: &str) -> Result<u32, RecurrenceError> {
    value.parse::<u32>().map_err(|_| RecurrenceError::InvalidRule(format!("{name} must be a positive integer")))
}

fn parse_ordinal_weekday(value: &str) -> Result<(i8, Weekday), RecurrenceError> {
    if value.len() < 3 { return Err(RecurrenceError::InvalidRule("BYDAY must contain one ordinal weekday such as 2TU or -1FR".into())); }
    let split = value.len() - 2;
    let (ordinal_text, weekday_text) = value.split_at(split);
    let ordinal = ordinal_text.parse::<i8>().map_err(|_| RecurrenceError::InvalidRule("BYDAY ordinal must be 1..5 or -1".into()))?;
    if !(1..=5).contains(&ordinal) && ordinal != -1 {
        return Err(RecurrenceError::InvalidRule("BYDAY ordinal must be 1..5 or -1".into()));
    }
    let weekday = Weekday::parse(weekday_text).ok_or_else(|| RecurrenceError::InvalidRule(format!("invalid ordinal weekday: {weekday_text}")))?;
    Ok((ordinal, weekday))
}

/// Expand date-only recurrence candidates inside an inclusive query window.
/// COUNT is consumed before EXDATE filtering; WEEKDAYS requires a covered local holiday set.
pub fn expand_dates(
    rule: &RecurrenceRule,
    dtstart: NaiveDate,
    options: ExpansionOptions<'_>,
) -> Result<ExpandedDates, RecurrenceError> {
    let ExpansionOptions {
        range_start,
        range_end,
        exdates,
        monthly_missing_day_policy,
        leap_day_policy,
        holidays,
        max_results,
    } = options;
    if range_start > range_end || max_results == 0 { return Err(RecurrenceError::InvalidWindow); }
    if matches!(&rule.until, Some(UntilBoundary::Instant(_))) {
        return Err(RecurrenceError::InvalidBoundary("date-only expansion requires a date UNTIL boundary".into()));
    }
    if dtstart > range_end {
        return Ok(ExpandedDates {
            dates: Vec::new(),
            holiday_country_code: None,
            holiday_subdivision_code: None,
            holiday_dataset_version: None,
        });
    }
    if matches!(&rule.frequency, Frequency::Weekdays) {
        let calendar = holidays.ok_or(RecurrenceError::HolidayCoverageMissing)?;
        calendar.validate()?;
        let required_start = if rule.count.is_some() { dtstart } else { dtstart.max(range_start) };
        if !calendar.covers(required_start, range_end) {
            return Err(RecurrenceError::HolidayCoverageMissing);
        }
    }

    let until = match &rule.until { Some(UntilBoundary::Date(date)) => Some(*date), _ => None };
    let mut results = Vec::new();
    let mut candidate_count = 0u32;
    let mut date = dtstart;
    loop {
        if until.is_some_and(|boundary| date > boundary) { break; }
        if is_candidate(&rule.frequency, date, monthly_missing_day_policy, leap_day_policy, holidays)? {
            candidate_count += 1;
            if rule.count.is_some_and(|limit| candidate_count > limit) { break; }
            if date >= range_start && !exdates.contains(&date) {
                results.push(date);
                if results.len() > max_results { return Err(RecurrenceError::ResultLimitExceeded); }
            }
        }
        if rule.count.is_some_and(|limit| candidate_count >= limit) { break; }
        if date == range_end { break; }
        date = date.succ_opt().ok_or(RecurrenceError::InvalidWindow)?;
    }
    let holiday_metadata = if matches!(&rule.frequency, Frequency::Weekdays) {
        holidays
    } else {
        None
    };
    Ok(ExpandedDates {
        dates: results,
        holiday_country_code: holiday_metadata.map(|calendar| calendar.country_code.clone()),
        holiday_subdivision_code: holiday_metadata.and_then(|calendar| calendar.subdivision_code.clone()),
        holiday_dataset_version: holiday_metadata.map(|calendar| calendar.dataset_version.clone()),
    })
}

/// One all-day occurrence represented exclusively by local calendar dates.
/// The end date is exclusive, matching calendar event storage semantics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpandedAllDayOccurrence {
    pub recurrence_id: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

/// Expand all-day recurrence without converting dates to UTC instants.
/// duration_days is positive; range_end is exclusive.
pub fn expand_all_day(
    rule: &RecurrenceRule,
    dtstart: NaiveDate,
    duration_days: u32,
    options: ExpansionOptions<'_>,
) -> Result<(Vec<ExpandedAllDayOccurrence>, Option<String>), RecurrenceError> {
    if duration_days == 0 || options.range_start >= options.range_end {
        return Err(RecurrenceError::InvalidWindow);
    }
    let inclusive_end = options.range_end.pred_opt().ok_or(RecurrenceError::InvalidWindow)?;
    let expanded = expand_dates(
        rule,
        dtstart,
        ExpansionOptions {
            range_start: options.range_start,
            range_end: inclusive_end,
            exdates: options.exdates,
            monthly_missing_day_policy: options.monthly_missing_day_policy,
            leap_day_policy: options.leap_day_policy,
            holidays: options.holidays,
            max_results: options.max_results,
        },
    )?;
    let mut occurrences = Vec::with_capacity(expanded.dates.len());
    for date in expanded.dates {
        let end_date = date
            .checked_add_days(chrono::Days::new(u64::from(duration_days)))
            .ok_or(RecurrenceError::InvalidWindow)?;
        occurrences.push(ExpandedAllDayOccurrence {
            recurrence_id: date.format("%Y-%m-%d").to_string(),
            start_date: date,
            end_date,
        });
    }
    Ok((occurrences, expanded.holiday_dataset_version))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpandedTimedOccurrence {
    /// Original local recurrence identity; it never changes when an occurrence is moved.
    pub recurrence_id: String,
    /// Resolved UTC instant. DST gaps/overlaps use the shared project resolver.
    pub start_at: DateTime<Utc>,
    pub resolution: crate::timezone::LocalTimeResolution,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpandedTimedOccurrences {
    pub occurrences: Vec<ExpandedTimedOccurrence>,
    pub holiday_country_code: Option<String>,
    pub holiday_subdivision_code: Option<String>,
    pub holiday_dataset_version: Option<String>,
}

pub struct TimedExpansionOptions<'a> {
    /// Inclusive lower bound of the query window.
    pub range_start: DateTime<Utc>,
    /// Exclusive upper bound of the query window.
    pub range_end: DateTime<Utc>,
    /// Original local recurrence IDs excluded by EXDATE.
    pub exdates: &'a HashSet<String>,
    pub monthly_missing_day_policy: MonthlyMissingDayPolicy,
    pub leap_day_policy: LeapDayPolicy,
    pub holidays: Option<&'a HolidayCalendar>,
    pub max_results: usize,
}

/// Expand timed recurrence candidates in a bounded UTC window while preserving
/// local wall-clock time across timezone transitions. COUNT is consumed before
/// EXDATE filtering; UNTIL is inclusive.
pub fn expand_timed(
    rule: &RecurrenceRule,
    dtstart: NaiveDateTime,
    timezone_id: &str,
    options: TimedExpansionOptions<'_>,
) -> Result<ExpandedTimedOccurrences, RecurrenceError> {
    let TimedExpansionOptions {
        range_start,
        range_end,
        exdates,
        monthly_missing_day_policy,
        leap_day_policy,
        holidays,
        max_results,
    } = options;
    if range_start >= range_end || max_results == 0 {
        return Err(RecurrenceError::InvalidWindow);
    }
    let timezone = crate::timezone::parse_timezone(timezone_id)
        .map_err(|error| RecurrenceError::InvalidBoundary(error.to_string()))?;
    let local_range_start = range_start.with_timezone(&timezone).date_naive();
    let local_range_end = range_end.with_timezone(&timezone).date_naive();
    if dtstart.date() > local_range_end {
        return Ok(ExpandedTimedOccurrences {
            occurrences: Vec::new(),
            holiday_country_code: None,
            holiday_subdivision_code: None,
            holiday_dataset_version: None,
        });
    }

    // COUNT depends on candidates before the requested window. Without COUNT,
    // scanning can begin at the first local date that intersects the window.
    let scan_start = if rule.count.is_some() {
        dtstart.date()
    } else {
        dtstart.date().max(local_range_start)
    };
    if matches!(&rule.frequency, Frequency::Weekdays) {
        let calendar = holidays.ok_or(RecurrenceError::HolidayCoverageMissing)?;
        calendar.validate()?;
        if !calendar.covers(scan_start, local_range_end) {
            return Err(RecurrenceError::HolidayCoverageMissing);
        }
    }

    let until_date = match &rule.until {
        Some(UntilBoundary::Date(date)) => Some(*date),
        _ => None,
    };
    let until_instant = match &rule.until {
        Some(UntilBoundary::Instant(value)) => Some(value.with_timezone(&Utc)),
        _ => None,
    };
    let local_time = dtstart.time();
    let mut occurrences = Vec::new();
    let mut candidate_count = 0u32;
    let mut date = scan_start;

    loop {
        if until_date.is_some_and(|boundary| date > boundary) {
            break;
        }
        let local = date.and_time(local_time);
        if is_candidate(
            &rule.frequency,
            date,
            monthly_missing_day_policy,
            leap_day_policy,
            holidays,
        )? {
            let resolved = crate::timezone::resolve_local_datetime(timezone_id, local)
                .map_err(|error| RecurrenceError::InvalidBoundary(error.to_string()))?;
            let start_at = DateTime::parse_from_rfc3339(&resolved.instant)
                .map_err(|error| RecurrenceError::InvalidBoundary(error.to_string()))?
                .with_timezone(&Utc);
            if until_instant.is_some_and(|boundary| start_at > boundary) {
                break;
            }
            candidate_count += 1;
            if rule.count.is_some_and(|limit| candidate_count > limit) {
                break;
            }
            let recurrence_id = local.format("%Y-%m-%dT%H:%M:%S%.f").to_string();
            if start_at >= range_start
                && start_at < range_end
                && !exdates.contains(&recurrence_id)
            {
                occurrences.push(ExpandedTimedOccurrence {
                    recurrence_id,
                    start_at,
                    resolution: resolved.resolution,
                });
                if occurrences.len() > max_results {
                    return Err(RecurrenceError::ResultLimitExceeded);
                }
            }
        }
        if rule.count.is_some_and(|limit| candidate_count >= limit) || date >= local_range_end {
            break;
        }
        date = date.succ_opt().ok_or(RecurrenceError::InvalidWindow)?;
    }

    let holiday_metadata = if matches!(&rule.frequency, Frequency::Weekdays) {
        holidays
    } else {
        None
    };
    Ok(ExpandedTimedOccurrences {
        occurrences,
        holiday_country_code: holiday_metadata.map(|calendar| calendar.country_code.clone()),
        holiday_subdivision_code: holiday_metadata
            .and_then(|calendar| calendar.subdivision_code.clone()),
        holiday_dataset_version: holiday_metadata
            .map(|calendar| calendar.dataset_version.clone()),
    })
}

/// Stable opaque occurrence key derived from the series and original recurrence ID.
pub fn stable_occurrence_id(
    series_id: &str,
    recurrence_id: &str,
) -> Result<String, RecurrenceError> {
    if series_id.trim().is_empty()
        || series_id.len() > 128
        || recurrence_id.trim().is_empty()
        || recurrence_id.len() > 128
    {
        return Err(RecurrenceError::InvalidRule(
            "series_id and recurrence_id must contain 1 to 128 characters".into(),
        ));
    }
    let digest = Sha256::digest(format!("{series_id}\0{recurrence_id}").as_bytes());
    Ok(format!("occ_{}", hex::encode(digest)))
}

fn is_candidate(
    frequency: &Frequency,
    date: NaiveDate,
    monthly_policy: MonthlyMissingDayPolicy,
    leap_policy: LeapDayPolicy,
    holidays: Option<&HolidayCalendar>,
) -> Result<bool, RecurrenceError> {
    let weekday = date.weekday();
    Ok(match frequency {
        Frequency::Daily => true,
        Frequency::Weekly { days } => days.iter().any(|day| day.matches(date)),
        Frequency::MonthlyDay { day } => {
            let last = days_in_month(date.year(), date.month());
            if *day <= last { date.day() == *day }
            else if date.day() == last {
                match monthly_policy {
                    MonthlyMissingDayPolicy::Ask => return Err(RecurrenceError::MonthlyMissingDay { year: date.year(), month: date.month(), day: *day }),
                    MonthlyMissingDayPolicy::LastDay => true,
                    MonthlyMissingDayPolicy::Skip => false,
                }
            } else { false }
        }
        Frequency::MonthlyOrdinalWeekday { ordinal, weekday: target } => {
            if !target.matches(date) { false }
            else if *ordinal == -1 { date.day() + 7 > days_in_month(date.year(), date.month()) }
            else { ((date.day() - 1) / 7 + 1) as i8 == *ordinal }
        }
        Frequency::Yearly { month, day } => {
            if date.month() == *month && date.day() == *day { true }
            else if *month == 2 && *day == 29 && !is_leap_year(date.year()) && date.month() == 2 && date.day() == 28 {
                match leap_policy {
                    LeapDayPolicy::Ask => return Err(RecurrenceError::LeapDayPolicyRequired { year: date.year() }),
                    LeapDayPolicy::Skip | LeapDayPolicy::March1 => false,
                    LeapDayPolicy::February28 => true,
                }
            } else if *month == 2 && *day == 29 && !is_leap_year(date.year()) && date.month() == 3 && date.day() == 1 {
                leap_policy == LeapDayPolicy::March1
            } else { false }
        }
        Frequency::Weekdays => matches!(weekday, ChronoWeekday::Mon | ChronoWeekday::Tue | ChronoWeekday::Wed | ChronoWeekday::Thu | ChronoWeekday::Fri)
            && !holidays.is_some_and(|calendar| calendar.dates.contains(&date)),
        Frequency::Weekend => matches!(weekday, ChronoWeekday::Sat | ChronoWeekday::Sun),
    })
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap_year(year: i32) -> bool { NaiveDate::from_ymd_opt(year, 2, 29).is_some() }

#[cfg(test)]
mod tests {
    use super::*;

    fn date(value: &str) -> NaiveDate { NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap() }

    fn expand(rule: &str, start: &str, end: &str, exdates: &[&str], monthly: MonthlyMissingDayPolicy, leap: LeapDayPolicy, holidays: Option<HolidayCalendar>) -> Result<ExpandedDates, RecurrenceError> {
        let parsed = RecurrenceRule::parse(rule)?;
        let exclusions = exdates.iter().map(|value| date(value)).collect();
        expand_dates(
            &parsed,
            date(start),
            ExpansionOptions {
                range_start: date(start),
                range_end: date(end),
                exdates: &exclusions,
                monthly_missing_day_policy: monthly,
                leap_day_policy: leap,
                holidays: holidays.as_ref(),
                max_results: 100,
            },
        )
    }

    fn timed_options<'a>(
        start: &str,
        end: &str,
        exdates: &'a HashSet<String>,
    ) -> TimedExpansionOptions<'a> {
        TimedExpansionOptions {
            range_start: DateTime::parse_from_rfc3339(start).unwrap().with_timezone(&Utc),
            range_end: DateTime::parse_from_rfc3339(end).unwrap().with_timezone(&Utc),
            exdates,
            monthly_missing_day_policy: MonthlyMissingDayPolicy::Skip,
            leap_day_policy: LeapDayPolicy::February28,
            holidays: None,
            max_results: 100,
        }
    }

    #[test]
    fn all_day_expansion_uses_local_dates_and_exclusive_end() {
        let rule = RecurrenceRule::parse("DAILY;COUNT=3").unwrap();
        let result = expand_all_day(&rule, date("2027-03-27"), 2, ExpansionOptions {
            range_start: date("2027-03-27"), range_end: date("2027-03-30"),
            exdates: &HashSet::new(),
            monthly_missing_day_policy: MonthlyMissingDayPolicy::Skip,
            leap_day_policy: LeapDayPolicy::February28, holidays: None, max_results: 10,
        }).unwrap();
        assert_eq!(result.0.iter().map(|item| item.recurrence_id.as_str()).collect::<Vec<_>>(),
            vec!["2027-03-27", "2027-03-28", "2027-03-29"]);
        assert_eq!(result.0[0].end_date, date("2027-03-29"));
        assert_eq!(result.0[2].end_date, date("2027-03-31"));
    }

    #[test]
    fn all_day_expansion_applies_exdates_count_and_exclusive_window() {
        let rule = RecurrenceRule::parse("DAILY;COUNT=3").unwrap();
        let excluded = HashSet::from([date("2027-01-02")]);
        let result = expand_all_day(&rule, date("2027-01-01"), 1, ExpansionOptions {
            range_start: date("2027-01-01"), range_end: date("2027-01-04"),
            exdates: &excluded,
            monthly_missing_day_policy: MonthlyMissingDayPolicy::Skip,
            leap_day_policy: LeapDayPolicy::February28, holidays: None, max_results: 10,
        }).unwrap();
        assert_eq!(result.0.iter().map(|item| item.recurrence_id.as_str()).collect::<Vec<_>>(),
            vec!["2027-01-01", "2027-01-03"]);
        assert_eq!(result.0[1].end_date, date("2027-01-04"));
    }

    #[test]
    fn all_day_expansion_rejects_zero_duration_and_empty_window() {
        let rule = RecurrenceRule::parse("DAILY").unwrap();
        let empty_exdates = HashSet::new();
        let options = |start, end| ExpansionOptions {
            range_start: date(start),
            range_end: date(end),
            exdates: &empty_exdates,
            monthly_missing_day_policy: MonthlyMissingDayPolicy::Skip,
            leap_day_policy: LeapDayPolicy::February28,
            holidays: None,
            max_results: 10,
        };
        assert_eq!(expand_all_day(&rule, date("2027-01-01"), 0, options("2027-01-01","2027-01-03")).unwrap_err().code(), "validation.invalid_interval");
        assert!(expand_all_day(&rule, date("2027-01-01"), 1, options("2027-01-03","2027-01-03")).is_err());
    }

    #[test]
    fn timed_expansion_preserves_wall_clock_time_and_resolves_dst_gap() {
        let rule = RecurrenceRule::parse("DAILY;COUNT=3").unwrap();
        let start = NaiveDate::parse_from_str("2027-03-27", "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(2, 30, 0)
            .unwrap();
        let result = expand_timed(
            &rule,
            start,
            "Europe/Berlin",
            timed_options("2027-03-26T23:00:00Z", "2027-03-29T23:00:00Z", &HashSet::new()),
        ).unwrap();
        assert_eq!(result.occurrences.len(), 3);
        assert_eq!(result.occurrences[0].start_at.to_rfc3339(), "2027-03-27T01:30:00+00:00");
        assert_eq!(result.occurrences[1].start_at.to_rfc3339(), "2027-03-28T01:30:00+00:00");
        assert_eq!(
            result.occurrences[1].resolution,
            crate::timezone::LocalTimeResolution::GapShiftedForward
        );
        assert_eq!(result.occurrences[2].start_at.to_rfc3339(), "2027-03-29T00:30:00+00:00");
    }

    #[test]
    fn timed_expansion_counts_excluded_candidates_and_applies_inclusive_until() {
        let rule = RecurrenceRule::parse("DAILY;COUNT=3").unwrap();
        let excluded = HashSet::from(["2027-01-02T09:00:00".to_string()]);
        let start = NaiveDate::parse_from_str("2027-01-01", "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        let result = expand_timed(
            &rule,
            start,
            "Etc/UTC",
            timed_options("2027-01-01T00:00:00Z", "2027-01-05T00:00:00Z", &excluded),
        ).unwrap();
        assert_eq!(
            result.occurrences.iter().map(|item| item.recurrence_id.as_str()).collect::<Vec<_>>(),
            vec!["2027-01-01T09:00:00", "2027-01-03T09:00:00"]
        );

        let until = RecurrenceRule::parse("DAILY;UNTIL=2027-01-02T09:00:00Z").unwrap();
        let until_result = expand_timed(
            &until,
            start,
            "Etc/UTC",
            timed_options("2027-01-01T00:00:00Z", "2027-01-04T00:00:00Z", &HashSet::new()),
        ).unwrap();
        assert_eq!(until_result.occurrences.len(), 2);
    }

    #[test]
    fn stable_occurrence_identity_uses_series_and_original_local_recurrence_id() {
        let first = stable_occurrence_id("series-a", "2027-01-01T09:00:00").unwrap();
        assert_eq!(first, stable_occurrence_id("series-a", "2027-01-01T09:00:00").unwrap());
        assert_ne!(first, stable_occurrence_id("series-a", "2027-01-02T09:00:00").unwrap());
        assert_ne!(first, stable_occurrence_id("series-b", "2027-01-01T09:00:00").unwrap());
    }

    #[test]
    fn parses_supported_frequency_shapes() {
        assert_eq!(RecurrenceRule::parse("WEEKLY;BYDAY=MO,WE").unwrap().frequency,
            Frequency::Weekly { days: vec![Weekday::Monday, Weekday::Wednesday] });
        assert_eq!(RecurrenceRule::parse("MONTHLY;BYDAY=-1FR").unwrap().frequency,
            Frequency::MonthlyOrdinalWeekday { ordinal: -1, weekday: Weekday::Friday });
        assert_eq!(RecurrenceRule::parse("YEARLY;BYMONTH=2;BYMONTHDAY=29").unwrap().frequency,
            Frequency::Yearly { month: 2, day: 29 });
    }

    #[test]
    fn rejects_unsupported_and_ambiguous_components() {
        assert_eq!(RecurrenceRule::parse("DAILY;INTERVAL=2").unwrap_err().code(), "recurrence.unsupported_component");
        assert!(RecurrenceRule::parse("DAILY;COUNT=2;UNTIL=2027-01-01").is_err());
        assert!(RecurrenceRule::parse("MONTHLY;BYDAY=0MO").is_err());
        assert!(RecurrenceRule::parse("MONTHLY;BYDAY=1MO,2TU").is_err());
        assert!(RecurrenceRule::parse("WEEKLY").is_err());
        assert!(RecurrenceRule::parse("YEARLY;BYMONTH=2;BYMONTHDAY=30").is_err());
    }

    #[test]
    fn count_includes_dtstart_and_exdate_does_not_extend_series() {
        let dates = expand("DAILY;COUNT=3", "2026-12-01", "2026-12-10", &["2026-12-02"],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::Ask, None).unwrap();
        assert_eq!(dates.dates, vec![date("2026-12-01"), date("2026-12-03")]);
    }

    #[test]
    fn dtstart_is_only_an_occurrence_when_it_matches_the_rule() {
        let dates = expand(
            "WEEKLY;BYDAY=MO;COUNT=2",
            "2026-12-02",
            "2026-12-20",
            &[],
            MonthlyMissingDayPolicy::Ask,
            LeapDayPolicy::Ask,
            None,
        )
        .unwrap();
        assert_eq!(dates.dates, vec![date("2026-12-07"), date("2026-12-14")]);
    }

    #[test]
    fn date_only_expansion_rejects_instant_until_without_timezone_resolution() {
        let rule = RecurrenceRule::parse("DAILY;UNTIL=2026-12-03T10:00:00Z").unwrap();
        let error = expand_dates(
            &rule,
            date("2026-12-01"),
            ExpansionOptions {
                range_start: date("2026-12-01"),
                range_end: date("2026-12-05"),
                exdates: &HashSet::new(),
                monthly_missing_day_policy: MonthlyMissingDayPolicy::Ask,
                leap_day_policy: LeapDayPolicy::Ask,
                holidays: None,
                max_results: 10,
            },
        )
        .unwrap_err();
        assert_eq!(error.code(), "recurrence.invalid_boundary");
    }

    #[test]
    fn monthly_day_28_is_literal_and_never_means_last_day() {
        let dates = expand(
            "MONTHLY;BYMONTHDAY=28;COUNT=3",
            "2027-01-28",
            "2027-04-30",
            &[],
            MonthlyMissingDayPolicy::Ask,
            LeapDayPolicy::Ask,
            None,
        )
        .unwrap();
        assert_eq!(dates.dates, vec![date("2027-01-28"), date("2027-02-28"), date("2027-03-28")]);
    }

    #[test]
    fn until_is_inclusive() {
        let dates = expand("DAILY;UNTIL=2026-12-03", "2026-12-01", "2026-12-10", &[],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::Ask, None).unwrap();
        assert_eq!(dates.dates, vec![date("2026-12-01"), date("2026-12-02"), date("2026-12-03")]);
    }

    #[test]
    fn monthly_missing_day_requires_input_or_applies_selected_policy() {
        assert_eq!(expand("MONTHLY;BYMONTHDAY=31", "2027-01-31", "2027-04-30", &[],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::Ask, None).unwrap_err().code(), "recurrence.monthly_missing_day");
        let skipped = expand("MONTHLY;BYMONTHDAY=31", "2027-01-31", "2027-04-30", &[],
            MonthlyMissingDayPolicy::Skip, LeapDayPolicy::Ask, None).unwrap();
        assert_eq!(skipped.dates, vec![date("2027-01-31"), date("2027-03-31")]);
        let last = expand("MONTHLY;BYMONTHDAY=31", "2027-01-31", "2027-04-30", &[],
            MonthlyMissingDayPolicy::LastDay, LeapDayPolicy::Ask, None).unwrap();
        assert_eq!(last.dates, vec![date("2027-01-31"), date("2027-02-28"), date("2027-03-31"), date("2027-04-30")]);
    }

    #[test]
    fn yearly_leap_day_requires_policy_and_supports_february_28_or_march_1() {
        assert_eq!(expand("YEARLY;BYMONTH=2;BYMONTHDAY=29", "2028-02-29", "2030-03-01", &[],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::Ask, None).unwrap_err().code(), "recurrence.leap_day_policy_required");
        let feb28 = expand("YEARLY;BYMONTH=2;BYMONTHDAY=29", "2028-02-29", "2030-03-01", &[],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::February28, None).unwrap();
        assert_eq!(feb28.dates, vec![date("2028-02-29"), date("2029-02-28"), date("2030-02-28")]);
        let mar1 = expand("YEARLY;BYMONTH=2;BYMONTHDAY=29", "2028-02-29", "2029-03-01", &[],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::March1, None).unwrap();
        assert_eq!(mar1.dates, vec![date("2028-02-29"), date("2029-03-01")]);
    }

    #[test]
    fn weekdays_requires_holiday_coverage_and_excludes_public_holidays() {
        assert_eq!(expand("WEEKDAYS", "2026-12-24", "2026-12-28", &[],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::Ask, None).unwrap_err().code(), "holiday.coverage_missing");
        let holidays = HolidayCalendar {
            country_code: "ES".into(),
            subdivision_code: None,
            dataset_version: "2026.1".into(),
            covered_from: date("2026-12-24"),
            covered_through: date("2026-12-28"),
            dates: HashSet::from([date("2026-12-25")]),
        };
        let dates = expand("WEEKDAYS", "2026-12-24", "2026-12-28", &[],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::Ask, Some(holidays)).unwrap();
        assert_eq!(dates.dates, vec![date("2026-12-24"), date("2026-12-28")]);
        assert_eq!(dates.holiday_dataset_version.as_deref(), Some("2026.1"));
        assert_eq!(dates.holiday_country_code.as_deref(), Some("ES"));
    }

    #[test]
    fn weekdays_rejects_calendar_without_requested_year_coverage() {
        let calendar = HolidayCalendar {
            country_code: "ES".into(),
            subdivision_code: None,
            dataset_version: "2026.1".into(),
            covered_from: date("2026-01-01"),
            covered_through: date("2026-12-31"),
            dates: HashSet::new(),
        };
        let error = expand(
            "WEEKDAYS",
            "2027-01-04",
            "2027-01-08",
            &[],
            MonthlyMissingDayPolicy::Ask,
            LeapDayPolicy::Ask,
            Some(calendar),
        )
        .unwrap_err();
        assert_eq!(error.code(), "holiday.coverage_missing");
    }

    #[test]
    fn ordinal_weekday_and_weekend_rules_expand() {
        let last_friday = expand("MONTHLY;BYDAY=-1FR", "2026-10-01", "2026-12-31", &[],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::Ask, None).unwrap();
        assert_eq!(last_friday.dates, vec![date("2026-10-30"), date("2026-11-27"), date("2026-12-25")]);
        let weekend = expand("WEEKEND", "2026-12-26", "2026-12-28", &[],
            MonthlyMissingDayPolicy::Ask, LeapDayPolicy::Ask, None).unwrap();
        assert_eq!(weekend.dates, vec![date("2026-12-26"), date("2026-12-27")]);
    }
}
