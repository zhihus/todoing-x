CREATE TABLE recurrence_series_segments (
    segment_id TEXT PRIMARY KEY CHECK(length(trim(segment_id)) BETWEEN 1 AND 128),
    series_id TEXT NOT NULL REFERENCES recurrence_series(series_id) ON DELETE RESTRICT,
    effective_from TEXT NOT NULL,
    recurrence_rule TEXT NOT NULL CHECK(length(trim(recurrence_rule)) BETWEEN 1 AND 2048),
    timezone_id TEXT NOT NULL CHECK(length(trim(timezone_id)) BETWEEN 1 AND 128),
    dtstart TEXT NOT NULL,
    duration_seconds INTEGER NOT NULL CHECK(duration_seconds > 0),
    monthly_missing_day_policy TEXT NOT NULL CHECK(monthly_missing_day_policy IN ('ask','last_day','skip')),
    leap_day_policy TEXT NOT NULL CHECK(leap_day_policy IN ('ask','skip','february_28','march_1')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(series_id, effective_from)
);

CREATE INDEX idx_recurrence_segments_effective
ON recurrence_series_segments(series_id, effective_from);

CREATE TABLE recurrence_series_history (
    history_id INTEGER PRIMARY KEY AUTOINCREMENT,
    series_id TEXT NOT NULL REFERENCES recurrence_series(series_id) ON DELETE RESTRICT,
    actor_id TEXT NOT NULL CHECK(length(trim(actor_id)) BETWEEN 1 AND 128),
    operation TEXT NOT NULL CHECK(operation IN ('edited')),
    occurred_at TEXT NOT NULL,
    before_json TEXT NOT NULL CHECK(json_valid(before_json)),
    after_json TEXT NOT NULL CHECK(json_valid(after_json))
);

CREATE INDEX idx_recurrence_series_history_series
ON recurrence_series_history(series_id, history_id);

CREATE TRIGGER recurrence_series_history_no_update
BEFORE UPDATE ON recurrence_series_history
BEGIN SELECT RAISE(ABORT, 'recurrence series history is append-only'); END;

CREATE TRIGGER recurrence_series_history_no_delete
BEFORE DELETE ON recurrence_series_history
BEGIN SELECT RAISE(ABORT, 'recurrence series history is append-only'); END;
