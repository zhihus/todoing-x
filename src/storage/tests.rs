use super::{Store, StoreError};
use crate::config::ProjectConfig;
use crate::domain::{ProjectId, TaskId};
use crate::storage::TaskRepository;
use rusqlite::Connection;
use sha2::Digest;
use std::{fs, path::Path};
use tempfile::tempdir;

fn project_id() -> ProjectId {
    ProjectId::new("test-project").unwrap()
}

#[test]
fn initialize_creates_project_local_database_and_metadata() {
    let root = tempdir().unwrap();
    let id = project_id();

    let store = Store::initialize(root.path(), id.clone()).unwrap();

    assert!(store.database_path().is_file());
    assert_eq!(store.project_id(), &id);
    assert!(root.path().join(".todoing").is_dir());

    let stored_id: String = store
        .connection()
        .unwrap()
        .query_row(
            "SELECT value FROM store_metadata WHERE key = 'project_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_id, "test-project");
}

#[test]
fn open_checks_expected_project_identity() {
    let root = tempdir().unwrap();
    Store::initialize(root.path(), project_id()).unwrap();

    let expected = ProjectId::new("another-project").unwrap();
    assert!(matches!(
        Store::open(root.path(), Some(&expected)),
        Err(StoreError::ProjectIdMismatch { .. })
    ));

    let opened = Store::open(root.path(), None).unwrap();
    assert_eq!(opened.project_id().as_str(), "test-project");
}

#[test]
fn initialize_refuses_to_overwrite_existing_store() {
    let root = tempdir().unwrap();
    Store::initialize(root.path(), project_id()).unwrap();

    assert!(matches!(
        Store::initialize(root.path(), project_id()),
        Err(StoreError::AlreadyExists(_))
    ));
}

#[test]
fn every_connection_enforces_required_sqlite_pragmas() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();

    let foreign_keys: i64 = connection
        .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
        .unwrap();
    let synchronous: i64 = connection
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .unwrap();
    let busy_timeout: i64 = connection
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .unwrap();
    let journal_mode: String = connection
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();

    assert_eq!(foreign_keys, 1);
    assert_eq!(synchronous, 2);
    assert_eq!(busy_timeout, 10_000);
    assert_eq!(journal_mode.to_ascii_lowercase(), "delete");
}

#[test]
fn verify_reports_integrity_and_schema_version() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();

    let report = store.verify().unwrap();

    assert_eq!(report.integrity_check, "ok");
    assert_eq!(report.foreign_key_violations, 0);
    assert_eq!(report.schema_version, 20);
}

#[test]
fn schema_v12_adds_fenced_delivery_claims_and_scheduler_watermark() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();

    let delivery_columns: Vec<String> = {
        let mut statement = connection.prepare("PRAGMA table_info(deliveries)").unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    for column in [
        "claim_token",
        "claim_expires_at",
        "claim_generation",
        "error_classification",
        "failure_reason",
        "acknowledged_at",
        "completed_at",
        "skipped_at",
    ] {
        assert!(
            delivery_columns.iter().any(|value| value == column),
            "missing {column}"
        );
    }
    let recovery_columns: Vec<String> = {
        let mut statement = connection
            .prepare("PRAGMA table_info(recovery_batches)")
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    for column in ["claim_token", "claim_expires_at", "claim_generation"] {
        assert!(
            recovery_columns.iter().any(|value| value == column),
            "missing {column}"
        );
    }
    let scheduler_table: i64 = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='scheduler_state')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(scheduler_table, 1);
    assert_eq!(store.verify().unwrap().schema_version, 20);
}

#[test]
fn schema_v11_upgrade_uses_backup_gate_and_installs_scheduler_state() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let database = store.database_path().to_path_buf();
    drop(store);

    let connection = Connection::open(&database).unwrap();
    connection
        .execute_batch(
            "DROP TRIGGER deliveries_validate_kind_insert;
         DROP TRIGGER deliveries_validate_kind_update;
         DROP TRIGGER deliveries_prevent_fallback_parent_delete;
         DROP INDEX idx_deliveries_fallback_parent;
         DROP INDEX idx_deliveries_kind_due;
         DROP INDEX idx_deliveries_alarm_occurrence_recipient;
         DROP INDEX idx_deliveries_alarm_once_recipient;
         ALTER TABLE deliveries DROP COLUMN parent_delivery_id;
         ALTER TABLE deliveries DROP COLUMN delivery_kind;
         CREATE UNIQUE INDEX idx_deliveries_alarm_occurrence_recipient
             ON deliveries(alarm_id,occurrence_id,recipient_key) WHERE occurrence_id IS NOT NULL;
         CREATE UNIQUE INDEX idx_deliveries_alarm_once_recipient
             ON deliveries(alarm_id,recipient_key) WHERE occurrence_id IS NULL;
         DROP TABLE recovery_batch_attempts;
         DROP TABLE recovery_missed_deliveries;
         ALTER TABLE deliveries DROP COLUMN missed_reason;
         ALTER TABLE deliveries DROP COLUMN missed_at;
         ALTER TABLE recovery_batches DROP COLUMN attempt_count;
         ALTER TABLE recovery_batches DROP COLUMN recipient_snapshot_json;
         DROP TABLE scheduler_state;
         DROP INDEX idx_deliveries_claim_expiry;
         DROP INDEX idx_recovery_batches_claim_expiry;
         ALTER TABLE deliveries DROP COLUMN skipped_at;
         ALTER TABLE deliveries DROP COLUMN completed_at;
         ALTER TABLE deliveries DROP COLUMN acknowledged_at;
         ALTER TABLE deliveries DROP COLUMN failure_reason;
         ALTER TABLE deliveries DROP COLUMN error_classification;
         ALTER TABLE deliveries DROP COLUMN claim_generation;
         ALTER TABLE deliveries DROP COLUMN claim_expires_at;
         ALTER TABLE deliveries DROP COLUMN claim_token;
         ALTER TABLE recovery_batches DROP COLUMN claim_generation;
         ALTER TABLE recovery_batches DROP COLUMN claim_expires_at;
         ALTER TABLE recovery_batches DROP COLUMN claim_token;
         ALTER TABLE deliveries DROP COLUMN recipient_snapshot_json;
         DROP TABLE api_requests;
         DROP TABLE api_requests_legacy_v16;
         DROP TABLE delivery_actions;
             DELETE FROM schema_migrations WHERE version IN (12,13,14,15,16,17,18,19,20);
         UPDATE store_metadata SET value='11' WHERE key='schema_version';",
        )
        .unwrap();
    drop(connection);

    let migrated = Store::open(root.path(), None).unwrap();
    assert_eq!(migrated.verify().unwrap().schema_version, 20);
    let backup_dir = root.path().join(".todoing").join("backups");
    let manifests = std::fs::read_dir(&backup_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("pre-upgrade-v11-to-v12")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        manifests.len(),
        2,
        "v11-to-v12 backup database and manifest must exist"
    );
    let next_manifests = std::fs::read_dir(&backup_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("pre-upgrade-v12-to-v13")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        next_manifests.len(),
        2,
        "v12-to-v13 backup database and manifest must exist"
    );
    let final_manifests = std::fs::read_dir(&backup_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("pre-upgrade-v13-to-v14")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        final_manifests.len(),
        2,
        "v13-to-v14 backup database and manifest must exist"
    );
    let latest_manifests = std::fs::read_dir(&backup_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("pre-upgrade-v14-to-v15")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        latest_manifests.len(),
        2,
        "v14-to-v15 backup database and manifest must exist"
    );
}

#[test]
fn schema_v13_persists_immutable_delivery_recipient_snapshot() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    let column: i64 = connection.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('deliveries') WHERE name='recipient_snapshot_json'",
        [], |row| row.get(0)
    ).unwrap();
    assert_eq!(column, 1);
    let default_value: String = connection.query_row(
        "SELECT dflt_value FROM pragma_table_info('deliveries') WHERE name='recipient_snapshot_json'",
        [], |row| row.get(0)
    ).unwrap();
    assert_eq!(default_value, "'{}'");
    assert_eq!(store.verify().unwrap().schema_version, 20);
}

#[test]
fn schema_v15_supports_explicit_fallback_delivery_identity() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    let kind: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('deliveries') WHERE name='delivery_kind'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let parent: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('deliveries') WHERE name='parent_delivery_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kind, 1);
    assert_eq!(parent, 1);
    let fallback_index: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_deliveries_fallback_parent'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(fallback_index, 1);
    assert_eq!(store.verify().unwrap().schema_version, 20);
}

