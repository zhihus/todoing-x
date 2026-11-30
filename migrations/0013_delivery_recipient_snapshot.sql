-- Immutable recipient routing snapshot for each logical delivery (schema v13).
ALTER TABLE deliveries ADD COLUMN recipient_snapshot_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(recipient_snapshot_json));
