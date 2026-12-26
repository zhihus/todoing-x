use super::StoreError;
use super::task_repository::ApiIdempotencyContext;
use crate::domain::ProjectId;
use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, backup::Backup, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::{NamedTempFile, TempPath};

const SCHEMA_VERSION: u32 = 20;
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);
const INITIAL_SCHEMA: &str = include_str!("../../migrations/0001_initial.sql");
const ARCHIVE_SCHEMA: &str = include_str!("../../migrations/0002_task_archive.sql");
const EXTENSIONS_SCHEMA: &str = include_str!("../../migrations/0003_task_references_reviews.sql");
const TASK_GROUPS_SCHEMA: &str = include_str!("../../migrations/0017_task_groups.sql");
/// SHA-256 of `migrations/0004_task_groups.sql` exactly as shipped by the local
/// line (schema version 4). Stores created with that file recorded this value in
/// `schema_migrations` row 4; reconciliation recognises them by this constant
/// (the new idempotent 0017 file has a different checksum).
const LOCAL_GROUP_SCHEMA_V4_CHECKSUM: &str =
    "a7750ebf424d70aca8666f1c9a2bf12868b06d487a77d0b8de8335480ae12adc";
const CALENDAR_SCHEMA: &str =
    include_str!("../../migrations/0004_calendar_recurrence_delivery.sql");
const EVENT_PARTICIPANTS_SCHEMA: &str =
    include_str!("../../migrations/0005_calendar_event_participants.sql");
const TASK_TIME_BLOCKING_SCHEMA: &str =
    include_str!("../../migrations/0006_task_time_blocking.sql");
const RECURRENCE_MATERIALIZATION_SCHEMA: &str =
    include_str!("../../migrations/0007_recurrence_materialization.sql");
const ALL_DAY_OCCURRENCE_DATES_SCHEMA: &str =
    include_str!("../../migrations/0008_all_day_occurrence_dates.sql");
const ALL_DAY_OVERRIDE_VALIDATION_SCHEMA: &str =
    include_str!("../../migrations/0009_all_day_override_validation.sql");
const RECURRENCE_SERIES_SEGMENTS_SCHEMA: &str =
    include_str!("../../migrations/0010_recurrence_series_segments.sql");
const RECURRENCE_SERIES_SEGMENT_ACTIVATION_SCHEMA: &str =
    include_str!("../../migrations/0011_recurrence_series_segment_activation.sql");
const SCHEDULER_CLAIMS_SCHEMA: &str =
    include_str!("../../migrations/0012_scheduler_claims_and_watermark.sql");
const DELIVERY_RECIPIENT_SNAPSHOT_SCHEMA: &str =
    include_str!("../../migrations/0013_delivery_recipient_snapshot.sql");
const RECOVERY_SUMMARIES_SCHEMA: &str =
    include_str!("../../migrations/0014_recovery_summaries.sql");
const FALLBACK_DELIVERIES_SCHEMA: &str =
    include_str!("../../migrations/0015_fallback_delivery.sql");
const API_REQUEST_IDEMPOTENCY_SCHEMA: &str =
    include_str!("../../migrations/0016_api_request_idempotency.sql");
const API_REQUEST_OPERATION_SCOPE_SCHEMA: &str =
    include_str!("../../migrations/0018_api_request_operation_scope.sql");
const API_ATOMIC_CLAIM_CONTRACT_SCHEMA: &str =
    include_str!("../../migrations/0019_api_atomic_claim_contract.sql");
const DELIVERY_LIFECYCLE_SCHEMA: &str =
    include_str!("../../migrations/0020_delivery_lifecycle_actions.sql");
