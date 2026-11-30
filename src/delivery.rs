//! Durable delivery outbox primitives.
//!
//! This module deliberately performs no external I/O. Callers claim inside a short
//! SQLite transaction, invoke a configured sink after the transaction commits, then
//! record the result with the claim token and fencing generation.

use crate::storage::{Store, StoreError};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryClaim {
    pub delivery_id: String,
    pub alarm_id: String,
    pub occurrence_id: Option<String>,
    pub recipient_key: String,
    pub recipient_snapshot_json: String,
    pub idempotency_key: String,
    pub cycle_id: String,
    pub scheduled_at: String,
    pub attempt_number: u32,
    pub claim_token: String,
    pub fencing_generation: u64,
    pub lease_until: String,
    pub claimed_at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryOutcome {
    Delivered,
    TransientFailure,
    PermanentFailure,
}

/// Atomically claims due or expired-lease deliveries. No sink work is performed here.
pub fn claim_due(
    store: &Store,
    now: DateTime<Utc>,
    lease_seconds: i64,
    limit: usize,
) -> Result<Vec<DeliveryClaim>, StoreError> {
    if lease_seconds <= 0 || limit == 0 || limit > 500 {
        return Err(StoreError::InvalidTask("invalid_delivery_claim_bounds".into()));
    }
    let now_text = now.to_rfc3339_opts(SecondsFormat::Micros, true);
    let lease_until = (now + chrono::Duration::seconds(lease_seconds))
        .to_rfc3339_opts(SecondsFormat::Micros, true);
    let mut connection = store.connection()?;
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "UPDATE deliveries SET status='failed', claim_token=NULL, lease_until=NULL, \
         last_error_code='lease_expired_retry_limit', \
         last_error_diagnostic='Delivery claim expired after the maximum of ten attempts', \
         completed_at=?1, updated_at=?1 \
         WHERE status='sending' AND lease_until IS NOT NULL AND lease_until<=?1 AND attempt_count>=10",
        params![now_text],
    )?;
    let mut statement = tx.prepare(
        "SELECT delivery_id, alarm_id, occurrence_id, recipient_key, recipient_snapshot_json, idempotency_key, cycle_id, scheduled_at, attempt_count, fencing_generation FROM deliveries          WHERE (status = 'pending' AND (next_attempt_at IS NULL OR next_attempt_at <= ?1))             OR (status = 'sending' AND lease_until IS NOT NULL AND lease_until <= ?1)          ORDER BY COALESCE(next_attempt_at, scheduled_at), delivery_id LIMIT ?2",
    )?;
    let rows = statement.query_map(params![now_text, limit as i64], |row| {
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
        ))
    })?;
    let mut candidates = Vec::new();
    for row in rows { candidates.push(row?); }
    drop(statement);

    let mut claims = Vec::with_capacity(candidates.len());
    for (delivery_id, alarm_id, occurrence_id, recipient_key, recipient_snapshot_json, idempotency_key, cycle_id,
         scheduled_at, attempt_count, generation) in candidates {
        let next_generation = generation.checked_add(1)
            .ok_or_else(|| StoreError::InvalidTask("delivery_fencing_exhausted".into()))?;
        let token_seed = format!("{delivery_id}:{now_text}:{next_generation}:{}", std::process::id());
        let token = hex::encode(Sha256::digest(token_seed.as_bytes()));
        let changed = tx.execute(
            "UPDATE deliveries SET status='sending', claim_token=?1, lease_until=?2,              fencing_generation=?3, attempt_count=attempt_count+1, updated_at=?4              WHERE delivery_id=?5 AND fencing_generation=?6                AND ((status='pending' AND (next_attempt_at IS NULL OR next_attempt_at<=?4))                  OR (status='sending' AND lease_until IS NOT NULL AND lease_until<=?4))",
            params![token, lease_until, next_generation, now_text, delivery_id, generation],
        )?;
        if changed == 1 {
            claims.push(DeliveryClaim {
                delivery_id, alarm_id, occurrence_id, recipient_key, recipient_snapshot_json, idempotency_key, cycle_id,
                scheduled_at, attempt_number: (attempt_count + 1) as u32,
                claim_token: token, fencing_generation: next_generation as u64,
                lease_until: lease_until.clone(), claimed_at: now_text.clone(),
            });
        }
    }
    tx.commit()?;
    Ok(claims)
}