#[test]
fn schema_v4_enforces_calendar_recurrence_and_delivery_identity() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
         VALUES ('scheduled task', 'todo', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
            [],
        )
        .unwrap();
    connection.execute(
        "INSERT INTO calendar_events(event_id, title, start_at, end_at, timezone_id, created_at, updated_at)
         VALUES ('event-1', 'Planning', '2026-11-30T09:00:00Z', '2026-11-30T10:00:00Z', 'Europe/Tallinn', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
        [],
    ).unwrap();
    connection.execute(
        "INSERT INTO recurrence_series(series_id, event_id, recurrence_rule, timezone_id, dtstart, created_at, updated_at)
         VALUES ('series-1', 'event-1', 'FREQ=DAILY', 'Europe/Tallinn', '2026-11-30T09:00:00', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
        [],
    ).unwrap();
    assert!(connection.execute(
        "INSERT INTO recurrence_series(series_id, event_id, recurrence_rule, timezone_id, dtstart, created_at, updated_at)
         VALUES ('series-duplicate-root', 'event-1', 'FREQ=WEEKLY', 'Europe/Tallinn', '2026-12-01T09:00:00', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
        [],
    ).is_err());
    connection.execute(
        "INSERT INTO recurrence_series(series_id, event_id, recurrence_rule, timezone_id, dtstart, created_at, updated_at, parent_series_id, segment_start_recurrence_id, segment_boundary_recurrence_id)
         VALUES ('series-2', 'event-1', 'FREQ=WEEKLY', 'Europe/Tallinn', '2026-12-07T09:00:00', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z', 'series-1', '2026-12-07T09:00:00', '2026-11-30T09:00:00')",
        [],
    ).unwrap();
    assert!(connection.execute(
        "INSERT INTO recurrence_series(series_id, event_id, recurrence_rule, timezone_id, dtstart, created_at, updated_at, parent_series_id)
         VALUES ('series-invalid-segment', 'event-1', 'FREQ=WEEKLY', 'Europe/Tallinn', '2026-12-07T09:00:00', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z', 'series-1')",
        [],
    ).is_err());
    connection.execute(
        "INSERT INTO occurrences(occurrence_id, series_id, recurrence_id, event_id, start_at, end_at, created_at, updated_at)
         VALUES ('occ-1', 'series-1', '2026-11-30T09:00:00', 'event-1', '2026-11-30T09:00:00Z', '2026-11-30T10:00:00Z', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
        [],
    ).unwrap();
    assert!(connection.execute(
        "INSERT INTO occurrences(occurrence_id, series_id, recurrence_id, event_id, created_at, updated_at)
         VALUES ('occ-duplicate', 'series-1', '2026-11-30T09:00:00', 'event-1', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
        [],
    ).is_err());
    connection.execute(
        "INSERT INTO alarms(alarm_id, occurrence_id, trigger_type, trigger_at, created_at, updated_at)
         VALUES ('alarm-1', 'occ-1', 'absolute', '2026-11-30T08:00:00Z', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
        [],
    ).unwrap();
    let delivery = "INSERT INTO deliveries(delivery_id, alarm_id, recipient_key, idempotency_key, status, scheduled_at, cycle_id, created_at, updated_at)
        VALUES (?1, 'alarm-1', 'user:1', ?2, 'pending', '2026-11-30T08:00:00Z', 'cycle-1', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')";
    connection
        .execute(delivery, rusqlite::params!["delivery-1", "key-1"])
        .unwrap();
    assert!(
        connection
            .execute(delivery, rusqlite::params!["delivery-2", "key-2"])
            .is_err()
    );
    connection.execute(
        "INSERT INTO delivery_attempts(delivery_id, cycle_id, attempt_number, started_at, completed_at, outcome)
         VALUES ('delivery-1', 'cycle-1', 1, '2026-11-30T08:00:00Z', '2026-11-30T08:00:01Z', 'success')",
        [],
    ).unwrap();
    assert!(
        connection
            .execute(
                "UPDATE delivery_attempts SET outcome = 'transient_failure' WHERE attempt_id = 1",
                [],
            )
            .is_err()
    );
    assert!(
        connection
            .execute("DELETE FROM delivery_attempts WHERE attempt_id = 1", [])
            .is_err()
    );
    assert_eq!(store.verify().unwrap().schema_version, 20);
}

#[test]
fn task_time_blocking_defaults_false_and_rejects_non_boolean_values() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
             VALUES ('non-blocking by default', 'todo', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
            [],
        )
        .unwrap();
    let value: i64 = connection
        .query_row(
            "SELECT time_blocking FROM tasks WHERE task_id = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(value, 0);
    assert!(
        connection
            .execute("UPDATE tasks SET time_blocking = 2 WHERE task_id = 1", [])
            .is_err()
    );
}

#[test]
fn database_constraints_prohibit_physical_task_deletion() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
         VALUES ('task', 'todo', '2026-11-21T00:00:00Z', '2026-11-21T00:00:00Z')",
            [],
        )
        .unwrap();

    let result = connection.execute("DELETE FROM tasks WHERE task_id = 1", []);
    assert!(result.is_err());
}

#[test]
fn database_constraints_protect_versions_history_and_lock_generations() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
         VALUES ('task', 'todo', '2026-11-21T00:00:00Z', '2026-11-21T00:00:00Z')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO task_versions(task_id, version_no, snapshot_json, created_at, actor_id)
         VALUES (1, 1, '{}', '2026-11-21T00:00:00Z', 'user:test')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO operation_history(task_id, actor_id, occurred_at, operation, outcome)
         VALUES (1, 'user:test', '2026-11-21T00:00:00Z', 'task.create', 'succeeded')",
            [],
        )
        .unwrap();
    connection.execute(
        "INSERT INTO task_locks(task_id, state, owner_id, token_hash, acquired_at, heartbeat_at, expires_at, fencing_generation)
         VALUES (1, 'active', 'session-1', zeroblob(32), 1000, 1000, 2000, 1)",
        [],
    ).unwrap();

    assert!(
        connection
            .execute(
                "UPDATE task_versions SET snapshot_json = '{\"x\":1}' WHERE version_id = 1",
                []
            )
            .is_err()
    );
    assert!(
        connection
            .execute("DELETE FROM task_versions WHERE version_id = 1", [])
            .is_err()
    );
    assert!(
        connection
            .execute(
                "UPDATE operation_history SET operation = 'changed' WHERE event_id = 1",
                []
            )
            .is_err()
    );
    assert!(
        connection
            .execute("DELETE FROM operation_history WHERE event_id = 1", [])
            .is_err()
    );

    connection.execute(
        "UPDATE task_locks
         SET state = 'released', owner_id = NULL, token_hash = NULL, expires_at = NULL, released_at = 2000
         WHERE task_id = 1",
        [],
    ).unwrap();
    assert!(
        connection
            .execute("DELETE FROM task_locks WHERE task_id = 1", [])
            .is_err()
    );

    let generation: i64 = connection
        .query_row(
            "SELECT fencing_generation FROM task_locks WHERE task_id = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(generation, 1);
}

#[test]
fn foreign_key_constraints_reject_invalid_task_references() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();

    let result = connection.execute(
        "INSERT INTO task_labels(task_id, position, label, label_key)
         VALUES (999, 0, 'orphan', 'orphan')",
        [],
    );
    assert!(result.is_err());
}

#[test]
fn open_rejects_uninitialized_project() {
    let root = tempdir().unwrap();
    assert!(matches!(
        Store::open(root.path(), None),
        Err(StoreError::NotInitialized)
    ));
}

#[test]
fn open_rejects_unknown_schema_versions() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute(
            "UPDATE store_metadata SET value = '21' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();

    assert!(matches!(
        Store::open(root.path(), None),
        Err(StoreError::UnsupportedSchemaVersion(21))
    ));
}

#[test]
fn verify_rejects_migration_checksum_drift() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute(
            "UPDATE schema_migrations SET checksum = 'invalid' WHERE version = 4",
            [],
        )
        .unwrap();

    assert!(matches!(
        store.verify(),
        Err(StoreError::MigrationChecksumMismatch { version: 4 })
    ));
}

#[test]
fn schema_v16_upgrade_preserves_legacy_idempotency_claims() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let database = store.database_path().to_path_buf();
    drop(store);

    let connection = Connection::open(&database).unwrap();
    connection
        .execute_batch(
            "DROP TABLE api_requests;
             DROP TABLE api_requests_legacy_v16;
             DROP TABLE delivery_actions;
             DELETE FROM schema_migrations WHERE version IN (17,18,19,20);
             UPDATE store_metadata SET value='16' WHERE key='schema_version';",
        )
        .unwrap();
    connection
        .execute_batch(include_str!(
            "../../migrations/0016_api_request_idempotency.sql"
        ))
        .unwrap();
    connection
        .execute(
            "INSERT INTO api_requests(
                project_id,actor_id,request_id,request_hash,state,response_json,started_at,completed_at
             ) VALUES (
                'legacy-project','legacy-actor','00000000-0000-4000-8000-000000000104',
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'completed','{}','2026-01-01T00:00:00Z','2026-01-01T00:00:01Z'
             )",
            [],
        )
        .unwrap();
    drop(connection);

    let migrated = Store::open(root.path(), None).unwrap();
    assert_eq!(migrated.verify().unwrap().schema_version, 20);
    let connection = migrated.connection().unwrap();
    let legacy_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM api_requests_legacy_v16", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(legacy_count, 1);
    let operation_column: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('api_requests') WHERE name='operation'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(operation_column, 1);
    let backup_found = std::fs::read_dir(root.path().join(".todoing").join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains("pre-upgrade-v16-to-v17")
        });
    assert!(backup_found, "v16-to-v17 migration must create a backup");
}

