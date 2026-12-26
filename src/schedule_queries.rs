use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interval {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl Interval {
    pub fn new(start: DateTime<Utc>, end: DateTime<Utc>) -> Result<Self, ScheduleQueryError> {
        if start >= end {
            return Err(ScheduleQueryError::Invalid(
                "interval end must be later than start".into(),
            ));
        }
        Ok(Self { start, end })
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.start < other.end && other.start < self.end
    }

    pub fn to_value(&self) -> Value {
        json!({
            "start_at": self.start.to_rfc3339(),
            "end_at": self.end.to_rfc3339()
        })
    }
}

#[derive(Debug)]
pub enum ScheduleQueryError {
    Database(rusqlite::Error),
    Invalid(String),
}

impl ScheduleQueryError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Database(_) => "internal_error",
            Self::Invalid(_) => "invalid_request",
        }
    }
}

impl fmt::Display for ScheduleQueryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(error) => write!(formatter, "schedule query database error: {error}"),
            Self::Invalid(message) => formatter.write_str(message),
        }
    }
}

impl From<rusqlite::Error> for ScheduleQueryError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

#[derive(Clone, Debug)]
pub struct Exclusion {
    pub task_id: Option<i64>,
    pub event_id: Option<String>,
    pub occurrence_id: Option<String>,
}

impl Exclusion {
    pub fn none() -> Self {
        Self {
            task_id: None,
            event_id: None,
            occurrence_id: None,
        }
    }

    fn excludes(&self, item: &ScheduleItem) -> bool {
        self.task_id.is_some_and(|id| item.task_id == Some(id))
            || self
                .event_id
                .as_deref()
                .is_some_and(|id| item.event_id.as_deref() == Some(id))
            || self
                .occurrence_id
                .as_deref()
                .is_some_and(|id| item.occurrence_id.as_deref() == Some(id))
    }
}

#[derive(Clone, Debug)]
pub struct ScheduleItem {
    pub kind: &'static str,
    pub task_id: Option<i64>,
    pub event_id: Option<String>,
    pub occurrence_id: Option<String>,
    pub series_id: Option<String>,
    pub recurrence_id: Option<String>,
    pub title: String,
    pub timezone_id: String,
    pub all_day: bool,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
    pub due_at: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub time_blocking: bool,
    pub busy: bool,
    pub interval: Option<Interval>,
    due_instant: Option<DateTime<Utc>>,
}

impl ScheduleItem {
    pub fn to_value(&self) -> Value {
        json!({
            "kind": self.kind,
            "task_id": self.task_id,
            "event_id": self.event_id,
            "occurrence_id": self.occurrence_id,
            "series_id": self.series_id,
            "recurrence_id": self.recurrence_id,
            "title": self.title,
            "timezone_id": self.timezone_id,
            "all_day": self.all_day,
            "start_at": self.start_at,
            "end_at": self.end_at,
            "due_at": self.due_at,
            "start_date": self.start_date,
            "end_date": self.end_date,
            "time_blocking": self.time_blocking,
            "busy": self.busy,
            "interval": self.interval.as_ref().map(Interval::to_value)
        })
    }

    fn agenda_contains(&self, range: &Interval) -> bool {
        self.interval
            .as_ref()
            .is_some_and(|interval| interval.overlaps(range))
            || self
                .due_instant
                .as_ref()
                .is_some_and(|due| due >= &range.start && due < &range.end)
    }

    fn sort_key(&self) -> Option<&DateTime<Utc>> {
        self.interval
            .as_ref()
            .map(|interval| &interval.start)
            .or(self.due_instant.as_ref())
    }

    fn stable_key(&self) -> String {
        self.occurrence_id
            .clone()
            .or_else(|| self.event_id.clone())
            .or_else(|| self.task_id.map(|id| id.to_string()))
            .unwrap_or_default()
    }
}

pub fn parse_range(start_at: &str, end_at: &str) -> Result<Interval, ScheduleQueryError> {
    let start = parse_instant(start_at, "range_start")?;
    let end = parse_instant(end_at, "range_end")?;
    Interval::new(start, end)
}