const REQUIRED_SCHEMA_OBJECTS: &[(&str, &str)] = &[
    ("table", "schema_migrations"),
    ("table", "api_requests"),
    ("table", "store_metadata"),
    ("table", "tasks"),
    ("table", "task_labels"),
    ("table", "task_commit_refs"),
    ("table", "task_dependencies"),
    ("table", "task_versions"),
    ("table", "task_baselines"),
    ("table", "operation_history"),
    ("table", "task_locks"),
    ("table", "task_external_references"),
    ("table", "task_reviews"),
    ("table", "task_groups"),
    ("table", "task_group_members"),
    ("table", "task_group_links"),
    ("table", "calendar_events"),
    ("table", "calendar_event_participants"),
    ("table", "calendar_event_history"),
    ("table", "recurrence_series"),
    ("index", "idx_recurrence_series_task_root"),
    ("index", "idx_recurrence_series_event_root"),
    ("index", "idx_recurrence_series_parent"),
    ("index", "idx_recurrence_series_active_parent"),
    ("trigger", "recurrence_series_segment_shape_insert"),
    ("trigger", "recurrence_series_segment_shape_update"),
    ("table", "occurrences"),
    ("table", "occurrence_overrides"),
    ("table", "recurrence_exdates"),
    ("table", "occurrence_history"),
    ("table", "alarms"),
    ("table", "alarm_recipients"),
    ("table", "deliveries"),
    ("table", "delivery_attempts"),
    ("table", "delivery_actions"),
    ("table", "recovery_batches"),
    ("table", "recovery_missed_deliveries"),
    ("table", "recovery_batch_attempts"),
    ("table", "scheduler_state"),
    ("table", "holiday_dataset_versions"),
    ("table", "holiday_dates"),
    ("table", "api_idempotency"),
    ("index", "idx_tasks_status"),
    ("index", "idx_tasks_due_at"),
    ("index", "idx_tasks_start_at"),
    ("index", "idx_tasks_time_blocking_start"),
    ("index", "idx_occurrences_series_start"),
    ("index", "idx_occurrences_series_start_date"),
    ("index", "idx_occurrences_task_start_date"),
    ("index", "idx_occurrences_event_start_date"),
    ("index", "idx_occurrence_history_occurrence"),
    ("index", "idx_task_labels_key"),
    ("index", "idx_task_commit_refs_sha"),
    ("index", "idx_tasks_outcome"),
    ("index", "idx_tasks_updated"),
    ("index", "idx_versions_task_no"),
    ("index", "idx_history_task_event"),
    ("index", "idx_dependencies_reverse"),
    ("index", "idx_locks_state_expiry"),
    ("index", "idx_tasks_archive"),
    ("index", "idx_external_ref_task_active"),
    ("index", "idx_external_ref_project_active"),
    ("index", "idx_external_ref_task_history"),
    ("index", "idx_task_reviews_task_record"),
    ("index", "idx_group_members_task"),
    ("index", "idx_group_members_order"),
    ("index", "idx_group_links_order"),
    ("index", "idx_groups_updated"),
    ("index", "idx_event_participants_event_order"),
    ("index", "idx_calendar_event_history_event"),
    ("index", "idx_occurrences_task_due"),
    ("index", "idx_occurrences_event_start"),
    ("index", "idx_occurrences_series_status"),
    ("index", "idx_alarms_task"),
    ("index", "idx_alarms_event"),
    ("index", "idx_alarms_occurrence"),
    ("index", "idx_deliveries_alarm_occurrence_recipient"),
    ("index", "idx_deliveries_alarm_once_recipient"),
    ("index", "idx_deliveries_due"),
    ("index", "idx_deliveries_recipient_status"),
    ("index", "idx_delivery_attempts_cycle"),
    ("index", "idx_recovery_batches_recipient_status"),
    ("index", "idx_deliveries_claim_expiry"),
    ("index", "idx_deliveries_fallback_parent"),
    ("index", "idx_deliveries_kind_due"),
    ("trigger", "deliveries_validate_kind_insert"),
    ("trigger", "deliveries_validate_kind_update"),
    ("trigger", "deliveries_prevent_fallback_parent_delete"),
    ("index", "idx_recovery_batches_claim_expiry"),
    ("index", "idx_recovery_missed_window"),
    ("index", "idx_recovery_attempts_batch"),
    ("index", "idx_holiday_dates_date"),
    ("trigger", "tasks_no_delete"),
    ("trigger", "task_versions_no_update"),
    ("trigger", "task_versions_no_delete"),
    ("trigger", "occurrence_history_no_update"),
    ("trigger", "occurrence_history_no_delete"),
    ("trigger", "occurrences_date_shape_insert"),
    ("trigger", "occurrences_date_shape_update"),
    ("trigger", "occurrence_overrides_date_shape_insert"),
    ("trigger", "occurrence_overrides_date_shape_update"),
    ("trigger", "operation_history_no_update"),
    ("trigger", "operation_history_no_delete"),
    ("trigger", "task_locks_no_delete"),
    ("trigger", "tasks_archive_metadata_insert"),
    ("trigger", "tasks_archive_metadata_update"),
    ("trigger", "task_reviews_no_update"),
    ("trigger", "task_reviews_no_delete"),
    ("trigger", "calendar_event_history_no_update"),
    ("trigger", "calendar_event_history_no_delete"),
    ("trigger", "delivery_attempts_no_update"),
    ("trigger", "delivery_attempts_no_delete"),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub integrity_check: String,
    pub foreign_key_violations: usize,
    pub schema_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotReport {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SnapshotVerificationReport {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub sha256: String,
    pub integrity: IntegrityReport,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReport {
    pub restored: IntegrityReport,
    pub safety_snapshot: SnapshotReport,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "journal", rename_all = "snake_case")]
enum MaintenanceJournal {
    Snapshot(SnapshotJournal),
    Restore(RestoreJournal),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SnapshotJournal {
    context: ApiIdempotencyContext,
    stage_path: PathBuf,
    destination_path: PathBuf,
    overwrite: bool,
    stage_sha256: String,
    response: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RestoreJournal {
    context: ApiIdempotencyContext,
    stage_path: PathBuf,
    stage_sha256: String,
    safety_snapshot: SnapshotReport,
    response: Value,
}

#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
    todoing_dir: PathBuf,
    database_path: PathBuf,
    project_id: ProjectId,
}

impl Store {
    pub fn initialize(root: impl AsRef<Path>, project_id: ProjectId) -> Result<Self, StoreError> {
        let root = root.as_ref().to_path_buf();
        let todoing_dir = root.join(".todoing");
        fs::create_dir_all(&todoing_dir)?;

        let database_path = todoing_dir.join("todoing.db");
        if database_path.exists() {
            return Err(StoreError::AlreadyExists(database_path));
        }

        let temporary_file = NamedTempFile::new_in(&todoing_dir)?;
        let temporary_path = temporary_file.into_temp_path();

        let connection = Connection::open(&temporary_path)?;
        set_journal_mode_delete(&connection)?;
        configure_connection(&connection)?;
        connection.execute_batch("BEGIN IMMEDIATE;")?;
        connection.execute_batch(INITIAL_SCHEMA)?;

        let created_at = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
        connection.execute(
            "INSERT INTO store_metadata(key, value) VALUES ('schema_version', '1')",
            [],
        )?;
        connection.execute(
            "INSERT INTO store_metadata(key, value) VALUES ('project_id', ?1)",
            params![project_id.as_str()],
        )?;
        connection.execute(
            "INSERT INTO store_metadata(key, value) VALUES ('created_at', ?1)",
            params![created_at],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (1, ?1, ?2)",
            params![initial_schema_checksum(), created_at],
        )?;
        connection.execute_batch(ARCHIVE_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '2' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (2, ?1, ?2)",
            params![archive_schema_checksum(), created_at],
        )?;
        connection.execute_batch(EXTENSIONS_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '3' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (3, ?1, ?2)",
            params![extensions_schema_checksum(), created_at],
        )?;
        connection.execute_batch(CALENDAR_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '4' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (4, ?1, ?2)",
            params![calendar_schema_checksum(), created_at],
        )?;
        connection.execute_batch(EVENT_PARTICIPANTS_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '5' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (5, ?1, ?2)",
            params![event_participants_schema_checksum(), created_at],
        )?;
        connection.execute_batch(TASK_TIME_BLOCKING_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '6' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (6, ?1, ?2)",
            params![task_time_blocking_schema_checksum(), created_at],
        )?;
        connection.execute_batch(RECURRENCE_MATERIALIZATION_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '7' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (7, ?1, ?2)",
            params![recurrence_materialization_schema_checksum(), created_at],
        )?;
        connection.execute_batch(ALL_DAY_OCCURRENCE_DATES_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '8' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (8, ?1, ?2)",
            params![all_day_occurrence_dates_schema_checksum(), created_at],
        )?;
        connection.execute_batch(ALL_DAY_OVERRIDE_VALIDATION_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '9' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (9, ?1, ?2)",
            params![all_day_override_validation_schema_checksum(), created_at],
        )?;
        connection.execute_batch(RECURRENCE_SERIES_SEGMENTS_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '10' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (10, ?1, ?2)",
            params![recurrence_series_segments_schema_checksum(), created_at],
        )?;
        connection.execute_batch(RECURRENCE_SERIES_SEGMENT_ACTIVATION_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '11' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (11, ?1, ?2)",
            params![
                recurrence_series_segment_activation_schema_checksum(),
                created_at
            ],
        )?;
        connection.execute_batch(SCHEDULER_CLAIMS_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '12' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (12, ?1, ?2)",
            params![scheduler_claims_schema_checksum(), created_at],
        )?;
        connection.execute_batch(DELIVERY_RECIPIENT_SNAPSHOT_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '13' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (13, ?1, ?2)",
            params![delivery_recipient_snapshot_schema_checksum(), created_at],
        )?;
        connection.execute_batch(RECOVERY_SUMMARIES_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '14' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (14, ?1, ?2)",
            params![recovery_summaries_schema_checksum(), created_at],
        )?;
        connection.execute_batch(FALLBACK_DELIVERIES_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '15' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (15, ?1, ?2)",
            params![fallback_deliveries_schema_checksum(), created_at],
        )?;
        connection.execute_batch(API_REQUEST_IDEMPOTENCY_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '16' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (16, ?1, ?2)",
            params![api_request_idempotency_schema_checksum(), created_at],
        )?;
        connection.execute_batch(TASK_GROUPS_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '17' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (17, ?1, ?2)",
            params![task_groups_schema_checksum(), created_at],
        )?;
        connection.execute_batch(API_REQUEST_OPERATION_SCOPE_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '18' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (18, ?1, ?2)",
            params![api_request_operation_scope_schema_checksum(), created_at],
        )?;
        connection.execute_batch(API_ATOMIC_CLAIM_CONTRACT_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '19' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (19, ?1, ?2)",
            params![api_atomic_claim_contract_schema_checksum(), created_at],
        )?;
        connection.execute_batch(DELIVERY_LIFECYCLE_SCHEMA)?;
        connection.execute(
            "UPDATE store_metadata SET value = '20' WHERE key = 'schema_version'",
            [],
        )?;
        connection.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (20, ?1, ?2)",
            params![delivery_lifecycle_schema_checksum(), created_at],
        )?;
        connection.execute_batch("COMMIT;")?;
        drop(connection);

        match temporary_path.persist_noclobber(&database_path) {
            Ok(()) => {}
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(StoreError::AlreadyExists(database_path));
            }
            Err(error) => return Err(StoreError::Io(error.error)),
        }

        let store = Self {
            root,
            todoing_dir,
            database_path,
            project_id,
        };
        store.verify()?;
        Ok(store)
    }

    pub fn open(
        root: impl AsRef<Path>,
        expected_project_id: Option<&ProjectId>,
    ) -> Result<Self, StoreError> {
        let root = root.as_ref().to_path_buf();
        let todoing_dir = root.join(".todoing");
        let database_path = todoing_dir.join("todoing.db");
        recover_maintenance_journals(&todoing_dir, &database_path, expected_project_id)?;
        if !database_path.is_file() {
            return Err(StoreError::NotInitialized);
        }

        let mut connection = connect(&database_path)?;
        let project_id_raw = metadata_value(&connection, "project_id")?;
        let project_id = ProjectId::new(project_id_raw.clone())
            .map_err(|_| StoreError::InvalidMetadata("project_id".into()))?;
        if let Some(expected) = expected_project_id
            && expected != &project_id
        {
            return Err(StoreError::ProjectIdMismatch {
                expected: expected.as_str().to_owned(),
                actual: project_id_raw,
            });
        }
        migrate_schema(&mut connection, &todoing_dir, &project_id)?;
        drop(connection);

        let store = Self {
            root,
            todoing_dir,
            database_path,
            project_id,
        };
        store.verify()?;
        Ok(store)
    }

    pub fn project_id(&self) -> &ProjectId {
        &self.project_id
    }

    pub fn database_path(&self) -> &Path {
        &self.database_path
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn todoing_dir(&self) -> &Path {
        &self.todoing_dir
    }

    /// Return active recurrence segments for the local scheduler.
    pub fn active_recurrence_series(&self) -> Result<Vec<(String, String, bool)>, StoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT series_id, timezone_id, all_day
             FROM recurrence_series
             WHERE segment_active = 1
             ORDER BY series_id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)? != 0,
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StoreError::from)
    }

    pub(crate) fn connection(&self) -> Result<Connection, StoreError> {
        connect(&self.database_path)
    }

    pub fn snapshot(
        &self,
        output_path: impl AsRef<Path>,
        overwrite: bool,
    ) -> Result<SnapshotReport, StoreError> {
        self.snapshot_internal(output_path, overwrite, None)
    }

    pub fn snapshot_with_api_idempotency(
        &self,
        output_path: impl AsRef<Path>,
        overwrite: bool,
        context: &ApiIdempotencyContext,
    ) -> Result<SnapshotReport, StoreError> {
        self.snapshot_internal(output_path, overwrite, Some(context))
    }

    fn snapshot_internal(
        &self,
        output_path: impl AsRef<Path>,
        overwrite: bool,
        idempotency_context: Option<&ApiIdempotencyContext>,
    ) -> Result<SnapshotReport, StoreError> {
        let _maintenance_lock = if let Some(context) = idempotency_context {
            Some(acquire_maintenance_lock(
                &maintenance_dir(&self.todoing_dir),
                &maintenance_key(context),
            )?)
        } else {
            None
        };
        if let Some(context) = idempotency_context
            && let Some(response) = read_cached_api_response(&self.database_path, context)?
        {
            return snapshot_report_from_response(&response);
        }
        let requested = output_path.as_ref();
        let requested = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            self.root.join(requested)
        };
        let parent = requested.parent().ok_or_else(|| {
            StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Snapshot path has no parent directory",
            ))
        })?;
        let file_name = requested.file_name().ok_or_else(|| {
            StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Snapshot path has no file name",
            ))
        })?;
        let canonical_parent = parent.canonicalize()?;
        let destination = canonical_parent.join(file_name);
        let destination = if destination.exists() {
            destination.canonicalize()?
        } else {
            destination
        };
        let active_database = self.database_path.canonicalize()?;
        if destination == active_database {
            return Err(StoreError::InvalidTask(
                "Snapshot destination must differ from the active database".into(),
            ));
        }
        if destination.exists() && !overwrite {
            return Err(StoreError::AlreadyExists(destination));
        }
        if destination.is_dir() {
            return Err(StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Snapshot destination is a directory",
            )));
        }

        let temporary = NamedTempFile::new_in(&canonical_parent)?;
        let temporary_path = temporary.into_temp_path();
        // Hold SQLite's RESERVED write lock during the backup. Repository writes and
        // EXCLUSIVE lock acquisition are blocked, while the separate backup source
        // connection can still read the consistent database snapshot.
        let mut guard = self.connection()?;
        let transaction = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let active_locks: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM task_locks WHERE state = 'active'",
            [],
            |row| row.get(0),
        )?;
        if active_locks > 0 {
            return Err(StoreError::TaskLocked);
        }

        let backup_source = self.connection()?;
        let mut target = Connection::open(&temporary_path)?;
        configure_connection(&target)?;
        {
            let backup = Backup::new(&backup_source, &mut target)?;
            backup.run_to_completion(5, Duration::from_millis(100), None)?;
        }
        drop(target);
        drop(backup_source);
        transaction.commit()?;

        let snapshot_connection = connect(&temporary_path)?;
        verify_connection(&snapshot_connection, &self.project_id)?;
        drop(snapshot_connection);

        let metadata = fs::metadata(&temporary_path)?;
        let mut file = File::open(&temporary_path)?;
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
        }
        let report = SnapshotReport {
            path: destination.clone(),
            size_bytes: metadata.len(),
            sha256: hex::encode(digest.finalize()),
        };

        if let Some(context) = idempotency_context {
            let stage_path = temporary_path
                .keep()
                .map_err(|error| StoreError::Io(error.error))?;
            let journal_path = write_maintenance_journal(
                &maintenance_dir(&self.todoing_dir),
                &maintenance_key(context),
                &MaintenanceJournal::Snapshot(SnapshotJournal {
                    context: context.clone(),
                    stage_path: stage_path.clone(),
                    destination_path: destination.clone(),
                    overwrite,
                    stage_sha256: report.sha256.clone(),
                    response: json!({
                        "snapshot_path": report.path,
                        "size_bytes": report.size_bytes,
                        "sha256": report.sha256
                    }),
                }),
            )?;
            install_snapshot_stage(&stage_path, &destination, overwrite, &report.sha256)?;
            let response = json!({
                "snapshot_path": report.path,
                "size_bytes": report.size_bytes,
                "sha256": report.sha256
            });
            persist_journal_response(&self.database_path, context, &response)?;
            fs::remove_file(journal_path)?;
            if stage_path.exists() {
                fs::remove_file(stage_path)?;
            }
            return Ok(report);
        }

        if overwrite {
            temporary_path
                .persist(&destination)
                .map_err(|error| StoreError::Io(error.error))?;
        } else {
            temporary_path
                .persist_noclobber(&destination)
                .map_err(|error| {
                    if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                        StoreError::AlreadyExists(destination.clone())
                    } else {
                        StoreError::Io(error.error)
                    }
                })?;
        }

        let metadata = fs::metadata(&destination)?;
        let mut file = File::open(&destination)?;
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
        }
        Ok(SnapshotReport {
            path: destination,
            size_bytes: metadata.len(),
            sha256: hex::encode(digest.finalize()),
        })
    }

    pub fn verify_snapshot(
        &self,
        snapshot_path: impl AsRef<Path>,
    ) -> Result<SnapshotVerificationReport, StoreError> {
        let path = resolve_store_path(&self.root, snapshot_path.as_ref())?;
        let active_database = self.database_path.canonicalize()?;
        if path == active_database {
            return Err(StoreError::InvalidTask(
                "Snapshot verification requires a separate snapshot file".into(),
            ));
        }
        let connection = Connection::open(&path)?;
        connection.busy_timeout(BUSY_TIMEOUT)?;
        let integrity = verify_connection(&connection, &self.project_id)?;
        drop(connection);
        let (size_bytes, sha256) = file_digest(&path)?;
        Ok(SnapshotVerificationReport {
            path,
            size_bytes,
            sha256,
            integrity,
        })
    }

    pub fn restore_snapshot(
        &self,
        snapshot_path: impl AsRef<Path>,
        expected_sha256: Option<&str>,
    ) -> Result<RestoreReport, StoreError> {
        let source_path = resolve_store_path(&self.root, snapshot_path.as_ref())?;
        let active_database = self.database_path.canonicalize()?;
        if source_path == active_database {
            return Err(StoreError::InvalidTask(
                "Restore source must differ from the active database".into(),
            ));
        }

        // Lock and verify the exact source connection that will be restored.
        // This prevents a snapshot file from being replaced or modified between
        // checksum verification and the Online Backup API copy.
        let source = Connection::open(&source_path)?;
        source.busy_timeout(BUSY_TIMEOUT)?;
        source.execute_batch("PRAGMA locking_mode = EXCLUSIVE;")?;
        verify_connection(&source, &self.project_id)?;
        let (_, source_sha256) = file_digest(&source_path)?;
        if let Some(expected) = expected_sha256
            && (!expected.eq_ignore_ascii_case(&source_sha256)
                || expected.len() != 64
                || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()))
        {
            return Err(StoreError::InvalidTask("snapshot_checksum_mismatch".into()));
        }

        let mut target = self.connection()?;

        // EXCLUSIVE locking mode retains the database lock for this connection's
        // lifetime after the first read. This lets the same idle connection serve
        // as the Online Backup API source for the safety snapshot, then as the
        // restore destination, without a transaction gap or a second DB handle.
        target.execute_batch("PRAGMA locking_mode = EXCLUSIVE;")?;
        let active_locks: i64 = target.query_row(
            "SELECT COUNT(*) FROM task_locks WHERE state = 'active'",
            [],
            |row| row.get(0),
        )?;
        if active_locks > 0 {
            return Err(StoreError::TaskLocked);
        }

        // Snapshot the exact database state protected by the exclusive lock.
        let backup_dir = self.todoing_dir.join("backups");
        fs::create_dir_all(&backup_dir)?;
        let backup_name = format!(
            "pre-restore-{}-{}.db",
            Utc::now().format("%Y%m%dT%H%M%S%.6fZ"),
            std::process::id()
        );
        let temporary = NamedTempFile::new_in(&backup_dir)?;
        let temporary_path = temporary.into_temp_path();
        let mut safety_target = Connection::open(&temporary_path)?;
        configure_connection(&safety_target)?;
        {
            let backup = Backup::new(&target, &mut safety_target)?;
            backup.run_to_completion(5, Duration::from_millis(100), None)?;
        }
        drop(safety_target);
        let safety_connection = connect(&temporary_path)?;
        verify_connection(&safety_connection, &self.project_id)?;
        drop(safety_connection);
        let (safety_size_bytes, safety_sha256) = file_digest(&temporary_path)?;
        let safety_path = backup_dir.join(backup_name);
        temporary_path
            .persist_noclobber(&safety_path)
            .map_err(|error| {
                if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                    StoreError::AlreadyExists(safety_path.clone())
                } else {
                    StoreError::Io(error.error)
                }
            })?;
        let safety_snapshot = SnapshotReport {
            path: safety_path,
            size_bytes: safety_size_bytes,
            sha256: safety_sha256,
        };

        let restore_result = (|| {
            {
                let backup = Backup::new(&source, &mut target)?;
                backup.run_to_completion(5, Duration::from_millis(100), None)?;
            }
            verify_connection(&target, &self.project_id)
        })();

        let restored = match restore_result {
            Ok(report) => report,
            Err(restore_error) => {
                let rollback_result = (|| {
                    let safety_source = Connection::open(&safety_snapshot.path)?;
                    safety_source.busy_timeout(BUSY_TIMEOUT)?;
                    {
                        let backup = Backup::new(&safety_source, &mut target)?;
                        backup.run_to_completion(5, Duration::from_millis(100), None)?;
                    }
                    verify_connection(&target, &self.project_id)
                })();
                if let Err(rollback_error) = rollback_result {
                    return Err(StoreError::IntegrityCheckFailed(format!(
                        "Snapshot restore failed ({restore_error}); automatic rollback from {} also failed ({rollback_error})",
                        safety_snapshot.path.display()
                    )));
                }
                return Err(restore_error);
            }
        };
        drop(target);
        drop(source);

        Ok(RestoreReport {
            restored,
            safety_snapshot,
        })
    }

    pub fn restore_snapshot_with_api_idempotency(
        &self,
        snapshot_path: impl AsRef<Path>,
        expected_sha256: Option<&str>,
        context: &ApiIdempotencyContext,
    ) -> Result<RestoreReport, StoreError> {
        let maintenance = maintenance_dir(&self.todoing_dir);
        let _maintenance_lock = acquire_maintenance_lock(&maintenance, &maintenance_key(context))?;
        if let Some(response) = read_cached_api_response(&self.database_path, context)? {
            let restored: IntegrityReport =
                serde_json::from_value(response.get("restored").cloned().ok_or_else(|| {
                    StoreError::InvalidMetadata("restore response integrity".into())
                })?)
                .map_err(|error| StoreError::InvalidMetadata(error.to_string()))?;
            let safety_value = response.get("safety_snapshot").ok_or_else(|| {
                StoreError::InvalidMetadata("restore response safety snapshot".into())
            })?;
            let safety_snapshot = SnapshotReport {
                path: PathBuf::from(
                    safety_value
                        .get("snapshot_path")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            StoreError::InvalidMetadata("restore response safety path".into())
                        })?,
                ),
                size_bytes: safety_value
                    .get("size_bytes")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| {
                        StoreError::InvalidMetadata("restore response safety size".into())
                    })?,
                sha256: safety_value
                    .get("sha256")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        StoreError::InvalidMetadata("restore response safety checksum".into())
                    })?
                    .to_owned(),
            };
            return Ok(RestoreReport {
                restored,
                safety_snapshot,
            });
        }

        let source_path = resolve_store_path(&self.root, snapshot_path.as_ref())?;
        let active_database = self.database_path.canonicalize()?;
        if source_path == active_database {
            return Err(StoreError::InvalidTask(
                "Restore source must differ from the active database".into(),
            ));
        }

        let source = Connection::open(&source_path)?;
        source.busy_timeout(BUSY_TIMEOUT)?;
        source.execute_batch("PRAGMA locking_mode = EXCLUSIVE;")?;
        verify_connection(&source, &self.project_id)?;
        let (_, source_sha256) = file_digest(&source_path)?;
        if let Some(expected) = expected_sha256
            && (!expected.eq_ignore_ascii_case(&source_sha256)
                || expected.len() != 64
                || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()))
        {
            return Err(StoreError::InvalidTask("snapshot_checksum_mismatch".into()));
        }

        let mut target = self.connection()?;
        target.execute_batch("PRAGMA locking_mode = EXCLUSIVE;")?;
        let active_locks: i64 = target.query_row(
            "SELECT COUNT(*) FROM task_locks WHERE state = 'active'",
            [],
            |row| row.get(0),
        )?;
        if active_locks > 0 {
            return Err(StoreError::TaskLocked);
        }

        let backup_dir = self.todoing_dir.join("backups");
        fs::create_dir_all(&backup_dir)?;
        let backup_name = format!(
            "pre-restore-{}-{}.db",
            Utc::now().format("%Y%m%dT%H%M%S%.6fZ"),
            std::process::id()
        );
        let temporary_safety = NamedTempFile::new_in(&backup_dir)?;
        let safety_temp_path = temporary_safety.into_temp_path();
        let mut safety_target = Connection::open(&safety_temp_path)?;
        configure_connection(&safety_target)?;
        {
            let backup = Backup::new(&target, &mut safety_target)?;
            backup.run_to_completion(5, Duration::from_millis(100), None)?;
        }
        drop(safety_target);
        let safety_connection = connect(&safety_temp_path)?;
        verify_connection(&safety_connection, &self.project_id)?;
        drop(safety_connection);
        let (safety_size_bytes, safety_sha256) = file_digest(&safety_temp_path)?;
        let safety_path = backup_dir.join(backup_name);
        safety_temp_path
            .persist_noclobber(&safety_path)
            .map_err(|error| {
                if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                    StoreError::AlreadyExists(safety_path.clone())
                } else {
                    StoreError::Io(error.error)
                }
            })?;
        let safety_snapshot = SnapshotReport {
            path: safety_path,
            size_bytes: safety_size_bytes,
            sha256: safety_sha256,
        };

        let temporary_stage = NamedTempFile::new_in(&maintenance)?;
        let stage_temp_path = temporary_stage.into_temp_path();
        let mut stage_target = Connection::open(&stage_temp_path)?;
        configure_connection(&stage_target)?;
        {
            let backup = Backup::new(&source, &mut stage_target)?;
            backup.run_to_completion(5, Duration::from_millis(100), None)?;
        }
        drop(stage_target);
        let staged_connection = connect(&stage_temp_path)?;
        let restored = verify_connection(&staged_connection, &self.project_id)?;
        drop(staged_connection);

        let response = json!({
            "restored": restored,
            "safety_snapshot": {
                "snapshot_path": safety_snapshot.path,
                "size_bytes": safety_snapshot.size_bytes,
                "sha256": safety_snapshot.sha256
            }
        });
        let stage_path = stage_temp_path
            .keep()
            .map_err(|error| StoreError::Io(error.error))?;
        let mut staged_database = connect(&stage_path)?;
        let staged_transaction =
            staged_database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        context.persist_in_transaction(&staged_transaction, &response)?;
        staged_transaction.commit()?;
        drop(staged_database);
        let (_, stage_sha256) = file_digest(&stage_path)?;

        let journal_path = write_maintenance_journal(
            &maintenance,
            &maintenance_key(context),
            &MaintenanceJournal::Restore(RestoreJournal {
                context: context.clone(),
                stage_path: stage_path.clone(),
                stage_sha256,
                safety_snapshot: safety_snapshot.clone(),
                response: response.clone(),
            }),
        )?;

        let stage_source = Connection::open(&stage_path)?;
        stage_source.busy_timeout(BUSY_TIMEOUT)?;
        {
            let backup = Backup::new(&stage_source, &mut target)?;
            backup.run_to_completion(5, Duration::from_millis(100), None)?;
        }
        let final_report = verify_connection(&target, &self.project_id)?;
        verify_persisted_api_response(&target, context, &response)?;
        drop(target);
        drop(stage_source);
        drop(source);
        fs::remove_file(&journal_path)?;
        fs::remove_file(&stage_path)?;

        Ok(RestoreReport {
            restored: final_report,
            safety_snapshot,
        })
    }

    pub fn verify(&self) -> Result<IntegrityReport, StoreError> {
        let connection = self.connection()?;
        let actual_raw = metadata_value(&connection, "project_id")?;
        let actual = ProjectId::new(actual_raw.clone())
            .map_err(|_| StoreError::InvalidMetadata("project_id".into()))?;
        if actual != self.project_id {
            return Err(StoreError::ProjectIdMismatch {
                expected: self.project_id.as_str().to_owned(),
                actual: actual_raw,
            });
        }
        validate_schema(&connection)?;

        let integrity_check: String =
            connection.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        if integrity_check != "ok" {
            return Err(StoreError::IntegrityCheckFailed(integrity_check));
        }

        let mut statement = connection.prepare("PRAGMA foreign_key_check")?;
        let rows = statement.query_map([], |_| Ok(()))?;
        let mut foreign_key_violations = 0;
        for row in rows {
            row?;
            foreign_key_violations += 1;
        }
        if foreign_key_violations != 0 {
            return Err(StoreError::ForeignKeyViolations(foreign_key_violations));
        }

        Ok(IntegrityReport {
            integrity_check,
            foreign_key_violations,
            schema_version: SCHEMA_VERSION,
        })
    }
}

