ALTER TABLE tasks
ADD COLUMN time_blocking INTEGER NOT NULL DEFAULT 0
CHECK (time_blocking IN (0, 1));

CREATE INDEX idx_tasks_time_blocking_start
ON tasks(start_at, due_at)
WHERE time_blocking = 1
  AND outcome IS NULL
  AND archived_at IS NULL;
