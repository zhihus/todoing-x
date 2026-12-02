use crate::sink::{SinkFailureClass, SinkOutcome, SinkRegistry, SinkRequest};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use todoing::{
    storage::{DeliveryFailureClassification, Store},
    timezone::{detect_system_timezone, read_project_timezone},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TickReport {
    pub first_run: bool,
    pub window_start: Option<String>,
    pub window_end: Option<String>,
    pub planned_created: usize,
    pub planned_rescheduled: usize,
    pub planned_cancelled: usize,
    pub watermark_advanced: bool,
    pub missed_recovered: usize,
    pub recovery_summaries_created: usize,
    pub recovery_claimed: usize,
    pub recovery_delivered: usize,
    pub recovery_transient_failed: usize,
    pub recovery_permanent_failed: usize,
    pub recovery_stale_claims: usize,
    pub recovery_reclaimed_expired: usize,
    pub reclaimed_expired: usize,
    pub claimed: usize,
    pub delivered: usize,
    pub transient_failed: usize,
    pub permanent_failed: usize,
    pub stale_claims: usize,
    pub dispatch_deferred_no_sink_config: bool,
    pub recurrence_series_processed: usize,
    pub recurrence_occurrences_materialized: usize,
    pub recurrence_expansion_needs_input: Vec<Value>,
}

const RECURRENCE_LOOKAHEAD_DAYS: i64 = 365;

fn scheduler_request_id() -> Result<String, String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("cannot create scheduler request ID: {error}"))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let value = hex::encode(bytes);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &value[0..8],
        &value[8..12],
        &value[12..16],
        &value[16..20],
        &value[20..32]
    ))
}

/// Materialize recurring occurrences through a rolling one-year window before
/// the alarm planner runs. The recurrence rule itself may be finite or unbounded.
fn materialize_recurrences(
    store: &Store,
    project_root: &Path,
    window_start: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<(usize, usize, Vec<Value>), String> {
    let window_end = now + ChronoDuration::days(RECURRENCE_LOOKAHEAD_DAYS);
    let series = {
        let connection = store.connection().map_err(|error| error.to_string())?;
        let mut statement = connection
            .prepare(
                "SELECT series_id, timezone_id, all_day
                 FROM recurrence_series
                 WHERE segment_active = 1
                 ORDER BY series_id",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? != 0,
                ))
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?
    };

    let mut processed = 0;
    let mut materialized = 0;
    let mut needs_input = Vec::new();
    for (series_id, timezone_id, all_day) in series {
        let (range_start, range_end) = if all_day {
            let timezone = todoing::timezone::parse_timezone(&timezone_id)
                .map_err(|error| format!("series {series_id} has invalid timezone: {error}"))?;
            let start = window_start.with_timezone(&timezone).date_naive();
            let end = window_end
                .with_timezone(&timezone)
                .date_naive()
                .succ_opt()
                .ok_or_else(|| format!("series {series_id} recurrence window is out of range"))?;
            (start.to_string(), end.to_string())
        } else {
            (window_start.to_rfc3339(), window_end.to_rfc3339())
        };
        let request_id = scheduler_request_id()?;
        let response = todoing::api::expand_series_for_scheduler(
            project_root,
            store.project_id().as_str(),
            &request_id,
            &series_id,
            &range_start,
            &range_end,
        )
        .map_err(|error| format!("cannot expand recurrence series {series_id}: {error}"))?;
        if response.get("status").and_then(Value::as_str) == Some("needs_input") {
            needs_input.push(json!({
                "series_id": series_id,
                "code": response.get("code").cloned().unwrap_or(Value::Null),
                "message": response.get("message").cloned().unwrap_or(Value::Null),
                "context": response.get("context").cloned().unwrap_or(Value::Null)
            }));
            continue;
        }
        processed += 1;
        materialized += response
            .get("materialized_count")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
    }
    Ok((processed, materialized, needs_input))
}

