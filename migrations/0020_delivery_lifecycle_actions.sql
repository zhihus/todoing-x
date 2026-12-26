-- Delivery lifecycle normalization (schema v20).
-- Additive: every existing deliveries row is copied with its values unchanged;
-- historical busy-skip rows keep status 'cancelled' and are displayed as
-- 'skipped' by the read projection. The status CHECK gains 'skipped' so new
-- busy-policy skips and user skips persist the single lifecycle term, and the
-- append-only delivery_actions audit table records user actions.
CREATE TABLE deliveries_v20 (
 delivery_id TEXT PRIMARY KEY CHECK(length(trim(delivery_id)) BETWEEN 1 AND 128),
 alarm_id TEXT NOT NULL REFERENCES alarms(alarm_id) ON DELETE RESTRICT,
 occurrence_id TEXT REFERENCES occurrences(occurrence_id) ON DELETE RESTRICT,
 recipient_key TEXT NOT NULL CHECK(length(trim(recipient_key)) BETWEEN 1 AND 256),
 idempotency_key TEXT NOT NULL UNIQUE CHECK(length(trim(idempotency_key)) BETWEEN 1 AND 256),
 status TEXT NOT NULL CHECK(status IN ('pending','sending','delivered','failed','cancelled','skipped','dead_letter')),
 scheduled_at TEXT NOT NULL, next_attempt_at TEXT,
 cycle_id TEXT NOT NULL CHECK(length(trim(cycle_id)) BETWEEN 1 AND 128),
 attempt_count INTEGER NOT NULL DEFAULT 0 CHECK(attempt_count>=0),
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 claim_token TEXT,
 claim_expires_at TEXT,
 claim_generation INTEGER NOT NULL DEFAULT 0 CHECK(claim_generation >= 0),
 error_classification TEXT CHECK(error_classification IS NULL OR error_classification IN ('transient','permanent')),
 failure_reason TEXT,
 acknowledged_at TEXT,
 completed_at TEXT,
 skipped_at TEXT,
 missed_at TEXT,
 missed_reason TEXT,
 recipient_snapshot_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(recipient_snapshot_json)),
 delivery_kind TEXT NOT NULL DEFAULT 'reminder',
 parent_delivery_id TEXT
);
INSERT INTO deliveries_v20 (
    delivery_id,alarm_id,occurrence_id,recipient_key,idempotency_key,status,scheduled_at,
    next_attempt_at,cycle_id,attempt_count,created_at,updated_at,claim_token,claim_expires_at,
    claim_generation,error_classification,failure_reason,acknowledged_at,completed_at,skipped_at,
    missed_at,missed_reason,recipient_snapshot_json,delivery_kind,parent_delivery_id
)
SELECT
    delivery_id,alarm_id,occurrence_id,recipient_key,idempotency_key,status,scheduled_at,
    next_attempt_at,cycle_id,attempt_count,created_at,updated_at,claim_token,claim_expires_at,
    claim_generation,error_classification,failure_reason,acknowledged_at,completed_at,skipped_at,
    missed_at,missed_reason,recipient_snapshot_json,delivery_kind,parent_delivery_id
FROM deliveries;
DROP TABLE deliveries;
ALTER TABLE deliveries_v20 RENAME TO deliveries;

CREATE UNIQUE INDEX idx_deliveries_alarm_occurrence_recipient
    ON deliveries(alarm_id,occurrence_id,recipient_key,delivery_kind)
    WHERE occurrence_id IS NOT NULL;
CREATE UNIQUE INDEX idx_deliveries_alarm_once_recipient
    ON deliveries(alarm_id,recipient_key,delivery_kind)
    WHERE occurrence_id IS NULL;
CREATE INDEX idx_deliveries_due ON deliveries(status,next_attempt_at);
CREATE INDEX idx_deliveries_recipient_status ON deliveries(recipient_key,status,next_attempt_at);
CREATE INDEX idx_deliveries_claim_expiry ON deliveries(status,claim_expires_at);
CREATE UNIQUE INDEX idx_deliveries_fallback_parent
    ON deliveries(parent_delivery_id)
    WHERE delivery_kind='fallback_notice';
CREATE INDEX idx_deliveries_kind_due
    ON deliveries(delivery_kind,status,next_attempt_at);

CREATE TRIGGER deliveries_validate_kind_insert
BEFORE INSERT ON deliveries
WHEN
    NEW.delivery_kind NOT IN ('reminder','fallback_notice','snooze')
    OR (NEW.delivery_kind='reminder' AND NEW.parent_delivery_id IS NOT NULL)
    OR (
        NEW.delivery_kind='fallback_notice'
        AND (
            NEW.parent_delivery_id IS NULL
            OR NOT EXISTS (
                SELECT 1 FROM deliveries p
                WHERE p.delivery_id=NEW.parent_delivery_id
                  AND p.delivery_kind='reminder'
                  AND p.status IN ('failed','dead_letter')
            )
        )
    )
    OR (NEW.delivery_kind='snooze' AND NEW.parent_delivery_id IS NULL)
BEGIN
    SELECT RAISE(ABORT, 'invalid fallback delivery parent');
END;

CREATE TRIGGER deliveries_validate_kind_update
BEFORE UPDATE OF delivery_kind,parent_delivery_id ON deliveries
WHEN
    NEW.delivery_kind NOT IN ('reminder','fallback_notice','snooze')
    OR (NEW.delivery_kind='reminder' AND NEW.parent_delivery_id IS NOT NULL)
    OR (
        NEW.delivery_kind='fallback_notice'
        AND (
            NEW.parent_delivery_id IS NULL
            OR NOT EXISTS (
                SELECT 1 FROM deliveries p
                WHERE p.delivery_id=NEW.parent_delivery_id
                  AND p.delivery_kind='reminder'
                  AND p.status IN ('failed','dead_letter')
            )
        )
    )
    OR (NEW.delivery_kind='snooze' AND NEW.parent_delivery_id IS NULL)
BEGIN
    SELECT RAISE(ABORT, 'invalid fallback delivery parent');
END;

CREATE TRIGGER deliveries_prevent_fallback_parent_delete
BEFORE DELETE ON deliveries
WHEN EXISTS (
    SELECT 1 FROM deliveries f
    WHERE f.parent_delivery_id=OLD.delivery_id AND f.delivery_kind='fallback_notice'
)
BEGIN
    SELECT RAISE(ABORT, 'cannot delete a delivery with a fallback child');
END;

-- Immutable audit of user delivery actions (acknowledge, complete, snooze, skip).
CREATE TABLE delivery_actions (
    action_id INTEGER PRIMARY KEY AUTOINCREMENT,
    delivery_id TEXT NOT NULL REFERENCES deliveries(delivery_id) ON DELETE RESTRICT,
    action TEXT NOT NULL CHECK(action IN ('acknowledge','complete','snooze','skip')),
    actor_id TEXT NOT NULL CHECK(length(trim(actor_id)) BETWEEN 1 AND 128),
    reason TEXT,
    payload_json TEXT CHECK(payload_json IS NULL OR json_valid(payload_json)),
    created_at TEXT NOT NULL
);
CREATE INDEX idx_delivery_actions_delivery ON delivery_actions(delivery_id, action_id);
CREATE TRIGGER delivery_actions_no_update
BEFORE UPDATE ON delivery_actions
BEGIN
    SELECT RAISE(ABORT, 'delivery actions are append-only');
END;
CREATE TRIGGER delivery_actions_no_delete
BEFORE DELETE ON delivery_actions
BEGIN
    SELECT RAISE(ABORT, 'delivery actions are append-only');
END;