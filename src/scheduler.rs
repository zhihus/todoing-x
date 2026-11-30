use crate::sink::{SinkFailureClass, SinkOutcome, SinkRegistry, SinkRequest};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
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
    pub reclaimed_expired: usize,
    pub claimed: usize,
    pub delivered: usize,
    pub transient_failed: usize,
    pub permanent_failed: usize,
    pub stale_claims: usize,
    pub dispatch_deferred_no_sink_config: bool,
}

pub fn run_tick(
    store: &Store,
    project_root: &Path,
    now: DateTime<Utc>,
    limit: usize,
    lease: Duration,
    plan_only: bool,
) -> Result<TickReport, String> {
    if limit == 0 || lease < Duration::from_secs(10) || lease > Duration::from_secs(600) {
        return Err(
            "tick limit must be positive and lease must be between 10 and 600 seconds".into(),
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
    let planned = store
        .plan_alarm_deliveries(now, &timezone_id)
        .map_err(|error| error.to_string())?;
    let watermark_advanced = store
        .commit_scheduler_tick(window.window_start, now)
        .map_err(|error| error.to_string())?;

    let mut report = TickReport {
        first_run: window.first_run,
        window_start: Some(window.window_start.to_rfc3339()),
        window_end: Some(window.window_end.to_rfc3339()),
        planned_created: planned.created,
        planned_rescheduled: planned.rescheduled,
        planned_cancelled: planned.cancelled,
        watermark_advanced,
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
    let claims = store
        .claim_due_deliveries(now, limit, lease)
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
        let request = SinkRequest {
            protocol_version: 1,
            delivery_id: claim.delivery_id.clone(),
            idempotency_key: claim.idempotency_key.clone(),
            alarm_id: claim.alarm_id.clone(),
            occurrence_id: claim.occurrence_id.clone(),
            recipient_key: claim.recipient_key.clone(),
            scheduled_at: claim.scheduled_at.clone(),
            recipient_snapshot: snapshot,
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
                } else if result.status.as_deref() == Some("dead_letter") {
                    report.transient_failed += 1;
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
        let store = Store::initialize(root.path(), ProjectId::new("tick-test").unwrap()).unwrap();
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO calendar_events(event_id,title,timezone_id,start_at,end_at,status,created_at,updated_at)
             VALUES ('event-1','Event','UTC','2026-01-01T10:00:00Z','2026-01-01T11:00:00Z','active','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,enabled,busy_policy,created_at,updated_at)
             VALUES ('alarm-1','event-1','absolute','2026-01-01T09:00:00Z',1,'deliver','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
             VALUES ('alarm-1','recipient-1',?1,'2026-01-01T00:00:00Z')",
            ["{\"sink_id\":\"local\"}"],
        ).unwrap();
        drop(connection);

        let now = DateTime::parse_from_rfc3339("2026-01-01T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let report =
            run_tick(&store, root.path(), now, 10, Duration::from_secs(120), true).unwrap();
        assert_eq!(report.planned_created, 1);
        assert!(report.watermark_advanced);
        assert_eq!(report.claimed, 0);
        let pending: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM deliveries WHERE status='pending'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, 1);
    }
}