#[test]
fn schema_v18_upgrade_marks_existing_processing_claims_legacy_and_creates_backup() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let database = store.database_path().to_path_buf();
    drop(store);

    let connection = Connection::open(&database).unwrap();
    connection
        .execute_batch(
            "ALTER TABLE api_requests DROP COLUMN transaction_mode;
             DROP TABLE delivery_actions;
             DELETE FROM schema_migrations WHERE version IN (19,20);
             UPDATE store_metadata SET value='18' WHERE key='schema_version';",
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO api_requests(
                project_id,actor_id,operation,request_id,request_hash,state,started_at
             ) VALUES (
                'test-project','uid:1000','task.create',
                '00000000-0000-4000-8000-000000000188',
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'processing','2026-12-01T00:00:00Z'
             )",
            [],
        )
        .unwrap();
    drop(connection);

    let migrated = Store::open(root.path(), None).unwrap();
    assert_eq!(migrated.verify().unwrap().schema_version, 20);
    let connection = migrated.connection().unwrap();
    let transaction_mode: String = connection
        .query_row(
            "SELECT transaction_mode FROM api_requests
             WHERE request_id='00000000-0000-4000-8000-000000000188'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(transaction_mode, "legacy");

    let backup_found = std::fs::read_dir(root.path().join(".todoing").join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains("pre-upgrade-v18-to-v19")
        });
    assert!(backup_found, "v18-to-v19 migration must create a backup");
}

#[test]
fn schema_v19_upgrade_preserves_rows_and_adds_delivery_lifecycle() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let database = store.database_path().to_path_buf();
    drop(store);

    // Simulate a v19 database: busy-skip rows persisted as 'cancelled'
    // (the historical representation) plus an ordinary cancellation row.
    let connection = Connection::open(&database).unwrap();
    connection
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO calendar_events(event_id,title,timezone_id,start_at,end_at,status,created_at,updated_at)
             VALUES ('event-legacy','Legacy event','UTC','2026-01-01T00:00:00Z','2026-01-02T00:00:00Z','active','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z');
             INSERT INTO alarms(alarm_id,event_id,trigger_type,trigger_at,enabled,busy_policy,created_at,updated_at)
             VALUES ('alarm-legacy','event-legacy','absolute','2026-01-01T09:00:00Z',1,'skip','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z');
             INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,idempotency_key,
                                    status,scheduled_at,cycle_id,attempt_count,
                                    created_at,updated_at,skipped_at,failure_reason)
             VALUES ('delivery-legacy-skip','alarm-legacy','recipient-1','key-legacy',
                     'cancelled','2026-01-01T09:00:00Z','cycle-legacy',0,
                     '2026-01-01T00:00:00Z','2026-01-01T00:00:00Z',
                     '2026-01-01T09:00:00Z','busy_policy');
             INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,idempotency_key,
                                    status,scheduled_at,cycle_id,attempt_count,
                                    created_at,updated_at)
             VALUES ('delivery-legacy-cancel','alarm-legacy','recipient-2','key-cancel',
                     'cancelled','2026-01-01T09:00:00Z','cycle-cancel',0,
                     '2026-01-01T00:00:00Z','2026-01-01T00:00:00Z');
             DROP TABLE delivery_actions;
             DELETE FROM schema_migrations WHERE version=20;
             UPDATE store_metadata SET value='19' WHERE key='schema_version';",
        )
        .unwrap();
    drop(connection);

    let migrated = Store::open(root.path(), None).unwrap();
    assert_eq!(migrated.verify().unwrap().schema_version, 20);

    let connection = Connection::open(&database).unwrap();
    let (skip_status, skip_at, cancel_status): (String, Option<String>, String) = connection
        .query_row(
            "SELECT s.status,s.skipped_at,c.status FROM deliveries s
             JOIN deliveries c ON c.delivery_id='delivery-legacy-cancel'
             WHERE s.delivery_id='delivery-legacy-skip'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        skip_status, "cancelled",
        "historical busy-skip rows must not be rewritten"
    );
    assert!(skip_at.is_some());
    assert_eq!(cancel_status, "cancelled");

    connection
        .execute(
            "INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,idempotency_key,
                                    status,scheduled_at,cycle_id,attempt_count,
                                    created_at,updated_at,skipped_at,failure_reason)
             VALUES ('delivery-new-skip','alarm-legacy','recipient-3','key-new',
                     'skipped','2026-01-01T09:00:00Z','cycle-new',0,
                     '2026-01-01T00:00:00Z','2026-01-01T00:00:00Z',
                     '2026-01-01T09:00:00Z','busy_policy')",
            [],
        )
        .unwrap();

    connection
        .execute(
            "INSERT INTO delivery_actions(delivery_id,action,actor_id,created_at)
             VALUES ('delivery-legacy-skip','skip','actor-1','2026-01-01T10:00:00Z')",
            [],
        )
        .unwrap();
    let tamper = connection.execute(
        "UPDATE delivery_actions SET reason='tampered' WHERE delivery_id='delivery-legacy-skip'",
        [],
    );
    assert!(tamper.is_err(), "delivery_actions must be append-only");
    drop(connection);

    let backup_found = std::fs::read_dir(root.path().join(".todoing").join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains("pre-upgrade-v19-to-v20")
        });
    assert!(backup_found, "v19-to-v20 migration must create a backup");
}

#[test]
fn schema_v15_upgrade_creates_backup_and_request_idempotency_ledger() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute_batch(
            "DROP TABLE api_requests;
             DROP TABLE api_requests_legacy_v16;
             DROP TABLE delivery_actions;
             DELETE FROM schema_migrations WHERE version IN (16,17,18,19,20);
             UPDATE store_metadata SET value='15' WHERE key='schema_version';",
        )
        .unwrap();
    drop(connection);

    let reopened = Store::open(root.path(), None).unwrap();
    assert_eq!(reopened.verify().unwrap().schema_version, 20);
    let ledger_exists: i64 = reopened
        .connection()
        .unwrap()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='api_requests')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ledger_exists, 1);

    let backup_dir = root.path().join(".todoing").join("backups");
    let backup_found = std::fs::read_dir(backup_dir)
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains("pre-upgrade-v15-to-v16")
        });
    assert!(
        backup_found,
        "v15-to-v16 migration must create a pre-upgrade backup"
    );
}

#[test]
fn open_rejects_checksum_drift_and_succeeds_after_checksum_repair() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute(
            "UPDATE schema_migrations SET checksum = 'invalid' WHERE version = 4",
            [],
        )
        .unwrap();

    assert!(matches!(
        Store::open(root.path(), None),
        Err(StoreError::MigrationChecksumMismatch { version: 4 })
    ));

    let connection = Connection::open(store.database_path()).unwrap();
    let expected = super::store::migration_checksum(include_str!(
        "../../migrations/0004_calendar_recurrence_delivery.sql"
    ));
    connection
        .execute(
            "UPDATE schema_migrations SET checksum = ?1 WHERE version = 4",
            [expected],
        )
        .unwrap();
    drop(connection);

    let reopened = Store::open(root.path(), None).unwrap();
    assert_eq!(reopened.verify().unwrap().schema_version, 20);
}

#[test]
fn migration_checksum_is_line_ending_invariant() {
    let lf = super::store::migration_checksum(
        "CREATE TABLE t (a INTEGER);\nINSERT INTO t VALUES (1);\n",
    );
    let crlf = super::store::migration_checksum(
        "CREATE TABLE t (a INTEGER);\r\nINSERT INTO t VALUES (1);\r\n",
    );
    assert_eq!(lf, crlf);
    // The stale raw-bytes form (CRLF) differs from the normalized one.
    assert_ne!(
        lf,
        super::store::migration_checksum_legacy_crlf("CREATE TABLE t (a INTEGER);\n")
    );
}

