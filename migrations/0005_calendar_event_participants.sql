-- Event participant snapshots and immutable calendar event audit history.
CREATE TABLE calendar_event_participants (
 participant_id TEXT PRIMARY KEY CHECK(length(trim(participant_id)) BETWEEN 1 AND 128),
 event_id TEXT NOT NULL REFERENCES calendar_events(event_id) ON DELETE RESTRICT,
 display_label TEXT NOT NULL CHECK(length(trim(display_label)) BETWEEN 1 AND 256),
 routing_key TEXT CHECK(routing_key IS NULL OR length(trim(routing_key)) BETWEEN 1 AND 256),
 position INTEGER NOT NULL CHECK(position >= 0),
 created_at TEXT NOT NULL,
 updated_at TEXT NOT NULL,
 UNIQUE(event_id, position),
 UNIQUE(event_id, participant_id)
);
CREATE INDEX idx_event_participants_event_order
 ON calendar_event_participants(event_id, position);

CREATE TABLE calendar_event_history (
 history_id INTEGER PRIMARY KEY AUTOINCREMENT,
 event_id TEXT NOT NULL REFERENCES calendar_events(event_id) ON DELETE RESTRICT,
 actor_id TEXT NOT NULL CHECK(length(trim(actor_id)) BETWEEN 1 AND 128),
 operation TEXT NOT NULL CHECK(operation IN ('created','updated','cancelled')),
 occurred_at TEXT NOT NULL,
 before_json TEXT CHECK(before_json IS NULL OR json_valid(before_json)),
 after_json TEXT NOT NULL CHECK(json_valid(after_json))
);
CREATE INDEX idx_calendar_event_history_event
 ON calendar_event_history(event_id, history_id);
CREATE TRIGGER calendar_event_history_no_update
BEFORE UPDATE ON calendar_event_history
BEGIN SELECT RAISE(ABORT, 'calendar event history is append-only'); END;
CREATE TRIGGER calendar_event_history_no_delete
BEFORE DELETE ON calendar_event_history
BEGIN SELECT RAISE(ABORT, 'calendar event history is append-only'); END;