pub fn parse_proposed_interval(
    start_at: Option<&str>,
    end_at: Option<&str>,
    start_date: Option<&str>,
    end_date: Option<&str>,
    timezone_id: &str,
) -> Result<Interval, ScheduleQueryError> {
    let timed =
        start_at.is_some() && end_at.is_some() && start_date.is_none() && end_date.is_none();
    let all_day =
        start_date.is_some() && end_date.is_some() && start_at.is_none() && end_at.is_none();
    if timed == all_day {
        return Err(ScheduleQueryError::Invalid(
            "proposed interval must contain either start_at/end_at or start_date/end_date".into(),
        ));
    }
    if timed {
        Interval::new(
            parse_instant(start_at.unwrap(), "start_at")?,
            parse_instant(end_at.unwrap(), "end_at")?,
        )
    } else {
        interval_from_dates(start_date.unwrap(), end_date.unwrap(), timezone_id)
    }
}

pub fn agenda(
    connection: &Connection,
    range: &Interval,
) -> Result<Vec<ScheduleItem>, ScheduleQueryError> {
    let mut items = load_items(connection)?
        .into_iter()
        .filter(|item| item.agenda_contains(range))
        .collect::<Vec<_>>();
    sort_items(&mut items);
    Ok(items)
}

pub fn busy(
    connection: &Connection,
    range: &Interval,
) -> Result<Vec<ScheduleItem>, ScheduleQueryError> {
    let mut items = load_items(connection)?
        .into_iter()
        .filter(|item| {
            item.busy
                && item
                    .interval
                    .as_ref()
                    .is_some_and(|interval| interval.overlaps(range))
        })
        .collect::<Vec<_>>();
    sort_items(&mut items);
    Ok(items)
}

pub fn continuous_busy_end(
    connection: &Connection,
    instant: DateTime<Utc>,
    exclusion: &Exclusion,
) -> Result<Option<DateTime<Utc>>, ScheduleQueryError> {
    let mut intervals = load_items(connection)?
        .into_iter()
        .filter(|item| item.busy && !exclusion.excludes(item))
        .filter_map(|item| item.interval)
        .filter(|interval| interval.end > instant)
        .collect::<Vec<_>>();
    intervals.sort_by_key(|interval| interval.start);
    Ok(merge_busy_end(&intervals, instant))
}

fn merge_busy_end(intervals: &[Interval], instant: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let mut end = intervals
        .iter()
        .filter(|interval| interval.start <= instant && interval.end > instant)
        .map(|interval| interval.end)
        .max()?;
    for interval in intervals.iter().filter(|interval| interval.start > instant) {
        if interval.start > end {
            break;
        }
        if interval.end > end {
            end = interval.end;
        }
    }
    Some(end)
}

pub fn overlaps(
    connection: &Connection,
    proposed: &Interval,
    exclusion: &Exclusion,
) -> Result<Vec<ScheduleItem>, ScheduleQueryError> {
    let mut items = load_items(connection)?
        .into_iter()
        .filter(|item| !exclusion.excludes(item))
        .filter(|item| {
            item.busy
                && item
                    .interval
                    .as_ref()
                    .is_some_and(|interval| interval.overlaps(proposed))
        })
        .collect::<Vec<_>>();
    sort_items(&mut items);
    Ok(items)
}

