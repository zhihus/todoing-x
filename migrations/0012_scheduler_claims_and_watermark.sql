-- Durable scheduler state and fenced delivery claims (schema v12).
ALTER TABLE deliveries ADD COLUMN claim_token TEXT;
ALTER TABLE deliveries ADD COLUMN claim_expires_at TEXT;
ALTER TABLE deliveries ADD COLUMN claim_generation INTEGER NOT NULL DEFAULT 0 CHECK(claim_generation >= 0);
ALTER TABLE deliveries ADD COLUMN error_classification TEXT CHECK(error_classification IS NULL OR error_classification IN ('transient','permanent'));
ALTER TABLE deliveries ADD COLUMN failure_reason TEXT;
ALTER TABLE deliveries ADD COLUMN acknowledged_at TEXT;
ALTER TABLE deliveries ADD COLUMN completed_at TEXT;
ALTER TABLE deliveries ADD COLUMN skipped_at TEXT;

ALTER TABLE recovery_batches ADD COLUMN claim_token TEXT;
ALTER TABLE recovery_batches ADD COLUMN claim_expires_at TEXT;
ALTER TABLE recovery_batches ADD COLUMN claim_generation INTEGER NOT NULL DEFAULT 0 CHECK(claim_generation >= 0);

CREATE INDEX idx_deliveries_claim_expiry ON deliveries(status, claim_expires_at);
CREATE INDEX idx_recovery_batches_claim_expiry ON recovery_batches(status, claim_expires_at);

CREATE TABLE scheduler_state (
    singleton_id INTEGER PRIMARY KEY CHECK(singleton_id = 1),
    initialized_at TEXT,
    last_successful_tick_at TEXT,
    updated_at TEXT NOT NULL,
    CHECK(last_successful_tick_at IS NULL OR initialized_at IS NOT NULL),
    CHECK(last_successful_tick_at IS NULL OR last_successful_tick_at >= initialized_at)
);
