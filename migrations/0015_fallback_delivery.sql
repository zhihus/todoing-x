
-- Explicit one-hop fallback delivery support (schema v15).
ALTER TABLE deliveries
    ADD COLUMN delivery_kind TEXT NOT NULL DEFAULT 'reminder';
ALTER TABLE deliveries
    ADD COLUMN parent_delivery_id TEXT;

DROP INDEX idx_deliveries_alarm_occurrence_recipient;
DROP INDEX idx_deliveries_alarm_once_recipient;

CREATE UNIQUE INDEX idx_deliveries_alarm_occurrence_recipient
    ON deliveries(alarm_id,occurrence_id,recipient_key,delivery_kind)
    WHERE occurrence_id IS NOT NULL;
CREATE UNIQUE INDEX idx_deliveries_alarm_once_recipient
    ON deliveries(alarm_id,recipient_key,delivery_kind)
    WHERE occurrence_id IS NULL;
CREATE UNIQUE INDEX idx_deliveries_fallback_parent
    ON deliveries(parent_delivery_id)
    WHERE delivery_kind='fallback_notice';
CREATE INDEX idx_deliveries_kind_due
    ON deliveries(delivery_kind,status,next_attempt_at);

CREATE TRIGGER deliveries_validate_kind_insert
BEFORE INSERT ON deliveries
WHEN
    NEW.delivery_kind NOT IN ('reminder','fallback_notice')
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
BEGIN
    SELECT RAISE(ABORT, 'invalid fallback delivery parent');
END;

CREATE TRIGGER deliveries_validate_kind_update
BEFORE UPDATE OF delivery_kind,parent_delivery_id ON deliveries
WHEN
    NEW.delivery_kind NOT IN ('reminder','fallback_notice')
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
