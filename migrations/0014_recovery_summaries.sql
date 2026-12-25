-- Durable per-recipient recovery summaries and missed-delivery audit (schema v14).
ALTER TABLE deliveries ADD COLUMN missed_at TEXT;
ALTER TABLE deliveries ADD COLUMN missed_reason TEXT;
ALTER TABLE recovery_batches ADD COLUMN recipient_snapshot_json TEXT NOT NULL DEFAULT '{}'
    CHECK(json_valid(recipient_snapshot_json));
ALTER TABLE recovery_batches ADD COLUMN attempt_count INTEGER NOT NULL DEFAULT 0 CHECK(attempt_count >= 0);

CREATE TABLE recovery_missed_deliveries (
    delivery_id TEXT PRIMARY KEY REFERENCES deliveries(delivery_id) ON DELETE RESTRICT,
    recipient_key TEXT NOT NULL CHECK(length(trim(recipient_key)) BETWEEN 1 AND 256),
    recipient_snapshot_json TEXT NOT NULL CHECK(json_valid(recipient_snapshot_json)),
    scheduled_at TEXT NOT NULL,
    window_start TEXT NOT NULL,
    window_end TEXT NOT NULL CHECK(window_start < window_end),
    reason_code TEXT NOT NULL CHECK(reason_code IN ('machine_unavailable','expired_by_policy','busy_policy')),
    recorded_at TEXT NOT NULL
);
CREATE INDEX idx_recovery_missed_window ON recovery_missed_deliveries(window_start,window_end,recipient_key);

CREATE TABLE recovery_batch_attempts (
    attempt_id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id TEXT NOT NULL REFERENCES recovery_batches(batch_id) ON DELETE RESTRICT,
    attempt_number INTEGER NOT NULL CHECK(attempt_number > 0),
    started_at TEXT NOT NULL,
    completed_at TEXT,
    outcome TEXT CHECK(outcome IS NULL OR outcome IN ('success','transient_failure','permanent_failure')),
    error_code TEXT,
    diagnostic TEXT,
    UNIQUE(batch_id,attempt_number)
);
CREATE INDEX idx_recovery_attempts_batch ON recovery_batch_attempts(batch_id,attempt_number);
