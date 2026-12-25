ALTER TABLE occurrences ADD COLUMN start_date TEXT;
ALTER TABLE occurrences ADD COLUMN end_date TEXT;
ALTER TABLE occurrence_overrides ADD COLUMN start_date TEXT;
ALTER TABLE occurrence_overrides ADD COLUMN end_date TEXT;

CREATE INDEX idx_occurrences_series_start_date
ON occurrences(series_id, start_date, end_date)
WHERE start_date IS NOT NULL;

CREATE INDEX idx_occurrences_task_start_date
ON occurrences(task_id, start_date, end_date)
WHERE task_id IS NOT NULL AND start_date IS NOT NULL;

CREATE INDEX idx_occurrences_event_start_date
ON occurrences(event_id, start_date, end_date)
WHERE event_id IS NOT NULL AND start_date IS NOT NULL;

CREATE TRIGGER occurrences_date_shape_insert
BEFORE INSERT ON occurrences
BEGIN
    SELECT CASE
        WHEN (SELECT all_day FROM recurrence_series WHERE series_id = NEW.series_id) = 1
             AND (NEW.start_date IS NULL OR NEW.end_date IS NULL OR NEW.start_date >= NEW.end_date OR date(NEW.start_date) IS NOT NEW.start_date OR date(NEW.end_date) IS NOT NEW.end_date
                  OR NEW.start_at IS NOT NULL OR NEW.end_at IS NOT NULL OR NEW.due_at IS NOT NULL)
        THEN RAISE(ABORT, 'all-day occurrence requires exclusive local dates only')
        WHEN (SELECT all_day FROM recurrence_series WHERE series_id = NEW.series_id) = 0
             AND (NEW.start_date IS NOT NULL OR NEW.end_date IS NOT NULL
                  OR NEW.start_at IS NULL OR NEW.end_at IS NULL)
        THEN RAISE(ABORT, 'timed occurrence requires timestamp bounds only')
    END;
END;

CREATE TRIGGER occurrences_date_shape_update
BEFORE UPDATE OF series_id, start_at, end_at, due_at, start_date, end_date ON occurrences
BEGIN
    SELECT CASE
        WHEN (SELECT all_day FROM recurrence_series WHERE series_id = NEW.series_id) = 1
             AND (NEW.start_date IS NULL OR NEW.end_date IS NULL OR NEW.start_date >= NEW.end_date OR date(NEW.start_date) IS NOT NEW.start_date OR date(NEW.end_date) IS NOT NEW.end_date
                  OR NEW.start_at IS NOT NULL OR NEW.end_at IS NOT NULL OR NEW.due_at IS NOT NULL)
        THEN RAISE(ABORT, 'all-day occurrence requires exclusive local dates only')
        WHEN (SELECT all_day FROM recurrence_series WHERE series_id = NEW.series_id) = 0
             AND (NEW.start_date IS NOT NULL OR NEW.end_date IS NOT NULL
                  OR NEW.start_at IS NULL OR NEW.end_at IS NULL)
        THEN RAISE(ABORT, 'timed occurrence requires timestamp bounds only')
    END;
END;

CREATE TRIGGER occurrence_overrides_date_shape_insert
BEFORE INSERT ON occurrence_overrides
BEGIN
    SELECT CASE
        WHEN (SELECT s.all_day FROM occurrences o JOIN recurrence_series s ON s.series_id=o.series_id
              WHERE o.occurrence_id=NEW.occurrence_id) = 1
             AND (
                 NEW.start_at IS NOT NULL OR NEW.end_at IS NOT NULL OR NEW.due_at IS NOT NULL
                 OR ((NEW.start_date IS NOT NULL OR NEW.end_date IS NOT NULL)
                     AND (NEW.start_date IS NULL OR NEW.end_date IS NULL OR NEW.start_date >= NEW.end_date OR date(NEW.start_date) IS NOT NEW.start_date OR date(NEW.end_date) IS NOT NEW.end_date
                          OR date(NEW.start_date) IS NOT NEW.start_date OR date(NEW.end_date) IS NOT NEW.end_date))
             )
        THEN RAISE(ABORT, 'all-day override requires exclusive local dates only')
        WHEN (SELECT s.all_day FROM occurrences o JOIN recurrence_series s ON s.series_id=o.series_id
              WHERE o.occurrence_id=NEW.occurrence_id) = 0
             AND (NEW.start_date IS NOT NULL OR NEW.end_date IS NOT NULL)
        THEN RAISE(ABORT, 'timed override cannot contain local date bounds')
    END;
END;

CREATE TRIGGER occurrence_overrides_date_shape_update
BEFORE UPDATE OF start_at, end_at, due_at, start_date, end_date ON occurrence_overrides
BEGIN
    SELECT CASE
        WHEN (SELECT s.all_day FROM occurrences o JOIN recurrence_series s ON s.series_id=o.series_id
              WHERE o.occurrence_id=NEW.occurrence_id) = 1
             AND (
                 NEW.start_at IS NOT NULL OR NEW.end_at IS NOT NULL OR NEW.due_at IS NOT NULL
                 OR ((NEW.start_date IS NOT NULL OR NEW.end_date IS NOT NULL)
                     AND (NEW.start_date IS NULL OR NEW.end_date IS NULL OR NEW.start_date >= NEW.end_date OR date(NEW.start_date) IS NOT NEW.start_date OR date(NEW.end_date) IS NOT NEW.end_date
                          OR date(NEW.start_date) IS NOT NEW.start_date OR date(NEW.end_date) IS NOT NEW.end_date))
             )
        THEN RAISE(ABORT, 'all-day override requires exclusive local dates only')
        WHEN (SELECT s.all_day FROM occurrences o JOIN recurrence_series s ON s.series_id=o.series_id
              WHERE o.occurrence_id=NEW.occurrence_id) = 0
             AND (NEW.start_date IS NOT NULL OR NEW.end_date IS NOT NULL)
        THEN RAISE(ABORT, 'timed override cannot contain local date bounds')
    END;
END;