fn maintenance_dir(todoing_dir: &Path) -> PathBuf {
    todoing_dir.join("maintenance")
}

fn maintenance_key(context: &ApiIdempotencyContext) -> String {
    let identity = format!(
        "{}|{}|{}|{}",
        context.project_id, context.actor_id, context.operation, context.request_id
    );
    hex::encode(Sha256::digest(identity.as_bytes()))
}

fn acquire_maintenance_lock(dir: &Path, key: &str) -> Result<File, StoreError> {
    fs::create_dir_all(dir)?;
    let lock_path = dir.join(format!("{key}.lock"));
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)?;
    file.lock()?;
    Ok(file)
}

fn write_maintenance_journal(
    dir: &Path,
    key: &str,
    journal: &MaintenanceJournal,
) -> Result<PathBuf, StoreError> {
    fs::create_dir_all(dir)?;
    let journal_path = dir.join(format!("{key}.json"));
    let mut temporary = NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut temporary, journal).map_err(|error| {
        StoreError::InvalidConfig(format!("Cannot serialize maintenance journal: {error}"))
    })?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(&journal_path)
        .map_err(|error| StoreError::Io(error.error))?;
    Ok(journal_path)
}

fn install_snapshot_stage(
    stage_path: &Path,
    destination_path: &Path,
    overwrite: bool,
    expected_sha256: &str,
) -> Result<(), StoreError> {
    if stage_path.is_file() {
        let (_, actual) = file_digest(stage_path)?;
        if !actual.eq_ignore_ascii_case(expected_sha256) {
            return Err(StoreError::IntegrityCheckFailed(
                "Snapshot maintenance stage checksum mismatch".into(),
            ));
        }
    } else if destination_path.is_file() {
        let (_, actual) = file_digest(destination_path)?;
        if actual.eq_ignore_ascii_case(expected_sha256) {
            return Ok(());
        }
        return Err(StoreError::InvalidMetadata(
            "Snapshot stage is missing and destination does not match the journal".into(),
        ));
    } else {
        return Err(StoreError::InvalidMetadata(
            "Snapshot maintenance stage and destination are both missing".into(),
        ));
    }

    if destination_path.is_file() {
        let (_, existing_hash) = file_digest(destination_path)?;
        if existing_hash.eq_ignore_ascii_case(expected_sha256) {
            return Ok(());
        }
        if !overwrite {
            return Err(StoreError::AlreadyExists(destination_path.to_path_buf()));
        }
    } else if destination_path.exists() {
        return Err(StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Snapshot destination is not a regular file",
        )));
    }

    let parent = destination_path.parent().ok_or_else(|| {
        StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Snapshot destination has no parent directory",
        ))
    })?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    let mut source = File::open(stage_path)?;
    std::io::copy(&mut source, &mut temporary)?;
    temporary.as_file().sync_all()?;
    if overwrite {
        temporary
            .persist(destination_path)
            .map_err(|error| StoreError::Io(error.error))?;
    } else {
        temporary
            .persist_noclobber(destination_path)
            .map_err(|error| {
                if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                    StoreError::AlreadyExists(destination_path.to_path_buf())
                } else {
                    StoreError::Io(error.error)
                }
            })?;
    }
    let (_, installed_hash) = file_digest(destination_path)?;
    if !installed_hash.eq_ignore_ascii_case(expected_sha256) {
        return Err(StoreError::IntegrityCheckFailed(
            "Installed snapshot checksum differs from its verified stage".into(),
        ));
    }
    Ok(())
}

