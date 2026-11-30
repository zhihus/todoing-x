use super::{DeliveryFailureClassification, DeliveryFailureResult, Store, StoreError};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{TransactionBehavior, params};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Duration};

const MAX_RECOVERY_ATTEMPTS: i64 = 10;
const RECOVERY_RETRY_BACKOFF_MINUTES: [i64; 9] = [1, 5, 15, 30, 60, 120, 240, 480, 960];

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecoveryBatchClaim {
    pub batch_id: String,
    pub recipient_key: String,
    pub recipient_snapshot_json: String,
    pub idempotency_key: String,
    pub summary_json: String,
    pub window_end: String,
    pub attempt_count: u32,
    pub claim_token: String,
    pub claim_generation: u64,
    pub claim_started_at: String,
    pub claim_expires_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecoveryClaimResult {
    pub claimed: Vec<RecoveryBatchClaim>,
    pub reclaimed_expired: usize,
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
        let mut missed = 0usize;
        let mut batches = Vec::new();
        if downtime {
            // Aggregate in SQLite instead of materializing every missed delivery in memory.
            // The immutable per-delivery details remain in recovery_missed_deliveries.
            let groups = {
                let mut statement = transaction.prepare(
                    "SELECT d.recipient_key,
                            (SELECT latest.recipient_snapshot_json
                             FROM deliveries latest
                             WHERE latest.status='pending' AND latest.delivery_kind='reminder'
                               AND latest.attempt_count=0 AND latest.recipient_key=d.recipient_key
                               AND julianday(latest.scheduled_at)>julianday(?1)
                               AND julianday(latest.scheduled_at)<=julianday(?2)
                             ORDER BY julianday(latest.scheduled_at) DESC,latest.delivery_id DESC
                             LIMIT 1),
                            COUNT(*)
                     FROM deliveries d
                     WHERE d.status='pending' AND d.delivery_kind='reminder' AND d.attempt_count=0
                       AND julianday(d.scheduled_at)>julianday(?1)
                       AND julianday(d.scheduled_at)<=julianday(?2)
                     GROUP BY d.recipient_key
                     ORDER BY d.recipient_key",
                )?;
                let rows = statement.query_map(params![start, end], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })?;
                rows.collect::<Result<Vec<_>, _>>()?
            };

            for (recipient_key, snapshot, count) in groups {
                let count = usize::try_from(count)
                    .map_err(|_| StoreError::InvalidMetadata("recovery_missed.count".into()))?;
                missed = missed.checked_add(count).ok_or_else(|| {
                    StoreError::InvalidMetadata("recovery_missed.count_overflow".into())
                })?;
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
                // Keep the outbound payload bounded even for very large outage windows.
                // Full per-delivery detail is available in the durable audit table.
                let summary = json!({
                    "count": count,
                    "reasons": {"machine_unavailable": count},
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
                    recipient_key,
                    recipient_snapshot_json: snapshot,
                    idempotency_key,
                    summary_json,
                });
            }

            transaction.execute(
                "INSERT OR IGNORE INTO recovery_missed_deliveries(
                    delivery_id,recipient_key,recipient_snapshot_json,scheduled_at,
                    window_start,window_end,reason_code,recorded_at
                 )
                 SELECT delivery_id,recipient_key,recipient_snapshot_json,scheduled_at,
                        ?1,?2,'machine_unavailable',?2
                 FROM deliveries
                 WHERE status='pending' AND delivery_kind='reminder' AND attempt_count=0
                   AND julianday(scheduled_at)>julianday(?1)
                   AND julianday(scheduled_at)<=julianday(?2)",
                params![start, end],
            )?;
            transaction.execute(
                "UPDATE deliveries
                 SET status='cancelled',missed_at=?1,missed_reason='machine_unavailable',
                     failure_reason='recovered_in_summary',updated_at=?1
                 WHERE status='pending' AND delivery_kind='reminder' AND attempt_count=0
                   AND julianday(scheduled_at)>julianday(?2)
                   AND julianday(scheduled_at)<=julianday(?1)",
                params![end, start],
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
            missed,
            batches,
        })
    }

    /// Claims pending recovery summaries with a durable lease and fencing generation.
    /// Expired leases are recorded as failed attempts and become retryable with backoff.
    pub fn claim_recovery_batches(
        &self,
        now: DateTime<Utc>,
        limit: usize,
        lease: Duration,
    ) -> Result<RecoveryClaimResult, StoreError> {
        if limit == 0 || lease.is_zero() {
            return Ok(RecoveryClaimResult {
                claimed: Vec::new(),
                reclaimed_expired: 0,
            });
        }
        let now_text = now.to_rfc3339_opts(SecondsFormat::Micros, true);
        let expires_at = now
            + chrono::Duration::from_std(lease).map_err(|error| {
                StoreError::InvalidConfig(format!("invalid recovery lease: {error}"))
            })?;
        let expires_text = expires_at.to_rfc3339_opts(SecondsFormat::Micros, true);
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let expired = {
            let mut statement = transaction.prepare(
                "SELECT batch_id,attempt_count,claim_generation
                 FROM recovery_batches
                 WHERE status='sending'
                   AND (claim_expires_at IS NULL OR claim_expires_at<=?1)
                 ORDER BY batch_id",
            )?;
            let rows = statement.query_map(params![now_text], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (batch_id, attempt_count, generation) in &expired {
            transaction.execute(
                "UPDATE recovery_batch_attempts
                 SET completed_at=?1,outcome='transient_failure',error_code='claim_expired',
                     diagnostic='recovery claim lease expired before a result was recorded'
                 WHERE batch_id=?2 AND attempt_number=?3 AND outcome IS NULL",
                params![now_text, batch_id, attempt_count],
            )?;
            let retry_at = recovery_retry_at(*attempt_count, now);
            let status = if *attempt_count >= MAX_RECOVERY_ATTEMPTS {
                "failed"
            } else {
                "pending"
            };
            transaction.execute(
                "UPDATE recovery_batches
                 SET status=?1,updated_at=?2,claim_token=NULL,claim_expires_at=NULL
                 WHERE batch_id=?3 AND status='sending' AND claim_generation=?4",
                params![
                    status,
                    retry_at.unwrap_or_else(|| now_text.clone()),
                    batch_id,
                    generation
                ],
            )?;
        }
        let reclaimed_expired = expired.len();

        let ids = {
            let mut statement = transaction.prepare(
                "SELECT batch_id FROM recovery_batches
                 WHERE status='pending' AND attempt_count<?1 AND julianday(updated_at)<=julianday(?2)
                 ORDER BY julianday(window_end),batch_id LIMIT ?3",
            )?;
            let rows = statement.query_map(
                params![
                    MAX_RECOVERY_ATTEMPTS,
                    now_text,
                    i64::try_from(limit).unwrap_or(i64::MAX)
                ],
                |row| row.get::<_, String>(0),
            )?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        let mut claimed = Vec::with_capacity(ids.len());
        for batch_id in ids {
            let token = recovery_claim_token()?;
            let changed = transaction.execute(
                "UPDATE recovery_batches
                 SET status='sending',claim_token=?1,claim_expires_at=?2,
                     claim_generation=claim_generation+1,attempt_count=attempt_count+1,updated_at=?3
                 WHERE batch_id=?4 AND status='pending' AND attempt_count<?5
                   AND julianday(updated_at)<=julianday(?3)",
                params![
                    token,
                    expires_text,
                    now_text,
                    batch_id,
                    MAX_RECOVERY_ATTEMPTS
                ],
            )?;
            if changed != 1 {
                continue;
            }
            let row = transaction.query_row(
                "SELECT batch_id,recipient_key,recipient_snapshot_json,idempotency_key,
                        summary_json,window_end,attempt_count,claim_generation
                 FROM recovery_batches WHERE batch_id=?1 AND claim_token=?2",
                params![batch_id, token],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, i64>(7)?,
                    ))
                },
            )?;
            transaction.execute(
                "INSERT INTO recovery_batch_attempts(batch_id,attempt_number,started_at)
                 VALUES (?1,?2,?3)",
                params![row.0, row.6, now_text],
            )?;
            claimed.push(RecoveryBatchClaim {
                batch_id: row.0,
                recipient_key: row.1,
                recipient_snapshot_json: row.2,
                idempotency_key: row.3,
                summary_json: row.4,
                window_end: row.5,
                attempt_count: u32::try_from(row.6).map_err(|_| {
                    StoreError::InvalidMetadata("recovery_batches.attempt_count".into())
                })?,
                claim_token: token,
                claim_generation: u64::try_from(row.7).map_err(|_| {
                    StoreError::InvalidMetadata("recovery_batches.claim_generation".into())
                })?,
                claim_started_at: now_text.clone(),
                claim_expires_at: expires_text.clone(),
            });
        }
        transaction.commit()?;
        Ok(RecoveryClaimResult {
            claimed,
            reclaimed_expired,
        })
    }

    /// Completes a recovery summary only if the lease and fencing generation are current.
    pub fn complete_recovery_batch_claim(
        &self,
        claim: &RecoveryBatchClaim,
        completed_at: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let timestamp = completed_at.to_rfc3339_opts(SecondsFormat::Micros, true);
        let generation = i64::try_from(claim.claim_generation)
            .map_err(|_| StoreError::InvalidMetadata("recovery_batches.claim_generation".into()))?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = transaction.execute(
            "UPDATE recovery_batches
             SET status='delivered',updated_at=?1,claim_token=NULL,claim_expires_at=NULL
             WHERE batch_id=?2 AND status='sending' AND claim_token=?3
               AND claim_generation=?4 AND claim_expires_at>?1",
            params![timestamp, claim.batch_id, claim.claim_token, generation],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        let attempt_changed = transaction.execute(
            "UPDATE recovery_batch_attempts
             SET completed_at=?1,outcome='success'
             WHERE batch_id=?2 AND attempt_number=?3 AND outcome IS NULL",
            params![timestamp, claim.batch_id, claim.attempt_count],
        )?;
        if attempt_changed != 1 {
            return Err(StoreError::InvalidMetadata(
                "recovery_batch_attempts.current_attempt".into(),
            ));
        }
        transaction.commit()?;
        Ok(true)
    }

    /// Records a summary dispatch failure. Transient errors retain the same batch/idempotency
    /// identity and use bounded exponential backoff; permanent errors become terminal.
    pub fn fail_recovery_batch_claim(
        &self,
        claim: &RecoveryBatchClaim,
        failed_at: DateTime<Utc>,
        classification: DeliveryFailureClassification,
        error_code: &str,
        diagnostic: &str,
    ) -> Result<DeliveryFailureResult, StoreError> {
        if error_code.trim().is_empty()
            || error_code.len() > 128
            || diagnostic.len() > 2048
            || claim.attempt_count == 0
            || i64::from(claim.attempt_count) > MAX_RECOVERY_ATTEMPTS
        {
            return Err(StoreError::InvalidConfig(
                "invalid recovery failure metadata".into(),
            ));
        }
        let timestamp = failed_at.to_rfc3339_opts(SecondsFormat::Micros, true);
        let (status, next_attempt_at, outcome) = match classification {
            DeliveryFailureClassification::Permanent => ("failed", None, "permanent_failure"),
            DeliveryFailureClassification::Transient => {
                let retry_at = recovery_retry_at(i64::from(claim.attempt_count), failed_at);
                match retry_at {
                    Some(retry_at) => ("pending", Some(retry_at), "transient_failure"),
                    None => ("failed", None, "transient_failure"),
                }
            }
        };
        let generation = i64::try_from(claim.claim_generation)
            .map_err(|_| StoreError::InvalidMetadata("recovery_batches.claim_generation".into()))?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = transaction.execute(
            "UPDATE recovery_batches
             SET status=?1,updated_at=?2,claim_token=NULL,claim_expires_at=NULL
             WHERE batch_id=?3 AND status='sending' AND claim_token=?4
               AND claim_generation=?5 AND claim_expires_at>?6",
            params![
                status,
                next_attempt_at.as_deref().unwrap_or(&timestamp),
                claim.batch_id,
                claim.claim_token,
                generation,
                timestamp
            ],
        )?;
        if changed == 0 {
            return Ok(DeliveryFailureResult {
                accepted: false,
                status: None,
                next_attempt_at: None,
            });
        }
        let attempt_changed = transaction.execute(
            "UPDATE recovery_batch_attempts
             SET completed_at=?1,outcome=?2,error_code=?3,diagnostic=?4
             WHERE batch_id=?5 AND attempt_number=?6 AND outcome IS NULL",
            params![
                timestamp,
                outcome,
                error_code,
                diagnostic,
                claim.batch_id,
                claim.attempt_count
            ],
        )?;
        if attempt_changed != 1 {
            return Err(StoreError::InvalidMetadata(
                "recovery_batch_attempts.current_attempt".into(),
            ));
        }
        transaction.commit()?;
        Ok(DeliveryFailureResult {
            accepted: true,
            status: Some(status.into()),
            next_attempt_at,
        })
    }
}