pub fn run_tick(
    store: &Store,
    project_root: &Path,
    now: DateTime<Utc>,
    limit: usize,
    lease: Duration,
    recovery_threshold: Duration,
    plan_only: bool,
) -> Result<TickReport, String> {
    if limit == 0
        || lease < Duration::from_secs(10)
        || lease > Duration::from_secs(600)
        || recovery_threshold.is_zero()
        || recovery_threshold > Duration::from_secs(604_800)
    {
        return Err(
            "tick limit must be positive, lease must be 10..=600 seconds, and recovery threshold must be 1..=604800 seconds".into(),
        );
    }
    let timezone_id = read_project_timezone(project_root)
        .map_err(|error| error.to_string())?
        .map(|config| config.project_timezone_id)
        .or_else(|| detect_system_timezone().ok())
        .unwrap_or_else(|| "UTC".into());

    let window = store
        .prepare_scheduler_tick(now)
        .map_err(|error| error.to_string())?;
    let (
        recurrence_series_processed,
        recurrence_occurrences_materialized,
        recurrence_expansion_needs_input,
    ) = materialize_recurrences(store, project_root, window.window_start, now)?;
    let planned = store
        .plan_alarm_deliveries(now, &timezone_id)
        .map_err(|error| error.to_string())?;
    let recovery = store
        .commit_scheduler_tick_with_recovery(window.window_start, now, recovery_threshold)
        .map_err(|error| error.to_string())?;

    let mut report = TickReport {
        first_run: window.first_run,
        window_start: Some(window.window_start.to_rfc3339()),
        window_end: Some(window.window_end.to_rfc3339()),
        planned_created: planned.created,
        planned_rescheduled: planned.rescheduled,
        planned_cancelled: planned.cancelled,
        watermark_advanced: recovery.watermark_advanced,
        missed_recovered: recovery.missed,
        recovery_summaries_created: recovery.batches.len(),
        recurrence_series_processed,
        recurrence_occurrences_materialized,
        recurrence_expansion_needs_input,
        ..TickReport::default()
    };
    if plan_only {
        return Ok(report);
    }

    // Configuration is validated before any delivery is claimed.
    let Some(registry) = SinkRegistry::load_optional(project_root)? else {
        report.dispatch_deferred_no_sink_config = true;
        return Ok(report);
    };
    if registry.sinks.is_empty() {
        report.dispatch_deferred_no_sink_config = true;
        return Ok(report);
    }
    // Recovery summaries are dispatched before individual reminders. They are a bounded,
    // durable outbox and remain retryable if the process exits during dispatch.
    let recovery_claims = store
        .claim_recovery_batches(now, limit, lease)
        .map_err(|error| error.to_string())?;
    report.recovery_reclaimed_expired = recovery_claims.reclaimed_expired;
    report.recovery_claimed = recovery_claims.claimed.len();

    for claim in recovery_claims.claimed {
        let recipient_snapshot: Value = match serde_json::from_str(&claim.recipient_snapshot_json) {
            Ok(snapshot) => snapshot,
            Err(_) => {
                let failed = store
                    .fail_recovery_batch_claim(
                        &claim,
                        Utc::now(),
                        DeliveryFailureClassification::Permanent,
                        "invalid_recipient_snapshot",
                        "stored recovery recipient snapshot is not valid JSON",
                    )
                    .map_err(|error| error.to_string())?;
                if failed.accepted {
                    report.recovery_permanent_failed += 1;
                } else {
                    report.recovery_stale_claims += 1;
                }
                continue;
            }
        };
        let payload: Value = match serde_json::from_str(&claim.summary_json) {
            Ok(payload) => payload,
            Err(_) => {
                let failed = store
                    .fail_recovery_batch_claim(
                        &claim,
                        Utc::now(),
                        DeliveryFailureClassification::Permanent,
                        "invalid_recovery_summary",
                        "stored recovery summary is not valid JSON",
                    )
                    .map_err(|error| error.to_string())?;
                if failed.accepted {
                    report.recovery_permanent_failed += 1;
                } else {
                    report.recovery_stale_claims += 1;
                }
                continue;
            }
        };
        let request = SinkRequest {
            schema: "todoing.sink.v1".into(),
            project_id: store.project_id().as_str().to_owned(),
            attempt_number: claim.attempt_count,
            cycle_id: format!("recovery:{}", claim.batch_id),
            kind: "recovery_summary".into(),
            parent_delivery_id: None,
            failure_code: None,
            delivery_id: claim.batch_id.clone(),
            idempotency_key: claim.idempotency_key.clone(),
            alarm_id: format!("recovery:{}", claim.batch_id),
            entity_id: format!("recovery:{}", claim.batch_id),
            occurrence_id: None,
            scheduled_at: claim.window_end.clone(),
            timezone_id: timezone_id.clone(),
            text: format!(
                "Missed reminders: {}",
                payload["count"].as_u64().unwrap_or(0)
            ),
            recipient_key: claim.recipient_key.clone(),
            recipient_snapshot,
            created_at: claim.claim_started_at.clone(),
            payload: Some(payload),
        };
        match registry.dispatch(&request) {
            SinkOutcome::Success => {
                if store
                    .complete_recovery_batch_claim(&claim, Utc::now())
                    .map_err(|error| error.to_string())?
                {
                    report.recovery_delivered += 1;
                } else {
                    report.recovery_stale_claims += 1;
                }
            }
            SinkOutcome::Failure {
                classification,
                error_code,
                diagnostic,
            } => {
                let classification = match classification {
                    SinkFailureClass::Transient => DeliveryFailureClassification::Transient,
                    SinkFailureClass::Permanent => DeliveryFailureClassification::Permanent,
                };
                let result = store
                    .fail_recovery_batch_claim(
                        &claim,
                        Utc::now(),
                        classification,
                        &error_code,
                        &diagnostic,
                    )
                    .map_err(|error| error.to_string())?;
                if !result.accepted {
                    report.recovery_stale_claims += 1;
                } else if result.status.as_deref() == Some("failed") {
                    report.recovery_permanent_failed += 1;
                } else {
                    report.recovery_transient_failed += 1;
                }
            }
        }
    }

    let remaining_delivery_limit = limit.saturating_sub(report.recovery_claimed);
    let claims = store
        .claim_due_deliveries(now, remaining_delivery_limit, lease)
        .map_err(|error| error.to_string())?;
    report.reclaimed_expired = claims.reclaimed_expired;
    report.claimed = claims.claimed.len();

    for claim in claims.claimed {
        let snapshot: Value = match serde_json::from_str(&claim.recipient_snapshot_json) {
            Ok(snapshot) => snapshot,
            Err(_) => {
                let failed = store
                    .fail_delivery_claim(
                        &claim,
                        Utc::now(),
                        DeliveryFailureClassification::Permanent,
                        "invalid_recipient_snapshot",
                        "stored recipient snapshot is not valid JSON",
                    )
                    .map_err(|error| error.to_string())?;
                if failed.accepted {
                    report.permanent_failed += 1;
                } else {
                    report.stale_claims += 1;
                }
                continue;
            }
        };
        let mut dispatch_snapshot = snapshot;
        if claim.delivery_kind == "reminder"
            && let Some(object) = dispatch_snapshot.as_object_mut()
        {
            object.remove("fallback");
        }
        let request = SinkRequest {
            schema: "todoing.sink.v1".into(),
            project_id: store.project_id().as_str().to_owned(),
            delivery_id: claim.delivery_id.clone(),
            idempotency_key: claim.idempotency_key.clone(),
            attempt_number: claim.attempt_count,
            cycle_id: claim.cycle_id.clone(),
            kind: claim.delivery_kind.clone(),
            parent_delivery_id: claim.parent_delivery_id.clone(),
            failure_code: if claim.delivery_kind == "fallback_notice" {
                claim.failure_reason.clone()
            } else {
                None
            },
            alarm_id: claim.alarm_id.clone(),
            entity_id: claim.entity_id.clone(),
            occurrence_id: claim.occurrence_id.clone(),
            scheduled_at: claim.scheduled_at.clone(),
            timezone_id: claim.timezone_id.clone(),
            text: claim.text.clone(),
            recipient_key: claim.recipient_key.clone(),
            recipient_snapshot: dispatch_snapshot,
            created_at: claim.created_at.clone(),
            payload: None,
        };
        match registry.dispatch(&request) {
            SinkOutcome::Success => {
                if store
                    .complete_delivery_claim(&claim, Utc::now())
                    .map_err(|error| error.to_string())?
                {
                    report.delivered += 1;
                } else {
                    report.stale_claims += 1;
                }
            }
            SinkOutcome::Failure {
                classification,
                error_code,
                diagnostic,
            } => {
                let classification = match classification {
                    SinkFailureClass::Transient => DeliveryFailureClassification::Transient,
                    SinkFailureClass::Permanent => DeliveryFailureClassification::Permanent,
                };
                let result = store
                    .fail_delivery_claim(
                        &claim,
                        Utc::now(),
                        classification,
                        &error_code,
                        &diagnostic,
                    )
                    .map_err(|error| error.to_string())?;
                if !result.accepted {
                    report.stale_claims += 1;
                } else if result.status.as_deref() == Some("failed") {
                    report.permanent_failed += 1;
                } else {
                    report.transient_failed += 1;
                }
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use todoing::domain::ProjectId;

    #[test]
    fn plan_only_tick_persists_planned_deliveries_and_advances_watermark() {
        let root = tempdir().unwrap();
        let project_id = ProjectId::new("tick-test").unwrap();
        todoing::initialization::initialize(root.path(), Some(project_id.clone()), Some("UTC"))
            .unwrap();
        let store = Store::open(root.path(), Some(&project_id)).unwrap();

        let event_request = serde_json::json!({
            "api_version": 1,
            "request_id": "00000000-0000-4000-8000-000000000301",
            "project_id": "tick-test",
            "actor_id": "scheduler-test",
            "operation": "calendar.event.create",
            "args": {
                "event_id": "event-1",
                "title": "Event",
                "timezone_id": "UTC",
                "start_at": "2026-01-01T10:00:00Z",
                "end_at": "2026-01-01T11:00:00Z",
                "participants": []
            }
        });
        let (event_status, _) = todoing::api::handle(&event_request.to_string(), root.path());
        assert_eq!(event_status, 200);

        let alarm_request = serde_json::json!({
            "api_version": 1,
            "request_id": "00000000-0000-4000-8000-000000000302",
            "project_id": "tick-test",
            "actor_id": "scheduler-test",
            "operation": "alarm.create",
            "args": {
                "alarm_id": "alarm-1",
                "event_id": "event-1",
                "trigger_type": "absolute",
                "trigger_at": "2026-01-01T09:00:00Z",
                "enabled": true,
                "busy_policy": "deliver_anyway",
                "recipients": [{
                    "recipient_key": "recipient-1",
                    "recipient_snapshot": {"sink_id": "local"}
                }]
            }
        });
        let (alarm_status, _) = todoing::api::handle(&alarm_request.to_string(), root.path());
        assert_eq!(alarm_status, 200);

        let now = DateTime::parse_from_rfc3339("2026-01-01T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let report = run_tick(
            &store,
            root.path(),
            now,
            10,
            Duration::from_secs(120),
            Duration::from_secs(600),
            true,
        )
        .unwrap();
        assert_eq!(report.planned_created, 1);
        assert!(report.watermark_advanced);
        assert_eq!(report.claimed, 0);
    }

    #[test]
    fn repeated_and_concurrent_ticks_create_only_one_recovery_summary() {
        use std::sync::{Arc, Barrier};

        let root = tempdir().unwrap();
        let project_id = ProjectId::new("tick-recovery-test").unwrap();
        todoing::initialization::initialize(root.path(), Some(project_id.clone()), Some("UTC"))
            .unwrap();
        let store = Store::open(root.path(), Some(&project_id)).unwrap();

        let event_request = serde_json::json!({
            "api_version": 1,
            "request_id": "00000000-0000-4000-8000-000000000303",
            "project_id": "tick-recovery-test",
            "actor_id": "scheduler-test",
            "operation": "calendar.event.create",
            "args": {
                "event_id": "event-1",
                "title": "Event",
                "timezone_id": "UTC",
                "start_at": "2026-01-01T12:00:00Z",
                "end_at": "2026-01-01T13:00:00Z",
                "participants": []
            }
        });
        let (event_status, _) = todoing::api::handle(&event_request.to_string(), root.path());
        assert_eq!(event_status, 200);
        let alarm_request = serde_json::json!({
            "api_version": 1,
            "request_id": "00000000-0000-4000-8000-000000000304",
            "project_id": "tick-recovery-test",
            "actor_id": "scheduler-test",
            "operation": "alarm.create",
            "args": {
                "alarm_id": "alarm-1",
                "event_id": "event-1",
                "trigger_type": "absolute",
                "trigger_at": "2026-01-01T10:30:00Z",
                "enabled": true,
                "busy_policy": "deliver_anyway",
                "recipients": [{
                    "recipient_key": "recipient-1",
                    "recipient_snapshot": {"sink_id": "local"}
                }]
            }
        });
        let (alarm_status, _) = todoing::api::handle(&alarm_request.to_string(), root.path());
        assert_eq!(alarm_status, 200);

        let first_time = DateTime::parse_from_rfc3339("2026-01-01T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let first = run_tick(
            &store,
            root.path(),
            first_time,
            10,
            Duration::from_secs(120),
            Duration::from_secs(600),
            true,
        )
        .unwrap();
        assert_eq!(first.planned_created, 1);

        let recovery_time = DateTime::parse_from_rfc3339("2026-01-01T11:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let barrier = Arc::new(Barrier::new(3));
        let root_path = root.path().to_path_buf();
        let mut handles = Vec::new();
        for _ in 0..2 {
            let store = store.clone();
            let barrier = Arc::clone(&barrier);
            let root_path = root_path.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                run_tick(
                    &store,
                    &root_path,
                    recovery_time,
                    10,
                    Duration::from_secs(120),
                    Duration::from_secs(600),
                    true,
                )
                .unwrap()
            }));
        }
        barrier.wait();
        let reports = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>();
        let pending_summaries = store
            .claim_recovery_batches(recovery_time, 10, Duration::from_secs(60))
            .unwrap();
        assert_eq!(pending_summaries.claimed.len(), 1);
        let summary: Value =
            serde_json::from_str(&pending_summaries.claimed[0].summary_json).unwrap();
        assert_eq!(summary["count"], 1);
        assert_eq!(
            reports
                .iter()
                .map(|r| r.recovery_summaries_created)
                .sum::<usize>(),
            1
        );

        let repeated = run_tick(
            &store,
            root.path(),
            recovery_time,
            10,
            Duration::from_secs(120),
            Duration::from_secs(600),
            true,
        )
        .unwrap();
        assert_eq!(repeated.recovery_summaries_created, 0);
        assert_eq!(repeated.missed_recovered, 0);
    }

    #[test]
    fn tick_materializes_unbounded_recurrence_before_planning_deliveries() {
        let root = tempdir().unwrap();
        let project_id = ProjectId::new("tick-recurrence-test").unwrap();
        todoing::initialization::initialize(root.path(), Some(project_id.clone()), Some("UTC"))
            .unwrap();
        let store = Store::open(root.path(), Some(&project_id)).unwrap();
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO calendar_events(event_id,title,timezone_id,start_at,end_at,status,created_at,updated_at)
             VALUES ('event-recurring','Daily event','UTC','2026-01-02T10:00:00Z','2026-01-02T11:00:00Z','active','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection
            .execute(
                "INSERT INTO recurrence_series(
                    series_id,event_id,recurrence_rule,timezone_id,dtstart,occurrence_count,until_at,
                    created_at,updated_at,all_day,duration_seconds,duration_days,
                    monthly_missing_day_policy,leap_day_policy,segment_active
                 ) VALUES (
                    'series-daily','event-recurring','DAILY','UTC','2026-01-02T10:00:00',
                    NULL,NULL,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z',
                    0,3600,NULL,'skip','february_28',1
                 )",
                [],
            )
            .unwrap();
        drop(connection);

        let now = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let report = run_tick(
            &store,
            root.path(),
            now,
            10,
            Duration::from_secs(120),
            Duration::from_secs(600),
            true,
        )
        .unwrap();

        assert_eq!(report.recurrence_series_processed, 1);
        assert!(report.recurrence_occurrences_materialized >= 360);
        let count: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM occurrences WHERE series_id='series-daily'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count as usize, report.recurrence_occurrences_materialized);
        assert!(report.recurrence_expansion_needs_input.is_empty());
    }
}
