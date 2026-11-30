use super::{Store, StoreError};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{TransactionBehavior, params};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;

const MAX_ATTEMPTS_PER_CYCLE: i64 = 10;
const RETRY_BACKOFF_MINUTES: [i64; 9] = [1, 5, 15, 30, 60, 120, 240, 480, 960];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryClaim {
    pub delivery_id: String,
    pub alarm_id: String,
    pub occurrence_id: Option<String>,
    pub recipient_key: String,
    pub recipient_snapshot_json: String,
    pub idempotency_key: String,
    pub delivery_kind: String,
    pub parent_delivery_id: Option<String>,
    pub failure_reason: Option<String>,
    pub entity_id: String,
    pub timezone_id: String,
    pub text: String,
    pub created_at: String,
    pub scheduled_at: String,
    pub cycle_id: String,
    pub attempt_count: u32,
    pub claim_token: String,
    pub claim_generation: u64,
    pub claim_started_at: String,
    pub claim_expires_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryClaimResult {
    pub claimed: Vec<DeliveryClaim>,
    pub reclaimed_expired: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryFailureClassification {
    Transient,
    Permanent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryFailureResult {
    pub accepted: bool,
    pub status: Option<String>,
    pub next_attempt_at: Option<String>,
}

impl Store {
    /// Atomically claims due deliveries. Dispatch must happen after this method returns.
    pub fn claim_due_deliveries(
        &self,
        now: DateTime<Utc>,
        limit: usize,
        lease: Duration,
    ) -> Result<DeliveryClaimResult, StoreError> {
        if limit == 0 || lease.is_zero() {
            return Ok(DeliveryClaimResult {
                claimed: Vec::new(),
                reclaimed_expired: 0,
            });
        }
        let now_text = now.to_rfc3339_opts(SecondsFormat::Micros, true);
        let expires = now
            + chrono::Duration::from_std(lease).map_err(|error| {
                StoreError::InvalidConfig(format!("invalid delivery lease: {error}"))
            })?;
        let expires_text = expires.to_rfc3339_opts(SecondsFormat::Micros, true);
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let expired_claims = {
            let mut statement = transaction.prepare(
                "SELECT delivery_id, cycle_id, attempt_count, updated_at, delivery_kind,
                        alarm_id, occurrence_id, recipient_key, recipient_snapshot_json
                 FROM deliveries
                 WHERE status='sending'
                   AND (claim_expires_at IS NULL OR claim_expires_at<=?1)
                 ORDER BY delivery_id",
            )?;
            let rows = statement.query_map(params![now_text], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        for (
            delivery_id,
            cycle_id,
            attempt_count,
            started_at,
            delivery_kind,
            alarm_id,
            occurrence_id,
            recipient_key,
            recipient_snapshot_json,
        ) in &expired_claims
        {
            if *attempt_count > 0 {
                transaction.execute(
                    "INSERT OR IGNORE INTO delivery_attempts(
                        delivery_id, cycle_id, attempt_number, started_at, completed_at,
                        outcome, error_code, diagnostic
                     ) VALUES (?1,?2,?3,?4,?5,'transient_failure','claim_expired',
                               'claim lease expired before a result was recorded')",
                    params![delivery_id, cycle_id, attempt_count, started_at, now_text],
                )?;
            }
            let retry_at = retry_at_after_failure(*attempt_count, now);
            let status = if *attempt_count >= MAX_ATTEMPTS_PER_CYCLE {
                "dead_letter"
            } else {
                "pending"
            };
            transaction.execute(
                "UPDATE deliveries
                 SET status=?1, next_attempt_at=?2, error_classification='transient',
                     failure_reason='claim_expired', claim_token=NULL,
                     claim_expires_at=NULL, updated_at=?3
                 WHERE delivery_id=?4 AND status='sending'",
                params![status, retry_at, now_text, delivery_id],
            )?;
            if status == "dead_letter" && delivery_kind == "reminder" {
                enqueue_fallback_delivery(
                    &transaction,
                    FallbackDeliverySource {
                        primary_delivery_id: delivery_id,
                        alarm_id,
                        occurrence_id: occurrence_id.as_deref(),
                        recipient_key,
                        recipient_snapshot_json,
                    },
                    &now_text,
                    "claim_expired",
                )?;
            }
        }
        let reclaimed_expired = expired_claims.len();

        let ids = {
            let mut statement = transaction.prepare(
                "SELECT delivery_id FROM deliveries
                 WHERE status='pending'
                   AND attempt_count < ?3
                   AND julianday(scheduled_at)<=julianday(?1)
                   AND (next_attempt_at IS NULL OR julianday(next_attempt_at)<=julianday(?1))
                   AND (
                       deliveries.delivery_kind='fallback_notice'
                       OR EXISTS (
                           SELECT 1 FROM alarms a
                           WHERE a.alarm_id=deliveries.alarm_id AND a.enabled=1
                             AND (a.task_id IS NULL OR EXISTS (
                                 SELECT 1 FROM tasks t
                                 WHERE t.task_id=a.task_id AND t.outcome IS NULL AND t.archived_at IS NULL
                             ))
                             AND (a.event_id IS NULL OR EXISTS (
                                 SELECT 1 FROM calendar_events e
                                 WHERE e.event_id=a.event_id AND e.status='active'
                             ))
                             AND (a.occurrence_id IS NULL OR EXISTS (
                                 SELECT 1 FROM occurrences o
                                 WHERE o.occurrence_id=a.occurrence_id
                                   AND o.status NOT IN ('cancelled','skipped','completed')
                             ))
                       )
                   )
                   AND (
                       deliveries.delivery_kind='fallback_notice'
                       OR deliveries.occurrence_id IS NULL
                       OR EXISTS (
                           SELECT 1 FROM occurrences o
                           WHERE o.occurrence_id=deliveries.occurrence_id
                             AND o.status NOT IN ('cancelled','skipped')
                       )
                   )
                 ORDER BY julianday(COALESCE(next_attempt_at, scheduled_at)), delivery_id
                 LIMIT ?2",
            )?;
            let rows = statement.query_map(
                params![
                    now_text,
                    i64::try_from(limit).unwrap_or(i64::MAX),
                    MAX_ATTEMPTS_PER_CYCLE
                ],
                |row| row.get::<_, String>(0),
            )?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        let mut claimed = Vec::with_capacity(ids.len());
        for delivery_id in ids {
            let token = claim_token()?;
            let changed = transaction.execute(
                "UPDATE deliveries
                 SET status='sending', claim_token=?1, claim_expires_at=?2,
                     claim_generation=claim_generation+1, attempt_count=attempt_count+1,
                     updated_at=?3
                 WHERE delivery_id=?4 AND status='pending'
                   AND attempt_count < ?5
                   AND julianday(scheduled_at)<=julianday(?3)
                   AND (next_attempt_at IS NULL OR julianday(next_attempt_at)<=julianday(?3))
                   AND (
                       deliveries.delivery_kind='fallback_notice'
                       OR EXISTS (
                           SELECT 1 FROM alarms a
                           WHERE a.alarm_id=deliveries.alarm_id AND a.enabled=1
                             AND (a.task_id IS NULL OR EXISTS (
                                 SELECT 1 FROM tasks t
                                 WHERE t.task_id=a.task_id AND t.outcome IS NULL AND t.archived_at IS NULL
                             ))
                             AND (a.event_id IS NULL OR EXISTS (
                                 SELECT 1 FROM calendar_events e
                                 WHERE e.event_id=a.event_id AND e.status='active'
                             ))
                             AND (a.occurrence_id IS NULL OR EXISTS (
                                 SELECT 1 FROM occurrences o
                                 WHERE o.occurrence_id=a.occurrence_id
                                   AND o.status NOT IN ('cancelled','skipped')
                             ))
                       )
                   )
                   AND (
                       deliveries.delivery_kind='fallback_notice'
                       OR deliveries.occurrence_id IS NULL
                       OR EXISTS (
                           SELECT 1 FROM occurrences o
                           WHERE o.occurrence_id=deliveries.occurrence_id
                             AND o.status NOT IN ('cancelled','skipped')
                       )
                   )",
                params![token, expires_text, now_text, delivery_id, MAX_ATTEMPTS_PER_CYCLE],
            )?;
            if changed == 1 {
                let row = transaction.query_row(
                    "SELECT delivery_id, alarm_id, occurrence_id, recipient_key,
                            idempotency_key, recipient_snapshot_json, scheduled_at, cycle_id,
                            attempt_count, claim_generation, updated_at, delivery_kind,
                            parent_delivery_id, failure_reason,
                            COALESCE(
                              (SELECT COALESCE(CAST(o.task_id AS TEXT),o.event_id,o.occurrence_id) FROM occurrences o WHERE o.occurrence_id=deliveries.occurrence_id),
                              (SELECT CAST(a.task_id AS TEXT) FROM alarms a WHERE a.alarm_id=deliveries.alarm_id),
                              (SELECT a.event_id FROM alarms a WHERE a.alarm_id=deliveries.alarm_id),
                              (SELECT a.occurrence_id FROM alarms a WHERE a.alarm_id=deliveries.alarm_id),
                              deliveries.alarm_id
                            ),
                            COALESCE(
                              (SELECT rs.timezone_id FROM occurrences o JOIN recurrence_series rs ON rs.series_id=o.series_id WHERE o.occurrence_id=deliveries.occurrence_id),
                              (SELECT t.timezone_id FROM alarms a JOIN tasks t ON t.task_id=a.task_id WHERE a.alarm_id=deliveries.alarm_id),
                              (SELECT e.timezone_id FROM alarms a JOIN calendar_events e ON e.event_id=a.event_id WHERE a.alarm_id=deliveries.alarm_id),
                              'UTC'
                            ),
                            COALESCE(
                              (SELECT COALESCE(oo.title,e.title,t.title) FROM occurrences o
                               LEFT JOIN occurrence_overrides oo ON oo.occurrence_id=o.occurrence_id
                               LEFT JOIN calendar_events e ON e.event_id=o.event_id
                               LEFT JOIN tasks t ON t.task_id=o.task_id
                               WHERE o.occurrence_id=deliveries.occurrence_id),
                              (SELECT t.title FROM alarms a JOIN tasks t ON t.task_id=a.task_id WHERE a.alarm_id=deliveries.alarm_id),
                              (SELECT e.title FROM alarms a JOIN calendar_events e ON e.event_id=a.event_id WHERE a.alarm_id=deliveries.alarm_id),
                              'Reminder'
                            ),
                            deliveries.created_at
                     FROM deliveries WHERE delivery_id=?1 AND claim_token=?2",
                    params![delivery_id, token],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, String>(6)?,
                            row.get::<_, String>(7)?,
                            row.get::<_, i64>(8)?,
                            row.get::<_, i64>(9)?,
                            row.get::<_, String>(10)?,
                            row.get::<_, String>(11)?,
                            row.get::<_, Option<String>>(12)?,
                            row.get::<_, Option<String>>(13)?,
                            row.get::<_, String>(14)?,
                            row.get::<_, String>(15)?,
                            row.get::<_, String>(16)?,
                            row.get::<_, String>(17)?,
                        ))
                    },
                )?;
                claimed.push(DeliveryClaim {
                    delivery_id: row.0,
                    alarm_id: row.1,
                    occurrence_id: row.2,
                    recipient_key: row.3,
                    idempotency_key: row.4,
                    recipient_snapshot_json: row.5,
                    scheduled_at: row.6,
                    cycle_id: row.7,
                    attempt_count: u32::try_from(row.8).map_err(|_| {
                        StoreError::InvalidMetadata("deliveries.attempt_count".into())
                    })?,
                    claim_token: token.clone(),
                    claim_generation: u64::try_from(row.9).map_err(|_| {
                        StoreError::InvalidMetadata("deliveries.claim_generation".into())
                    })?,
                    claim_started_at: row.10,
                    claim_expires_at: expires_text.clone(),
                    delivery_kind: row.11,
                    parent_delivery_id: row.12,
                    failure_reason: row.13,
                    entity_id: row.14,
                    timezone_id: row.15,
                    text: row.16,
                    created_at: row.17,
                });
            }
        }
        transaction.commit()?;
        Ok(DeliveryClaimResult {
            claimed,
            reclaimed_expired,
        })
    }

    /// Completes a claim only while its fencing token and generation are current.
    pub fn complete_delivery_claim(
        &self,
        claim: &DeliveryClaim,
        completed_at: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let timestamp = completed_at.to_rfc3339_opts(SecondsFormat::Micros, true);
        let generation = i64::try_from(claim.claim_generation)
            .map_err(|_| StoreError::InvalidMetadata("deliveries.claim_generation".into()))?;
        let attempt_number = i64::from(claim.attempt_count);
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = transaction.execute(
            "UPDATE deliveries
             SET status='delivered', completed_at=?1, updated_at=?1,
                 claim_token=NULL, claim_expires_at=NULL,
                 error_classification=NULL, failure_reason=NULL
             WHERE delivery_id=?2 AND status='sending'
               AND claim_token=?3 AND claim_generation=?4
               AND claim_expires_at>?1",
            params![timestamp, claim.delivery_id, claim.claim_token, generation],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        transaction.execute(
            "INSERT INTO delivery_attempts(
                delivery_id,cycle_id,attempt_number,started_at,completed_at,outcome
             ) VALUES (?1,?2,?3,?4,?5,'success')",
            params![
                claim.delivery_id,
                claim.cycle_id,
                attempt_number,
                claim.claim_started_at,
                timestamp
            ],
        )?;
        transaction.commit()?;
        Ok(true)
    }

    /// Records a transient or permanent sink failure under the current claim fence.
    pub fn fail_delivery_claim(
        &self,
        claim: &DeliveryClaim,
        failed_at: DateTime<Utc>,
        classification: DeliveryFailureClassification,
        error_code: &str,
        diagnostic: &str,
    ) -> Result<DeliveryFailureResult, StoreError> {
        if error_code.trim().is_empty()
            || error_code.len() > 128
            || diagnostic.len() > 2048
            || claim.attempt_count == 0
            || i64::from(claim.attempt_count) > MAX_ATTEMPTS_PER_CYCLE
        {
            return Err(StoreError::InvalidConfig(
                "invalid delivery failure metadata or attempt number".into(),
            ));
        }
        let timestamp = failed_at.to_rfc3339_opts(SecondsFormat::Micros, true);
        let (classification_text, outcome, status, next_attempt_at) = match classification {
            DeliveryFailureClassification::Permanent => {
                ("permanent", "permanent_failure", "failed", None)
            }
            DeliveryFailureClassification::Transient => {
                let retry_at = retry_at_after_failure(i64::from(claim.attempt_count), failed_at);
                if let Some(retry_at) = retry_at {
                    ("transient", "transient_failure", "pending", Some(retry_at))
                } else {
                    ("transient", "transient_failure", "dead_letter", None)
                }
            }
        };
        let generation = i64::try_from(claim.claim_generation)
            .map_err(|_| StoreError::InvalidMetadata("deliveries.claim_generation".into()))?;
        let attempt_number = i64::from(claim.attempt_count);
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = transaction.execute(
            "UPDATE deliveries
             SET status=?1, next_attempt_at=?2, error_classification=?3,
                 failure_reason=?4, updated_at=?5, claim_token=NULL,
                 claim_expires_at=NULL
             WHERE delivery_id=?6 AND status='sending'
               AND claim_token=?7 AND claim_generation=?8
               AND claim_expires_at>?5",
            params![
                status,
                next_attempt_at,
                classification_text,
                error_code,
                timestamp,
                claim.delivery_id,
                claim.claim_token,
                generation
            ],
        )?;
        if changed == 0 {
            return Ok(DeliveryFailureResult {
                accepted: false,
                status: None,
                next_attempt_at: None,
            });
        }
        transaction.execute(
            "INSERT INTO delivery_attempts(
                delivery_id,cycle_id,attempt_number,started_at,completed_at,
                outcome,error_code,diagnostic
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                claim.delivery_id,
                claim.cycle_id,
                attempt_number,
                claim.claim_started_at,
                timestamp,
                outcome,
                error_code,
                diagnostic
            ],
        )?;
        if claim.delivery_kind == "reminder" && matches!(status, "failed" | "dead_letter") {
            enqueue_fallback_delivery(
                &transaction,
                FallbackDeliverySource {
                    primary_delivery_id: &claim.delivery_id,
                    alarm_id: &claim.alarm_id,
                    occurrence_id: claim.occurrence_id.as_deref(),
                    recipient_key: &claim.recipient_key,
                    recipient_snapshot_json: &claim.recipient_snapshot_json,
                },
                &timestamp,
                error_code,
            )?;
        }
        transaction.commit()?;
        Ok(DeliveryFailureResult {
            accepted: true,
            status: Some(status.into()),
            next_attempt_at,
        })
    }
}

struct FallbackDeliverySource<'a> {
    primary_delivery_id: &'a str,
    alarm_id: &'a str,
    occurrence_id: Option<&'a str>,
    recipient_key: &'a str,
    recipient_snapshot_json: &'a str,
}

