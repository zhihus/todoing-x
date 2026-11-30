use super::{Store, StoreError};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{TransactionBehavior, params};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecoveryBatch {
    pub batch_id: String,
    pub recipient_key: String,
    pub recipient_snapshot_json: String,
    pub idempotency_key: String,
    pub summary_json: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecoveryCommitResult {
    pub watermark_advanced: bool,
    pub missed: usize,
    pub batches: Vec<RecoveryBatch>,
}

impl Store {
    /// Atomically audits missed deliveries, creates deterministic recipient summaries,
    /// and advances the scheduler watermark. A stale concurrent tick commits nothing.
    pub fn commit_scheduler_tick_with_recovery(
        &self,
        expected_window_start: DateTime<Utc>,
        completed_at: DateTime<Utc>,
        recovery_threshold: std::time::Duration,
    ) -> Result<RecoveryCommitResult, StoreError> {
        let start = expected_window_start.to_rfc3339_opts(SecondsFormat::Micros, true);
        let end = completed_at.to_rfc3339_opts(SecondsFormat::Micros, true);
        if completed_at < expected_window_start {
            return Err(StoreError::InvalidConfig(
                "scheduler watermark cannot move backwards".into(),
            ));
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<String> = transaction.query_row(
            "SELECT COALESCE(last_successful_tick_at, initialized_at) FROM scheduler_state WHERE singleton_id=1",
            [], |row| row.get(0),
        )?;
        if current.as_deref() != Some(start.as_str()) {
            return Ok(RecoveryCommitResult {
                watermark_advanced: false,
                missed: 0,
                batches: Vec::new(),
            });
        }

        let downtime = completed_at
            .signed_duration_since(expected_window_start)
            .to_std()
            .map(|elapsed| elapsed > recovery_threshold)
            .unwrap_or(false);
        let rows = if downtime {
            let mut statement = transaction.prepare(
                "SELECT d.delivery_id,d.recipient_key,d.recipient_snapshot_json,d.scheduled_at
                 FROM deliveries d
                 WHERE d.status='pending' AND d.delivery_kind='reminder'
                   AND julianday(d.scheduled_at)>julianday(?1)
                   AND julianday(d.scheduled_at)<=julianday(?2)
                 ORDER BY d.recipient_key,julianday(d.scheduled_at),d.delivery_id",
            )?;
            let mapped = statement.query_map(params![start, end], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            mapped.collect::<Result<Vec<_>, _>>()?
        } else {
            Vec::new()
        };

        let mut grouped: BTreeMap<String, (String, Vec<(String, String)>)> = BTreeMap::new();
        for (delivery_id, recipient_key, snapshot, scheduled_at) in &rows {
            let entry = grouped
                .entry(recipient_key.clone())
                .or_insert_with(|| (snapshot.clone(), Vec::new()));
            // Rows are ordered by scheduled time; use the latest immutable recipient snapshot.
            entry.0 = snapshot.clone();
            entry.1.push((delivery_id.clone(), scheduled_at.clone()));
        }
        let mut batches = Vec::new();
        for (recipient_key, (snapshot, missed)) in &grouped {
            let identity = format!(
                "{}|{}|{}|{}",
                self.project_id().as_str(),
                start,
                end,
                recipient_key,
            );
            let digest = hex::encode(Sha256::digest(identity.as_bytes()));
            let batch_id = format!("r-{}", digest);
            let idempotency_key = format!("todoing:recovery:v1:{}", digest);
            let delivery_ids: Vec<String> = missed.iter().map(|item| item.0.clone()).collect();
            let summary = json!({
                "count": missed.len(),
                "reasons": {"machine_unavailable": missed.len()},
                "delivery_ids": delivery_ids,
                "window_start": start,
                "window_end": end
            });
            let summary_json = serde_json::to_string(&summary).map_err(|error| {
                StoreError::InvalidMetadata(format!("recovery_summary: {error}"))
            })?;
            transaction.execute(
                "INSERT OR IGNORE INTO recovery_batches(
                    batch_id,recipient_key,window_start,window_end,summary_json,idempotency_key,
                    status,created_at,updated_at,recipient_snapshot_json,attempt_count
                 ) VALUES (?1,?2,?3,?4,?5,?6,'pending',?7,?7,?8,0)",
                params![
                    batch_id,
                    recipient_key,
                    start,
                    end,
                    summary_json,
                    idempotency_key,
                    end,
                    snapshot
                ],
            )?;
            batches.push(RecoveryBatch {
                batch_id,
                recipient_key: recipient_key.clone(),
                recipient_snapshot_json: snapshot.clone(),
                idempotency_key,
                summary_json,
            });
        }
        for (delivery_id, recipient_key, snapshot, scheduled_at) in &rows {
            transaction.execute(
                "INSERT OR IGNORE INTO recovery_missed_deliveries(
                    delivery_id,recipient_key,recipient_snapshot_json,scheduled_at,window_start,window_end,reason_code,recorded_at
                 ) VALUES (?1,?2,?3,?4,?5,?6,'machine_unavailable',?7)",
                params![delivery_id, recipient_key, snapshot, scheduled_at, start, end, end],
            )?;
            transaction.execute(
                "UPDATE deliveries SET status='cancelled',missed_at=?1,missed_reason='machine_unavailable',
                    failure_reason='recovered_in_summary',updated_at=?1
                 WHERE delivery_id=?2 AND status='pending' AND delivery_kind='reminder'",
                params![end, delivery_id],
            )?;
        }
        let changed = transaction.execute(
            "UPDATE scheduler_state SET last_successful_tick_at=?1,updated_at=?1
             WHERE singleton_id=1 AND COALESCE(last_successful_tick_at,initialized_at)=?2
               AND initialized_at<=?1",
            params![end, start],
        )?;
        if changed != 1 {
            return Ok(RecoveryCommitResult {
                watermark_advanced: false,
                missed: 0,
                batches: Vec::new(),
            });
        }
        transaction.commit()?;
        Ok(RecoveryCommitResult {
            watermark_advanced: true,
            missed: rows.len(),
            batches,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{domain::ProjectId, storage::Store};
    use serde_json::Value;
    use tempfile::tempdir;

    fn instant(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn store() -> Store {
        let root = tempdir().unwrap();
        let path = root.keep();
        Store::initialize(&path, ProjectId::new("recovery-test").unwrap()).unwrap()
    }

    #[test]
    fn recovery_window_is_half_open_and_summary_is_aggregated_per_recipient() {
        let store = store();
        let start = instant("2026-01-01T10:00:00Z");
        let end = instant("2026-01-01T11:00:00Z");
        store.prepare_scheduler_tick(start).unwrap();
        store.commit_scheduler_tick(start, start).unwrap();
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO calendar_events(event_id,title,description,start_at,end_at,timezone_id,status,created_at,updated_at)
             VALUES ('e','E','','2026-01-01T12:00:00Z','2026-01-01T13:00:00Z','UTC','active',?1,?1)",
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,enabled,busy_policy,created_at,updated_at)
             VALUES ('a1','e','absolute','2026-01-01T10:30:00Z',1,'deliver',?1,?1),
                    ('a2','e','absolute','2026-01-01T11:00:00Z',1,'deliver',?1,?1),
                    ('a3','e','absolute','2026-01-01T10:00:00Z',1,'deliver',?1,?1),
                    ('a4','e','absolute','2026-01-01T10:45:00Z',1,'deliver',?1,?1)",
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
             VALUES ('a1','r1','{"sink_id":"local"}',?1),
                    ('a2','r1','{"sink_id":"local-new"}',?1),
                    ('a3','r1','{"sink_id":"local"}',?1),
                    ('a4','r2','{"sink_id":"local"}',?1)"#,
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at)
             VALUES ('d1','a1','r1','{"sink_id":"local"}','k1','pending','2026-01-01T10:30:00Z','c1',0,?1,?1),
                    ('d2','a2','r1','{"sink_id":"local-new"}','k2','pending','2026-01-01T11:00:00Z','c2',0,?1,?1),
                    ('d3','a3','r1','{"sink_id":"local"}','k3','pending','2026-01-01T10:00:00Z','c3',0,?1,?1),
                    ('d4','a4','r2','{"sink_id":"local"}','k4','pending','2026-01-01T10:45:00Z','c4',0,?1,?1)"#,
            [start.to_rfc3339()],
        ).unwrap();
        drop(connection);

        let result = store
            .commit_scheduler_tick_with_recovery(start, end, std::time::Duration::from_secs(600))
            .unwrap();
        assert!(result.watermark_advanced);
        assert_eq!(result.missed, 3);
        assert_eq!(result.batches.len(), 2);
        let summaries = result
            .batches
            .iter()
            .map(|batch| {
                let summary: Value = serde_json::from_str(&batch.summary_json).unwrap();
                (
                    batch.recipient_key.as_str(),
                    summary["count"].as_u64().unwrap(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(summaries.get("r1"), Some(&2));
        assert_eq!(summaries.get("r2"), Some(&1));
        let r1_batch = result
            .batches
            .iter()
            .find(|batch| batch.recipient_key == "r1")
            .unwrap();
        assert_eq!(
            r1_batch.recipient_snapshot_json,
            r#"{"sink_id":"local-new"}"#
        );
        let connection = store.connection().unwrap();
        let audited: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM recovery_missed_deliveries",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(audited, 3);
        let statuses: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM deliveries WHERE status='cancelled' AND missed_at IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(statuses, 3);
    }

    #[test]
    fn normal_tick_delay_does_not_create_recovery_summary_or_cancel_pending_delivery() {
        let store = store();
        let start = instant("2026-01-01T10:00:00Z");
        store.prepare_scheduler_tick(start).unwrap();
        store.commit_scheduler_tick(start, start).unwrap();
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO calendar_events(event_id,title,description,start_at,end_at,timezone_id,status,created_at,updated_at)
             VALUES ('e','E','','2026-01-01T12:00:00Z','2026-01-01T13:00:00Z','UTC','active',?1,?1)",
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,enabled,busy_policy,created_at,updated_at)
             VALUES ('a','e','absolute','2026-01-01T10:02:00Z',1,'deliver',?1,?1)",
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
             VALUES ('a','r1','{"sink_id":"local"}',?1)"#,
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at)
             VALUES ('d1','a','r1','{"sink_id":"local"}','k1','pending','2026-01-01T10:02:00Z','c1',0,?1,?1)"#,
            [start.to_rfc3339()],
        ).unwrap();
        drop(connection);

        let result = store
            .commit_scheduler_tick_with_recovery(
                start,
                instant("2026-01-01T10:05:00Z"),
                std::time::Duration::from_secs(600),
            )
            .unwrap();
        assert!(result.watermark_advanced);
        assert_eq!(result.missed, 0);
        assert!(result.batches.is_empty());
        let connection = store.connection().unwrap();
        let status: String = connection
            .query_row(
                "SELECT status FROM deliveries WHERE delivery_id='d1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "pending");
    }

    #[test]
    fn recovery_audit_failure_rolls_back_summary_and_watermark_atomically() {
        let store = store();
        let start = instant("2026-01-01T10:00:00Z");
        store.prepare_scheduler_tick(start).unwrap();
        store.commit_scheduler_tick(start, start).unwrap();
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO calendar_events(event_id,title,description,start_at,end_at,timezone_id,status,created_at,updated_at)
             VALUES ('e','E','','2026-01-01T12:00:00Z','2026-01-01T13:00:00Z','UTC','active',?1,?1)",
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,enabled,busy_policy,created_at,updated_at)
             VALUES ('a','e','absolute','2026-01-01T10:30:00Z',1,'deliver',?1,?1)",
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
             VALUES ('a','r1','{"sink_id":"local"}',?1)"#,
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at)
             VALUES ('d1','a','r1','{"sink_id":"local"}','k1','pending','2026-01-01T10:30:00Z','c1',0,?1,?1)"#,
            [start.to_rfc3339()],
        ).unwrap();
        connection
            .execute_batch(
                "CREATE TRIGGER reject_recovery_audit
             BEFORE INSERT ON recovery_missed_deliveries
             BEGIN SELECT RAISE(ABORT, 'injected recovery audit failure'); END;",
            )
            .unwrap();
        drop(connection);

        let result = store.commit_scheduler_tick_with_recovery(
            start,
            instant("2026-01-01T11:00:00Z"),
            std::time::Duration::from_secs(600),
        );
        assert!(result.is_err());
        let connection = store.connection().unwrap();
        let watermark: Option<String> = connection
            .query_row(
                "SELECT last_successful_tick_at FROM scheduler_state WHERE singleton_id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(watermark.as_deref(), Some("2026-01-01T10:00:00.000000Z"));
        let batches: i64 = connection
            .query_row("SELECT COUNT(*) FROM recovery_batches", [], |row| {
                row.get(0)
            })
            .unwrap();
        let audited: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM recovery_missed_deliveries",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let status: String = connection
            .query_row(
                "SELECT status FROM deliveries WHERE delivery_id='d1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(batches, 0);
        assert_eq!(audited, 0);
        assert_eq!(status, "pending");
    }

    #[test]
    fn repeated_or_stale_tick_cannot_create_duplicate_summary_or_advance_watermark() {
        let store = store();
        let start = instant("2026-01-01T10:00:00Z");
        store.prepare_scheduler_tick(start).unwrap();
        store.commit_scheduler_tick(start, start).unwrap();

        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO calendar_events(event_id,title,description,start_at,end_at,timezone_id,status,created_at,updated_at)
             VALUES ('e','E','','2026-01-01T12:00:00Z','2026-01-01T13:00:00Z','UTC','active',?1,?1)",
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,enabled,busy_policy,created_at,updated_at)
             VALUES ('a','e','absolute','2026-01-01T10:30:00Z',1,'deliver',?1,?1)",
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
             VALUES ('a','r1','{"sink_id":"local"}',?1)"#,
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at)
             VALUES ('d1','a','r1','{"sink_id":"local"}','k1','pending','2026-01-01T10:30:00Z','c1',0,?1,?1)"#,
            [start.to_rfc3339()],
        ).unwrap();
        drop(connection);

        let end = instant("2026-01-01T11:00:00Z");
        let first = store
            .commit_scheduler_tick_with_recovery(start, end, std::time::Duration::from_secs(600))
            .unwrap();
        assert!(first.watermark_advanced);
        assert_eq!(first.missed, 1);
        assert_eq!(first.batches.len(), 1);
        let retry = store
            .commit_scheduler_tick_with_recovery(start, end, std::time::Duration::from_secs(600))
            .unwrap();
        assert!(!retry.watermark_advanced);
        assert!(retry.batches.is_empty());
        let count: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM recovery_batches", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 1);
    }
}