/// Commits a sink result only while this exact claim still owns the delivery.
pub fn finish_claim(
    store: &Store,
    claim: &DeliveryClaim,
    now: DateTime<Utc>,
    outcome: DeliveryOutcome,
    error_code: Option<&str>,
    diagnostic: Option<&str>,
) -> Result<bool, StoreError> {
    let now_text = now.to_rfc3339_opts(SecondsFormat::Micros, true);
    let mut connection = store.connection()?;
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: Option<(i64, String)> = tx.query_row(
        "SELECT attempt_count, status FROM deliveries          WHERE delivery_id=?1 AND claim_token=?2 AND fencing_generation=?3",
        params![claim.delivery_id, claim.claim_token, claim.fencing_generation as i64],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    let Some((attempt_number, status)) = current else { tx.rollback()?; return Ok(false); };
    if status != "sending" || attempt_number as u32 != claim.attempt_number {
        tx.rollback()?;
        return Ok(false);
    }

    let (attempt_outcome, next_status, next_attempt_at) = match outcome {
        DeliveryOutcome::Delivered => ("success", "delivered", None),
        DeliveryOutcome::PermanentFailure => ("permanent_failure", "failed", None),
        DeliveryOutcome::TransientFailure if attempt_number >= 10 => ("transient_failure", "failed", None),
        DeliveryOutcome::TransientFailure => {
            let delay_minutes = match attempt_number {
                1 => 1, 2 => 5, 3 => 15, 4 => 30, 5 => 60,
                6 => 120, 7 => 240, 8 => 480, _ => 960,
            };
            let next = (now + chrono::Duration::minutes(delay_minutes))
                .to_rfc3339_opts(SecondsFormat::Micros, true);
            ("transient_failure", "pending", Some(next))
        }
    };
    tx.execute(
        "INSERT INTO delivery_attempts(delivery_id,cycle_id,attempt_number,started_at,completed_at,outcome,error_code,diagnostic)          VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![claim.delivery_id, claim.cycle_id, attempt_number,
            claim.claimed_at.clone(), now_text, attempt_outcome, error_code, diagnostic],
    )?;
    tx.execute(
        "UPDATE deliveries SET status=?1, next_attempt_at=?2, claim_token=NULL, lease_until=NULL,          last_error_code=?3, last_error_diagnostic=?4,          completed_at=CASE WHEN ?1 IN ('delivered','failed') THEN ?5 ELSE NULL END, updated_at=?5          WHERE delivery_id=?6 AND claim_token=?7 AND fencing_generation=?8",
        params![next_status, next_attempt_at, error_code, diagnostic, now_text,
            claim.delivery_id, claim.claim_token, claim.fencing_generation as i64],
    )?;
    tx.commit()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ProjectId;
    use tempfile::tempdir;

    fn store_with_delivery() -> (tempfile::TempDir, Store) {
        let dir = tempdir().unwrap();
        let store = Store::initialize(dir.path(), ProjectId::new("delivery-test").unwrap()).unwrap();
        let connection = store.connection().unwrap();
        connection.execute(
            "INSERT INTO calendar_events(event_id,title,description,start_at,end_at,start_date,end_date,timezone_id,status,created_at,updated_at) \
             VALUES('e1','Event','', '2026-01-01T00:00:00Z','2026-01-01T01:00:00Z',NULL,NULL,'UTC','active','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,offset_seconds,enabled,busy_policy,created_at,updated_at) \
             VALUES('a1','e1','absolute','2026-01-01T00:00:00Z',NULL,1,'deliver','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO deliveries(delivery_id,alarm_id,occurrence_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,next_attempt_at,cycle_id,created_at,updated_at)              VALUES('d1','a1',NULL,'recipient-1','{}','idem-1','pending','2026-01-01T00:00:00Z',NULL,'cycle-1','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        (dir, store)
    }

    #[test]
    fn only_one_live_claim_is_issued_and_stale_claim_is_fenced() {
        let (_dir, store) = store_with_delivery();
        let now = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z").unwrap().with_timezone(&Utc);
        let first = claim_due(&store, now, 30, 10).unwrap().pop().unwrap();
        assert!(claim_due(&store, now, 30, 10).unwrap().is_empty());
        let expired = now + chrono::Duration::seconds(31);
        let second = claim_due(&store, expired, 30, 10).unwrap().pop().unwrap();
        assert!(second.fencing_generation > first.fencing_generation);
        assert!(!finish_claim(&store, &first, expired, DeliveryOutcome::Delivered, None, None).unwrap());
        assert!(finish_claim(&store, &second, expired, DeliveryOutcome::Delivered, None, None).unwrap());
        assert!(claim_due(&store, expired, 30, 10).unwrap().is_empty());
    }

    #[test]
    fn transient_failures_follow_bounded_retry_schedule_and_keep_idempotency() {
        let store = store_with_delivery();
        let now = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z").unwrap().with_timezone(&Utc);
        let claim = claim_due(&store, now, 30, 1).unwrap().pop().unwrap();
        assert!(finish_claim(&store, &claim, now, DeliveryOutcome::TransientFailure, Some("timeout"), None).unwrap());
        let connection = store.connection().unwrap();
        let (status, next, key): (String, String, String) = connection.query_row(
            "SELECT status,next_attempt_at,idempotency_key FROM deliveries WHERE delivery_id='d1'",
            [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))
        ).unwrap();
        assert_eq!(status, "pending");
        assert_eq!(next, "2026-01-01T00:01:00.000000+00:00");
        assert_eq!(key, "idem-1");
    }
}