fn read_cached_api_response(
    database_path: &Path,
    context: &ApiIdempotencyContext,
) -> Result<Option<Value>, StoreError> {
    let connection = connect(database_path)?;
    let existing: Option<(String, String, Option<String>)> = connection
        .query_row(
            "SELECT request_hash,state,response_json FROM api_requests
             WHERE project_id=?1 AND actor_id=?2 AND operation=?3 AND request_id=?4",
            params![
                context.project_id,
                context.actor_id,
                context.operation,
                context.request_id
            ],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    match existing {
        None => Ok(None),
        Some((hash, _, _)) if hash != context.request_hash => {
            Err(StoreError::ApiIdempotencyKeyReused)
        }
        Some((_, state, Some(json))) if state == "completed" => serde_json::from_str(&json)
            .map(Some)
            .map_err(|error| StoreError::InvalidMetadata(format!("stored API response: {error}"))),
        Some((_, state, _)) if state == "processing" => Err(StoreError::InvalidConfig(
            "A legacy processing claim blocks this maintenance request".into(),
        )),
        _ => Err(StoreError::InvalidMetadata(
            "Completed API request has no replayable response".into(),
        )),
    }
}

fn snapshot_report_from_response(response: &Value) -> Result<SnapshotReport, StoreError> {
    let path = response
        .get("snapshot_path")
        .and_then(Value::as_str)
        .ok_or_else(|| StoreError::InvalidMetadata("snapshot response path".into()))?;
    let size_bytes = response
        .get("size_bytes")
        .and_then(Value::as_u64)
        .ok_or_else(|| StoreError::InvalidMetadata("snapshot response size".into()))?;
    let sha256 = response
        .get("sha256")
        .and_then(Value::as_str)
        .ok_or_else(|| StoreError::InvalidMetadata("snapshot response checksum".into()))?;
    Ok(SnapshotReport {
        path: PathBuf::from(path),
        size_bytes,
        sha256: sha256.to_owned(),
    })
}

fn verify_persisted_api_response(
    connection: &Connection,
    context: &ApiIdempotencyContext,
    response: &Value,
) -> Result<(), StoreError> {
    let existing: Option<(String, String, Option<String>)> = connection
        .query_row(
            "SELECT request_hash,state,response_json FROM api_requests
             WHERE project_id=?1 AND actor_id=?2 AND operation=?3 AND request_id=?4",
            params![
                context.project_id,
                context.actor_id,
                context.operation,
                context.request_id
            ],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    match existing {
        Some((hash, state, Some(json)))
            if hash == context.request_hash
                && state == "completed"
                && serde_json::from_str::<Value>(&json).ok().as_ref() == Some(response) =>
        {
            Ok(())
        }
        Some((hash, _, _)) if hash != context.request_hash => {
            Err(StoreError::ApiIdempotencyKeyReused)
        }
        _ => Err(StoreError::InvalidMetadata(
            "Maintenance journal response is missing or differs from the completed API result"
                .into(),
        )),
    }
}

fn persist_journal_response(
    database_path: &Path,
    context: &ApiIdempotencyContext,
    response: &Value,
) -> Result<(), StoreError> {
    let mut connection = connect(database_path)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match context.persist_in_transaction(&transaction, response) {
        Ok(()) => {
            transaction.commit()?;
            Ok(())
        }
        Err(StoreError::ApiIdempotencyReplay) => {
            drop(transaction);
            let connection = connect(database_path)?;
            verify_persisted_api_response(&connection, context, response)
        }
        Err(error) => Err(error),
    }
}

fn restore_database_from_stage(
    stage_path: &Path,
    database_path: &Path,
    project_id: &ProjectId,
) -> Result<IntegrityReport, StoreError> {
    let source = Connection::open(stage_path)?;
    source.busy_timeout(BUSY_TIMEOUT)?;
    verify_connection(&source, project_id)?;
    let mut target = Connection::open(database_path)?;
    target.busy_timeout(BUSY_TIMEOUT)?;
    target.execute_batch("PRAGMA locking_mode = EXCLUSIVE;")?;
    {
        let backup = Backup::new(&source, &mut target)?;
        backup.run_to_completion(5, Duration::from_millis(100), None)?;
    }
    let report = verify_connection(&target, project_id)?;
    drop(target);
    drop(source);
    Ok(report)
}

fn rollback_database_from_safety(
    safety_path: &Path,
    database_path: &Path,
    project_id: &ProjectId,
) -> Result<(), StoreError> {
    let source = Connection::open(safety_path)?;
    source.busy_timeout(BUSY_TIMEOUT)?;
    verify_connection(&source, project_id)?;
    let mut target = Connection::open(database_path)?;
    target.busy_timeout(BUSY_TIMEOUT)?;
    target.execute_batch("PRAGMA locking_mode = EXCLUSIVE;")?;
    {
        let backup = Backup::new(&source, &mut target)?;
        backup.run_to_completion(5, Duration::from_millis(100), None)?;
    }
    verify_connection(&target, project_id)?;
    drop(target);
    drop(source);
    Ok(())
}

fn recover_maintenance_journals(
    todoing_dir: &Path,
    database_path: &Path,
    expected_project_id: Option<&ProjectId>,
) -> Result<(), StoreError> {
    let dir = maintenance_dir(todoing_dir);
    if !dir.is_dir() {
        return Ok(());
    }
    let journal_paths = fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect::<Vec<_>>();
    for journal_path in journal_paths {
        let initial: MaintenanceJournal = serde_json::from_slice(&fs::read(&journal_path)?)
            .map_err(|error| {
                StoreError::InvalidMetadata(format!("maintenance journal: {error}"))
            })?;
        let context = match &initial {
            MaintenanceJournal::Snapshot(journal) => &journal.context,
            MaintenanceJournal::Restore(journal) => &journal.context,
        };
        let key = maintenance_key(context);
        if journal_path.file_stem().and_then(|value| value.to_str()) != Some(key.as_str()) {
            return Err(StoreError::InvalidMetadata(
                "Maintenance journal identity does not match its file name".into(),
            ));
        }
        let _lock = acquire_maintenance_lock(&dir, &key)?;
        if !journal_path.is_file() {
            continue;
        }
        let journal: MaintenanceJournal = serde_json::from_slice(&fs::read(&journal_path)?)
            .map_err(|error| {
                StoreError::InvalidMetadata(format!("maintenance journal: {error}"))
            })?;
        let context = match &journal {
            MaintenanceJournal::Snapshot(journal) => &journal.context,
            MaintenanceJournal::Restore(journal) => &journal.context,
        };
        let project_id = ProjectId::new(context.project_id.clone())
            .map_err(|error| StoreError::InvalidMetadata(error.to_string()))?;
        if expected_project_id.is_some_and(|expected| expected != &project_id) {
            return Err(StoreError::ProjectIdMismatch {
                expected: expected_project_id.unwrap().as_str().to_owned(),
                actual: project_id.to_string(),
            });
        }
        match journal {
            MaintenanceJournal::Snapshot(journal) => {
                let stage_parent = journal
                    .stage_path
                    .parent()
                    .and_then(|path| path.canonicalize().ok());
                let destination_parent = journal
                    .destination_path
                    .parent()
                    .and_then(|path| path.canonicalize().ok());
                if stage_parent.is_none() || stage_parent != destination_parent {
                    return Err(StoreError::InvalidMetadata(
                        "Snapshot journal stage must be beside its destination".into(),
                    ));
                }
                if database_path.is_file() {
                    let active = connect(database_path)?;
                    verify_connection(&active, &project_id)?;
                } else {
                    return Err(StoreError::NotInitialized);
                }
                install_snapshot_stage(
                    &journal.stage_path,
                    &journal.destination_path,
                    journal.overwrite,
                    &journal.stage_sha256,
                )?;
                persist_journal_response(database_path, &journal.context, &journal.response)?;
                fs::remove_file(&journal_path)?;
                if journal.stage_path.exists() {
                    fs::remove_file(&journal.stage_path)?;
                }
            }
            MaintenanceJournal::Restore(journal) => {
                if journal.stage_path.parent() != Some(dir.as_path()) {
                    return Err(StoreError::InvalidMetadata(
                        "Restore journal stage is outside the maintenance directory".into(),
                    ));
                }
                let valid_stage = if journal.stage_path.is_file() {
                    match file_digest(&journal.stage_path) {
                        Ok((_, hash)) if hash.eq_ignore_ascii_case(&journal.stage_sha256) => {
                            match Connection::open(&journal.stage_path) {
                                Ok(stage) => {
                                    stage.busy_timeout(BUSY_TIMEOUT).is_ok()
                                        && verify_connection(&stage, &project_id).is_ok()
                                }
                                Err(_) => false,
                            }
                        }
                        _ => false,
                    }
                } else {
                    false
                };
                if valid_stage {
                    restore_database_from_stage(&journal.stage_path, database_path, &project_id)?;
                    let active = connect(database_path)?;
                    verify_persisted_api_response(&active, &journal.context, &journal.response)?;
                } else {
                    let (_, safety_hash) = file_digest(&journal.safety_snapshot.path)?;
                    if !safety_hash.eq_ignore_ascii_case(&journal.safety_snapshot.sha256) {
                        return Err(StoreError::IntegrityCheckFailed(
                            "Restore safety snapshot checksum mismatch".into(),
                        ));
                    }
                    rollback_database_from_safety(
                        &journal.safety_snapshot.path,
                        database_path,
                        &project_id,
                    )?;
                }
                fs::remove_file(&journal_path)?;
                if journal.stage_path.exists() {
                    fs::remove_file(&journal.stage_path)?;
                }
            }
        }
    }
    Ok(())
}

fn resolve_store_path(root: &Path, requested: &Path) -> Result<PathBuf, StoreError> {
    let path = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        root.join(requested)
    };
    Ok(path.canonicalize()?)
}

fn file_digest(path: &Path) -> Result<(u64, String), StoreError> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(StoreError::InvalidTask(
            "Snapshot path must identify a regular file".into(),
        ));
    }
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok((metadata.len(), hex::encode(digest.finalize())))
}

