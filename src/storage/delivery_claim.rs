use super::{Store, StoreError};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use std::time::Duration;

const CLAIM_LEASE_SECONDS: i64 = 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryClaim {
    pub delivery_id: String,
    pub alarm_id: String,
    pub occurrence_id: Option<String>,
    pub recipient_key: String,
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
            return Ok(DeliveryClaimResult { claimed: Vec::new(), reclaimed_expired: 0 });
        }
        let now_text = now.to_rfc3339_opts(SecondsFormat::Micros, true);
        let expires = now + chrono::Duration::from_std(lease)
            .map_err(|error| StoreError::InvalidConfig(format!("invalid delivery lease: {error}")))?;
        let expires_text = expires.to_rfc3339_opts(SecondsFormat::Micros, true);
        let token = claim_token()?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let reclaimed_expired = transaction.execute(
            "UPDATE deliveries
             SET status='pending', claim_token=NULL, claim_expires_at=NULL, updated_at=?1
             WHERE status='sending' AND claim_expires_at IS NOT NULL AND claim_expires_at<=?1",
            params![now_text],
        )?;

        let ids = {
            let mut statement = transaction.prepare(
                "SELECT delivery_id FROM deliveries
                 WHERE status='pending' AND scheduled_at<=?1
                   AND (next_attempt_at IS NULL OR next_attempt_at<=?1)
                 ORDER BY COALESCE(next_attempt_at, scheduled_at), delivery_id
                 LIMIT ?2"
            )?;
            let rows = statement.query_map(params![now_text, limit as i64], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        let mut claimed = Vec::with_capacity(ids.len());
        for delivery_id in ids {
            let changed = transaction.execute(
                "UPDATE deliveries
                 SET status='sending', claim_token=?1, claim_expires_at=?2,
                     claim_generation=claim_generation+1, updated_at=?3
                 WHERE delivery_id=?4 AND status='pending'
                   AND scheduled_at<=?3
                   AND (next_attempt_at IS NULL OR next_attempt_at<=?3)",
                params![token, expires_text, now_text, delivery_id],
            )?;
            if changed == 1 {
                let row = transaction.query_row(
                    "SELECT delivery_id, alarm_id, occurrence_id, recipient_key,
                            idempotency_key, scheduled_at, cycle_id, attempt_count,
                            claim_generation
                     FROM deliveries WHERE delivery_id=?1 AND claim_token=?2",
                    params![delivery_id, token],
                    |row| Ok((
                        row.get::<_, String>(0)?, row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?, row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?, row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?, row.get::<_, u32>(7)?,
                        row.get::<_, u64>(8)?,
                    )),
                )?;
                claimed.push(DeliveryClaim {
                    delivery_id: row.0, alarm_id: row.1, occurrence_id: row.2,
                    recipient_key: row.3, idempotency_key: row.4, scheduled_at: row.5,
                    cycle_id: row.6, attempt_count: row.7, claim_token: token.clone(),
                    claim_generation: row.8, claim_expires_at: expires_text.clone(),
                });
            }
        }
        transaction.commit()?;
        Ok(DeliveryClaimResult { claimed, reclaimed_expired })
    }

    /// Completes a claim only while its fencing token and generation are current.
    pub fn complete_delivery_claim(
        &self,
        claim: &DeliveryClaim,
        completed_at: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let timestamp = completed_at.to_rfc3339_opts(SecondsFormat::Micros, true);
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE deliveries
             SET status='delivered', completed_at=?1, updated_at=?1,
                 claim_token=NULL, claim_expires_at=NULL
             WHERE delivery_id=?2 AND status='sending'
               AND claim_token=?3 AND claim_generation=?4
               AND claim_expires_at>?1",
            params![timestamp, claim.delivery_id, claim.claim_token, claim.claim_generation],
        )?;
        Ok(changed == 1)
    }
}

fn claim_token() -> Result<String, StoreError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| StoreError::InvalidConfig(format!("cannot create delivery claim token: {error}")))?;
    Ok(hex::encode(bytes))
}
