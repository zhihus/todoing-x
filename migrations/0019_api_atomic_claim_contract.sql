-- Distinguish provisional claims for handlers whose domain write and response commit together.
-- Existing rows remain legacy/fail-closed because their handler transaction boundary is unknown.
ALTER TABLE api_requests
    ADD COLUMN transaction_mode TEXT NOT NULL DEFAULT 'legacy'
    CHECK(transaction_mode IN ('legacy','atomic_v1'));