fn sort_items(items: &mut [ScheduleItem]) {
    items.sort_by(|left, right| {
        match (left.sort_key(), right.sort_key()) {
            (Some(left), Some(right)) => left.cmp(right),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
        .then_with(|| left.kind.cmp(right.kind))
        .then_with(|| left.stable_key().cmp(&right.stable_key()))
    });
}

fn load_items(connection: &Connection) -> Result<Vec<ScheduleItem>, ScheduleQueryError> {
    let mut items = Vec::new();

    {
        let mut statement = connection.prepare(
            "SELECT event_id,title,start_at,end_at,start_date,end_date,timezone_id
             FROM calendar_events
             WHERE status='active'
               AND NOT EXISTS (
                 SELECT 1 FROM recurrence_series rs WHERE rs.event_id=calendar_events.event_id
               )",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
            ))
        })?;
        for row in rows {
            let (event_id, title, start_at, end_at, start_date, end_date, timezone_id) = row?;
            let interval = interval_from_optional_parts(
                start_at.as_deref(),
                end_at.as_deref(),
                start_date.as_deref(),
                end_date.as_deref(),
                &timezone_id,
            )?
            .ok_or_else(|| ScheduleQueryError::Invalid("active event has no interval".into()))?;
            let due_instant = None;
            items.push(ScheduleItem {
                kind: "event",
                task_id: None,
                event_id: Some(event_id),
                occurrence_id: None,
                series_id: None,
                recurrence_id: None,
                title,
                timezone_id,
                all_day: start_date.is_some(),
                start_at,
                end_at,
                due_at: None,
                start_date,
                end_date,
                time_blocking: true,
                busy: true,
                interval: Some(interval),
                due_instant,
            });
        }
    }

    {
        let mut statement = connection.prepare(
            "SELECT task_id,title,start_at,due_at,timezone_id,all_day,start_date,due_date,time_blocking
             FROM tasks
             WHERE outcome IS NULL
               AND archived_at IS NULL
               AND (start_at IS NOT NULL OR due_at IS NOT NULL OR start_date IS NOT NULL OR due_date IS NOT NULL)
               AND NOT EXISTS (
                 SELECT 1 FROM recurrence_series rs WHERE rs.task_id=tasks.task_id
               )",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, i64>(5)? != 0,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, i64>(8)? != 0,
            ))
        })?;
        for row in rows {
            let (
                task_id,
                title,
                start_at,
                due_at,
                timezone_id,
                all_day,
                start_date,
                due_date,
                time_blocking,
            ) = row?;
            if all_day != (start_date.is_some() || due_date.is_some()) {
                return Err(ScheduleQueryError::Invalid(format!(
                    "task {task_id} has inconsistent all_day temporal fields"
                )));
            }
            let interval = if start_at.is_some() && due_at.is_some() {
                interval_from_optional_parts(
                    start_at.as_deref(),
                    due_at.as_deref(),
                    None,
                    None,
                    "",
                )?
            } else if start_date.is_some() && due_date.is_some() {
                interval_from_optional_parts(
                    None,
                    None,
                    start_date.as_deref(),
                    due_date.as_deref(),
                    timezone_id.as_deref().unwrap_or(""),
                )?
            } else {
                None
            };
            if time_blocking && interval.is_none() {
                return Err(ScheduleQueryError::Invalid(format!(
                    "time-blocking task {task_id} has no complete interval"
                )));
            }
            let due_instant = due_at
                .as_deref()
                .map(|value| parse_instant(value, "task due_at"))
                .transpose()?;
            items.push(ScheduleItem {
                kind: "task",
                task_id: Some(task_id),
                event_id: None,
                occurrence_id: None,
                series_id: None,
                recurrence_id: None,
                title,
                timezone_id: timezone_id.unwrap_or_default(),
                all_day,
                start_at,
                end_at: None,
                due_at,
                start_date,
                end_date: due_date,
                time_blocking,
                busy: time_blocking,
                interval,
                due_instant,
            });
        }
    }

    {
        let mut statement = connection.prepare(
            "SELECT o.occurrence_id,o.series_id,o.recurrence_id,o.task_id,o.event_id,
                    COALESCE(oo.start_at,o.start_at),COALESCE(oo.end_at,o.end_at),
                    COALESCE(oo.due_at,o.due_at),COALESCE(oo.start_date,o.start_date),
                    COALESCE(oo.end_date,o.end_date),COALESCE(oo.title,e.title,t.title),
                    rs.timezone_id,
                    CASE WHEN o.event_id IS NOT NULL THEN 1 ELSE COALESCE(t.time_blocking,0) END,
                    CASE WHEN o.event_id IS NOT NULL THEN e.start_date IS NOT NULL ELSE COALESCE(t.all_day,0) END
             FROM occurrences o
             JOIN recurrence_series rs ON rs.series_id=o.series_id
             LEFT JOIN occurrence_overrides oo ON oo.occurrence_id=o.occurrence_id
             LEFT JOIN calendar_events e ON e.event_id=o.event_id
             LEFT JOIN tasks t ON t.task_id=o.task_id
             WHERE o.status IN ('pending','in_progress')
               AND ((o.event_id IS NOT NULL AND e.status='active')
                 OR (o.task_id IS NOT NULL AND t.outcome IS NULL AND t.archived_at IS NULL))",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, String>(11)?,
                row.get::<_, i64>(12)? != 0,
                row.get::<_, bool>(13)?,
            ))
        })?;
        for row in rows {
            let (
                occurrence_id,
                series_id,
                recurrence_id,
                task_id,
                event_id,
                start_at,
                end_at,
                due_at,
                start_date,
                end_date,
                title,
                timezone_id,
                time_blocking,
                all_day,
            ) = row?;
            let interval_end_at = if event_id.is_some() {
                end_at.as_deref()
            } else {
                end_at.as_deref().or(due_at.as_deref())
            };
            let interval = interval_from_optional_parts(
                start_at.as_deref(),
                interval_end_at,
                start_date.as_deref(),
                end_date.as_deref(),
                &timezone_id,
            )?;
            if time_blocking && interval.is_none() {
                return Err(ScheduleQueryError::Invalid(format!(
                    "time-blocking occurrence {occurrence_id} has no complete interval"
                )));
            }
            let due_instant = due_at
                .as_deref()
                .map(|value| parse_instant(value, "occurrence due_at"))
                .transpose()?;
            items.push(ScheduleItem {
                kind: "occurrence",
                task_id,
                event_id,
                occurrence_id: Some(occurrence_id),
                series_id: Some(series_id),
                recurrence_id: Some(recurrence_id),
                title,
                timezone_id,
                all_day,
                start_at,
                end_at,
                due_at,
                start_date,
                end_date,
                time_blocking,
                busy: time_blocking,
                interval,
                due_instant,
            });
        }
    }

    Ok(items)
}

