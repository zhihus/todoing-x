-- Scope API request idempotency by operation. Existing v16 claims are retained
-- in a legacy table because their operation cannot be recovered from a hash.
ALTER TABLE api_requests RENAME TO api_requests_legacy_v16;
DROP INDEX idx_api_requests_started_at;
CREATE TABLE api_requests (
    project_id TEXT NOT NULL,
    actor_id TEXT NOT NULL,
    operation TEXT NOT NULL CHECK(length(operation) BETWEEN 1 AND 128),
    request_id TEXT NOT NULL CHECK(length(request_id) BETWEEN 1 AND 128),
    request_hash TEXT NOT NULL CHECK(length(request_hash) = 64),
    state TEXT NOT NULL CHECK(state IN ('processing','completed')),
    response_json TEXT,
    started_at TEXT NOT NULL,
    completed_at TEXT,
    PRIMARY KEY(project_id, actor_id, operation, request_id),
    CHECK (
        (state='processing' AND response_json IS NULL AND completed_at IS NULL)
        OR
        (state='completed' AND response_json IS NOT NULL AND completed_at IS NOT NULL)
    )
);
CREATE INDEX idx_api_requests_started_at ON api_requests(state, started_at);