fn recovery_retry_at(attempt_count: i64, failed_at: DateTime<Utc>) -> Option<String> {
    let delay = RECOVERY_RETRY_BACKOFF_MINUTES.get(usize::try_from(attempt_count - 1).ok()?)?;
    Some(
        (failed_at + chrono::Duration::minutes(*delay))
            .to_rfc3339_opts(SecondsFormat::Micros, true),
    )
}

fn recovery_claim_token() -> Result<String, StoreError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| {
        StoreError::InvalidConfig(format!("cannot create recovery claim token: {error}"))
    })?;
    Ok(hex::encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{domain::ProjectId, storage::Store};
    use serde_json::Value;
    use std::collections::BTreeMap;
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
    fn recovery_claims_are_fenced_and_retry_with_stable_identity() {
        let store = store();
        let start = instant("2026-01-01T10:00:00Z");
        let end = instant("2026-01-01T11:00:00Z");
        store.prepare_scheduler_tick(start).unwrap();
        store.commit_scheduler_tick(start, start).unwrap();
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO recovery_batches(batch_id,recipient_key,window_start,window_end,summary_json,idempotency_key,status,created_at,updated_at,recipient_snapshot_json,attempt_count)
             VALUES ('batch-1','recipient-1',?1,?2,'{\"count\":2}','stable-key','pending',?2,?2,'{\"sink_id\":\"local\"}',0)",
            rusqlite::params![start.to_rfc3339(), end.to_rfc3339()],
        ).unwrap();
        drop(connection);

        let first = store
            .claim_recovery_batches(end, 10, Duration::from_secs(30))
            .unwrap();
        assert_eq!(first.claimed.len(), 1);
        let first_claim = first.claimed[0].clone();
        assert_eq!(first_claim.idempotency_key, "stable-key");
        assert!(
            !store
                .complete_recovery_batch_claim(&first_claim, end + chrono::Duration::seconds(31))
                .unwrap()
        );

        let reclaimed = store
            .claim_recovery_batches(
                end + chrono::Duration::seconds(91),
                10,
                Duration::from_secs(30),
            )
            .unwrap();
        assert_eq!(reclaimed.reclaimed_expired, 1);
        assert!(reclaimed.claimed.is_empty());

        let retried = store
            .claim_recovery_batches(
                end + chrono::Duration::seconds(152),
                10,
                Duration::from_secs(30),
            )
            .unwrap();
        assert_eq!(retried.claimed.len(), 1);
        let second = retried.claimed[0].clone();
        assert_eq!(second.batch_id, first_claim.batch_id);
        assert_eq!(second.idempotency_key, first_claim.idempotency_key);
        assert_ne!(second.claim_token, first_claim.claim_token);
        assert!(
            !store
                .complete_recovery_batch_claim(&first_claim, end + chrono::Duration::seconds(92))
                .unwrap()
        );
        assert!(
            store
                .complete_recovery_batch_claim(&second, end + chrono::Duration::seconds(153))
                .unwrap()
        );
        let status: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT status FROM recovery_batches WHERE batch_id='batch-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "delivered");
        let attempts: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM recovery_batch_attempts WHERE batch_id='batch-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 2);
    }

    #[test]
    fn recovery_transient_failure_isolated_and_backed_off_per_recipient() {
        let store = store();
        let start = instant("2026-01-01T10:00:00Z");
        let now = instant("2026-01-01T11:00:00Z");
        store.prepare_scheduler_tick(start).unwrap();
        store.commit_scheduler_tick(start, start).unwrap();
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO recovery_batches(batch_id,recipient_key,window_start,window_end,summary_json,idempotency_key,status,created_at,updated_at,recipient_snapshot_json,attempt_count)
             VALUES ('batch-a','recipient-a',?1,?2,'{\"count\":1}','key-a','pending',?2,?2,'{\"sink_id\":\"a\"}',0),
                    ('batch-b','recipient-b',?1,?2,'{\"count\":1}','key-b','pending',?2,?2,'{\"sink_id\":\"b\"}',0)",
            rusqlite::params![start.to_rfc3339(), now.to_rfc3339()],
        ).unwrap();
        drop(connection);

        let claims = store
            .claim_recovery_batches(now, 10, Duration::from_secs(60))
            .unwrap();
        assert_eq!(claims.claimed.len(), 2);
        let a = claims
            .claimed
            .iter()
            .find(|c| c.recipient_key == "recipient-a")
            .unwrap()
            .clone();
        let b = claims
            .claimed
            .iter()
            .find(|c| c.recipient_key == "recipient-b")
            .unwrap()
            .clone();
        let failure = store
            .fail_recovery_batch_claim(
                &a,
                now + chrono::Duration::seconds(1),
                DeliveryFailureClassification::Transient,
                "sink_timeout",
                "recipient a timed out",
            )
            .unwrap();
        assert!(failure.accepted);
        assert_eq!(failure.status.as_deref(), Some("pending"));
        assert!(
            store
                .complete_recovery_batch_claim(&b, now + chrono::Duration::seconds(1))
                .unwrap()
        );
        let due_before_backoff = store
            .claim_recovery_batches(
                now + chrono::Duration::seconds(30),
                10,
                Duration::from_secs(60),
            )
            .unwrap();
        assert!(due_before_backoff.claimed.is_empty());
        let due_after_backoff = store
            .claim_recovery_batches(
                now + chrono::Duration::minutes(2),
                10,
                Duration::from_secs(60),
            )
            .unwrap();
        assert_eq!(due_after_backoff.claimed.len(), 1);
        assert_eq!(due_after_backoff.claimed[0].batch_id, a.batch_id);
        assert_eq!(
            due_after_backoff.claimed[0].idempotency_key,
            a.idempotency_key
        );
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
                    ('a4','e','absolute','2026-01-01T10:45:00Z',1,'deliver',?1,?1),
                    ('a5','e','absolute','2026-01-01T10:50:00Z',1,'deliver',?1,?1)",
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
             VALUES ('a1','r1','{"sink_id":"local"}',?1),
                    ('a2','r1','{"sink_id":"local-new"}',?1),
                    ('a3','r1','{"sink_id":"local"}',?1),
                    ('a4','r2','{"sink_id":"local"}',?1),
                    ('a5','r2','{"sink_id":"local"}',?1)"#,
            [start.to_rfc3339()],
        ).unwrap();
        connection.execute(
            r#"INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at)
             VALUES ('d1','a1','r1','{"sink_id":"local"}','k1','pending','2026-01-01T10:30:00Z','c1',0,?1,?1),
                    ('d2','a2','r1','{"sink_id":"local-new"}','k2','pending','2026-01-01T11:00:00Z','c2',0,?1,?1),
                    ('d3','a3','r1','{"sink_id":"local"}','k3','pending','2026-01-01T10:00:00Z','c3',0,?1,?1),
                    ('d4','a4','r2','{"sink_id":"local"}','k4','pending','2026-01-01T10:45:00Z','c4',0,?1,?1),
                    ('d5','a5','r2','{"sink_id":"local"}','k5','pending','2026-01-01T10:50:00Z','c5',1,?1,?1)"#,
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
        let retry_status: String = connection
            .query_row(
                "SELECT status FROM deliveries WHERE delivery_id='d5'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(retry_status, "pending");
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