fn enqueue_fallback_delivery(
    transaction: &rusqlite::Transaction<'_>,
    source: FallbackDeliverySource<'_>,
    failed_at: &str,
    error_code: &str,
) -> Result<(), StoreError> {
    let snapshot: Value = match serde_json::from_str(source.recipient_snapshot_json) {
        Ok(snapshot) => snapshot,
        Err(_) => return Ok(()),
    };
    let Some(fallback) = snapshot.get("fallback") else {
        return Ok(());
    };
    let Some(fallback_sink_id) = fallback.get("sink_id").and_then(Value::as_str) else {
        return Ok(());
    };
    let Some(fallback_snapshot) = fallback.get("recipient_snapshot") else {
        return Ok(());
    };
    let primary_sink_id = snapshot.get("sink_id").and_then(Value::as_str);
    if fallback_sink_id.trim().is_empty()
        || fallback_sink_id.len() > 128
        || primary_sink_id == Some(fallback_sink_id)
        || fallback_snapshot.get("sink_id").and_then(Value::as_str) != Some(fallback_sink_id)
        || fallback_snapshot.get("fallback").is_some()
        || !fallback_snapshot.is_object()
    {
        return Ok(());
    }

    let identity = format!("{}|{fallback_sink_id}", source.primary_delivery_id);
    let digest = hex::encode(Sha256::digest(identity.as_bytes()));
    let fallback_delivery_id = format!("f-{digest}");
    let idempotency_key = format!("todoing:fallback:v1:{digest}");
    let cycle_id = format!("fallback-{}", &digest[..32]);
    let recipient_snapshot_json = serde_json::to_string(fallback_snapshot)
        .map_err(|error| StoreError::InvalidMetadata(format!("fallback_snapshot: {error}")))?;
    transaction.execute(
        "INSERT OR IGNORE INTO deliveries(
            delivery_id,alarm_id,occurrence_id,recipient_key,recipient_snapshot_json,
            idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at,
            delivery_kind,parent_delivery_id,failure_reason
         ) VALUES (?1,?2,?3,?4,?5,?6,'pending',?7,?8,0,?7,?7,'fallback_notice',?9,?10)",
        params![
            fallback_delivery_id,
            source.alarm_id,
            source.occurrence_id,
            source.recipient_key,
            recipient_snapshot_json,
            idempotency_key,
            failed_at,
            cycle_id,
            source.primary_delivery_id,
            error_code
        ],
    )?;
    Ok(())
}

