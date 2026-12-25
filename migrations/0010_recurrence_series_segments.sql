-- Allow a logical recurrence series to be split into linked segments.
-- Existing occurrences remain attached to their original segment and are never rewritten.
ALTER TABLE recurrence_series ADD COLUMN parent_series_id TEXT
    REFERENCES recurrence_series(series_id) ON DELETE RESTRICT;
ALTER TABLE recurrence_series ADD COLUMN segment_start_recurrence_id TEXT;
ALTER TABLE recurrence_series ADD COLUMN segment_boundary_recurrence_id TEXT;

DROP INDEX idx_recurrence_series_task;
DROP INDEX idx_recurrence_series_event;
CREATE UNIQUE INDEX idx_recurrence_series_task_root
    ON recurrence_series(task_id) WHERE task_id IS NOT NULL AND parent_series_id IS NULL;
CREATE UNIQUE INDEX idx_recurrence_series_event_root
    ON recurrence_series(event_id) WHERE event_id IS NOT NULL AND parent_series_id IS NULL;

CREATE INDEX idx_recurrence_series_parent
    ON recurrence_series(parent_series_id) WHERE parent_series_id IS NOT NULL;

CREATE TRIGGER recurrence_series_segment_shape_insert
BEFORE INSERT ON recurrence_series
WHEN (NEW.parent_series_id IS NULL AND
      (NEW.segment_start_recurrence_id IS NOT NULL OR NEW.segment_boundary_recurrence_id IS NOT NULL))
  OR (NEW.parent_series_id IS NOT NULL AND
      (NEW.segment_start_recurrence_id IS NULL OR NEW.segment_boundary_recurrence_id IS NULL
       OR NEW.segment_start_recurrence_id = NEW.segment_boundary_recurrence_id))
BEGIN
    SELECT RAISE(ABORT, 'invalid recurrence series segment metadata');
END;

CREATE TRIGGER recurrence_series_segment_shape_update
BEFORE UPDATE OF parent_series_id, segment_start_recurrence_id, segment_boundary_recurrence_id
ON recurrence_series
WHEN (NEW.parent_series_id IS NULL AND
      (NEW.segment_start_recurrence_id IS NOT NULL OR NEW.segment_boundary_recurrence_id IS NOT NULL))
  OR (NEW.parent_series_id IS NOT NULL AND
      (NEW.segment_start_recurrence_id IS NULL OR NEW.segment_boundary_recurrence_id IS NULL
       OR NEW.segment_start_recurrence_id = NEW.segment_boundary_recurrence_id))
BEGIN
    SELECT RAISE(ABORT, 'invalid recurrence series segment metadata');
END;
