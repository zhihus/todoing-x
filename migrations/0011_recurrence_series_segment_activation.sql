-- A whole-series edit supersedes prior recurrence segments without deleting
-- their occurrences, overrides, EXDATEs, deliveries or lifecycle history.
ALTER TABLE recurrence_series
    ADD COLUMN segment_active INTEGER NOT NULL DEFAULT 1
    CHECK (segment_active IN (0, 1));

CREATE INDEX idx_recurrence_series_active_parent
    ON recurrence_series(parent_series_id, segment_active);
