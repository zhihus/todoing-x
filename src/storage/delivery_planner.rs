use super::{Store, StoreError};
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, SecondsFormat, Utc};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DeliveryPlanResult {
    pub created: usize,
    pub rescheduled: usize,
    pub cancelled: usize,
    pub skipped_busy: usize,
}

#[derive(Clone, Debug)]
struct Alarm {
    alarm_id: String,
    task_id: Option<i64>,
    event_id: Option<String>,
    occurrence_id: Option<String>,
    trigger_type: String,
    trigger_at: Option<String>,
    offset_seconds: Option<i64>,
    enabled: bool,
    busy_policy: String,
}

type ResolvedBounds = (Option<DateTime<Utc>>, Option<DateTime<Utc>>);

#[derive(Clone, Debug)]
struct SourceTimes {
    occurrence_id: Option<String>,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
}

impl Store {
    /// Materializes stable per-recipient outbox rows for all enabled alarms.
    /// This method performs database work only; it never invokes a sink.
    pub fn plan_alarm_deliveries(
        &self,
        now: DateTime<Utc>,
        default_timezone_id: &str,
    ) -> Result<DeliveryPlanResult, StoreError> {
        let now_text = now.to_rfc3339_opts(SecondsFormat::Micros, true);
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let alarms = {
            let mut statement = transaction.prepare(
                "SELECT alarm_id,task_id,event_id,occurrence_id,trigger_type,trigger_at,offset_seconds,enabled,busy_policy
                 FROM alarms ORDER BY alarm_id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(Alarm {
                    alarm_id: row.get(0)?,
                    task_id: row.get(1)?,
                    event_id: row.get(2)?,
                    occurrence_id: row.get(3)?,
                    trigger_type: row.get(4)?,
                    trigger_at: row.get(5)?,
                    offset_seconds: row.get(6)?,
                    enabled: row.get::<_, i64>(7)? != 0,
                    busy_policy: row.get(8)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        let mut result = DeliveryPlanResult::default();
        for alarm in alarms {
            if !alarm.enabled {
                result.cancelled +=
                    cancel_pending(&transaction, &alarm.alarm_id, "alarm_disabled", &now_text)?;
                continue;
            }

            let (source_active, sources) =
                resolve_alarm_sources(&transaction, &alarm, default_timezone_id)?;
            if !source_active {
                result.cancelled +=
                    cancel_pending(&transaction, &alarm.alarm_id, "source_inactive", &now_text)?;
                continue;
            }

            let recipients = {
                let mut statement = transaction.prepare(
                    "SELECT recipient_key,recipient_snapshot_json
                     FROM alarm_recipients WHERE alarm_id=?1 ORDER BY recipient_key",
                )?;
                let rows = statement.query_map([&alarm.alarm_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                rows.collect::<Result<Vec<_>, _>>()?
            };

            for source in &sources {
                let Some(original_scheduled_at) = scheduled_at(&alarm, source)? else {
                    continue;
                };
                // Evaluate policy only once the reminder becomes due. This avoids pre-skipping
                // future deliveries and recalculates the entire connected busy interval each tick.
                let exclusion = crate::schedule_queries::Exclusion {
                    task_id: alarm.task_id,
                    event_id: alarm.event_id.clone(),
                    occurrence_id: source
                        .occurrence_id
                        .clone()
                        .or_else(|| alarm.occurrence_id.clone()),
                };
                let busy_end = if original_scheduled_at <= now && alarm.busy_policy != "deliver" {
                    crate::schedule_queries::continuous_busy_end(
                        &transaction,
                        original_scheduled_at,
                        &exclusion,
                    )
                    .map_err(|error| {
                        StoreError::InvalidConfig(format!(
                            "cannot evaluate alarm busy policy: {error}"
                        ))
                    })?
                } else {
                    None
                };
                let skipped_busy = alarm.busy_policy == "skip" && busy_end.is_some();
                let effective_scheduled_at = if alarm.busy_policy == "defer" {
                    busy_end.unwrap_or(original_scheduled_at)
                } else {
                    original_scheduled_at
                };
                let scheduled_text =
                    effective_scheduled_at.to_rfc3339_opts(SecondsFormat::Micros, true);
                for (recipient_key, recipient_snapshot_json) in &recipients {
                    let identity = format!(
                        "{}|{}|{}",
                        alarm.alarm_id,
                        source.occurrence_id.as_deref().unwrap_or("once"),
                        recipient_key
                    );
                    let digest = hex::encode(Sha256::digest(identity.as_bytes()));
                    let delivery_id = format!("d-{digest}");
                    let idempotency_key = format!("todoing:v1:{digest}");
                    let cycle_id = format!("c-{}", &digest[..32]);
                    let initial_status = if skipped_busy { "cancelled" } else { "pending" };
                    let skipped_at = skipped_busy.then_some(now_text.as_str());
                    let failure_reason = skipped_busy.then_some("busy_policy");
                    let inserted = transaction.execute(
                        "INSERT OR IGNORE INTO deliveries(
                            delivery_id,alarm_id,occurrence_id,recipient_key,
                            recipient_snapshot_json,idempotency_key,status,scheduled_at,
                            cycle_id,attempt_count,created_at,updated_at,skipped_at,failure_reason
                         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,0,?10,?10,?11,?12)",
                        params![
                            delivery_id,
                            alarm.alarm_id,
                            source.occurrence_id,
                            recipient_key,
                            recipient_snapshot_json,
                            idempotency_key,
                            initial_status,
                            scheduled_text,
                            cycle_id,
                            now_text,
                            skipped_at,
                            failure_reason
                        ],
                    )?;
                    if inserted == 1 {
                        result.created += 1;
                        if skipped_busy {
                            result.skipped_busy += 1;
                        }
                    } else if skipped_busy {
                        let changed = transaction.execute(
                            "UPDATE deliveries SET status='cancelled',failure_reason='busy_policy',skipped_at=?1,updated_at=?1
                             WHERE delivery_id=?2 AND status='pending'",
                            params![now_text, delivery_id],
                        )?;
                        result.skipped_busy += changed;
                    } else {
                        result.rescheduled += transaction.execute(
                            "UPDATE deliveries SET scheduled_at=?1,updated_at=?2
                             WHERE delivery_id=?3 AND status='pending' AND scheduled_at<>?1",
                            params![scheduled_text, now_text, delivery_id],
                        )?;
                    }
                }
            }
        }
        transaction.commit()?;
        Ok(result)
    }
}

fn cancel_pending(
    transaction: &rusqlite::Transaction<'_>,
    alarm_id: &str,
    reason: &str,
    now: &str,
) -> Result<usize, StoreError> {
    Ok(transaction.execute(
        "UPDATE deliveries SET status='cancelled',failure_reason=?1,updated_at=?2
         WHERE alarm_id=?3 AND status='pending' AND delivery_kind='reminder'",
        params![reason, now, alarm_id],
    )?)
}

fn resolve_alarm_sources(
    transaction: &rusqlite::Transaction<'_>,
    alarm: &Alarm,
    default_timezone_id: &str,
) -> Result<(bool, Vec<SourceTimes>), StoreError> {
    if let Some(occurrence_id) = alarm.occurrence_id.as_deref() {
        let sources =
            load_occurrences(transaction, None, Some(occurrence_id), default_timezone_id)?;
        return Ok((!sources.is_empty(), sources));
    }

    if let Some(task_id) = alarm.task_id {
        let task = transaction
            .query_row(
                "SELECT outcome,archived_at,start_at,due_at,timezone_id,all_day,start_date,due_date
                 FROM tasks WHERE task_id=?1",
                [task_id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, i64>(5)? != 0,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            outcome,
            archived_at,
            start_at,
            due_at,
            timezone_id,
            all_day,
            start_date,
            due_date,
        )) = task
        else {
            return Ok((false, Vec::new()));
        };
        if outcome.is_some() || archived_at.is_some() {
            return Ok((false, Vec::new()));
        }
        if alarm.trigger_type == "absolute" {
            return Ok((
                true,
                vec![SourceTimes {
                    occurrence_id: None,
                    start: None,
                    end: None,
                }],
            ));
        }
        let series_id: Option<String> = transaction
            .query_row(
                "SELECT series_id FROM recurrence_series WHERE task_id=?1",
                [task_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(series_id) = series_id {
            return Ok((
                true,
                load_occurrences(transaction, Some(&series_id), None, default_timezone_id)?,
            ));
        }
        let timezone_id = timezone_id.as_deref().unwrap_or(default_timezone_id);
        let (start, end) = resolve_bounds(
            all_day,
            timezone_id,
            start_at.as_deref(),
            due_at.as_deref(),
            start_date.as_deref(),
            due_date.as_deref(),
        )?;
        return Ok((
            true,
            vec![SourceTimes {
                occurrence_id: None,
                start,
                end,
            }],
        ));
    }

    if let Some(event_id) = alarm.event_id.as_deref() {
        let event = transaction
            .query_row(
                "SELECT status,start_at,end_at,start_date,end_date,timezone_id
                 FROM calendar_events WHERE event_id=?1",
                [event_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((status, start_at, end_at, start_date, end_date, timezone_id)) = event else {
            return Ok((false, Vec::new()));
        };
        if status != "active" {
            return Ok((false, Vec::new()));
        }
        if alarm.trigger_type == "absolute" {
            return Ok((
                true,
                vec![SourceTimes {
                    occurrence_id: None,
                    start: None,
                    end: None,
                }],
            ));
        }
        let series_id: Option<String> = transaction
            .query_row(
                "SELECT series_id FROM recurrence_series WHERE event_id=?1",
                [event_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(series_id) = series_id {
            return Ok((
                true,
                load_occurrences(transaction, Some(&series_id), None, default_timezone_id)?,
            ));
        }
        let (start, end) = resolve_bounds(
            start_date.is_some(),
            &timezone_id,
            start_at.as_deref(),
            end_at.as_deref(),
            start_date.as_deref(),
            end_date.as_deref(),
        )?;
        return Ok((
            true,
            vec![SourceTimes {
                occurrence_id: None,
                start,
                end,
            }],
        ));
    }

    Ok((false, Vec::new()))
}

fn load_occurrences(
    transaction: &rusqlite::Transaction<'_>,
    series_id: Option<&str>,
    occurrence_id: Option<&str>,
    default_timezone_id: &str,
) -> Result<Vec<SourceTimes>, StoreError> {
    let mut statement = transaction.prepare(
        "SELECT o.occurrence_id,rs.all_day,rs.timezone_id,
                COALESCE(oo.start_at,o.start_at),COALESCE(oo.end_at,o.end_at),
                COALESCE(oo.due_at,o.due_at),COALESCE(oo.start_date,o.start_date),
                COALESCE(oo.end_date,o.end_date)
         FROM occurrences o
         JOIN recurrence_series rs ON rs.series_id=o.series_id
         LEFT JOIN occurrence_overrides oo ON oo.occurrence_id=o.occurrence_id
         WHERE o.status IN ('pending','in_progress')
           AND (?1 IS NULL OR o.series_id=?1)
           AND (?2 IS NULL OR o.occurrence_id=?2)
         ORDER BY COALESCE(o.start_at,o.start_date,o.due_at),o.occurrence_id",
    )?;
    let rows = statement.query_map(params![series_id, occurrence_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)? != 0,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<String>>(7)?,
        ))
    })?;
    let mut sources = Vec::new();
    for row in rows {
        let (id, all_day, timezone_id, start_at, end_at, due_at, start_date, end_date) = row?;
        let timezone_id = if timezone_id.trim().is_empty() {
            default_timezone_id
        } else {
            &timezone_id
        };
        let (start, end) = resolve_bounds(
            all_day,
            timezone_id,
            start_at.as_deref(),
            end_at.as_deref().or(due_at.as_deref()),
            start_date.as_deref(),
            end_date.as_deref(),
        )?;
        sources.push(SourceTimes {
            occurrence_id: Some(id),
            start,
            end,
        });
    }
    Ok(sources)
}

fn resolve_bounds(
    all_day: bool,
    timezone_id: &str,
    start_at: Option<&str>,
    end_at: Option<&str>,
    start_date: Option<&str>,
    end_date: Option<&str>,
) -> Result<ResolvedBounds, StoreError> {
    if all_day {
        return Ok((
            start_date
                .map(|value| resolve_date_boundary(value, timezone_id))
                .transpose()?,
            end_date
                .map(|value| resolve_date_boundary(value, timezone_id))
                .transpose()?,
        ));
    }
    Ok((
        start_at.map(parse_instant).transpose()?,
        end_at.map(parse_instant).transpose()?,
    ))
}

fn resolve_date_boundary(value: &str, timezone_id: &str) -> Result<DateTime<Utc>, StoreError> {
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|error| StoreError::InvalidConfig(format!("invalid all-day date: {error}")))?;
    let resolved =
        crate::timezone::resolve_local_datetime(timezone_id, date.and_time(NaiveTime::MIN))
            .map_err(|error| StoreError::InvalidConfig(error.to_string()))?;
    parse_instant(&resolved.instant)
}

fn parse_instant(value: &str) -> Result<DateTime<Utc>, StoreError> {
    DateTime::parse_from_rfc3339(value)
        .map(|instant| instant.with_timezone(&Utc))
        .map_err(|error| StoreError::InvalidConfig(format!("invalid schedule instant: {error}")))
}

fn scheduled_at(alarm: &Alarm, source: &SourceTimes) -> Result<Option<DateTime<Utc>>, StoreError> {
    if alarm.trigger_type == "absolute" {
        return alarm.trigger_at.as_deref().map(parse_instant).transpose();
    }
    let base = match alarm.trigger_type.as_str() {
        "before_start" => source.start,
        "before_end" => source.end,
        _ => None,
    };
    let Some(base) = base else {
        return Ok(None);
    };
    let offset = alarm.offset_seconds.ok_or_else(|| {
        StoreError::InvalidConfig("relative alarm is missing offset_seconds".into())
    })?;
    base.checked_sub_signed(Duration::seconds(offset))
        .map(Some)
        .ok_or_else(|| StoreError::InvalidConfig("alarm trigger time is out of range".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ProjectId;
    use tempfile::tempdir;

    fn store() -> Store {
        let root = tempdir().unwrap();
        let path = root.keep();
        Store::initialize(&path, ProjectId::new("planner-test").unwrap()).unwrap()
    }

    fn instant(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn insert_event_and_alarm(
        store: &Store,
        trigger_type: &str,
        trigger_at: Option<&str>,
        offset: Option<i64>,
    ) {
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO calendar_events(event_id,title,timezone_id,start_at,end_at,status,created_at,updated_at)
             VALUES ('event-1','Event','UTC','2026-01-01T10:00:00Z','2026-01-01T11:00:00Z','active','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,offset_seconds,enabled,busy_policy,created_at,updated_at)
             VALUES ('alarm-1','event-1',?1,?2,?3,1,'deliver','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            params![trigger_type, trigger_at, offset],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
             VALUES ('alarm-1','recipient-1','{\"channel\":\"local\",\"route\":\"one\"}','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
    }

    #[test]
    fn absolute_alarm_planning_is_idempotent_and_copies_recipient_snapshot() {
        let store = store();
        insert_event_and_alarm(&store, "absolute", Some("2026-01-01T10:00:00+02:00"), None);
        let now = instant("2026-01-01T00:00:00Z");
        let first = store.plan_alarm_deliveries(now, "UTC").unwrap();
        assert_eq!(first.created, 1);
        let second = store.plan_alarm_deliveries(now, "UTC").unwrap();
        assert_eq!(second.created, 0);
        let connection = store.connection().unwrap();
        let row: (String, String, String) = connection
            .query_row(
                "SELECT scheduled_at,idempotency_key,recipient_snapshot_json FROM deliveries",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            parse_instant(&row.0).unwrap(),
            instant("2026-01-01T08:00:00Z")
        );
        assert!(row.1.starts_with("todoing:v1:"));
        assert!(row.2.contains("one"));
    }

    #[test]
    fn relative_alarm_reschedules_pending_delivery_without_changing_snapshot() {
        let store = store();
        insert_event_and_alarm(&store, "before_start", None, Some(600));
        let now = instant("2026-01-01T00:00:00Z");
        let first = store.plan_alarm_deliveries(now, "UTC").unwrap();
        assert_eq!(first.created, 1);

        let connection = store.connection().unwrap();
        connection.execute(
            "UPDATE calendar_events SET start_at='2026-01-01T11:00:00Z',end_at='2026-01-01T12:00:00Z' WHERE event_id='event-1'",
            [],
        ).unwrap();
        connection.execute(
            "UPDATE alarm_recipients SET recipient_snapshot_json='{\"channel\":\"local\",\"route\":\"two\"}' WHERE alarm_id='alarm-1'",
            [],
        ).unwrap();
        drop(connection);

        let second = store.plan_alarm_deliveries(now, "UTC").unwrap();
        assert_eq!(second.created, 0);
        assert_eq!(second.rescheduled, 1);
        let connection = store.connection().unwrap();
        let row: (String, String) = connection
            .query_row(
                "SELECT scheduled_at,recipient_snapshot_json FROM deliveries",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            parse_instant(&row.0).unwrap(),
            instant("2026-01-01T10:50:00Z")
        );
        assert!(row.1.contains("one"));
        assert!(!row.1.contains("two"));
    }

    #[test]
    fn recurring_alarm_creates_one_delivery_per_active_occurrence() {
        let store = store();
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO calendar_events(event_id,title,timezone_id,start_at,end_at,status,created_at,updated_at)
             VALUES ('event-1','Event','UTC','2026-01-01T10:00:00Z','2026-01-01T11:00:00Z','active','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO recurrence_series(series_id,event_id,recurrence_rule,timezone_id,all_day,dtstart,created_at,updated_at)
             VALUES ('series-1','event-1','FREQ=DAILY','UTC',0,'2026-01-01T10:00:00Z','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO occurrences(occurrence_id,series_id,recurrence_id,event_id,start_at,end_at,status,created_at,updated_at)
             VALUES ('occ-1','series-1','2026-01-01T10:00:00Z','event-1','2026-01-01T10:00:00Z','2026-01-01T11:00:00Z','pending','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'),
                    ('occ-2','series-1','2026-01-02T10:00:00Z','event-1','2026-01-02T10:00:00Z','2026-01-02T11:00:00Z','pending','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'),
                    ('occ-done','series-1','2025-12-31T10:00:00Z','event-1','2025-12-31T10:00:00Z','2025-12-31T11:00:00Z','completed','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarms(alarm_id,event_id,trigger_type,offset_seconds,enabled,busy_policy,created_at,updated_at)
             VALUES ('alarm-1','event-1','before_start',600,1,'deliver','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
             VALUES ('alarm-1','recipient-1','{}','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        drop(connection);

        let result = store
            .plan_alarm_deliveries(instant("2026-01-01T00:00:00Z"), "UTC")
            .unwrap();
        assert_eq!(result.created, 2);
        let count: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM deliveries", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn multi_recipient_planning_is_idempotent_and_partial_success_is_isolated() {
        use crate::storage::DeliveryFailureClassification;
        use std::time::Duration as StdDuration;

        let store = store();
        insert_event_and_alarm(&store, "absolute", Some("2026-01-01T10:00:00+02:00"), None);
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
                 VALUES ('alarm-1','recipient-2','{\"channel\":\"local\",\"route\":\"two\"}','2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();

        let planning_time = instant("2026-01-01T00:00:00Z");
        let first_plan = store.plan_alarm_deliveries(planning_time, "UTC").unwrap();
        assert_eq!(first_plan.created, 2);

        let planned: Vec<(String, String, String, String)> = {
            let connection = store.connection().unwrap();
            let mut statement = connection
                .prepare(
                    "SELECT recipient_key,delivery_id,idempotency_key,recipient_snapshot_json
                     FROM deliveries ORDER BY recipient_key",
                )
                .unwrap();
            statement
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(planned.len(), 2);
        assert_ne!(planned[0].1, planned[1].1);
        assert_ne!(planned[0].2, planned[1].2);
        assert!(planned[0].3.contains("one"));
        assert!(planned[1].3.contains("two"));

        let repeated_plan = store.plan_alarm_deliveries(planning_time, "UTC").unwrap();
        assert_eq!(repeated_plan.created, 0);
        assert_eq!(repeated_plan.rescheduled, 0);

        let dispatch_time = instant("2026-01-01T09:00:00Z");
        let claims = store
            .claim_due_deliveries(dispatch_time, 2, StdDuration::from_secs(60))
            .unwrap()
            .claimed;
        assert_eq!(claims.len(), 2);
        let successful = claims
            .iter()
            .find(|claim| claim.recipient_key == "recipient-1")
            .unwrap();
        let retrying = claims
            .iter()
            .find(|claim| claim.recipient_key == "recipient-2")
            .unwrap();
        assert!(
            store
                .complete_delivery_claim(successful, dispatch_time + chrono::Duration::seconds(1))
                .unwrap()
        );
        let failure = store
            .fail_delivery_claim(
                retrying,
                dispatch_time + chrono::Duration::seconds(1),
                DeliveryFailureClassification::Transient,
                "temporary_failure",
                "recipient endpoint unavailable",
            )
            .unwrap();
        assert!(failure.accepted);
        assert_eq!(failure.status.as_deref(), Some("pending"));

        let statuses: Vec<(String, String)> = {
            let connection = store.connection().unwrap();
            let mut statement = connection
                .prepare("SELECT recipient_key,status FROM deliveries ORDER BY recipient_key")
                .unwrap();
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(
            statuses,
            vec![
                ("recipient-1".into(), "delivered".into()),
                ("recipient-2".into(), "pending".into())
            ]
        );

        let after_dispatch: Vec<(String, String, String, String)> = {
            let connection = store.connection().unwrap();
            let mut statement = connection
                .prepare(
                    "SELECT recipient_key,delivery_id,idempotency_key,recipient_snapshot_json
                     FROM deliveries ORDER BY recipient_key",
                )
                .unwrap();
            statement
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(after_dispatch, planned);
    }

    #[test]
    fn defer_uses_end_of_continuous_busy_chain_and_skip_is_audited() {
        let store = store();
        let connection = store.connection().unwrap();
        for (id, title, start, end) in [
            (
                "busy-a",
                "Busy A",
                "2026-01-01T10:00:00Z",
                "2026-01-01T11:00:00Z",
            ),
            (
                "busy-b",
                "Busy B",
                "2026-01-01T11:00:00Z",
                "2026-01-01T12:00:00Z",
            ),
            (
                "remind-defer",
                "Deferred reminder source",
                "2026-01-01T08:00:00Z",
                "2026-01-01T08:30:00Z",
            ),
            (
                "remind-skip",
                "Skipped reminder source",
                "2026-01-01T08:00:00Z",
                "2026-01-01T08:30:00Z",
            ),
        ] {
            connection.execute(
                "INSERT INTO calendar_events(event_id,title,timezone_id,start_at,end_at,status,created_at,updated_at)
                 VALUES (?1,?2,'UTC',?3,?4,'active','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
                params![id, title, start, end],
            ).unwrap();
        }
        for (alarm_id, event_id, policy) in [
            ("alarm-defer", "remind-defer", "defer"),
            ("alarm-skip", "remind-skip", "skip"),
        ] {
            connection.execute(
                "INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,enabled,busy_policy,created_at,updated_at)
                 VALUES (?1,?2,'absolute','2026-01-01T10:30:00Z',1,?3,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
                params![alarm_id, event_id, policy],
            ).unwrap();
            connection.execute(
                "INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
                 VALUES (?1,'recipient-1','{}','2026-01-01T00:00:00Z')",
                [alarm_id],
            ).unwrap();
        }
        drop(connection);

        let now = instant("2026-01-01T10:30:00Z");
        let result = store.plan_alarm_deliveries(now, "UTC").unwrap();
        assert_eq!(result.created, 2);
        assert_eq!(result.skipped_busy, 1);

        let connection = store.connection().unwrap();
        let deferred: String = connection
            .query_row(
                "SELECT scheduled_at FROM deliveries WHERE alarm_id='alarm-defer'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            parse_instant(&deferred).unwrap(),
            instant("2026-01-01T12:00:00Z")
        );
        let skipped: (String, Option<String>, Option<String>) = connection.query_row(
            "SELECT status,skipped_at,failure_reason FROM deliveries WHERE alarm_id='alarm-skip'",
            [],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
        ).unwrap();
        assert_eq!(skipped.0, "cancelled");
        assert!(skipped.1.is_some());
        assert_eq!(skipped.2.as_deref(), Some("busy_policy"));
    }
}
