use super::{Store, StoreError};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{TransactionBehavior, params};
use serde::Serialize;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryClaim {
    pub delivery_id: String,
    pub alarm_id: String,
    pub occurrence_id: Option<String>,
    pub recipient_key: String,
    pub recipient_snapshot_json: String,
    pub idempotency_key: String,
    pub scheduled_at: String,
    pub cycle_id: String,
    pub attempt_count: u32,
    pub claim_token: String,
    pub claim_generation: u64,
    pub claim_expires_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryClaimResult {
    pub claimed: Vec<DeliveryClaim>,
    pub reclaimed_expired: usize,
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
        let token = claim_token()?;
        let mut connection = self.connection()?;
        let transaction =
            connection.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let reclaimed_expired = transaction.execute(
            "UPDATE deliveries
             SET status='pending', claim_token=NULL, claim_expires_at=NULL, updated_at=?1
             WHERE status='sending' AND (claim_expires_at IS NULL OR claim_expires_at<=?1)",
            params![now_text],
        )?;

        let ids = {
            let mut statement = transaction.prepare(
                "SELECT delivery_id FROM deliveries
                 WHERE status='pending' AND julianday(scheduled_at)<=julianday(?1)
                   AND (next_attempt_at IS NULL OR julianday(next_attempt_at)<=julianday(?1))
                 ORDER BY julianday(COALESCE(next_attempt_at, scheduled_at)), delivery_id
                 LIMIT ?2",
            )?;
            let rows = statement.query_map(
                params![now_text, i64::try_from(limit).unwrap_or(i64::MAX)],
                |row| row.get::<_, String>(0),
            )?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        let mut claimed = Vec::with_capacity(ids.len());
        for delivery_id in ids {
            let changed = transaction.execute(
                "UPDATE deliveries
                 SET status='sending', claim_token=?1, claim_expires_at=?2,
                     claim_generation=claim_generation+1, updated_at=?3
                 WHERE delivery_id=?4 AND status='pending'
                   AND julianday(scheduled_at)<=julianday(?3)
                   AND (next_attempt_at IS NULL OR julianday(next_attempt_at)<=julianday(?3))",
                params![token, expires_text, now_text, delivery_id],
            )?;
            if changed == 1 {
                let row = transaction.query_row(
                    "SELECT delivery_id, alarm_id, occurrence_id, recipient_key,
                            idempotency_key, recipient_snapshot_json, scheduled_at, cycle_id, attempt_count,
                            claim_generation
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
                    claim_expires_at: expires_text.clone(),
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
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE deliveries
             SET status='delivered', completed_at=?1, updated_at=?1,
                 claim_token=NULL, claim_expires_at=NULL
             WHERE delivery_id=?2 AND status='sending'
               AND claim_token=?3 AND claim_generation=?4
               AND claim_expires_at>?1",
            params![
                timestamp,
                claim.delivery_id,
                claim.claim_token,
                generation
            ],
        )?;
        Ok(changed == 1)
    }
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

    #[test]
    fn claims_due_rows_and_completes_with_current_fence() {
        let store = store_with_deliveries(2);
        let now = DateTime::parse_from_rfc3339("2026-01-01T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let result = store
            .claim_due_deliveries(now, 1, Duration::from_secs(60))
            .unwrap();
        assert_eq!(result.claimed.len(), 1);
        assert_eq!(result.reclaimed_expired, 0);
        assert!(
            store
                .complete_delivery_claim(
                    &result.claimed[0],
                    now + chrono::Duration::seconds(1)
                )
                .unwrap()
        );

        let second = store
            .claim_due_deliveries(now, 10, Duration::from_secs(60))
            .unwrap();
        assert_eq!(second.claimed.len(), 1);
        assert_ne!(result.claimed[0].claim_token, second.claimed[0].claim_token);
    }

    #[test]
    fn expired_claim_is_reclaimed_and_old_fence_cannot_complete() {
        let store = store_with_deliveries(1);
        let now = DateTime::parse_from_rfc3339("2026-01-01T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let first = store
            .claim_due_deliveries(now, 1, Duration::from_secs(1))
            .unwrap();
        assert_eq!(first.claimed.len(), 1);

        let expired_at =
            (now + chrono::Duration::seconds(2)).to_rfc3339_opts(SecondsFormat::Micros, true);
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE deliveries SET claim_expires_at=?1 WHERE delivery_id=?2",
                params![expired_at, first.claimed[0].delivery_id],
            )
            .unwrap();

        let reclaimed = store
            .claim_due_deliveries(
                now + chrono::Duration::seconds(3),
                1,
                Duration::from_secs(60),
            )
            .unwrap();
        assert_eq!(reclaimed.reclaimed_expired, 1);
        assert_eq!(reclaimed.claimed.len(), 1);
        assert!(reclaimed.claimed[0].claim_generation > first.claimed[0].claim_generation);
        assert!(
            !store
                .complete_delivery_claim(
                    &first.claimed[0],
                    now + chrono::Duration::seconds(4)
                )
                .unwrap()
        );
        assert!(
            store
                .complete_delivery_claim(
                    &reclaimed.claimed[0],
                    now + chrono::Duration::seconds(4)
                )
                .unwrap()
        );
    }

    #[test]
    fn concurrent_claimers_never_receive_the_same_delivery() {
        let store = store_with_deliveries(1);
        let other = store.clone();
        let now = DateTime::parse_from_rfc3339("2026-01-01T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let first = std::thread::spawn(move || {
            store
                .claim_due_deliveries(now, 1, Duration::from_secs(60))
                .unwrap()
        });
        let second = std::thread::spawn(move || {
            other
                .claim_due_deliveries(now, 1, Duration::from_secs(60))
                .unwrap()
        });
        let first = first.join().unwrap();
        let second = second.join().unwrap();
        assert_ne!(first.claimed.len(), second.claimed.len());
        assert_eq!(first.claimed.len() + second.claimed.len(), 1);
    }
}