fn verify_connection(
    connection: &Connection,
    expected_project_id: &ProjectId,
) -> Result<IntegrityReport, StoreError> {
    let actual_raw = metadata_value(connection, "project_id")?;
    let actual = ProjectId::new(actual_raw.clone())
        .map_err(|_| StoreError::InvalidMetadata("project_id".into()))?;
    if &actual != expected_project_id {
        return Err(StoreError::ProjectIdMismatch {
            expected: expected_project_id.as_str().to_owned(),
            actual: actual_raw,
        });
    }
    validate_schema(connection)?;
    let integrity_check: String =
        connection.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity_check != "ok" {
        return Err(StoreError::IntegrityCheckFailed(integrity_check));
    }
    let mut statement = connection.prepare("PRAGMA foreign_key_check")?;
    let rows = statement.query_map([], |_| Ok(()))?;
    let mut foreign_key_violations = 0;
    for row in rows {
        row?;
        foreign_key_violations += 1;
    }
    if foreign_key_violations != 0 {
        return Err(StoreError::ForeignKeyViolations(foreign_key_violations));
    }
    Ok(IntegrityReport {
        integrity_check,
        foreign_key_violations,
        schema_version: SCHEMA_VERSION,
    })
}

fn connect(path: &Path) -> Result<Connection, StoreError> {
    let connection = Connection::open(path)?;
    configure_connection(&connection)?;
    Ok(connection)
}

fn set_journal_mode_delete(connection: &Connection) -> Result<(), StoreError> {
    let journal_mode: String =
        connection.query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("delete") {
        return Err(StoreError::InvalidMetadata("journal_mode".into()));
    }
    Ok(())
}

fn configure_connection(connection: &Connection) -> Result<(), StoreError> {
    connection.busy_timeout(BUSY_TIMEOUT)?;
    connection.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL;")?;

    let journal_mode: String = connection.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("delete") {
        return Err(StoreError::InvalidMetadata("journal_mode".into()));
    }

    let foreign_keys: i64 = connection.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
    if foreign_keys != 1 {
        return Err(StoreError::InvalidMetadata("foreign_keys".into()));
    }

    let synchronous: i64 = connection.query_row("PRAGMA synchronous", [], |row| row.get(0))?;
    if synchronous != 2 {
        return Err(StoreError::InvalidMetadata("synchronous".into()));
    }

    let busy_timeout: i64 = connection.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
    if busy_timeout != BUSY_TIMEOUT.as_millis() as i64 {
        return Err(StoreError::InvalidMetadata("busy_timeout".into()));
    }

    Ok(())
}