#[test]
fn open_accepts_stale_crlf_migration_checksums() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    for (version, migration) in [
        (1, include_str!("../../migrations/0001_initial.sql")),
        (17, include_str!("../../migrations/0017_task_groups.sql")),
    ] {
        // What a `core.autocrlf=true` checkout recorded before normalization.
        let stale = hex::encode(sha2::Sha256::digest(
            migration
                .replace("\r\n", "\n")
                .replace('\n', "\r\n")
                .as_bytes(),
        ));
        connection
            .execute(
                "UPDATE schema_migrations SET checksum = ?1 WHERE version = ?2",
                rusqlite::params![stale, version],
            )
            .unwrap();
    }
    drop(connection);

    let reopened = Store::open(root.path(), None).unwrap();
    assert_eq!(reopened.verify().unwrap().schema_version, 20);
}

#[test]
fn fresh_store_records_normalized_migration_checksums() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    for (version, migration) in [
        (1, include_str!("../../migrations/0001_initial.sql")),
        (17, include_str!("../../migrations/0017_task_groups.sql")),
    ] {
        let stored: String = connection
            .query_row(
                "SELECT checksum FROM schema_migrations WHERE version = ?1",
                rusqlite::params![version],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            stored,
            super::store::migration_checksum(migration),
            "version {version} must record the normalized checksum"
        );
    }
}

#[test]
fn initial_migration_matches_the_documented_schema() {
    const DOCUMENTED: &str = include_str!("../../docs/architecture/sqlite-schema-v1.sql");
    const MIGRATION: &str = include_str!("../../migrations/0001_initial.sql");
    assert_eq!(MIGRATION, DOCUMENTED);
}

#[test]
fn verify_rejects_project_identity_drift() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute(
            "UPDATE store_metadata SET value = 'different-project' WHERE key = 'project_id'",
            [],
        )
        .unwrap();

    assert!(matches!(
        store.verify(),
        Err(StoreError::ProjectIdMismatch { .. })
    ));
}

#[test]
fn verify_detects_foreign_key_violations_created_by_external_writer() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();

    let external = Connection::open(store.database_path()).unwrap();
    external
        .execute_batch("PRAGMA foreign_keys = OFF;")
        .unwrap();
    external
        .execute(
            "INSERT INTO task_labels(task_id, position, label, label_key)
         VALUES (999, 0, 'orphan', 'orphan')",
            [],
        )
        .unwrap();
    drop(external);

    assert!(matches!(
        store.verify(),
        Err(StoreError::ForeignKeyViolations(1))
    ));
}

#[test]
fn verify_rejects_missing_protection_triggers() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute_batch("DROP TRIGGER tasks_no_delete;")
        .unwrap();

    assert!(matches!(
        store.verify(),
        Err(StoreError::InvalidMetadata(message)) if message.contains("tasks_no_delete")
    ));
}

#[test]
fn online_backup_snapshot_is_verified_hashed_and_respects_overwrite_policy() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
         VALUES ('snapshot task', 'todo', '2026-11-21T00:00:00Z', '2026-11-21T00:00:00Z')",
            [],
        )
        .unwrap();

    let report = store.snapshot("backup.db", false).unwrap();
    assert!(report.path.is_file());
    assert!(report.size_bytes > 0);
    assert_eq!(report.sha256.len(), 64);

    let snapshot = Connection::open(&report.path).unwrap();
    let title: String = snapshot
        .query_row("SELECT title FROM tasks WHERE task_id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(title, "snapshot task");
    drop(snapshot);

    assert!(matches!(
        store.snapshot("backup.db", false),
        Err(StoreError::AlreadyExists(_))
    ));
    assert!(store.snapshot("backup.db", true).is_ok());
}

#[test]
fn snapshot_verification_and_restore_round_trip_preserve_store_state() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
             VALUES ('before snapshot', 'todo', '2026-11-21T00:00:00Z', '2026-11-21T00:00:00Z')",
            [],
        )
        .unwrap();
    drop(connection);

    let snapshot = store.snapshot("round-trip.db", false).unwrap();
    let verified = store.verify_snapshot(&snapshot.path).unwrap();
    assert_eq!(verified.sha256, snapshot.sha256);
    assert_eq!(verified.integrity.integrity_check, "ok");

    store
        .connection()
        .unwrap()
        .execute(
            "UPDATE tasks SET title = 'after snapshot' WHERE task_id = 1",
            [],
        )
        .unwrap();

    let restored = store
        .restore_snapshot(&snapshot.path, Some(&snapshot.sha256))
        .unwrap();
    assert_eq!(restored.restored.integrity_check, "ok");
    assert!(restored.safety_snapshot.path.is_file());
    let safety = Connection::open(&restored.safety_snapshot.path).unwrap();
    let safety_title: String = safety
        .query_row("SELECT title FROM tasks WHERE task_id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(safety_title, "after snapshot");
    drop(safety);
    let title: String = store
        .connection()
        .unwrap()
        .query_row("SELECT title FROM tasks WHERE task_id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(title, "before snapshot");
    assert!(store.verify().is_ok());
}

#[test]
fn snapshot_restore_rejects_checksum_mismatch_without_changing_store() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let snapshot = store.snapshot("checksum.db", false).unwrap();

    let error = store
        .restore_snapshot(&snapshot.path, Some(&"0".repeat(64)))
        .unwrap_err();
    assert!(
        matches!(error, StoreError::InvalidTask(message) if message == "snapshot_checksum_mismatch")
    );
    assert!(store.verify().is_ok());
}

#[test]
fn snapshot_restore_refuses_active_task_locks() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let snapshot = store.snapshot("locked-restore.db", false).unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
         VALUES ('locked task', 'todo', '2026-11-21T00:00:00Z', '2026-11-21T00:00:00Z')",
            [],
        )
        .unwrap();
    connection.execute(
        "INSERT INTO task_locks(task_id, state, owner_id, token_hash, acquired_at, heartbeat_at, expires_at, fencing_generation)
         VALUES (1, 'active', 'session-1', zeroblob(32), 1000, 1000, 2000, 1)",
        [],
    ).unwrap();
    drop(connection);

    assert!(matches!(
        store.restore_snapshot(&snapshot.path, None),
        Err(StoreError::TaskLocked)
    ));
    assert!(!root.path().join(".todoing/backups").exists());
    let title: String = store
        .connection()
        .unwrap()
        .query_row("SELECT title FROM tasks WHERE task_id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(title, "locked task");
}

#[test]
fn snapshot_verification_rejects_corrupt_file_without_mutating_store() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
         VALUES ('preserved task', 'todo', '2026-11-21T00:00:00Z', '2026-11-21T00:00:00Z')",
            [],
        )
        .unwrap();
    let snapshot = store.snapshot("corrupt.db", false).unwrap();
    std::fs::write(&snapshot.path, b"not a SQLite database").unwrap();

    assert!(store.verify_snapshot(&snapshot.path).is_err());
    assert!(store.restore_snapshot(&snapshot.path, None).is_err());
    let title: String = store
        .connection()
        .unwrap()
        .query_row("SELECT title FROM tasks WHERE task_id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(title, "preserved task");
    assert!(store.verify().is_ok());
}

#[test]
fn online_backup_snapshot_refuses_active_task_locks() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
         VALUES ('locked task', 'todo', '2026-11-21T00:00:00Z', '2026-11-21T00:00:00Z')",
            [],
        )
        .unwrap();
    connection.execute(
        "INSERT INTO task_locks(task_id, state, owner_id, token_hash, acquired_at, heartbeat_at, expires_at, fencing_generation)
         VALUES (1, 'active', 'session-1', zeroblob(32), 1000, 1000, 2000, 1)",
        [],
    ).unwrap();
    drop(connection);

    assert!(matches!(
        store.snapshot("blocked.db", false),
        Err(StoreError::TaskLocked)
    ));
    assert!(!root.path().join("blocked.db").exists());
}

#[test]
fn online_backup_snapshot_refuses_the_active_database_as_destination() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();

    assert!(matches!(
        store.snapshot(store.database_path(), true),
        Err(StoreError::InvalidTask(_))
    ));
}

