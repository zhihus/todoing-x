-- Additive calendar, recurrence, alarm delivery and API idempotency schema.
ALTER TABLE tasks ADD COLUMN start_at TEXT;
ALTER TABLE tasks ADD COLUMN due_at TEXT;
ALTER TABLE tasks ADD COLUMN timezone_id TEXT;
ALTER TABLE tasks ADD COLUMN all_day INTEGER NOT NULL DEFAULT 0 CHECK(all_day IN (0,1));
ALTER TABLE tasks ADD COLUMN start_date TEXT;
ALTER TABLE tasks ADD COLUMN due_date TEXT;
ALTER TABLE tasks ADD COLUMN duration_seconds INTEGER CHECK(duration_seconds IS NULL OR duration_seconds > 0);
CREATE INDEX idx_tasks_due_at ON tasks(due_at);
CREATE INDEX idx_tasks_start_at ON tasks(start_at);

CREATE TABLE calendar_events (
 event_id TEXT PRIMARY KEY CHECK(length(trim(event_id)) BETWEEN 1 AND 128),
 title TEXT NOT NULL CHECK(length(trim(title)) BETWEEN 1 AND 512),
 description TEXT NOT NULL DEFAULT '',
 start_at TEXT, end_at TEXT, start_date TEXT, end_date TEXT,
 timezone_id TEXT NOT NULL CHECK(length(trim(timezone_id)) BETWEEN 1 AND 128),
 status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('active','cancelled','archived')),
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 CHECK((start_at IS NOT NULL AND end_at IS NOT NULL AND start_date IS NULL AND end_date IS NULL AND start_at < end_at)
    OR (start_at IS NULL AND end_at IS NULL AND start_date IS NOT NULL AND end_date IS NOT NULL AND start_date < end_date))
);
CREATE TABLE recurrence_series (
 series_id TEXT PRIMARY KEY CHECK(length(trim(series_id)) BETWEEN 1 AND 128),
 task_id INTEGER REFERENCES tasks(task_id) ON DELETE RESTRICT,
 event_id TEXT REFERENCES calendar_events(event_id) ON DELETE RESTRICT,
 recurrence_rule TEXT NOT NULL CHECK(length(trim(recurrence_rule)) BETWEEN 1 AND 2048),
 timezone_id TEXT NOT NULL CHECK(length(trim(timezone_id)) BETWEEN 1 AND 128),
 dtstart TEXT NOT NULL, occurrence_count INTEGER CHECK(occurrence_count IS NULL OR occurrence_count > 0),
 until_at TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 CHECK((task_id IS NOT NULL AND event_id IS NULL) OR (task_id IS NULL AND event_id IS NOT NULL)),
 CHECK(NOT(occurrence_count IS NOT NULL AND until_at IS NOT NULL))
);
CREATE UNIQUE INDEX idx_recurrence_series_task ON recurrence_series(task_id) WHERE task_id IS NOT NULL;
CREATE UNIQUE INDEX idx_recurrence_series_event ON recurrence_series(event_id) WHERE event_id IS NOT NULL;
CREATE TABLE occurrences (
 occurrence_id TEXT PRIMARY KEY CHECK(length(trim(occurrence_id)) BETWEEN 1 AND 128),
 series_id TEXT NOT NULL REFERENCES recurrence_series(series_id) ON DELETE RESTRICT,
 recurrence_id TEXT NOT NULL CHECK(length(trim(recurrence_id)) BETWEEN 1 AND 128),
 task_id INTEGER REFERENCES tasks(task_id) ON DELETE RESTRICT,
 event_id TEXT REFERENCES calendar_events(event_id) ON DELETE RESTRICT,
 start_at TEXT, end_at TEXT, due_at TEXT,
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','in_progress','completed','skipped','cancelled')),
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 UNIQUE(series_id, recurrence_id),
 CHECK((task_id IS NOT NULL AND event_id IS NULL) OR (task_id IS NULL AND event_id IS NOT NULL)),
 CHECK((start_at IS NULL AND end_at IS NULL) OR (start_at IS NOT NULL AND end_at IS NOT NULL AND start_at < end_at))
);
CREATE INDEX idx_occurrences_task_due ON occurrences(task_id,due_at) WHERE task_id IS NOT NULL;
CREATE INDEX idx_occurrences_event_start ON occurrences(event_id,start_at) WHERE event_id IS NOT NULL;
CREATE INDEX idx_occurrences_series_status ON occurrences(series_id,status);
CREATE TABLE occurrence_overrides (
 occurrence_id TEXT PRIMARY KEY REFERENCES occurrences(occurrence_id) ON DELETE RESTRICT,
 start_at TEXT, end_at TEXT, due_at TEXT, title TEXT, description TEXT, updated_at TEXT NOT NULL,
 CHECK((start_at IS NULL AND end_at IS NULL) OR (start_at IS NOT NULL AND end_at IS NOT NULL AND start_at < end_at))
);
CREATE TABLE recurrence_exdates (
 series_id TEXT NOT NULL REFERENCES recurrence_series(series_id) ON DELETE RESTRICT,
 recurrence_id TEXT NOT NULL CHECK(length(trim(recurrence_id)) BETWEEN 1 AND 128),
 created_at TEXT NOT NULL, PRIMARY KEY(series_id,recurrence_id)
);
CREATE TABLE alarms (
 alarm_id TEXT PRIMARY KEY CHECK(length(trim(alarm_id)) BETWEEN 1 AND 128),
 task_id INTEGER REFERENCES tasks(task_id) ON DELETE RESTRICT,
 event_id TEXT REFERENCES calendar_events(event_id) ON DELETE RESTRICT,
 occurrence_id TEXT REFERENCES occurrences(occurrence_id) ON DELETE RESTRICT,
 trigger_type TEXT NOT NULL CHECK(trigger_type IN ('absolute','before_start','before_end')),
 trigger_at TEXT, offset_seconds INTEGER,
 enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
 busy_policy TEXT NOT NULL DEFAULT 'deliver' CHECK(busy_policy IN ('deliver','skip','defer')),
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 CHECK((task_id IS NOT NULL)+(event_id IS NOT NULL)+(occurrence_id IS NOT NULL)=1),
 CHECK((trigger_type='absolute' AND trigger_at IS NOT NULL AND offset_seconds IS NULL)
    OR (trigger_type IN ('before_start','before_end') AND trigger_at IS NULL AND offset_seconds IS NOT NULL AND offset_seconds>=0))
);
CREATE INDEX idx_alarms_task ON alarms(task_id) WHERE task_id IS NOT NULL;
CREATE INDEX idx_alarms_event ON alarms(event_id) WHERE event_id IS NOT NULL;
CREATE INDEX idx_alarms_occurrence ON alarms(occurrence_id) WHERE occurrence_id IS NOT NULL;
CREATE TABLE alarm_recipients (
 alarm_id TEXT NOT NULL REFERENCES alarms(alarm_id) ON DELETE RESTRICT,
 recipient_key TEXT NOT NULL CHECK(length(trim(recipient_key)) BETWEEN 1 AND 256),
 recipient_snapshot_json TEXT NOT NULL CHECK(json_valid(recipient_snapshot_json)),
 created_at TEXT NOT NULL, PRIMARY KEY(alarm_id,recipient_key)
);
CREATE TABLE deliveries (
 delivery_id TEXT PRIMARY KEY CHECK(length(trim(delivery_id)) BETWEEN 1 AND 128),
 alarm_id TEXT NOT NULL REFERENCES alarms(alarm_id) ON DELETE RESTRICT,
 occurrence_id TEXT REFERENCES occurrences(occurrence_id) ON DELETE RESTRICT,
 recipient_key TEXT NOT NULL CHECK(length(trim(recipient_key)) BETWEEN 1 AND 256),
 idempotency_key TEXT NOT NULL UNIQUE CHECK(length(trim(idempotency_key)) BETWEEN 1 AND 256),
 status TEXT NOT NULL CHECK(status IN ('pending','sending','delivered','failed','cancelled','dead_letter')),
 scheduled_at TEXT NOT NULL, next_attempt_at TEXT,
 cycle_id TEXT NOT NULL CHECK(length(trim(cycle_id)) BETWEEN 1 AND 128),
 attempt_count INTEGER NOT NULL DEFAULT 0 CHECK(attempt_count>=0),
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_deliveries_alarm_occurrence_recipient ON deliveries(alarm_id,occurrence_id,recipient_key) WHERE occurrence_id IS NOT NULL;
CREATE UNIQUE INDEX idx_deliveries_alarm_once_recipient ON deliveries(alarm_id,recipient_key) WHERE occurrence_id IS NULL;
CREATE INDEX idx_deliveries_due ON deliveries(status,next_attempt_at);
CREATE INDEX idx_deliveries_recipient_status ON deliveries(recipient_key,status,next_attempt_at);
CREATE TABLE delivery_attempts (
 attempt_id INTEGER PRIMARY KEY AUTOINCREMENT,
 delivery_id TEXT NOT NULL REFERENCES deliveries(delivery_id) ON DELETE RESTRICT,
 cycle_id TEXT NOT NULL CHECK(length(trim(cycle_id)) BETWEEN 1 AND 128),
 attempt_number INTEGER NOT NULL CHECK(attempt_number>0),
 started_at TEXT NOT NULL, completed_at TEXT,
 outcome TEXT CHECK(outcome IS NULL OR outcome IN ('success','transient_failure','permanent_failure')),
 error_code TEXT, diagnostic TEXT,
 UNIQUE(delivery_id,cycle_id,attempt_number)
);
CREATE INDEX idx_delivery_attempts_cycle ON delivery_attempts(delivery_id,cycle_id,attempt_number);
CREATE TABLE recovery_batches (
 batch_id TEXT PRIMARY KEY CHECK(length(trim(batch_id)) BETWEEN 1 AND 128),
 recipient_key TEXT NOT NULL CHECK(length(trim(recipient_key)) BETWEEN 1 AND 256),
 window_start TEXT NOT NULL, window_end TEXT NOT NULL CHECK(window_start<window_end),
 summary_json TEXT NOT NULL CHECK(json_valid(summary_json)),
 idempotency_key TEXT NOT NULL UNIQUE CHECK(length(trim(idempotency_key)) BETWEEN 1 AND 256),
 status TEXT NOT NULL CHECK(status IN ('pending','sending','delivered','failed')),
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE INDEX idx_recovery_batches_recipient_status ON recovery_batches(recipient_key,status);
CREATE TABLE holiday_dataset_versions (
 dataset_version_id TEXT PRIMARY KEY CHECK(length(trim(dataset_version_id)) BETWEEN 1 AND 128),
 country_code TEXT NOT NULL CHECK(length(country_code)=2), subdivision_code TEXT,
 year INTEGER NOT NULL CHECK(year BETWEEN 1900 AND 2200), source_version TEXT NOT NULL,
 fetched_at TEXT NOT NULL, content_sha256 TEXT NOT NULL CHECK(length(content_sha256)=64),
 UNIQUE(country_code,subdivision_code,year,source_version)
);
CREATE TABLE holiday_dates (
 dataset_version_id TEXT NOT NULL REFERENCES holiday_dataset_versions(dataset_version_id) ON DELETE RESTRICT,
 holiday_date TEXT NOT NULL, name TEXT NOT NULL, holiday_type TEXT NOT NULL CHECK(holiday_type='Public'),
 PRIMARY KEY(dataset_version_id,holiday_date,name)
);
CREATE INDEX idx_holiday_dates_date ON holiday_dates(holiday_date);
CREATE TABLE api_idempotency (
 project_id TEXT NOT NULL, actor_key TEXT NOT NULL, operation TEXT NOT NULL, request_key TEXT NOT NULL,
 payload_hash TEXT NOT NULL CHECK(length(payload_hash)=64), response_json TEXT,
 response_status TEXT NOT NULL CHECK(response_status IN ('ok','needs_input','error')),
 created_at TEXT NOT NULL, PRIMARY KEY(project_id,actor_key,operation,request_key)
);

CREATE TRIGGER delivery_attempts_no_update
BEFORE UPDATE ON delivery_attempts
BEGIN SELECT RAISE(ABORT, 'delivery attempts are append-only'); END;
CREATE TRIGGER delivery_attempts_no_delete
BEFORE DELETE ON delivery_attempts
BEGIN SELECT RAISE(ABORT, 'delivery attempts are append-only'); END;