fn metadata_value(connection: &Connection, key: &str) -> Result<String, StoreError> {
    connection
        .query_row(
            "SELECT value FROM store_metadata WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| StoreError::MissingMetadata(key.to_owned()))
}

fn migrate_schema(
    connection: &mut Connection,
    todoing_dir: &Path,
    project_id: &ProjectId,
) -> Result<(), StoreError> {
    let version_raw = metadata_value(connection, "schema_version")?;
    let version = version_raw
        .parse::<u32>()
        .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
    if version > SCHEMA_VERSION {
        return Err(StoreError::UnsupportedSchemaVersion(version));
    }

    // The OS releases this lock automatically if the process exits unexpectedly.
    let _migration_lock = if version < SCHEMA_VERSION {
        let lock_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(todoing_dir.join("migration.lock"))?;
        lock_file.lock()?;
        Some(lock_file)
    } else {
        None
    };

    if version == 1 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 1, 2)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 1 {
            verify_migration_checksum(&transaction, 1)?;
            transaction.execute_batch(ARCHIVE_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '2' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (2, ?1, ?2)",
                params![
                    archive_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 2 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 2, 3)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 2 {
            verify_migration_checksum(&transaction, 2)?;
            transaction.execute_batch(EXTENSIONS_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '3' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (3, ?1, ?2)",
                params![
                    extensions_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 3 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 3, 4)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 3 {
            verify_migration_checksum(&transaction, 3)?;
            transaction.execute_batch(CALENDAR_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '4' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (4, ?1, ?2)",
                params![
                    calendar_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 4 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 4, 5)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 4 {
            let row4_checksum: String = transaction.query_row(
                "SELECT checksum FROM schema_migrations WHERE version = 4",
                [],
                |row| row.get(0),
            )?;
            if row4_checksum == LOCAL_GROUP_SCHEMA_V4_CHECKSUM {
                reconcile_legacy_group_store(&transaction)?;
            } else {
                verify_migration_checksum(&transaction, 4)?;
                transaction.execute_batch(EVENT_PARTICIPANTS_SCHEMA)?;
                transaction.execute(
                    "UPDATE store_metadata SET value = '5' WHERE key = 'schema_version'",
                    [],
                )?;
                transaction.execute(
                    "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (5, ?1, ?2)",
                    params![
                        event_participants_schema_checksum(),
                        Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                    ],
                )?;
            }
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 5 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 5, 6)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 5 {
            verify_migration_checksum(&transaction, 5)?;
            transaction.execute_batch(TASK_TIME_BLOCKING_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '6' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (6, ?1, ?2)",
                params![
                    task_time_blocking_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 6 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 6, 7)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 6 {
            verify_migration_checksum(&transaction, 6)?;
            transaction.execute_batch(RECURRENCE_MATERIALIZATION_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '7' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (7, ?1, ?2)",
                params![
                    recurrence_materialization_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 7 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 7, 8)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 7 {
            verify_migration_checksum(&transaction, 7)?;
            transaction.execute_batch(ALL_DAY_OCCURRENCE_DATES_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '8' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (8, ?1, ?2)",
                params![
                    all_day_occurrence_dates_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 8 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 8, 9)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 8 {
            verify_migration_checksum(&transaction, 8)?;
            transaction.execute_batch(ALL_DAY_OVERRIDE_VALIDATION_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '9' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (9, ?1, ?2)",
                params![
                    all_day_override_validation_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 9 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 9, 10)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 9 {
            verify_migration_checksum(&transaction, 9)?;
            transaction.execute_batch(RECURRENCE_SERIES_SEGMENTS_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '10' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (10, ?1, ?2)",
                params![
                    recurrence_series_segments_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 10 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 10, 11)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 10 {
            verify_migration_checksum(&transaction, 10)?;
            transaction.execute_batch(RECURRENCE_SERIES_SEGMENT_ACTIVATION_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '11' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (11, ?1, ?2)",
                params![
                    recurrence_series_segment_activation_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 11 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 11, 12)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 11 {
            verify_migration_checksum(&transaction, 11)?;
            transaction.execute_batch(SCHEDULER_CLAIMS_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '12' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (12, ?1, ?2)",
                params![
                    scheduler_claims_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 12 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 12, 13)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 12 {
            verify_migration_checksum(&transaction, 12)?;
            transaction.execute_batch(DELIVERY_RECIPIENT_SNAPSHOT_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '13' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (13, ?1, ?2)",
                params![
                    delivery_recipient_snapshot_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 13 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 13, 14)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 13 {
            verify_migration_checksum(&transaction, 13)?;
            transaction.execute_batch(RECOVERY_SUMMARIES_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '14' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (14, ?1, ?2)",
                params![
                    recovery_summaries_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 14 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 14, 15)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 14 {
            verify_migration_checksum(&transaction, 14)?;
            transaction.execute_batch(FALLBACK_DELIVERIES_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '15' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (15, ?1, ?2)",
                params![
                    fallback_deliveries_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 15 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 15, 16)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 15 {
            verify_migration_checksum(&transaction, 15)?;
            transaction.execute_batch(API_REQUEST_IDEMPOTENCY_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '16' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (16, ?1, ?2)",
                params![
                    api_request_idempotency_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 16 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 16, 17)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 16 {
            verify_migration_checksum(&transaction, 16)?;
            transaction.execute_batch(TASK_GROUPS_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '17' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (17, ?1, ?2)",
                params![
                    task_groups_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 17 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 17, 18)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 17 {
            verify_migration_checksum(&transaction, 17)?;
            transaction.execute_batch(API_REQUEST_OPERATION_SCOPE_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '18' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (18, ?1, ?2)",
                params![
                    api_request_operation_scope_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 18 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 18, 19)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let locked_version = metadata_value(&transaction, "schema_version")?
            .parse::<u32>()
            .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
        if locked_version == 18 {
            verify_migration_checksum(&transaction, 18)?;
            transaction.execute_batch(API_ATOMIC_CLAIM_CONTRACT_SCHEMA)?;
            transaction.execute(
                "UPDATE store_metadata SET value = '19' WHERE key = 'schema_version'",
                [],
            )?;
            transaction.execute(
                "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (19, ?1, ?2)",
                params![
                    api_atomic_claim_contract_schema_checksum(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                ],
            )?;
        } else if locked_version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchemaVersion(locked_version));
        }
        transaction.commit()?;
    }

    if version <= 19 {
        create_pre_upgrade_snapshot(connection, todoing_dir, project_id, 19, 20)?;
        // The deliveries rebuild drops and recreates the table while
        // delivery_attempts still references it by name. SQLite ignores
        // foreign_keys toggles inside a transaction, so the pragma is applied
        // around the exclusive transaction.
        connection.execute_batch("PRAGMA foreign_keys = OFF;")?;
        let result = (|| -> Result<(), StoreError> {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
            let locked_version = metadata_value(&transaction, "schema_version")?
                .parse::<u32>()
                .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
            if locked_version == 19 {
                verify_migration_checksum(&transaction, 19)?;
                transaction.execute_batch(DELIVERY_LIFECYCLE_SCHEMA)?;
                transaction.execute(
                    "UPDATE store_metadata SET value = '20' WHERE key = 'schema_version'",
                    [],
                )?;
                transaction.execute(
                    "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (20, ?1, ?2)",
                    params![
                        delivery_lifecycle_schema_checksum(),
                        Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
                    ],
                )?;
            } else if locked_version > SCHEMA_VERSION {
                return Err(StoreError::UnsupportedSchemaVersion(locked_version));
            }
            transaction.commit()?;
            Ok(())
        })();
        connection.execute_batch("PRAGMA foreign_keys = ON;")?;
        result?;
    }

    validate_schema(connection)
}

/// Brings a legacy local-line store (schema version 4 whose row 4 carries the
/// checksum of the old `0004_task_groups.sql`) up to version 17 inside the
/// caller's exclusive transaction: row 4 is replaced by the calendar checksum,
/// migrations 5-16 are applied in order, and the idempotent group schema
/// (0017) is recorded without touching the already existing group tables.
fn reconcile_legacy_group_store(transaction: &Connection) -> Result<(), StoreError> {
    transaction.execute_batch(CALENDAR_SCHEMA)?;
    transaction.execute(
        "UPDATE schema_migrations SET checksum = ?1 WHERE version = 4",
        params![calendar_schema_checksum()],
    )?;
    let created_at = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
    let steps: [(&str, u32, String); 12] = [
        (
            EVENT_PARTICIPANTS_SCHEMA,
            5,
            event_participants_schema_checksum(),
        ),
        (
            TASK_TIME_BLOCKING_SCHEMA,
            6,
            task_time_blocking_schema_checksum(),
        ),
        (
            RECURRENCE_MATERIALIZATION_SCHEMA,
            7,
            recurrence_materialization_schema_checksum(),
        ),
        (
            ALL_DAY_OCCURRENCE_DATES_SCHEMA,
            8,
            all_day_occurrence_dates_schema_checksum(),
        ),
        (
            ALL_DAY_OVERRIDE_VALIDATION_SCHEMA,
            9,
            all_day_override_validation_schema_checksum(),
        ),
        (
            RECURRENCE_SERIES_SEGMENTS_SCHEMA,
            10,
            recurrence_series_segments_schema_checksum(),
        ),
        (
            RECURRENCE_SERIES_SEGMENT_ACTIVATION_SCHEMA,
            11,
            recurrence_series_segment_activation_schema_checksum(),
        ),
        (
            SCHEDULER_CLAIMS_SCHEMA,
            12,
            scheduler_claims_schema_checksum(),
        ),
        (
            DELIVERY_RECIPIENT_SNAPSHOT_SCHEMA,
            13,
            delivery_recipient_snapshot_schema_checksum(),
        ),
        (
            RECOVERY_SUMMARIES_SCHEMA,
            14,
            recovery_summaries_schema_checksum(),
        ),
        (
            FALLBACK_DELIVERIES_SCHEMA,
            15,
            fallback_deliveries_schema_checksum(),
        ),
        (
            API_REQUEST_IDEMPOTENCY_SCHEMA,
            16,
            api_request_idempotency_schema_checksum(),
        ),
    ];
    for (schema, version, checksum) in steps {
        transaction.execute_batch(schema)?;
        transaction.execute(
            "UPDATE store_metadata SET value = ?1 WHERE key = 'schema_version'",
            params![version.to_string()],
        )?;
        transaction.execute(
            "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (?1, ?2, ?3)",
            params![version, checksum, created_at],
        )?;
    }
    transaction.execute_batch(TASK_GROUPS_SCHEMA)?;
    transaction.execute(
        "UPDATE store_metadata SET value = '17' WHERE key = 'schema_version'",
        [],
    )?;
    transaction.execute(
        "INSERT INTO schema_migrations(version, checksum, applied_at) VALUES (17, ?1, ?2)",
        params![task_groups_schema_checksum(), created_at],
    )?;
    Ok(())
}

fn create_pre_upgrade_snapshot(
    connection: &mut Connection,
    todoing_dir: &Path,
    project_id: &ProjectId,
    from_version: u32,
    to_version: u32,
) -> Result<(), StoreError> {
    // A store that already reached `to_version` (e.g. a reconciled legacy v4
    // group store that jumped straight to 17) needs no pre-upgrade snapshot.
    let current_version = metadata_value(connection, "schema_version")?
        .parse::<u32>()
        .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
    if current_version >= to_version {
        return Ok(());
    }

    let backup_dir = todoing_dir.join("backups");
    fs::create_dir_all(&backup_dir)?;

    // Hold a SQLite write reservation while the Online Backup API copies the database.
    let migration_guard = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let source = Connection::open(todoing_dir.join("todoing.db"))?;
    configure_connection(&source)?;

    let temporary = NamedTempFile::new_in(&backup_dir)?;
    let temporary_path = temporary.into_temp_path();
    let mut target = Connection::open(&temporary_path)?;
    configure_connection(&target)?;
    {
        let backup = Backup::new(&source, &mut target)?;
        backup.run_to_completion(5, Duration::from_millis(100), None)?;
    }
    drop(target);
    drop(source);

    let snapshot = Connection::open(&temporary_path)?;
    snapshot.busy_timeout(BUSY_TIMEOUT)?;
    verify_pre_upgrade_snapshot(&snapshot, project_id, from_version)?;
    drop(snapshot);

    let (size_bytes, sha256) = file_digest(&temporary_path)?;
    OpenOptions::new()
        .write(true)
        .open(&temporary_path)?
        .sync_all()?;

    let created_at = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
    let stamp = Utc::now().format("%Y%m%dT%H%M%S%.6fZ");
    let file_name = format!(
        "pre-upgrade-v{from_version}-to-v{to_version}-{stamp}-{}.db",
        std::process::id()
    );
    let snapshot_path = backup_dir.join(&file_name);
    persist_backup_file(temporary_path, &snapshot_path)?;
    sync_directory(&backup_dir)?;

    let manifest = serde_json::json!({
        "from_schema_version": from_version,
        "to_schema_version": to_version,
        "created_at": created_at,
        "application_version": env!("CARGO_PKG_VERSION"),
        "snapshot_file": file_name,
        "size_bytes": size_bytes,
        "sha256": sha256,
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| StoreError::InvalidMetadata(format!("backup_manifest: {error}")))?;
    let manifest_temp = NamedTempFile::new_in(&backup_dir)?;
    let manifest_temp_path = manifest_temp.into_temp_path();
    {
        let mut manifest_file = File::create(&manifest_temp_path)?;
        manifest_file.write_all(&manifest_bytes)?;
        manifest_file.sync_all()?;
    }
    let manifest_path = backup_dir.join(format!("{file_name}.manifest.json"));
    persist_backup_file(manifest_temp_path, &manifest_path)?;
    sync_directory(&backup_dir)?;

    // A snapshot without a durable manifest does not satisfy the backup gate.
    migration_guard.commit()?;
    Ok(())
}

fn verify_pre_upgrade_snapshot(
    connection: &Connection,
    project_id: &ProjectId,
    expected_version: u32,
) -> Result<(), StoreError> {
    let actual_project_id = metadata_value(connection, "project_id")?;
    if actual_project_id != project_id.as_str() {
        return Err(StoreError::ProjectIdMismatch {
            expected: project_id.as_str().to_owned(),
            actual: actual_project_id,
        });
    }

    let version = metadata_value(connection, "schema_version")?
        .parse::<u32>()
        .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
    if version != expected_version {
        return Err(StoreError::UnsupportedSchemaVersion(version));
    }

    let integrity: String = connection.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        return Err(StoreError::IntegrityCheckFailed(integrity));
    }

    let mut statement = connection.prepare("PRAGMA foreign_key_check")?;
    let rows = statement.query_map([], |_| Ok(()))?;
    let mut violations = 0;
    for row in rows {
        row?;
        violations += 1;
    }
    if violations != 0 {
        return Err(StoreError::ForeignKeyViolations(violations));
    }

    verify_migration_checksum(connection, 1)?;
    if expected_version >= 2 {
        verify_migration_checksum(connection, 2)?;
    }
    if expected_version >= 3 {
        verify_migration_checksum(connection, 3)?;
    }
    if expected_version >= 4 {
        // A v4 store is either the normal calendar schema or the legacy local
        // group schema (row 4 carries the group checksum and is reconciled on
        // the next open). Both are valid pre-upgrade sources.
        let row4: String = connection
            .query_row(
                "SELECT checksum FROM schema_migrations WHERE version = 4",
                [],
                |row| row.get(0),
            )
            .unwrap_or_default();
        if row4 != calendar_schema_checksum()
            && row4 != migration_checksum_legacy_crlf(CALENDAR_SCHEMA)
            && row4 != LOCAL_GROUP_SCHEMA_V4_CHECKSUM
        {
            return Err(StoreError::MigrationChecksumMismatch { version: 4 });
        }
    }
    if expected_version >= 5 {
        verify_migration_checksum(connection, 5)?;
    }
    Ok(())
}

fn persist_backup_file(temporary_path: TempPath, destination: &Path) -> Result<(), StoreError> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;

        const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
        #[link(name = "Kernel32")]
        unsafe extern "system" {
            fn MoveFileExW(
                existing_file_name: *const u16,
                new_file_name: *const u16,
                flags: u32,
            ) -> i32;
        }

        let source_path = temporary_path.to_path_buf();
        let source: Vec<u16> = source_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let target: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // Same-volume MoveFileEx is atomic; WRITE_THROUGH makes the move durable
        // before returning. Omitting REPLACE_EXISTING preserves no-overwrite semantics.
        let moved =
            unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), MOVEFILE_WRITE_THROUGH) };
        if moved == 0 {
            return Err(StoreError::Io(std::io::Error::last_os_error()));
        }
        drop(temporary_path);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        temporary_path
            .persist_noclobber(destination)
            .map(|_| ())
            .map_err(|error| {
                if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                    StoreError::AlreadyExists(destination.to_path_buf())
                } else {
                    StoreError::Io(error.error)
                }
            })
    }
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), StoreError> {
    File::open(path)?.sync_all()?;
    Ok(())
}

#[cfg(windows)]
fn sync_directory(_path: &Path) -> Result<(), StoreError> {
    // Windows directory handles cannot be flushed through std::fs::File.
    // The same-volume MoveFileExW calls above use MOVEFILE_WRITE_THROUGH.
    Ok(())
}

/// Migration checksums are SHA-256 over the migration content with line
/// endings normalized to LF. Checkouts with `core.autocrlf=true` would
/// otherwise hand CRLF bytes to `include_str!` and hash the same migration
/// differently depending on the checkout state.
fn normalize_migration_sql(sql: &str) -> String {
    sql.replace("\r\n", "\n")
}

pub(super) fn migration_checksum(sql: &str) -> String {
    hex::encode(Sha256::digest(normalize_migration_sql(sql).as_bytes()))
}

/// Stale line-ending form accepted during verification: stores written before
/// normalization hashed the raw working-tree bytes (CRLF on Windows).
pub(super) fn migration_checksum_legacy_crlf(sql: &str) -> String {
    hex::encode(Sha256::digest(
        normalize_migration_sql(sql)
            .replace('\n', "\r\n")
            .as_bytes(),
    ))
}

fn migration_sql(version: u32) -> &'static str {
    match version {
        1 => INITIAL_SCHEMA,
        2 => ARCHIVE_SCHEMA,
        3 => EXTENSIONS_SCHEMA,
        4 => CALENDAR_SCHEMA,
        5 => EVENT_PARTICIPANTS_SCHEMA,
        6 => TASK_TIME_BLOCKING_SCHEMA,
        7 => RECURRENCE_MATERIALIZATION_SCHEMA,
        8 => ALL_DAY_OCCURRENCE_DATES_SCHEMA,
        9 => ALL_DAY_OVERRIDE_VALIDATION_SCHEMA,
        10 => RECURRENCE_SERIES_SEGMENTS_SCHEMA,
        11 => RECURRENCE_SERIES_SEGMENT_ACTIVATION_SCHEMA,
        12 => SCHEDULER_CLAIMS_SCHEMA,
        13 => DELIVERY_RECIPIENT_SNAPSHOT_SCHEMA,
        14 => RECOVERY_SUMMARIES_SCHEMA,
        15 => FALLBACK_DELIVERIES_SCHEMA,
        16 => API_REQUEST_IDEMPOTENCY_SCHEMA,
        17 => TASK_GROUPS_SCHEMA,
        18 => API_REQUEST_OPERATION_SCOPE_SCHEMA,
        19 => API_ATOMIC_CLAIM_CONTRACT_SCHEMA,
        20 => DELIVERY_LIFECYCLE_SCHEMA,
        other => unreachable!("migration {other} has no registered SQL"),
    }
}

fn verify_migration_checksum(connection: &Connection, version: u32) -> Result<(), StoreError> {
    let checksum: Option<String> = connection
        .query_row(
            "SELECT checksum FROM schema_migrations WHERE version = ?1",
            params![version],
            |row| row.get(0),
        )
        .optional()?;
    let sql = migration_sql(version);
    let accepted = checksum.as_deref() == Some(migration_checksum(sql).as_str())
        || checksum.as_deref() == Some(migration_checksum_legacy_crlf(sql).as_str());
    if !accepted {
        return Err(StoreError::MigrationChecksumMismatch { version });
    }
    Ok(())
}

fn validate_schema(connection: &Connection) -> Result<(), StoreError> {
    for (object_type, object_name) in REQUIRED_SCHEMA_OBJECTS {
        let exists: i64 = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = ?1 AND name = ?2)",
            params![*object_type, *object_name],
            |row| row.get(0),
        )?;
        if exists != 1 {
            return Err(StoreError::InvalidMetadata(format!(
                "schema object {object_type}:{object_name}"
            )));
        }
    }

    let version_raw = metadata_value(connection, "schema_version")?;
    let version = version_raw
        .parse::<u32>()
        .map_err(|_| StoreError::InvalidMetadata("schema_version".into()))?;
    if version != SCHEMA_VERSION {
        return Err(StoreError::UnsupportedSchemaVersion(version));
    }
    verify_migration_checksum(connection, 1)?;
    verify_migration_checksum(connection, 2)?;
    verify_migration_checksum(connection, 3)?;
    verify_migration_checksum(connection, 4)?;
    verify_migration_checksum(connection, 5)?;
    verify_migration_checksum(connection, 6)?;
    verify_migration_checksum(connection, 7)?;
    verify_migration_checksum(connection, 8)?;
    verify_migration_checksum(connection, 9)?;
    verify_migration_checksum(connection, 10)?;
    verify_migration_checksum(connection, 11)?;
    verify_migration_checksum(connection, 12)?;
    verify_migration_checksum(connection, 13)?;
    verify_migration_checksum(connection, 14)?;
    verify_migration_checksum(connection, 15)?;
    verify_migration_checksum(connection, 16)?;
    verify_migration_checksum(connection, 17)?;
    verify_migration_checksum(connection, 18)?;
    verify_migration_checksum(connection, 19)?;
    verify_migration_checksum(connection, 20)?;

    let atomic_mode_column: i64 = connection.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('api_requests') WHERE name='transaction_mode'",
        [],
        |row| row.get(0),
    )?;
    if atomic_mode_column != 1 {
        return Err(StoreError::InvalidMetadata(
            "api_requests.transaction_mode".into(),
        ));
    }
    Ok(())
}

fn initial_schema_checksum() -> String {
    migration_checksum(INITIAL_SCHEMA)
}

fn archive_schema_checksum() -> String {
    migration_checksum(ARCHIVE_SCHEMA)
}

fn extensions_schema_checksum() -> String {
    migration_checksum(EXTENSIONS_SCHEMA)
}

fn task_groups_schema_checksum() -> String {
    migration_checksum(TASK_GROUPS_SCHEMA)
}

fn calendar_schema_checksum() -> String {
    migration_checksum(CALENDAR_SCHEMA)
}

fn event_participants_schema_checksum() -> String {
    migration_checksum(EVENT_PARTICIPANTS_SCHEMA)
}

fn task_time_blocking_schema_checksum() -> String {
    migration_checksum(TASK_TIME_BLOCKING_SCHEMA)
}

fn recurrence_materialization_schema_checksum() -> String {
    migration_checksum(RECURRENCE_MATERIALIZATION_SCHEMA)
}

fn all_day_occurrence_dates_schema_checksum() -> String {
    migration_checksum(ALL_DAY_OCCURRENCE_DATES_SCHEMA)
}

fn all_day_override_validation_schema_checksum() -> String {
    migration_checksum(ALL_DAY_OVERRIDE_VALIDATION_SCHEMA)
}

fn recurrence_series_segments_schema_checksum() -> String {
    migration_checksum(RECURRENCE_SERIES_SEGMENTS_SCHEMA)
}

fn recurrence_series_segment_activation_schema_checksum() -> String {
    migration_checksum(RECURRENCE_SERIES_SEGMENT_ACTIVATION_SCHEMA)
}

fn scheduler_claims_schema_checksum() -> String {
    migration_checksum(SCHEDULER_CLAIMS_SCHEMA)
}

fn delivery_recipient_snapshot_schema_checksum() -> String {
    migration_checksum(DELIVERY_RECIPIENT_SNAPSHOT_SCHEMA)
}

fn recovery_summaries_schema_checksum() -> String {
    migration_checksum(RECOVERY_SUMMARIES_SCHEMA)
}

fn fallback_deliveries_schema_checksum() -> String {
    migration_checksum(FALLBACK_DELIVERIES_SCHEMA)
}

fn api_request_idempotency_schema_checksum() -> String {
    migration_checksum(API_REQUEST_IDEMPOTENCY_SCHEMA)
}

fn api_request_operation_scope_schema_checksum() -> String {
    migration_checksum(API_REQUEST_OPERATION_SCOPE_SCHEMA)
}

fn api_atomic_claim_contract_schema_checksum() -> String {
    migration_checksum(API_ATOMIC_CLAIM_CONTRACT_SCHEMA)
}

fn delivery_lifecycle_schema_checksum() -> String {
    migration_checksum(DELIVERY_LIFECYCLE_SCHEMA)
}

#[cfg(test)]
mod maintenance_recovery_tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    fn context(operation: &str, request_id: &str) -> ApiIdempotencyContext {
        ApiIdempotencyContext {
            project_id: "maintenance-recovery-test".into(),
            actor_id: "test:maintenance-recovery".into(),
            operation: operation.into(),
            request_id: request_id.into(),
            request_hash: "a".repeat(64),
            started_at: Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true),
        }
    }

    #[test]
    fn snapshot_journal_recovers_install_and_replay_after_interruption() {
        let root = tempdir().unwrap();
        let project_id = ProjectId::new("maintenance-recovery-test").unwrap();
        let store = Store::initialize(root.path(), project_id.clone()).unwrap();
        let context = context("store.snapshot", "00000000-0000-4000-8000-000000000901");
        let stage_path = root.path().join("snapshot.stage");
        let destination_path = root.path().join("recovered-snapshot.db");
        fs::copy(&store.database_path, &stage_path).unwrap();
        let (_, stage_sha256) = file_digest(&stage_path).unwrap();
        let response = json!({
            "snapshot_path": destination_path,
            "size_bytes": fs::metadata(&stage_path).unwrap().len(),
            "sha256": stage_sha256
        });
        let journal_path = write_maintenance_journal(
            &maintenance_dir(&store.todoing_dir),
            &maintenance_key(&context),
            &MaintenanceJournal::Snapshot(SnapshotJournal {
                context: context.clone(),
                stage_path: stage_path.clone(),
                destination_path: destination_path.clone(),
                overwrite: false,
                stage_sha256,
                response: response.clone(),
            }),
        )
        .unwrap();

        // Simulate process termination after the durable journal is written but
        // before the snapshot is installed or its idempotent response is stored.
        recover_maintenance_journals(&store.todoing_dir, &store.database_path, Some(&project_id))
            .unwrap();

        assert!(destination_path.is_file());
        assert!(!stage_path.exists());
        assert!(!journal_path.exists());
        assert_eq!(
            read_cached_api_response(&store.database_path, &context).unwrap(),
            Some(response)
        );
        // Recovery is safe to invoke again after a restart.
        recover_maintenance_journals(&store.todoing_dir, &store.database_path, Some(&project_id))
            .unwrap();
    }

    #[test]
    fn restore_journal_recovers_staged_database_and_replay_after_interruption() {
        let root = tempdir().unwrap();
        let project_id = ProjectId::new("maintenance-recovery-test").unwrap();
        let store = Store::initialize(root.path(), project_id.clone()).unwrap();
        let context = context(
            "store.snapshot.restore",
            "00000000-0000-4000-8000-000000000902",
        );
        let maintenance = maintenance_dir(&store.todoing_dir);
        fs::create_dir_all(&maintenance).unwrap();
        let stage_path = maintenance.join("restore.stage");
        fs::copy(&store.database_path, &stage_path).unwrap();

        let mut staged = connect(&stage_path).unwrap();
        let restored = verify_connection(&staged, &project_id).unwrap();
        let response = json!({
            "restored": restored,
            "safety_snapshot": {
                "snapshot_path": root.path().join("safety.db"),
                "size_bytes": 0,
                "sha256": "0".repeat(64)
            }
        });
        let transaction = staged
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        context
            .persist_in_transaction(&transaction, &response)
            .unwrap();
        transaction.commit().unwrap();
        drop(staged);

        let safety_path = root.path().join("safety.db");
        fs::copy(&store.database_path, &safety_path).unwrap();
        let (safety_size_bytes, safety_sha256) = file_digest(&safety_path).unwrap();
        let response = json!({
            "restored": restored,
            "safety_snapshot": {
                "snapshot_path": safety_path,
                "size_bytes": safety_size_bytes,
                "sha256": safety_sha256
            }
        });
        // The exact response must match the response committed into the staged DB.
        let mut staged = connect(&stage_path).unwrap();
        let transaction = staged
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        transaction
            .execute(
                "UPDATE api_requests SET response_json=?1
             WHERE project_id=?2 AND actor_id=?3 AND operation=?4 AND request_id=?5",
                params![
                    serde_json::to_string(&response).unwrap(),
                    context.project_id,
                    context.actor_id,
                    context.operation,
                    context.request_id
                ],
            )
            .unwrap();
        transaction.commit().unwrap();
        drop(staged);

        let (_, stage_sha256) = file_digest(&stage_path).unwrap();
        let journal_path = write_maintenance_journal(
            &maintenance,
            &maintenance_key(&context),
            &MaintenanceJournal::Restore(RestoreJournal {
                context: context.clone(),
                stage_path: stage_path.clone(),
                stage_sha256,
                safety_snapshot: SnapshotReport {
                    path: safety_path,
                    size_bytes: safety_size_bytes,
                    sha256: safety_sha256,
                },
                response: response.clone(),
            }),
        )
        .unwrap();

        // Simulate termination after the staged DB and journal are durable but
        // before the staged DB replaces the active database.
        recover_maintenance_journals(&store.todoing_dir, &store.database_path, Some(&project_id))
            .unwrap();

        assert!(!stage_path.exists());
        assert!(!journal_path.exists());
        let active = connect(&store.database_path).unwrap();
        verify_persisted_api_response(&active, &context, &response).unwrap();
        assert_eq!(
            read_cached_api_response(&store.database_path, &context).unwrap(),
            Some(response)
        );
    }
}