#[test]
fn opening_a_v1_store_applies_all_migrations_without_changing_existing_tasks() {
    let root = tempdir().unwrap();
    let todoing_dir = root.path().join(".todoing");
    std::fs::create_dir_all(&todoing_dir).unwrap();
    let database_path = todoing_dir.join("todoing.db");
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;",
        )
        .unwrap();
    connection
        .execute_batch(include_str!("../../migrations/0001_initial.sql"))
        .unwrap();
    let created_at = "2026-11-22T00:00:00Z";
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('schema_version', '1')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('project_id', 'task-repository-tests')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('created_at', ?1)",
            [created_at],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (1, ?1, ?2)",
            [
                hex::encode(sha2::Sha256::digest(
                    include_str!("../../migrations/0001_initial.sql").as_bytes(),
                )),
                created_at.to_owned(),
            ],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO tasks(task_id, title, status_id, outcome, body, created_at, updated_at)
         VALUES (42, 'legacy v1 task', 'todo', NULL, 'preserved body', ?1, ?1)",
            [created_at],
        )
        .unwrap();
    drop(connection);

    let store = Store::open(
        root.path(),
        Some(&ProjectId::new("task-repository-tests").unwrap()),
    )
    .unwrap();

    let backup_dir = todoing_dir.join("backups");
    let backup_files: Vec<_> = std::fs::read_dir(&backup_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "db"))
        .collect();
    assert_eq!(backup_files.len(), 19);
    for backup_path in &backup_files {
        let manifest_path = backup_path.with_file_name(format!(
            "{}.manifest.json",
            backup_path.file_name().unwrap().to_string_lossy()
        ));
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(manifest_path).unwrap()).unwrap();
        assert_eq!(
            manifest["size_bytes"].as_u64().unwrap(),
            std::fs::metadata(backup_path).unwrap().len()
        );
        assert_eq!(manifest["sha256"].as_str().unwrap().len(), 64);
    }

    let report = store.verify().unwrap();
    assert_eq!(report.schema_version, 20);

    let migrated = store.connection().unwrap();
    let archive_columns: Vec<String> = {
        let mut statement = migrated.prepare("PRAGMA table_info(tasks)").unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert!(archive_columns.contains(&"archived_at".to_owned()));
    assert!(archive_columns.contains(&"archived_by".to_owned()));
    assert!(archive_columns.contains(&"revision_count".to_owned()));
    assert!(archive_columns.contains(&"final_commit_sha".to_owned()));

    let values: (Option<String>, Option<String>, String, String) = migrated
        .query_row(
            "SELECT archived_at, archived_by, title, body FROM tasks WHERE task_id = 42",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        values,
        (None, None, "legacy v1 task".into(), "preserved body".into())
    );
    let extension_table_count: i64 = migrated.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('task_external_references', 'task_reviews')",
        [],
        |row| row.get(0),
    ).unwrap();
    assert_eq!(extension_table_count, 2);
}