fn interval_from_optional_parts(
    start_at: Option<&str>,
    end_at: Option<&str>,
    start_date: Option<&str>,
    end_date: Option<&str>,
    timezone_id: &str,
) -> Result<Option<Interval>, ScheduleQueryError> {
    let timed = start_at.is_some() || end_at.is_some();
    let all_day = start_date.is_some() || end_date.is_some();
    if timed && all_day {
        return Err(ScheduleQueryError::Invalid(
            "schedule item cannot contain both timed and all-day fields".into(),
        ));
    }
    if timed {
        let (Some(start), Some(end)) = (start_at, end_at) else {
            return Err(ScheduleQueryError::Invalid(
                "schedule item has an incomplete timed interval".into(),
            ));
        };
        return Interval::new(
            parse_instant(start, "start_at")?,
            parse_instant(end, "end_at")?,
        )
        .map(Some);
    }
    if all_day {
        let (Some(start), Some(end)) = (start_date, end_date) else {
            return Err(ScheduleQueryError::Invalid(
                "schedule item has an incomplete all-day interval".into(),
            ));
        };
        return interval_from_dates(start, end, timezone_id).map(Some);
    }
    Ok(None)
}

fn interval_from_dates(
    start_date: &str,
    end_date: &str,
    timezone_id: &str,
) -> Result<Interval, ScheduleQueryError> {
    let start = NaiveDate::parse_from_str(start_date, "%Y-%m-%d")
        .map_err(|_| ScheduleQueryError::Invalid("start_date must be an ISO date".into()))?;
    let end = NaiveDate::parse_from_str(end_date, "%Y-%m-%d")
        .map_err(|_| ScheduleQueryError::Invalid("end_date must be an ISO date".into()))?;
    if start >= end {
        return Err(ScheduleQueryError::Invalid(
            "all-day end_date must be later than start_date".into(),
        ));
    }
    let midnight = NaiveTime::from_hms_opt(0, 0, 0)
        .ok_or_else(|| ScheduleQueryError::Invalid("invalid local midnight".into()))?;
    let start_local = start.and_time(midnight);
    let end_local = end.and_time(midnight);
    let start = crate::timezone::resolve_local_datetime(timezone_id, start_local)
        .map_err(|error| ScheduleQueryError::Invalid(error.to_string()))?;
    let end = crate::timezone::resolve_local_datetime(timezone_id, end_local)
        .map_err(|error| ScheduleQueryError::Invalid(error.to_string()))?;
    Interval::new(
        parse_instant(&start.instant, "resolved start date")?,
        parse_instant(&end.instant, "resolved end date")?,
    )
}