fn retry_at_after_failure(attempt_count: i64, failed_at: DateTime<Utc>) -> Option<String> {
    let delay = RETRY_BACKOFF_MINUTES.get(usize::try_from(attempt_count - 1).ok()?)?;
    Some(
        (failed_at + chrono::Duration::minutes(*delay))
            .to_rfc3339_opts(SecondsFormat::Micros, true),
    )
}

fn claim_token() -> Result<String, StoreError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| {
        StoreError::InvalidConfig(format!("cannot create delivery claim token: {error}"))
    })?;
    Ok(hex::encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ProjectId;
    use std::{
        collections::HashSet,
        sync::{Arc, Barrier},
    };
    use tempfile::tempdir;

    fn store_with_deliveries(count: usize) -> Store {
        let root = tempdir().unwrap();
        let path = root.keep();
        let store = Store::initialize(&path, ProjectId::new("claim-test").unwrap()).unwrap();
        let connection = store.connection().unwrap();
        connection
            .execute(
                "INSERT INTO calendar_events(event_id,title,timezone_id,start_at,end_at,status,created_at,updated_at)
             VALUES ('event-1','Event','UTC','2026-01-01T10:00:00Z','2026-01-01T11:00:00Z','active','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,enabled,busy_policy,created_at,updated_at)
             VALUES ('alarm-1','event-1','absolute','2026-01-01T09:00:00Z',1,'deliver','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
        for index in 0..count {
            connection
                .execute(
                    "INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at)
                 VALUES (?1,'alarm-1',?2,?3,'pending','2026-01-01T09:00:00.000000Z','cycle-1',0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
                    params![
                        format!("delivery-{index}"),
                        format!("recipient-{index}"),
                        format!("key-{index}")
                    ],
                )
                .unwrap();
        }
        drop(connection);
        store
    }

    fn instant(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn claims_due_rows_and_completes_with_current_fence() {
        let store = store_with_deliveries(2);
        let now = instant("2026-01-01T10:00:00Z");
        let result = store
            .claim_due_deliveries(now, 1, Duration::from_secs(60))
            .unwrap();
        assert_eq!(result.claimed.len(), 1);
        assert_eq!(result.reclaimed_expired, 0);
        assert_eq!(result.claimed[0].attempt_count, 1);
        assert!(
            store
                .complete_delivery_claim(&result.claimed[0], now + chrono::Duration::seconds(1))
                .unwrap()
        );
        let attempts: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM delivery_attempts WHERE delivery_id=?1 AND outcome='success'",
                [&result.claimed[0].delivery_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 1);

        let second = store
            .claim_due_deliveries(now, 10, Duration::from_secs(60))
            .unwrap();
        assert_eq!(second.claimed.len(), 1);
        assert_eq!(second.claimed[0].attempt_count, 1);
        assert_ne!(result.claimed[0].claim_token, second.claimed[0].claim_token);
    }

    #[test]
    fn expired_claim_is_reclaimed_and_old_fence_cannot_complete() {
        let store = store_with_deliveries(1);
        let now = instant("2026-01-01T10:00:00Z");
        let first = store
            .claim_due_deliveries(now, 1, Duration::from_secs(2))
            .unwrap();
        assert_eq!(first.claimed.len(), 1);

        let recovered = store
            .claim_due_deliveries(
                now + chrono::Duration::seconds(3),
                1,
                Duration::from_secs(60),
            )
            .unwrap();
        assert_eq!(recovered.reclaimed_expired, 1);
        assert!(recovered.claimed.is_empty());
        assert!(
            !store
                .complete_delivery_claim(&first.claimed[0], now + chrono::Duration::seconds(4))
                .unwrap()
        );

        let reclaimed = store
            .claim_due_deliveries(
                now + chrono::Duration::seconds(63),
                1,
                Duration::from_secs(60),
            )
            .unwrap();
        assert_eq!(reclaimed.claimed.len(), 1);
        assert_eq!(reclaimed.claimed[0].attempt_count, 2);
        assert!(reclaimed.claimed[0].claim_generation > first.claimed[0].claim_generation);
        assert!(
            !store
                .complete_delivery_claim(&first.claimed[0], now + chrono::Duration::seconds(64))
                .unwrap()
        );
        let stale_failure = store
            .fail_delivery_claim(
                &first.claimed[0],
                now + chrono::Duration::seconds(64),
                DeliveryFailureClassification::Transient,
                "stale_claim",
                "old owner must not mutate a reclaimed delivery",
            )
            .unwrap();
        assert!(!stale_failure.accepted);
        assert!(
            store
                .complete_delivery_claim(&reclaimed.claimed[0], now + chrono::Duration::seconds(64))
                .unwrap()
        );
        let abandoned_attempts: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM delivery_attempts WHERE error_code='claim_expired'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(abandoned_attempts, 1);
    }

    #[test]
    fn claimed_delivery_and_attempt_audit_survive_process_restart() {
        let store = store_with_deliveries(1);
        let root = store.root().to_path_buf();
        let project_id = store.project_id().clone();
        let now = instant("2026-01-01T10:00:00Z");
        let first = store
            .claim_due_deliveries(now, 1, Duration::from_secs(2))
            .unwrap();
        assert_eq!(first.claimed.len(), 1);
        let delivery_id = first.claimed[0].delivery_id.clone();
        let idempotency_key = first.claimed[0].idempotency_key.clone();
        drop(store);

        let reopened = Store::open(root, Some(&project_id)).unwrap();
        let expired = reopened
            .claim_due_deliveries(
                now + chrono::Duration::seconds(3),
                1,
                Duration::from_secs(60),
            )
            .unwrap();
        assert_eq!(expired.reclaimed_expired, 1);
        assert!(expired.claimed.is_empty());

        let retry = reopened
            .claim_due_deliveries(
                now + chrono::Duration::seconds(63),
                1,
                Duration::from_secs(60),
            )
            .unwrap();
        assert_eq!(retry.claimed.len(), 1);
        assert_eq!(retry.claimed[0].delivery_id, delivery_id);
        assert_eq!(retry.claimed[0].idempotency_key, idempotency_key);
        assert_eq!(retry.claimed[0].attempt_count, 2);
        assert!(
            !reopened
                .complete_delivery_claim(&first.claimed[0], now + chrono::Duration::seconds(64),)
                .unwrap()
        );
        assert!(
            reopened
                .complete_delivery_claim(&retry.claimed[0], now + chrono::Duration::seconds(64),)
                .unwrap()
        );

        let connection = reopened.connection().unwrap();
        let attempts: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM delivery_attempts WHERE delivery_id=?1",
                [&delivery_id],
                |row| row.get(0),
            )
            .unwrap();
        let expired_attempts: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM delivery_attempts
                 WHERE delivery_id=?1 AND error_code='claim_expired'
                   AND outcome='transient_failure'",
                [&delivery_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 2);
        assert_eq!(expired_attempts, 1);
    }

    #[test]
    fn fallback_is_enqueued_only_after_terminal_failure_and_never_recurses() {
        let store = store_with_deliveries(1);
        let primary_snapshot = serde_json::json!({
            "sink_id": "primary",
            "address": "primary@example.test",
            "fallback": {
                "sink_id": "secondary",
                "recipient_snapshot": {
                    "sink_id": "secondary",
                    "chat_id": "room-42"
                }
            }
        });
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE deliveries SET recipient_snapshot_json=?1 WHERE delivery_id='delivery-0'",
                [primary_snapshot.to_string()],
            )
            .unwrap();
        let now = instant("2026-01-01T10:00:00Z");
        let primary = store
            .claim_due_deliveries(now, 1, Duration::from_secs(60))
            .unwrap()
            .claimed
            .remove(0);

        let transient = store
            .fail_delivery_claim(
                &primary,
                now + chrono::Duration::seconds(1),
                DeliveryFailureClassification::Transient,
                "primary_timeout",
                "primary sink timed out",
            )
            .unwrap();
        assert_eq!(transient.status.as_deref(), Some("pending"));
        let no_fallback: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM deliveries WHERE delivery_kind='fallback_notice'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(no_fallback, 0);

        let retried = store
            .claim_due_deliveries(
                now + chrono::Duration::seconds(61),
                1,
                Duration::from_secs(60),
            )
            .unwrap()
            .claimed
            .remove(0);
        assert_eq!(retried.delivery_kind, "reminder");
        assert_eq!(retried.attempt_count, 2);
        let terminal = store
            .fail_delivery_claim(
                &retried,
                now + chrono::Duration::seconds(62),
                DeliveryFailureClassification::Permanent,
                "primary_rejected",
                "primary sink rejected the request",
            )
            .unwrap();
        assert_eq!(terminal.status.as_deref(), Some("failed"));

        store
            .connection()
            .unwrap()
            .execute("UPDATE alarms SET enabled=0 WHERE alarm_id='alarm-1'", [])
            .unwrap();
        let fallback = store
            .claim_due_deliveries(
                now + chrono::Duration::seconds(63),
                1,
                Duration::from_secs(60),
            )
            .unwrap()
            .claimed
            .remove(0);
        assert_eq!(fallback.delivery_kind, "fallback_notice");
        assert_eq!(fallback.parent_delivery_id.as_deref(), Some("delivery-0"));
        assert_eq!(fallback.failure_reason.as_deref(), Some("primary_rejected"));
        let fallback_snapshot: Value =
            serde_json::from_str(&fallback.recipient_snapshot_json).unwrap();
        assert_eq!(fallback_snapshot["sink_id"], "secondary");
        assert_eq!(fallback_snapshot["chat_id"], "room-42");
        assert!(fallback_snapshot.get("fallback").is_none());
        assert!(fallback.idempotency_key.starts_with("todoing:fallback:v1:"));
        assert_ne!(fallback.delivery_id, primary.delivery_id);
        assert_ne!(fallback.idempotency_key, primary.idempotency_key);
        assert_ne!(fallback.cycle_id, primary.cycle_id);

        let stale_primary = store
            .fail_delivery_claim(
                &primary,
                now + chrono::Duration::seconds(64),
                DeliveryFailureClassification::Permanent,
                "stale_primary",
                "stale primary claim",
            )
            .unwrap();
        assert!(!stale_primary.accepted);

        let fallback_failure = store
            .fail_delivery_claim(
                &fallback,
                now + chrono::Duration::seconds(64),
                DeliveryFailureClassification::Permanent,
                "fallback_rejected",
                "fallback sink rejected the request",
            )
            .unwrap();
        assert_eq!(fallback_failure.status.as_deref(), Some("failed"));
        let connection = store.connection().unwrap();
        let total: i64 = connection
            .query_row("SELECT COUNT(*) FROM deliveries", [], |row| row.get(0))
            .unwrap();
        let fallback_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM deliveries WHERE delivery_kind='fallback_notice'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let attempts: i64 = connection
            .query_row("SELECT COUNT(*) FROM delivery_attempts", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(total, 2);
        assert_eq!(fallback_count, 1);
        assert_eq!(attempts, 3);
        let primary_attempts: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM delivery_attempts WHERE delivery_id=?1",
                [&primary.delivery_id],
                |row| row.get(0),
            )
            .unwrap();
        let fallback_attempts: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM delivery_attempts WHERE delivery_id=?1",
                [&fallback.delivery_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(primary_attempts, 2);
        assert_eq!(fallback_attempts, 1);
    }

    #[test]
    fn terminal_failure_without_explicit_fallback_does_not_create_an_alternate_delivery() {
        let store = store_with_deliveries(1);
        let now = instant("2026-01-01T10:00:00Z");
        let claim = store
            .claim_due_deliveries(now, 1, Duration::from_secs(60))
            .unwrap()
            .claimed
            .remove(0);
        let result = store
            .fail_delivery_claim(
                &claim,
                now + chrono::Duration::seconds(1),
                DeliveryFailureClassification::Permanent,
                "sink_rejected",
                "no fallback configured",
            )
            .unwrap();
        assert_eq!(result.status.as_deref(), Some("failed"));
        let count: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM deliveries", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn transient_failures_follow_approved_backoff_and_preserve_identity() {
        let store = store_with_deliveries(1);
        let mut now = instant("2026-01-01T10:00:00Z");
        let expected_minutes = [1_i64, 5, 15, 30, 60, 120, 240, 480, 960];
        let mut delivery_id = String::new();
        let mut idempotency_key = String::new();

        for (index, delay) in expected_minutes.iter().enumerate() {
            let claim = store
                .claim_due_deliveries(now, 1, Duration::from_secs(60))
                .unwrap()
                .claimed
                .remove(0);
            if index == 0 {
                delivery_id = claim.delivery_id.clone();
                idempotency_key = claim.idempotency_key.clone();
            } else {
                assert_eq!(claim.delivery_id, delivery_id);
                assert_eq!(claim.idempotency_key, idempotency_key);
            }
            let failed_at = now + chrono::Duration::seconds(1);
            let result = store
                .fail_delivery_claim(
                    &claim,
                    failed_at,
                    DeliveryFailureClassification::Transient,
                    "timeout",
                    "sink timed out",
                )
                .unwrap();
            assert!(result.accepted);
            assert_eq!(result.status.as_deref(), Some("pending"));
            let next = instant(result.next_attempt_at.as_deref().unwrap());
            assert_eq!(next, failed_at + chrono::Duration::minutes(*delay));
            now = next;
        }

        let final_claim = store
            .claim_due_deliveries(now, 1, Duration::from_secs(60))
            .unwrap()
            .claimed
            .remove(0);
        assert_eq!(final_claim.attempt_count, 10);
        let final_result = store
            .fail_delivery_claim(
                &final_claim,
                now + chrono::Duration::seconds(1),
                DeliveryFailureClassification::Transient,
                "http_503",
                "upstream unavailable",
            )
            .unwrap();
        assert_eq!(final_result.status.as_deref(), Some("dead_letter"));
        assert_eq!(final_result.next_attempt_at, None);
    }

    #[test]
    fn permanent_failure_is_terminal_without_retry() {
        let store = store_with_deliveries(1);
        let now = instant("2026-01-01T10:00:00Z");
        let claim = store
            .claim_due_deliveries(now, 1, Duration::from_secs(60))
            .unwrap()
            .claimed
            .remove(0);
        let result = store
            .fail_delivery_claim(
                &claim,
                now + chrono::Duration::seconds(1),
                DeliveryFailureClassification::Permanent,
                "invalid_configuration",
                "recipient route is invalid",
            )
            .unwrap();
        assert_eq!(result.status.as_deref(), Some("failed"));
        assert_eq!(result.next_attempt_at, None);
        assert!(
            store
                .claim_due_deliveries(now + chrono::Duration::hours(1), 1, Duration::from_secs(60))
                .unwrap()
                .claimed
                .is_empty()
        );
    }

    #[test]
    fn claim_transaction_rolls_back_all_rows_when_any_claim_update_fails() {
        let store = store_with_deliveries(2);
        store
            .connection()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_second_claim
                 BEFORE UPDATE OF status ON deliveries
                 WHEN NEW.status='sending' AND NEW.delivery_id='delivery-1'
                 BEGIN SELECT RAISE(ABORT, 'injected claim failure'); END;",
            )
            .unwrap();

        let now = instant("2026-01-01T10:00:00Z");
        assert!(
            store
                .claim_due_deliveries(now, 2, Duration::from_secs(60))
                .is_err()
        );
        let connection = store.connection().unwrap();
        let pending: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM deliveries
                 WHERE status='pending' AND claim_token IS NULL
                   AND claim_generation=0 AND attempt_count=0",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let sending: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM deliveries WHERE status='sending'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, 2);
        assert_eq!(sending, 0);
    }

    #[test]
    fn concurrent_claimers_never_receive_the_same_delivery() {
        let store = store_with_deliveries(2);
        let other = store.clone();
        let now = instant("2026-01-01T10:00:00Z");
        let barrier = Arc::new(Barrier::new(3));
        let first_barrier = Arc::clone(&barrier);
        let second_barrier = Arc::clone(&barrier);
        let first = std::thread::spawn(move || {
            first_barrier.wait();
            store
                .claim_due_deliveries(now, 1, Duration::from_secs(60))
                .unwrap()
        });
        let second = std::thread::spawn(move || {
            second_barrier.wait();
            other
                .claim_due_deliveries(now, 1, Duration::from_secs(60))
                .unwrap()
        });
        barrier.wait();
        let first = first.join().unwrap();
        let second = second.join().unwrap();
        assert_eq!(first.claimed.len(), 1);
        assert_eq!(second.claimed.len(), 1);
        assert_ne!(first.claimed[0].delivery_id, second.claimed[0].delivery_id);
        let claimed_ids = HashSet::from([
            first.claimed[0].delivery_id.as_str(),
            second.claimed[0].delivery_id.as_str(),
        ]);
        assert_eq!(claimed_ids.len(), 2);
    }
}