#[test]
fn opening_a_v2_store_applies_extensions_migration_and_preserves_existing_data() {
    let root = tempdir().unwrap();
    let todoing_dir = root.path().join(".todoing");
    std::fs::create_dir_all(&todoing_dir).unwrap();
    let database_path = todoing_dir.join("todoing.db");
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;",
        )
        .unwrap();
    connection
        .execute_batch(include_str!("../../migrations/0001_initial.sql"))
        .unwrap();
    let created_at = "2026-11-23T00:00:00Z";
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('schema_version', '1')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('project_id', 'task-repository-tests')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('created_at', ?1)",
            [created_at],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (1, ?1, ?2)",
            [
                hex::encode(sha2::Sha256::digest(
                    include_str!("../../migrations/0001_initial.sql").as_bytes(),
                )),
                created_at.to_owned(),
            ],
        )
        .unwrap();
    connection
        .execute_batch(include_str!("../../migrations/0002_task_archive.sql"))
        .unwrap();
    connection
        .execute(
            "UPDATE store_metadata SET value = '2' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (2, ?1, ?2)",
            [
                hex::encode(sha2::Sha256::digest(
                    include_str!("../../migrations/0002_task_archive.sql").as_bytes(),
                )),
                created_at.to_owned(),
            ],
        )
        .unwrap();

    connection.execute(
        "INSERT INTO tasks(task_id, title, status_id, outcome, body, created_at, updated_at, archived_at, archived_by)
         VALUES (42, 'legacy v2 task', 'todo', NULL, 'preserved v2 body', ?1, ?1, '2026-11-22T12:00:00Z', 'user:archive')",
        [created_at],
    ).unwrap();
    connection
        .execute(
            "INSERT INTO tasks(task_id, title, status_id, outcome, body, created_at, updated_at)
         VALUES (43, 'dependent v2 task', 'in_progress', NULL, 'dependent body', ?1, ?1)",
            [created_at],
        )
        .unwrap();
    connection.execute(
        "INSERT INTO task_labels(task_id, position, label, label_key) VALUES (42, 0, 'Legacy', 'legacy')",
        [],
    ).unwrap();
    connection
        .execute(
            "INSERT INTO task_commit_refs(task_id, position, sha) VALUES (42, 0, ?1)",
            ["0123456789abcdef0123456789abcdef01234567"],
        )
        .unwrap();
    connection.execute(
        "INSERT INTO task_dependencies(task_id, depends_on_task_id, created_at) VALUES (43, 42, ?1)",
        [created_at],
    ).unwrap();
    let legacy_snapshot = serde_json::json!({
        "task_id": 42,
        "title": "legacy v2 task",
        "status_id": "todo",
        "outcome": null,
        "body": "preserved v2 body",
        "created_at": created_at,
        "updated_at": created_at,
        "archived_at": "2026-11-22T12:00:00Z",
        "archived_by": "user:archive",
        "labels": ["Legacy"],
        "commit_refs": ["0123456789abcdef0123456789abcdef01234567"],
        "dependencies": []
    })
    .to_string();
    connection
        .execute(
            "INSERT INTO task_versions(task_id, version_no, snapshot_json, created_at, actor_id)
         VALUES (42, 1, ?1, ?2, 'user:legacy')",
            rusqlite::params![legacy_snapshot, created_at],
        )
        .unwrap();
    let version_id: i64 = connection
        .query_row(
            "SELECT version_id FROM task_versions WHERE task_id = 42 AND version_no = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    connection.execute(
        "INSERT INTO task_baselines(task_id, version_id, approved_at, approved_by) VALUES (42, ?1, ?2, 'user:approver')",
        rusqlite::params![version_id, created_at],
    ).unwrap();
    connection
        .execute(
            "INSERT INTO operation_history(task_id, actor_id, occurred_at, operation, outcome)
         VALUES (42, 'user:legacy', ?1, 'task.create', 'succeeded')",
            [created_at],
        )
        .unwrap();
    connection.execute(
        "INSERT INTO task_locks(task_id, state, owner_id, token_hash, acquired_at, heartbeat_at, expires_at, fencing_generation)
         VALUES (43, 'active', 'legacy-owner', zeroblob(32), 1000, 1000, 9999999999999, 7)",
        [],
    ).unwrap();
    drop(connection);

    let store = Store::open(
        root.path(),
        Some(&ProjectId::new("task-repository-tests").unwrap()),
    )
    .unwrap();
    let report = store.verify().unwrap();
    assert_eq!(report.schema_version, 20);

    let backup_files = std::fs::read_dir(todoing_dir.join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "db"))
        .collect::<Vec<_>>();
    assert_eq!(backup_files.len(), 18);
    let manifests = backup_files
        .iter()
        .map(|backup_path| {
            let backup_name = backup_path.file_name().unwrap().to_string_lossy();
            serde_json::from_slice::<serde_json::Value>(
                &std::fs::read(
                    todoing_dir
                        .join("backups")
                        .join(format!("{backup_name}.manifest.json")),
                )
                .unwrap(),
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    assert!(
        manifests
            .iter()
            .any(|manifest| manifest["from_schema_version"] == 2
                && manifest["to_schema_version"] == 3)
    );
    assert!(
        manifests
            .iter()
            .any(|manifest| manifest["from_schema_version"] == 3
                && manifest["to_schema_version"] == 4)
    );
    assert!(
        manifests
            .iter()
            .any(|manifest| manifest["from_schema_version"] == 4
                && manifest["to_schema_version"] == 5)
    );
    assert!(
        manifests
            .iter()
            .any(|manifest| manifest["from_schema_version"] == 5
                && manifest["to_schema_version"] == 6)
    );
    assert!(
        manifests
            .iter()
            .any(|manifest| manifest["from_schema_version"] == 6
                && manifest["to_schema_version"] == 7)
    );
    assert!(manifests.iter().any(
        |manifest| manifest["from_schema_version"] == 9 && manifest["to_schema_version"] == 10
    ));
    assert!(manifests.iter().any(
        |manifest| manifest["from_schema_version"] == 10 && manifest["to_schema_version"] == 11
    ));

    let repository = TaskRepository::new(store.clone(), ProjectConfig::default()).unwrap();
    let legacy_version_diff = repository
        .compare_versions(TaskId::new(42).unwrap(), 1, 1)
        .unwrap();
    assert!(legacy_version_diff.changes.is_empty());

    let migrated = store.connection().unwrap();
    let task: (String, String, i64, Option<String>, Option<String>, Option<String>) = migrated.query_row(
        "SELECT title, body, revision_count, final_commit_sha, archived_at, archived_by FROM tasks WHERE task_id = 42",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
    ).unwrap();
    assert_eq!(
        task,
        (
            "legacy v2 task".into(),
            "preserved v2 body".into(),
            0,
            None,
            Some("2026-11-22T12:00:00Z".into()),
            Some("user:archive".into()),
        )
    );

    let label: String = migrated
        .query_row(
            "SELECT label FROM task_labels WHERE task_id = 42 AND position = 0",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(label, "Legacy");
    let commit_sha: String = migrated
        .query_row(
            "SELECT sha FROM task_commit_refs WHERE task_id = 42 AND position = 0",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(commit_sha, "0123456789abcdef0123456789abcdef01234567");
    let dependency: i64 = migrated
        .query_row(
            "SELECT depends_on_task_id FROM task_dependencies WHERE task_id = 43",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(dependency, 42);

    let baseline_count: i64 = migrated
        .query_row(
            "SELECT COUNT(*) FROM task_baselines b JOIN task_versions v
         ON v.task_id = b.task_id AND v.version_id = b.version_id
         WHERE b.task_id = 42 AND v.version_no = 1 AND b.approved_by = 'user:approver'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(baseline_count, 1);
    let history_count: i64 = migrated.query_row(
        "SELECT COUNT(*) FROM operation_history WHERE task_id = 42 AND operation = 'task.create'",
        [],
        |row| row.get(0),
    ).unwrap();
    assert_eq!(history_count, 1);
    let lock: (String, Option<String>, Option<i64>, Option<i64>, i64) = migrated
        .query_row(
            "SELECT state, owner_id, length(token_hash), released_at, fencing_generation
         FROM task_locks WHERE task_id = 43",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        lock,
        (
            "active".into(),
            Some("legacy-owner".into()),
            Some(32),
            None,
            7
        )
    );

    let migration_count: i64 = migrated
        .query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 3",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(migration_count, 1);
    let extension_table_count: i64 = migrated
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'
         AND name IN ('task_external_references', 'task_reviews')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(extension_table_count, 2);
}

#[test]
fn failed_archive_schema_migration_rolls_back_all_ddl_and_version_changes() {
    let root = tempdir().unwrap();
    let todoing_dir = root.path().join(".todoing");
    std::fs::create_dir_all(&todoing_dir).unwrap();
    let database_path = todoing_dir.join("todoing.db");
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;",
        )
        .unwrap();
    connection
        .execute_batch(include_str!("../../migrations/0001_initial.sql"))
        .unwrap();
    let created_at = "2026-11-22T00:00:00Z";
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('schema_version', '1')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('project_id', 'task-repository-tests')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('created_at', ?1)",
            [created_at],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (1, ?1, ?2)",
            [
                hex::encode(sha2::Sha256::digest(
                    include_str!("../../migrations/0001_initial.sql").as_bytes(),
                )),
                created_at.to_owned(),
            ],
        )
        .unwrap();
    connection
        .execute_batch("CREATE INDEX idx_tasks_archive ON tasks(task_id);")
        .unwrap();
    drop(connection);

    assert!(
        Store::open(
            root.path(),
            Some(&ProjectId::new("task-repository-tests").unwrap())
        )
        .is_err()
    );

    let connection = Connection::open(&database_path).unwrap();
    let version: String = connection
        .query_row(
            "SELECT value FROM store_metadata WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, "1");
    let columns: Vec<String> = {
        let mut statement = connection.prepare("PRAGMA table_info(tasks)").unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert!(!columns.contains(&"archived_at".to_owned()));
    assert!(!columns.contains(&"archived_by".to_owned()));
    let preserved_index: i64 = connection.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_tasks_archive'",
        [],
        |row| row.get(0),
    ).unwrap();
    assert_eq!(preserved_index, 1);

    // A failed migration is restart-safe: after removing the conflicting object,
    // a fresh open retries the migration from the unchanged v1 database.
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch("DROP INDEX idx_tasks_archive;")
        .unwrap();
    drop(connection);

    let reopened = Store::open(
        root.path(),
        Some(&ProjectId::new("task-repository-tests").unwrap()),
    )
    .unwrap();
    assert_eq!(reopened.verify().unwrap().schema_version, 20);
    let migrated = reopened.connection().unwrap();
    let archive_index: i64 = migrated
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_tasks_archive'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(archive_index, 1);
}

#[test]
fn opening_a_representative_v3_store_preserves_source_and_data_through_v6() {
    let root = tempdir().unwrap();
    let todoing_dir = root.path().join(".todoing");
    std::fs::create_dir_all(&todoing_dir).unwrap();
    let database_path = todoing_dir.join("todoing.db");
    let connection = Connection::open(&database_path).unwrap();
    connection
        .execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;",
        )
        .unwrap();

    let created_at = "2026-11-20T12:00:00Z";
    let project = "task-repository-tests";
    let migrations = [
        include_str!("../../migrations/0001_initial.sql"),
        include_str!("../../migrations/0002_task_archive.sql"),
        include_str!("../../migrations/0003_task_references_reviews.sql"),
    ];
    connection.execute_batch(migrations[0]).unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('schema_version', '1')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('project_id', ?1)",
            [project],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('created_at', ?1)",
            [created_at],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (1, ?1, ?2)",
            rusqlite::params![
                hex::encode(sha2::Sha256::digest(migrations[0].as_bytes())),
                created_at
            ],
        )
        .unwrap();

    connection.execute_batch(migrations[1]).unwrap();
    connection
        .execute(
            "UPDATE store_metadata SET value='2' WHERE key='schema_version'",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (2, ?1, ?2)",
            rusqlite::params![
                hex::encode(sha2::Sha256::digest(migrations[1].as_bytes())),
                created_at
            ],
        )
        .unwrap();

    connection.execute_batch(migrations[2]).unwrap();
    connection
        .execute(
            "UPDATE store_metadata SET value='3' WHERE key='schema_version'",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (3, ?1, ?2)",
            rusqlite::params![
                hex::encode(sha2::Sha256::digest(migrations[2].as_bytes())),
                created_at
            ],
        )
        .unwrap();

    connection
        .execute(
            "INSERT INTO tasks(task_id,title,status_id,outcome,body,created_at,updated_at,archived_at,archived_by,revision_count,final_commit_sha)
             VALUES (42,'Representative v3 task','todo',NULL,'body from v3',?1,?1,NULL,NULL,2,?2)",
            rusqlite::params![created_at, "0123456789abcdef0123456789abcdef01234567"],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO task_labels(task_id,position,label,label_key) VALUES (42,0,'Legacy','legacy')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO task_commit_refs(task_id,position,sha) VALUES (42,0,?1)",
            ["0123456789abcdef0123456789abcdef01234567"],
        )
        .unwrap();
    let snapshot = serde_json::json!({
        "task_id":42,"title":"Representative v3 task","status_id":"todo",
        "outcome":null,"body":"body from v3","created_at":created_at,
        "updated_at":created_at,"archived_at":null,"archived_by":null,
        "revision_count":2,"final_commit_sha":"0123456789abcdef0123456789abcdef01234567",
        "labels":["Legacy"],"commit_refs":["0123456789abcdef0123456789abcdef01234567"],
        "dependencies":[]
    })
    .to_string();
    connection
        .execute(
            "INSERT INTO task_versions(task_id,version_no,snapshot_json,created_at,actor_id) VALUES (42,1,?1,?2,'user:v3')",
            rusqlite::params![snapshot, created_at],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO task_external_references(reference_id,task_id,namespace,value,relation,scope,created_at)
             VALUES ('ref-v3',42,'openspec.change','legacy-change','implements','task',?1)",
            [created_at],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO task_reviews(task_id,review_id,version_no,reviewer,outcome,comments_json,actor_id,created_at)
             VALUES (42,'review-v3',1,'reviewer','approved','[]','user:reviewer',?1)",
            [created_at],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO operation_history(task_id,actor_id,occurred_at,operation,outcome)
             VALUES (42,'user:v3',?1,'task.create','succeeded')",
            [created_at],
        )
        .unwrap();
    drop(connection);

    // Keep an independent byte-for-byte copy of the pre-upgrade database.
    let source_copy = root.path().join("representative-v3-source.db");
    std::fs::copy(&database_path, &source_copy).unwrap();
    let source_hash = hex::encode(sha2::Sha256::digest(std::fs::read(&source_copy).unwrap()));

    let store = Store::open(root.path(), Some(&ProjectId::new(project).unwrap())).unwrap();
    assert_eq!(store.verify().unwrap().schema_version, 20);

    let source_after = std::fs::read(&source_copy).unwrap();
    assert_eq!(
        hex::encode(sha2::Sha256::digest(&source_after)),
        source_hash
    );
    let source_connection = Connection::open(&source_copy).unwrap();
    let source_version: String = source_connection
        .query_row(
            "SELECT value FROM store_metadata WHERE key='schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(source_version, "3");
    let source_title: String = source_connection
        .query_row("SELECT title FROM tasks WHERE task_id=42", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(source_title, "Representative v3 task");

    let migrated = store.connection().unwrap();
    let task: (String, String, i64, Option<String>) = migrated
        .query_row(
            "SELECT title,body,revision_count,final_commit_sha FROM tasks WHERE task_id=42",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        task,
        (
            "Representative v3 task".into(),
            "body from v3".into(),
            2,
            Some("0123456789abcdef0123456789abcdef01234567".into()),
        )
    );
    let preserved: (i64, i64, i64) = migrated
        .query_row(
            "SELECT
               (SELECT COUNT(*) FROM task_external_references WHERE reference_id='ref-v3'),
               (SELECT COUNT(*) FROM task_reviews WHERE review_id='review-v3'),
               (SELECT COUNT(*) FROM operation_history WHERE task_id=42)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(preserved, (1, 1, 1));

    let backup_dir = todoing_dir.join("backups");
    let manifests = std::fs::read_dir(&backup_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| {
            serde_json::from_slice::<serde_json::Value>(&std::fs::read(path).unwrap()).unwrap()
        })
        .collect::<Vec<_>>();
    assert!(
        manifests
            .iter()
            .any(|m| m["from_schema_version"] == 3 && m["to_schema_version"] == 4)
    );
    assert!(
        manifests
            .iter()
            .any(|m| m["from_schema_version"] == 4 && m["to_schema_version"] == 5)
    );
    assert!(
        manifests
            .iter()
            .any(|m| m["from_schema_version"] == 5 && m["to_schema_version"] == 6)
    );
    assert!(
        manifests
            .iter()
            .any(|m| m["from_schema_version"] == 6 && m["to_schema_version"] == 7)
    );
    assert!(
        manifests
            .iter()
            .any(|m| m["from_schema_version"] == 9 && m["to_schema_version"] == 10)
    );
    assert!(
        manifests
            .iter()
            .any(|m| m["from_schema_version"] == 10 && m["to_schema_version"] == 11)
    );
}

fn schema_checksum(migration: &str) -> String {
    hex::encode(sha2::Sha256::digest(migration.as_bytes()))
}

fn build_v3_store(root: &Path) {
    let todoing_dir = root.join(".todoing");
    fs::create_dir_all(&todoing_dir).unwrap();
    let connection = Connection::open(todoing_dir.join("todoing.db")).unwrap();
    connection
        .execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;",
        )
        .unwrap();
    connection
        .execute_batch(include_str!("../../migrations/0001_initial.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!("../../migrations/0002_task_archive.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!(
            "../../migrations/0003_task_references_reviews.sql"
        ))
        .unwrap();
    let created_at = "2026-11-22T00:00:00Z";
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('schema_version', '3')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('project_id', 'test-project')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('created_at', ?1)",
            [created_at],
        )
        .unwrap();
    for (version, migration) in [
        (1, include_str!("../../migrations/0001_initial.sql")),
        (2, include_str!("../../migrations/0002_task_archive.sql")),
        (
            3,
            include_str!("../../migrations/0003_task_references_reviews.sql"),
        ),
    ] {
        connection
            .execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![version, schema_checksum(migration), created_at],
            )
            .unwrap();
    }
}

#[test]
fn fresh_store_reports_schema_version_twenty_with_twenty_checksum_rows() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();

    assert_eq!(store.verify().unwrap().schema_version, 20);

    let connection = store.connection().unwrap();
    let version: String = connection
        .query_row(
            "SELECT value FROM store_metadata WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, "20");
    let checksum_rows: i64 = connection
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(checksum_rows, 20);
    let group_objects: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE (type = 'table' AND name IN ('task_groups', 'task_group_members', 'task_group_links')) OR (type = 'index' AND name IN ('idx_group_members_task', 'idx_group_members_order', 'idx_group_links_order', 'idx_groups_updated'))",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(group_objects, 7);
    let group_triggers: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'task_group%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(group_triggers, 0);
}

#[test]
fn opening_a_v3_store_applies_all_migrations_and_preserves_existing_data() {
    let root = tempdir().unwrap();
    build_v3_store(root.path());
    {
        let connection = Connection::open(root.path().join(".todoing/todoing.db")).unwrap();
        connection
            .execute_batch(
                "INSERT INTO tasks(task_id, title, status_id, outcome, body, created_at, updated_at, archived_at, archived_by)
             VALUES (42, 'v3 task', 'done', 'completed', 'v3 body', '2026-11-22T00:00:00Z', '2026-11-22T01:00:00Z', '2026-11-22T02:00:00Z', 'user:archive');
             INSERT INTO task_versions(task_id, version_no, snapshot_json, created_at, actor_id)
             VALUES (42, 1, '{\"title\":\"v3 task\"}', '2026-11-22T00:30:00Z', 'user:test');
             INSERT INTO operation_history(task_id, actor_id, occurred_at, operation, outcome)
             VALUES (42, 'user:test', '2026-11-22T00:30:00Z', 'task.create', 'succeeded');
             INSERT INTO task_locks(task_id, state, owner_id, token_hash, acquired_at, heartbeat_at, expires_at, released_at, fencing_generation)
             VALUES (42, 'released', NULL, NULL, 1000, 1000, NULL, 3000, 7);
             INSERT INTO tasks(task_id, title, status_id, created_at, updated_at)
             VALUES (43, 'v3 dependent', 'todo', '2026-11-22T00:00:00Z', '2026-11-22T00:00:00Z');
             INSERT INTO task_dependencies(task_id, depends_on_task_id, created_at)
             VALUES (43, 42, '2026-11-22T00:00:00Z');
             INSERT INTO task_external_references(reference_id, task_id, namespace, value, relation, scope, created_at)
             VALUES ('ref-1', 42, 'openspec', 'add-x', 'tracks', 'task', '2026-11-22T00:00:00Z');
             INSERT INTO task_reviews(task_id, review_id, version_no, reviewer, outcome, comments_json, actor_id, created_at)
             VALUES (42, 'review-1', 1, 'user:reviewer', 'approved', '{}', 'user:reviewer', '2026-11-22T00:40:00Z');",
            )
            .unwrap();
    }

    let store = Store::open(root.path(), Some(&project_id())).unwrap();
    assert_eq!(store.verify().unwrap().schema_version, 20);

    let connection = store.connection().unwrap();
    let task: (String, String, Option<String>, Option<String>, i64) = connection
        .query_row(
            "SELECT title, body, archived_at, archived_by, revision_count FROM tasks WHERE task_id = 42",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .unwrap();
    assert_eq!(
        task,
        (
            "v3 task".to_owned(),
            "v3 body".to_owned(),
            Some("2026-11-22T02:00:00Z".to_owned()),
            Some("user:archive".to_owned()),
            0,
        )
    );
    for (query, expected) in [
        (
            "SELECT COUNT(*) FROM task_versions WHERE task_id = 42",
            1i64,
        ),
        (
            "SELECT COUNT(*) FROM operation_history WHERE task_id = 42",
            1,
        ),
        ("SELECT COUNT(*) FROM task_locks WHERE task_id = 42", 1),
        (
            "SELECT COUNT(*) FROM task_external_references WHERE task_id = 42",
            1,
        ),
        ("SELECT COUNT(*) FROM task_reviews WHERE task_id = 42", 1),
    ] {
        let count: i64 = connection.query_row(query, [], |row| row.get(0)).unwrap();
        assert_eq!(count, expected, "query: {query}");
    }
    let history_task_id: Option<i64> = connection
        .query_row(
            "SELECT task_id FROM operation_history WHERE operation = 'task.create'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(history_task_id, Some(42));
    let version: String = connection
        .query_row(
            "SELECT value FROM store_metadata WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, "20");
    let checksum_rows: i64 = connection
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(checksum_rows, 20);
}

#[test]
fn open_rejects_v4_store_missing_group_objects() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute("DROP TABLE task_group_members", [])
        .unwrap();
    drop(store);
    assert!(matches!(
        Store::open(root.path(), Some(&project_id())),
        Err(StoreError::InvalidMetadata(_))
    ));

    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute("DROP INDEX idx_group_members_order", [])
        .unwrap();
    drop(store);
    assert!(matches!(
        Store::open(root.path(), Some(&project_id())),
        Err(StoreError::InvalidMetadata(_))
    ));
}

// The exact bytes of the local line's former migrations/0004_task_groups.sql
// (pre-merge). Its SHA-256 is the marker that identifies a legacy v4 group
// store during reconciliation.
const LEGACY_V4_GROUP_SCHEMA: &str = r#"CREATE TABLE task_groups (
    group_id    TEXT PRIMARY KEY CHECK (length(trim(group_id)) BETWEEN 1 AND 128),
    title       TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 256),
    goal        TEXT NOT NULL CHECK (length(trim(goal)) BETWEEN 1 AND 4096),
    done_when   TEXT NOT NULL CHECK (length(trim(done_when)) BETWEEN 1 AND 4096),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    created_by  TEXT NOT NULL CHECK (length(trim(created_by)) > 0)
);

CREATE TABLE task_group_members (
    group_id    TEXT NOT NULL REFERENCES task_groups(group_id) ON DELETE RESTRICT,
    task_id     INTEGER NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
    position    INTEGER NOT NULL CHECK (position >= 0),
    reason      TEXT NOT NULL CHECK (length(trim(reason)) BETWEEN 1 AND 2048),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (group_id, task_id),
    UNIQUE (task_id)
);

CREATE TABLE task_group_links (
    link_id     TEXT PRIMARY KEY CHECK (length(trim(link_id)) BETWEEN 1 AND 128),
    group_id    TEXT NOT NULL REFERENCES task_groups(group_id) ON DELETE RESTRICT,
    kind        TEXT NOT NULL CHECK (kind IN ('document', 'specification', 'url')),
    path        TEXT NOT NULL CHECK (length(trim(path)) BETWEEN 1 AND 1024),
    anchor      TEXT CHECK (anchor IS NULL OR length(trim(anchor)) BETWEEN 1 AND 256),
    answers     TEXT NOT NULL CHECK (length(trim(answers)) BETWEEN 1 AND 2048),
    open_when   TEXT NOT NULL CHECK (length(trim(open_when)) BETWEEN 1 AND 2048),
    required    INTEGER NOT NULL CHECK (required IN (0, 1)),
    position    INTEGER NOT NULL CHECK (position >= 0),
    created_at  TEXT NOT NULL
);

CREATE INDEX idx_group_members_task ON task_group_members(task_id);
CREATE INDEX idx_group_members_order ON task_group_members(group_id, position);
CREATE INDEX idx_group_links_order ON task_group_links(group_id, position);
CREATE INDEX idx_groups_updated ON task_groups(updated_at);"#;

const LEGACY_V4_GROUP_CHECKSUM: &str =
    "a7750ebf424d70aca8666f1c9a2bf12868b06d487a77d0b8de8335480ae12adc";

fn build_legacy_v4_group_store(root: &Path) {
    let todoing_dir = root.join(".todoing");
    fs::create_dir_all(&todoing_dir).unwrap();
    let connection = Connection::open(todoing_dir.join("todoing.db")).unwrap();
    connection
        .execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;",
        )
        .unwrap();
    connection
        .execute_batch(include_str!("../../migrations/0001_initial.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!("../../migrations/0002_task_archive.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!(
            "../../migrations/0003_task_references_reviews.sql"
        ))
        .unwrap();
    connection.execute_batch(LEGACY_V4_GROUP_SCHEMA).unwrap();
    let created_at = "2026-11-22T00:00:00Z";
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('schema_version', '4')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('project_id', 'test-project')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO store_metadata(key, value) VALUES ('created_at', ?1)",
            [created_at],
        )
        .unwrap();
    for (version, migration) in [
        (1, include_str!("../../migrations/0001_initial.sql")),
        (2, include_str!("../../migrations/0002_task_archive.sql")),
        (
            3,
            include_str!("../../migrations/0003_task_references_reviews.sql"),
        ),
    ] {
        connection
            .execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![version, schema_checksum(migration), created_at],
            )
            .unwrap();
    }
    connection
        .execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (4, ?1, ?2)",
            rusqlite::params![LEGACY_V4_GROUP_CHECKSUM, created_at],
        )
        .unwrap();
}

#[test]
fn opening_a_legacy_v4_group_store_reconciles_to_schema_twenty() {
    let root = tempdir().unwrap();
    build_legacy_v4_group_store(root.path());
    assert_eq!(
        schema_checksum(LEGACY_V4_GROUP_SCHEMA),
        LEGACY_V4_GROUP_CHECKSUM
    );
    {
        let connection = Connection::open(root.path().join(".todoing/todoing.db")).unwrap();
        connection
            .execute_batch(
                "INSERT INTO tasks(task_id, title, status_id, created_at, updated_at)
                 VALUES (42, 'legacy task', 'todo', '2026-11-22T00:00:00Z', '2026-11-22T00:00:00Z');
                 INSERT INTO task_groups(group_id, title, goal, done_when, created_at, updated_at, created_by)
                 VALUES ('group-1', 'legacy group', 'goal', 'done when', '2026-11-22T00:00:00Z', '2026-11-22T00:00:00Z', 'user:test');
                 INSERT INTO task_group_members(group_id, task_id, position, reason, created_at, updated_at)
                 VALUES ('group-1', 42, 0, 'reason', '2026-11-22T00:00:00Z', '2026-11-22T00:00:00Z');",
            )
            .unwrap();
    }

    let store = Store::open(root.path(), Some(&project_id())).unwrap();
    assert_eq!(store.verify().unwrap().schema_version, 20);

    let connection = store.connection().unwrap();
    let version: String = connection
        .query_row(
            "SELECT value FROM store_metadata WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, "20");
    let checksum_rows: i64 = connection
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(checksum_rows, 20);
    // Row 4 must now carry the calendar checksum, not the legacy group one.
    let row4: String = connection
        .query_row(
            "SELECT checksum FROM schema_migrations WHERE version = 4",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        row4,
        super::store::migration_checksum(include_str!(
            "../../migrations/0004_calendar_recurrence_delivery.sql"
        ))
    );
    let group_objects: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE (type = 'table' AND name IN ('task_groups', 'task_group_members', 'task_group_links')) OR (type = 'index' AND name IN ('idx_group_members_task', 'idx_group_members_order', 'idx_group_links_order', 'idx_groups_updated'))",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(group_objects, 7);
    let calendar_objects: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('calendar_events', 'recurrence_series', 'occurrences', 'calendar_event_participants', 'api_requests')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(calendar_objects, 5);
    // Legacy group data and task data survive reconciliation untouched.
    let title: String = connection
        .query_row("SELECT title FROM tasks WHERE task_id = 42", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(title, "legacy task");
    let members: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM task_group_members WHERE group_id = 'group-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(members, 1);
}

#[test]
fn opening_a_v16_store_applies_the_groups_migration_normally() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute_batch(
            "DROP TABLE task_group_members;
             DROP TABLE task_group_links;
             DROP TABLE task_groups;
             DROP TABLE api_requests_legacy_v16;
             DROP TABLE delivery_actions;
             DELETE FROM schema_migrations WHERE version IN (17,18,19,20);
             UPDATE store_metadata SET value = '16' WHERE key = 'schema_version';",
        )
        .unwrap();
    drop(connection);
    drop(store);

    let reopened = Store::open(root.path(), Some(&project_id())).unwrap();
    assert_eq!(reopened.verify().unwrap().schema_version, 20);
    let group_objects: i64 = reopened
        .connection()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE (type = 'table' AND name IN ('task_groups', 'task_group_members', 'task_group_links')) OR (type = 'index' AND name IN ('idx_group_members_task', 'idx_group_members_order', 'idx_group_links_order', 'idx_groups_updated'))",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(group_objects, 7);
    let backup_found = std::fs::read_dir(root.path().join(".todoing").join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains("pre-upgrade-v16-to-v17")
        });
    assert!(
        backup_found,
        "v16-to-v17 migration must create a pre-upgrade backup"
    );
}

#[test]
fn open_rejects_schema_seventeen_checksum_drift() {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), project_id()).unwrap();
    store
        .connection()
        .unwrap()
        .execute(
            "UPDATE schema_migrations SET checksum = 'invalid' WHERE version = 17",
            [],
        )
        .unwrap();
    drop(store);

    assert!(matches!(
        Store::open(root.path(), Some(&project_id())),
        Err(StoreError::MigrationChecksumMismatch { version: 17 })
    ));
}

#[test]
fn failed_migration_rolls_back_all_ddl_and_version_changes() {
    let root = tempdir().unwrap();
    build_v3_store(root.path());
    {
        // A stray object that collides with the calendar migration forces the
        // DDL batch to fail mid-way; the transaction must roll the whole step
        // back.
        let connection = Connection::open(root.path().join(".todoing/todoing.db")).unwrap();
        connection
            .execute("CREATE TABLE calendar_events (stray TEXT)", [])
            .unwrap();
    }

    assert!(Store::open(root.path(), Some(&project_id())).is_err());

    let connection = Connection::open(root.path().join(".todoing/todoing.db")).unwrap();
    let version: String = connection
        .query_row(
            "SELECT value FROM store_metadata WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, "3");
    let calendar_objects: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('calendar_events', 'recurrence_series', 'occurrences')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    // Only the stray object the test planted itself may remain.
    assert_eq!(calendar_objects, 1);
    let checksum_rows: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 4",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(checksum_rows, 0);
    let task_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM tasks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(task_count, 0);
}