fn parse_instant(value: &str, field: &str) -> Result<DateTime<Utc>, ScheduleQueryError> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .map_err(|_| ScheduleQueryError::Invalid(format!("{field} must be RFC3339")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_busy_end_merges_overlapping_and_adjacent_intervals() {
        let at = parse_instant("2026-12-01T10:00:00Z", "instant").unwrap();
        let intervals = vec![
            Interval::new(
                parse_instant("2026-12-01T09:00:00Z", "start").unwrap(),
                parse_instant("2026-12-01T10:30:00Z", "end").unwrap(),
            )
            .unwrap(),
            Interval::new(
                parse_instant("2026-12-01T10:30:00Z", "start").unwrap(),
                parse_instant("2026-12-01T11:00:00Z", "end").unwrap(),
            )
            .unwrap(),
            Interval::new(
                parse_instant("2026-12-01T10:45:00Z", "start").unwrap(),
                parse_instant("2026-12-01T12:00:00Z", "end").unwrap(),
            )
            .unwrap(),
            Interval::new(
                parse_instant("2026-12-01T12:01:00Z", "start").unwrap(),
                parse_instant("2026-12-01T13:00:00Z", "end").unwrap(),
            )
            .unwrap(),
        ];
        assert_eq!(
            merge_busy_end(&intervals, at).unwrap(),
            parse_instant("2026-12-01T12:00:00Z", "expected").unwrap()
        );
    }

    #[test]
    fn continuous_busy_end_returns_none_when_instant_is_free() {
        let at = parse_instant("2026-12-01T10:00:00Z", "instant").unwrap();
        let intervals = vec![
            Interval::new(
                parse_instant("2026-12-01T10:00:01Z", "start").unwrap(),
                parse_instant("2026-12-01T11:00:00Z", "end").unwrap(),
            )
            .unwrap(),
        ];
        assert_eq!(merge_busy_end(&intervals, at), None);
    }

    #[test]
    fn interval_overlap_uses_half_open_semantics() {
        let first = Interval::new(
            parse_instant("2026-12-01T09:00:00Z", "start").unwrap(),
            parse_instant("2026-12-01T10:00:00Z", "end").unwrap(),
        )
        .unwrap();
        let adjacent = Interval::new(
            parse_instant("2026-12-01T10:00:00Z", "start").unwrap(),
            parse_instant("2026-12-01T11:00:00Z", "end").unwrap(),
        )
        .unwrap();
        let overlapping = Interval::new(
            parse_instant("2026-12-01T09:59:00Z", "start").unwrap(),
            parse_instant("2026-12-01T11:00:00Z", "end").unwrap(),
        )
        .unwrap();
        assert!(!first.overlaps(&adjacent));
        assert!(first.overlaps(&overlapping));
    }

    #[test]
    fn all_day_interval_uses_timezone_dst_transitions() {
        let interval = interval_from_dates("2027-03-28", "2027-03-29", "Europe/Berlin").unwrap();
        assert_eq!(
            interval.end.timestamp() - interval.start.timestamp(),
            23 * 60 * 60
        );
    }

    #[test]
    fn all_day_interval_uses_half_open_dates() {
        let interval = interval_from_dates("2026-12-24", "2026-12-26", "Europe/Madrid").unwrap();
        assert_eq!(
            interval.end.timestamp() - interval.start.timestamp(),
            48 * 60 * 60
        );
    }
}
