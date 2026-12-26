ALTER TABLE recurrence_series
ADD COLUMN all_day INTEGER NOT NULL DEFAULT 0 CHECK (all_day IN (0, 1));

ALTER TABLE recurrence_series
ADD COLUMN duration_seconds INTEGER CHECK (duration_seconds IS NULL OR duration_seconds > 0);

ALTER TABLE recurrence_series
ADD COLUMN duration_days INTEGER CHECK (duration_days IS NULL OR duration_days > 0);

ALTER TABLE recurrence_series
ADD COLUMN monthly_missing_day_policy TEXT NOT NULL DEFAULT 'skip'
CHECK (monthly_missing_day_policy IN ('ask', 'last_day', 'skip'));

ALTER TABLE recurrence_series
ADD COLUMN leap_day_policy TEXT NOT NULL DEFAULT 'february_28'
CHECK (leap_day_policy IN ('ask', 'skip', 'february_28', 'march_1'));

ALTER TABLE occurrences
ADD COLUMN holiday_dataset_version TEXT;

CREATE INDEX idx_occurrences_series_start
ON occurrences(series_id, start_at, end_at);

CREATE TABLE occurrence_history (
    history_id INTEGER PRIMARY KEY AUTOINCREMENT,
    occurrence_id TEXT NOT NULL REFERENCES occurrences(occurrence_id) ON DELETE RESTRICT,
    actor_id TEXT NOT NULL CHECK (length(trim(actor_id)) BETWEEN 1 AND 128),
    operation TEXT NOT NULL CHECK (operation IN ('created', 'overridden', 'excluded', 'status_changed')),
    occurred_at TEXT NOT NULL,
    before_json TEXT CHECK (before_json IS NULL OR json_valid(before_json)),
    after_json TEXT NOT NULL CHECK (json_valid(after_json))
);

CREATE INDEX idx_occurrence_history_occurrence
ON occurrence_history(occurrence_id, history_id);

CREATE TRIGGER occurrence_history_no_update
BEFORE UPDATE ON occurrence_history
BEGIN SELECT RAISE(ABORT, 'occurrence history is append-only'); END;

CREATE TRIGGER occurrence_history_no_delete
BEFORE DELETE ON occurrence_history
BEGIN SELECT RAISE(ABORT, 'occurrence history is append-only'); END;
