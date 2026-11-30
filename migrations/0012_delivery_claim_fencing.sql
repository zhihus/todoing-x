-- Durable scheduler claims, fencing and delivery lifecycle metadata.
ALTER TABLE deliveries ADD COLUMN recipient_snapshot_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(recipient_snapshot_json));
UPDATE deliveries
SET recipient_snapshot_json = COALESCE(
  (SELECT recipient_snapshot_json FROM alarm_recipients
   WHERE alarm_recipients.alarm_id = deliveries.alarm_id
     AND alarm_recipients.recipient_key = deliveries.recipient_key),
  json_object('recipient_key', deliveries.recipient_key)
);
CREATE TRIGGER deliveries_recipient_snapshot_immutable
BEFORE UPDATE OF recipient_snapshot_json ON deliveries
WHEN OLD.recipient_snapshot_json <> NEW.recipient_snapshot_json
BEGIN SELECT RAISE(ABORT, 'delivery recipient snapshot is immutable'); END;
ALTER TABLE deliveries ADD COLUMN claim_token TEXT;
ALTER TABLE deliveries ADD COLUMN lease_until TEXT;
ALTER TABLE deliveries ADD COLUMN fencing_generation INTEGER NOT NULL DEFAULT 0 CHECK(fencing_generation >= 0);
ALTER TABLE deliveries ADD COLUMN last_error_code TEXT;
ALTER TABLE deliveries ADD COLUMN last_error_diagnostic TEXT;
ALTER TABLE deliveries ADD COLUMN acknowledged_at TEXT;
ALTER TABLE deliveries ADD COLUMN completed_at TEXT;
CREATE INDEX idx_deliveries_claim_lease ON deliveries(status, lease_until, next_attempt_at);
CREATE TABLE scheduler_state (
  state_key TEXT PRIMARY KEY CHECK(length(trim(state_key)) BETWEEN 1 AND 128),
  state_value TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
