use super::lock::{
    Clock, LockCredential, LockGrant, LockStatus, SystemClock, TaskLockService, check_lock_access,
    is_task_locked,
};
use super::{Store, StoreError};
use crate::config::ProjectConfig;
use crate::domain::{ActorContext, ActorId, StatusId, TaskId, TaskOutcome};
use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub title: String,
    pub status_id: StatusId,
    pub outcome: Option<TaskOutcome>,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    pub archived_at: Option<String>,
    pub archived_by: Option<ActorId>,
    pub labels: Vec<String>,
    pub commit_refs: Vec<String>,
    pub dependencies: Vec<TaskId>,
    /// Group membership derived at read time from `task_group_members`; never
    /// stored on the task row and absent from `TaskSnapshot`.
    pub group_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApiIdempotencyContext {
    pub project_id: String,
    pub actor_id: String,
    pub operation: String,
    pub request_id: String,
    pub request_hash: String,
    pub started_at: String,
}

impl ApiIdempotencyContext {
    pub fn persist_in_transaction(
        &self,
        transaction: &Transaction<'_>,
        response: &Value,
    ) -> Result<(), StoreError> {
        let response_json = serde_json::to_string(response).map_err(|error| {
            StoreError::InvalidConfig(format!("Cannot serialize API response: {error}"))
        })?;
        let completed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
        let existing: Option<(String, String, String)> = transaction
            .query_row(
                "SELECT request_hash,state,transaction_mode FROM api_requests
                 WHERE project_id=?1 AND actor_id=?2 AND operation=?3 AND request_id=?4",
                params![
                    self.project_id,
                    self.actor_id,
                    self.operation,
                    self.request_id
                ],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        match existing {
            Some((stored_hash, _, _)) if stored_hash != self.request_hash => {
                return Err(StoreError::ApiIdempotencyKeyReused);
            }
            Some((_, state, _)) if state == "completed" => {
                return Err(StoreError::ApiIdempotencyReplay);
            }
            Some((_, _, mode)) if mode != "atomic_v1" => {
                return Err(StoreError::InvalidConfig(
                    "A legacy API request claim cannot be completed atomically".into(),
                ));
            }
            Some(_) => {
                let changed = transaction.execute(
                    "UPDATE api_requests
                     SET state='completed',response_json=?1,completed_at=?2
                     WHERE project_id=?3 AND actor_id=?4 AND operation=?5
                       AND request_id=?6 AND state='processing' AND transaction_mode='atomic_v1'",
                    params![
                        response_json,
                        completed_at,
                        self.project_id,
                        self.actor_id,
                        self.operation,
                        self.request_id
                    ],
                )?;
                if changed != 1 {
                    return Err(StoreError::ApiIdempotencyReplay);
                }
            }
            None => {
                transaction.execute(
                    "INSERT INTO api_requests(
                        project_id,actor_id,operation,request_id,request_hash,state,
                        response_json,started_at,completed_at,transaction_mode
                     ) VALUES (?1,?2,?3,?4,?5,'completed',?6,?7,?8,'atomic_v1')",
                    params![
                        self.project_id,
                        self.actor_id,
                        self.operation,
                        self.request_id,
                        self.request_hash,
                        response_json,
                        self.started_at,
                        completed_at
                    ],
                )?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewTask {
    pub title: String,
    pub status_id: StatusId,
    pub outcome: Option<TaskOutcome>,
    pub body: String,
    pub labels: Vec<String>,
    pub commit_refs: Vec<String>,
    /// Cancellation reason, required when the target status maps to the
    /// cancelled outcome under the configured policy.
    pub cancel_reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryOutcome {
    Succeeded,
    Rejected,
}

impl HistoryOutcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Rejected => "rejected",
        }
    }

    fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "succeeded" => Ok(Self::Succeeded),
            "rejected" => Ok(Self::Rejected),
            other => Err(StoreError::InvalidTask(format!(
                "Unknown operation history outcome '{other}'"
            ))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskVersion {
    pub version_id: i64,
    pub task_id: TaskId,
    pub version_no: i64,
    pub snapshot_json: String,
    pub created_at: String,
    pub actor_id: ActorId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub event_id: i64,
    pub task_id: Option<TaskId>,
    pub actor_id: ActorId,
    pub occurred_at: String,
    pub operation: String,
    pub previous_json: Option<String>,
    pub requested_json: Option<String>,
    pub outcome: HistoryOutcome,
    pub error_code: Option<String>,
    pub details_json: Option<String>,
    pub config_revision: Option<String>,
    pub fencing_generation: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskArchiveResult {
    pub task: Task,
    pub no_op: bool,
}

/// How a status change was requested; every entry point resolves through
/// `apply_status_change` to the single `task.status.set` operation (D1).
#[derive(Clone, Debug)]
enum StatusIntent {
    Explicit(StatusId),
    Synonym(TaskOutcome),
    Reopen { target: Option<StatusId> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyState {
    pub task_id: TaskId,
    pub status_id: Option<StatusId>,
    pub outcome: Option<TaskOutcome>,
    pub archived: Option<bool>,
    pub locked: bool,
    /// True only when the dependency's outcome is `completed`; a cancelled
    /// dependency is terminal but never satisfied.
    pub satisfied: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskBaseline {
    pub task_id: TaskId,
    pub version_id: i64,
    pub version_no: i64,
    pub approved_at: String,
    pub approved_by: ActorId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskFieldChange {
    pub field: String,
    pub before: Value,
    pub after: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskVersionDiff {
    pub task_id: TaskId,
    pub from_version: i64,
    pub to_version: i64,
    pub changes: Vec<TaskFieldChange>,
}

#[derive(Clone, Debug)]
pub struct TaskRepository {
    store: Store,
    config: ProjectConfig,
    lock_credential: Option<LockCredential>,
    local_owner_id: Option<String>,
    api_idempotency: Option<ApiIdempotencyContext>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TaskSnapshot {
    task_id: TaskId,
    title: String,
    status_id: StatusId,
    outcome: Option<TaskOutcome>,
    body: String,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    archived_at: Option<String>,
    #[serde(default)]
    archived_by: Option<ActorId>,
    labels: Vec<String>,
    commit_refs: Vec<String>,
    dependencies: Vec<TaskId>,
    #[serde(default)]
    revision_count: i64,
    #[serde(default)]
    final_commit_sha: Option<String>,
    #[serde(default)]
    external_references: Vec<Value>,
    #[serde(default)]
    reviews: Vec<Value>,
}

impl TaskRepository {
    pub fn new(store: Store, config: ProjectConfig) -> Result<Self, StoreError> {
        config
            .validate()
            .map_err(|error| StoreError::InvalidConfig(error.to_string()))?;
        Ok(Self {
            store,
            config,
            lock_credential: None,
            local_owner_id: None,
            api_idempotency: None,
        })
    }

    pub fn open(
        root: impl AsRef<Path>,
        expected_project_id: Option<&crate::domain::ProjectId>,
        config: ProjectConfig,
    ) -> Result<Self, StoreError> {
        Self::new(Store::open(root, expected_project_id)?, config)
    }

    pub fn config(&self) -> &ProjectConfig {
        &self.config
    }

    pub fn with_lock_grant(&self, grant: &LockGrant) -> Self {
        let mut repository = self.clone();
        repository.lock_credential = Some(LockCredential::from(grant));
        repository
    }

    /// Records the deterministic owner identity of the local client so that a
    /// lock held by this same client without a credential is reported as a
    /// missing credential instead of a foreign lock.
    pub fn with_local_owner_id(mut self, owner_id: impl Into<String>) -> Self {
        self.local_owner_id = Some(owner_id.into());
        self
    }

    pub fn with_api_idempotency(&self, context: ApiIdempotencyContext) -> Self {
        let mut repository = self.clone();
        repository.api_idempotency = Some(context);
        repository
    }

    pub fn task_value_in_transaction(
        &self,
        transaction: &Transaction<'_>,
        task: &Task,
    ) -> Result<Value, StoreError> {
        api_task_value(transaction, task)
    }

    fn persist_api_response(
        &self,
        transaction: &Transaction<'_>,
        response: &Value,
    ) -> Result<(), StoreError> {
        if let Some(context) = &self.api_idempotency {
            context.persist_in_transaction(transaction, response)?;
        }
        Ok(())
    }

    pub fn lock_service(&self) -> Result<TaskLockService, StoreError> {
        let service = TaskLockService::new(self.store.clone(), self.config.clone())?;
        Ok(match &self.api_idempotency {
            Some(context) => service.with_api_idempotency(context.clone()),
            None => service,
        })
    }

    /// Read-only lock snapshot for task reads; `is_me` is filled from the
    /// recorded local owner identity.
    pub fn lock_status(&self, task_id: TaskId) -> Result<Option<LockStatus>, StoreError> {
        self.lock_service()?
            .status(task_id, self.local_owner_id.as_deref())
    }

    fn check_lock(
        &self,
        connection: &Connection,
        task_id: TaskId,
    ) -> Result<Option<i64>, StoreError> {
        check_lock_access(
            connection,
            task_id,
            self.lock_credential.as_ref(),
            self.local_owner_id.as_deref(),
            SystemClock.now_millis(),
        )
    }

    pub fn create(&self, mut new_task: NewTask, actor: &ActorContext) -> Result<Task, StoreError> {
        if let Err(error) =
            validate_task_input(&new_task.title, &new_task.labels, &new_task.commit_refs)
        {
            return self.reject_operation(
                None,
                actor,
                "task.create",
                "invalid_request",
                serde_json::to_string(&new_task).ok(),
                error,
            );
        }

        if !self
            .config
            .statuses
            .iter()
            .any(|status| status.id == new_task.status_id.as_str() && status.enabled)
        {
            return self.reject_operation(
                None,
                actor,
                "task.create",
                "invalid_status",
                serde_json::to_string(&new_task).ok(),
                StoreError::InvalidStatus(format!(
                    "'{}' is missing or disabled. Configured statuses: {}",
                    new_task.status_id,
                    self.configured_status_list()
                )),
            );
        }

        let mapped_outcome = self.config.outcome_for_status(new_task.status_id.as_str());
        if new_task.outcome.is_some() && new_task.outcome != mapped_outcome {
            return self.reject_operation(
                None, actor, "task.create", "invalid_request",
                serde_json::to_string(&new_task).ok(),
                StoreError::InvalidTask(
                    "Task outcome is determined by its configured status or explicit completion/cancellation operation".into(),
                ),
            );
        }
        new_task.outcome = mapped_outcome;

        if let Err(error) = self.ensure_cancel_reason(
            mapped_outcome,
            new_task.cancel_reason.as_deref(),
            "Pass --reason (CLI) or reason (API) with a non-empty text.",
        ) {
            return self.reject_operation(
                None,
                actor,
                "task.create",
                "reason_required",
                serde_json::to_string(&new_task).ok(),
                error,
            );
        }

        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_string();

        transaction.execute(
            "INSERT INTO tasks(title, status_id, outcome, body, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![
                new_task.title.trim(),
                new_task.status_id.as_str(),
                outcome_as_str(new_task.outcome),
                new_task.body,
                now
            ],
        )?;
        let id = TaskId::new(transaction.last_insert_rowid())
            .map_err(|error| StoreError::InvalidTask(error.to_string()))?;

        insert_labels(&transaction, id, &new_task.labels)?;
        insert_commit_refs(&transaction, id, &new_task.commit_refs)?;
        let task = load_task(&transaction, id)?;
        let snapshot = snapshot_json(&transaction, &task)?;
        insert_version(
            &transaction,
            id,
            1,
            &snapshot,
            &now,
            actor.actor_id().as_str(),
        )?;
        let details = (new_task.outcome == Some(TaskOutcome::Cancelled))
            .then(|| new_task.cancel_reason.as_deref().map(str::trim))
            .flatten()
            .filter(|reason| !reason.is_empty())
            .map(|reason| serde_json::json!({"reason": reason}).to_string());
        insert_history(
            &transaction,
            Some(id),
            actor.actor_id().as_str(),
            &now,
            "task.create",
            None,
            Some(&snapshot),
            HistoryOutcome::Succeeded,
            None,
            details.as_deref(),
            None,
        )?;
        if self
            .api_idempotency
            .as_ref()
            .is_some_and(|context| context.operation == "task.create")
        {
            let event_id: Option<i64> = transaction.query_row(
                "SELECT event_id FROM operation_history WHERE task_id=?1 AND operation='task.create' ORDER BY event_id DESC LIMIT 1",
                params![id.get()],
                |row| row.get(0),
            )?;
            let response = json!({
                "task": api_task_value(&transaction, &task)?,
                "version_no": 1,
                "event_id": event_id
            });
            self.persist_api_response(&transaction, &response)?;
        }
        transaction.commit()?;

        Ok(task)
    }

    /// Imports one validated legacy task with its original numeric identity and creation time.
    /// This is only intended for a fresh staging store during explicit migration.
    // The parameters are the distinct, individually-validated fields of a legacy task
    // record. There is a single call site (migration) and no reuse, so bundling them
    // into a struct would add a type without reducing complexity.
    #[allow(clippy::too_many_arguments)]
    pub fn import_legacy_task(
        &self,
        raw_id: i64,
        title: String,
        status_id: StatusId,
        outcome: Option<TaskOutcome>,
        body: String,
        created_at: String,
        labels: Vec<String>,
        commit_refs: Vec<String>,
        actor: &ActorContext,
    ) -> Result<Task, StoreError> {
        validate_task_input(&title, &labels, &commit_refs)?;
        let id = TaskId::new(raw_id).map_err(|error| StoreError::InvalidTask(error.to_string()))?;
        if !self
            .config
            .statuses
            .iter()
            .any(|status| status.id == status_id.as_str())
        {
            return Err(StoreError::InvalidConfig(format!(
                "Legacy status '{}' is not configured",
                status_id
            )));
        }
        if self.config.outcome_for_status(status_id.as_str()) != outcome {
            return Err(StoreError::InvalidConfig(format!(
                "Legacy outcome for status '{}' does not match project configuration",
                status_id
            )));
        }

        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO tasks(task_id, title, status_id, outcome, body, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![
                id.get(),
                title.trim(),
                status_id.as_str(),
                outcome_as_str(outcome),
                body,
                created_at
            ],
        )?;
        insert_labels(&transaction, id, &labels)?;
        insert_commit_refs(&transaction, id, &commit_refs)?;
        let task = load_task(&transaction, id)?;
        let snapshot = snapshot_json(&transaction, &task)?;
        insert_version(
            &transaction,
            id,
            1,
            &snapshot,
            &created_at,
            actor.actor_id().as_str(),
        )?;
        insert_history(
            &transaction,
            Some(id),
            actor.actor_id().as_str(),
            &created_at,
            "migration_import",
            None,
            Some(&snapshot),
            HistoryOutcome::Succeeded,
            None,
            None,
            None,
        )?;
        transaction.commit()?;
        Ok(task)
    }

    pub fn get(&self, id: TaskId) -> Result<Task, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let task = load_task(&transaction, id)?;
        transaction.commit()?;
        Ok(task)
    }

    pub fn list(&self) -> Result<Vec<Task>, StoreError> {
        self.list_with_archive_filter(Some(false))
    }

    pub fn list_archived(&self) -> Result<Vec<Task>, StoreError> {
        self.list_with_archive_filter(Some(true))
    }

    pub fn list_all(&self) -> Result<Vec<Task>, StoreError> {
        self.list_with_archive_filter(None)
    }

    fn list_with_archive_filter(&self, archived: Option<bool>) -> Result<Vec<Task>, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let sql = match archived {
            Some(false) => {
                "SELECT task_id FROM tasks WHERE archived_at IS NULL ORDER BY task_id ASC"
            }
            Some(true) => {
                "SELECT task_id FROM tasks WHERE archived_at IS NOT NULL ORDER BY task_id ASC"
            }
            None => "SELECT task_id FROM tasks ORDER BY task_id ASC",
        };
        let ids = {
            let mut statement = transaction.prepare(sql)?;
            let rows = statement.query_map([], |row| row.get::<_, i64>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        let mut tasks = Vec::with_capacity(ids.len());
        for raw_id in ids {
            let id =
                TaskId::new(raw_id).map_err(|error| StoreError::InvalidTask(error.to_string()))?;
            tasks.push(load_task(&transaction, id)?);
        }
        transaction.commit()?;
        Ok(tasks)
    }

    pub fn archive(
        &self,
        task_id: TaskId,
        actor: &ActorContext,
    ) -> Result<TaskArchiveResult, StoreError> {
        self.set_archive_state(task_id, true, actor)
    }

    pub fn restore(
        &self,
        task_id: TaskId,
        actor: &ActorContext,
    ) -> Result<TaskArchiveResult, StoreError> {
        self.set_archive_state(task_id, false, actor)
    }

    fn set_archive_state(
        &self,
        task_id: TaskId,
        archived: bool,
        actor: &ActorContext,
    ) -> Result<TaskArchiveResult, StoreError> {
        let operation = if archived {
            "task.archive"
        } else {
            "task.restore"
        };
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&transaction, task_id)?;
        let previous = match load_task(&transaction, task_id) {
            Ok(task) => task,
            Err(error @ StoreError::TaskNotFound(_)) => {
                drop(transaction);
                return self.reject_operation(
                    None,
                    actor,
                    operation,
                    "task_not_found",
                    None,
                    error,
                );
            }
            Err(error) => return Err(error),
        };

        let already_in_state = previous.archived_at.is_some() == archived;
        if already_in_state {
            let snapshot = snapshot_json(&transaction, &previous)?;
            let now = now_string();
            insert_history(
                &transaction,
                Some(task_id),
                actor.actor_id().as_str(),
                &now,
                operation,
                Some(&snapshot),
                Some(&snapshot),
                HistoryOutcome::Succeeded,
                None,
                Some(r#"{"no_op":true}"#),
                None,
            )?;
            let response = json!({
                "task": api_task_value(&transaction, &previous)?,
                "no_op": true
            });
            if self.api_idempotency.is_some() {
                self.persist_api_response(&transaction, &response)?;
            }
            transaction.commit()?;
            return Ok(TaskArchiveResult {
                task: previous,
                no_op: true,
            });
        }

        let mut updated = previous.clone();
        if archived {
            updated.archived_at = Some(now_string());
            updated.archived_by = Some(actor.actor_id().clone());
        } else {
            updated.archived_at = None;
            updated.archived_by = None;
        }
        let task = persist_task_change(
            &transaction,
            &previous,
            updated,
            actor,
            operation,
            None,
            None,
        )?;
        let response = json!({
            "task": api_task_value(&transaction, &task)?,
            "no_op": false
        });
        if self.api_idempotency.is_some() {
            self.persist_api_response(&transaction, &response)?;
        }
        transaction.commit()?;
        Ok(TaskArchiveResult { task, no_op: false })
    }

    pub fn update(&self, task: &Task, actor: &ActorContext) -> Result<Task, StoreError> {
        self.update_with_api_response(task, actor, None, |_, _| Ok(Value::Null))
    }

    pub fn update_with_api_response<F>(
        &self,
        task: &Task,
        actor: &ActorContext,
        idempotency: Option<&ApiIdempotencyContext>,
        build_response: F,
    ) -> Result<Task, StoreError>
    where
        F: FnOnce(&Transaction<'_>, &Task) -> Result<Value, String>,
    {
        if let Err(error) = validate_task_input(&task.title, &task.labels, &task.commit_refs) {
            return self.reject_operation(
                Some(task.id),
                actor,
                "task.update",
                "invalid_request",
                serde_json::to_string(task).ok(),
                error,
            );
        }

        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&transaction, task.id)?;
        let previous = match load_task(&transaction, task.id) {
            Ok(previous) => previous,
            Err(error @ StoreError::TaskNotFound(_)) => {
                drop(transaction);
                return self.reject_operation(
                    None,
                    actor,
                    "task.update",
                    "task_not_found",
                    serde_json::to_string(task).ok(),
                    error,
                );
            }
            Err(error) => return Err(error),
        };

        if previous.archived_at.is_some() {
            drop(transaction);
            return self.reject_operation(
                Some(task.id),
                actor,
                "task.update",
                "task_archived",
                serde_json::to_string(task).ok(),
                StoreError::TaskArchived,
            );
        }

        if task.dependencies != previous.dependencies {
            drop(transaction);
            return self.reject_operation(
                Some(task.id),
                actor,
                "task.update",
                "invalid_request",
                serde_json::to_string(task).ok(),
                StoreError::InvalidTask(
                    "Use dependency operations to change task dependencies".into(),
                ),
            );
        }

        let status_changed = previous.status_id != task.status_id;
        if status_changed && previous.outcome.is_some() {
            drop(transaction);
            return self.reject_operation(
                Some(task.id),
                actor,
                "task.update",
                "task_terminal",
                serde_json::to_string(task).ok(),
                StoreError::TaskTerminal,
            );
        }
        if task.outcome != previous.outcome {
            drop(transaction);
            return self.reject_operation(
                Some(task.id),
                actor,
                "task.update",
                "invalid_request",
                serde_json::to_string(task).ok(),
                StoreError::InvalidTask(
                    "Use complete, cancel, or reopen to change task outcome".into(),
                ),
            );
        }

        let mut updated = task.clone();
        updated.created_at = previous.created_at.clone();
        updated.updated_at = previous.updated_at.clone();
        let mut details = None;
        if status_changed {
            // A status-changing update runs the base operation's gates (D1) and
            // writes its history under `task.status.set`; update carries no
            // reason, so every mandatory-reason move is refused here.
            if !self.status_enabled(&task.status_id) {
                drop(transaction);
                return self.reject_operation(
                    Some(task.id),
                    actor,
                    "task.status.set",
                    "invalid_status",
                    serde_json::to_string(task).ok(),
                    StoreError::InvalidStatus(format!(
                        "'{}' is missing or disabled. Configured statuses: {}",
                        task.status_id,
                        self.configured_status_list()
                    )),
                );
            }
            updated.outcome = self.config.outcome_for_status(task.status_id.as_str());
            let retry = format!(
                "todoing status {} {} --reason \"...\"",
                task.id.get(),
                task.status_id
            );
            if let Err(error) =
                self.check_status_reason(&previous, &task.status_id, updated.outcome, None, &retry)
            {
                drop(transaction);
                return self.reject_operation(
                    Some(task.id),
                    actor,
                    "task.status.set",
                    "reason_required",
                    serde_json::to_string(task).ok(),
                    error,
                );
            }
            let mut row = serde_json::Map::new();
            row.insert("from_status".into(), json!(previous.status_id.as_str()));
            row.insert("to_status".into(), json!(task.status_id.as_str()));
            details = Some(Value::Object(row).to_string());
        }

        if same_task_state(&previous, &updated) {
            if let Some(context) = idempotency {
                let response =
                    build_response(&transaction, &previous).map_err(StoreError::InvalidConfig)?;
                context.persist_in_transaction(&transaction, &response)?;
                transaction.commit()?;
                return Ok(previous);
            }
            drop(transaction);
            return Ok(previous);
        }

        let revision = if status_changed {
            Some(self.config_revision()?)
        } else {
            None
        };
        let (intended_status, intended_outcome) = (updated.status_id.clone(), updated.outcome);
        let result = persist_task_change(
            &transaction,
            &previous,
            updated,
            actor,
            if status_changed {
                "task.status.set"
            } else {
                "task.update"
            },
            details.as_deref(),
            revision.as_deref(),
        )?;
        if status_changed
            && (result.status_id != intended_status || result.outcome != intended_outcome)
        {
            // D7: the re-read diverges from the intent; roll the write back.
            drop(transaction);
            return Err(StoreError::StateMismatch(format!(
                "stored status '{}' (outcome {:?}), intended '{}' (outcome {:?})",
                result.status_id, result.outcome, intended_status, intended_outcome
            )));
        }
        if let Some(context) = idempotency {
            let response =
                build_response(&transaction, &result).map_err(StoreError::InvalidConfig)?;
            context.persist_in_transaction(&transaction, &response)?;
        }
        transaction.commit()?;
        Ok(result)
    }

    /// Configured status ids a task may target, in configuration order, for
    /// error messages.
    fn configured_status_list(&self) -> String {
        self.config.enabled_status_ids().join(", ")
    }

    fn status_enabled(&self, status_id: &StatusId) -> bool {
        self.config
            .statuses
            .iter()
            .any(|status| status.id == status_id.as_str() && status.enabled)
    }

    /// The single base status operation (D1): `set_status` and every synonym
    /// resolve through this path.
    pub fn set_status(
        &self,
        task_id: TaskId,
        target: StatusId,
        reason: Option<&str>,
        actor: &ActorContext,
    ) -> Result<Task, StoreError> {
        self.apply_status_change(task_id, StatusIntent::Explicit(target), reason, actor)
    }

    /// Synonym of `set_status`: lands in the first enabled status carrying the
    /// `completed` outcome.
    pub fn complete(&self, task_id: TaskId, actor: &ActorContext) -> Result<Task, StoreError> {
        self.apply_status_change(
            task_id,
            StatusIntent::Synonym(TaskOutcome::Completed),
            None,
            actor,
        )
    }

    /// Synonym of `set_status`: lands in the first enabled status carrying the
    /// `cancelled` outcome.
    pub fn cancel(
        &self,
        task_id: TaskId,
        reason: Option<&str>,
        actor: &ActorContext,
    ) -> Result<Task, StoreError> {
        self.apply_status_change(
            task_id,
            StatusIntent::Synonym(TaskOutcome::Cancelled),
            reason,
            actor,
        )
    }

    /// Reverse synonym of `set_status`: clears the terminal outcome and lands
    /// in the first enabled status without an outcome, or in `target_status`
    /// when given (it must be enabled and carry no outcome; never ignored).
    pub fn reopen(
        &self,
        task_id: TaskId,
        target_status: Option<StatusId>,
        reason: Option<&str>,
        actor: &ActorContext,
    ) -> Result<Task, StoreError> {
        self.apply_status_change(
            task_id,
            StatusIntent::Reopen {
                target: target_status,
            },
            reason,
            actor,
        )
    }

    /// Number of successful status changes whose target is earlier than the
    /// source under the current declared board order (D5/D8). Rows that cannot
    /// be interpreted — missing from/to details, unknown status ids, legacy
    /// operation names — are skipped silently; no column or backfill exists.
    pub fn returns_count(&self, task_id: TaskId) -> Result<u64, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let mut returns = 0u64;
        {
            let mut statement = transaction.prepare(
                "SELECT operation, outcome, details_json FROM operation_history \
                 WHERE task_id = ?1 ORDER BY event_id ASC",
            )?;
            let rows = statement.query_map([task_id.get()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            for row in rows {
                let (operation, outcome, details) = row?;
                if operation != "task.status.set" || outcome != HistoryOutcome::Succeeded.as_str() {
                    continue;
                }
                let Some(details) = details else { continue };
                let Ok(parsed) = serde_json::from_str::<Value>(&details) else {
                    continue;
                };
                let (Some(from), Some(to)) = (
                    parsed.get("from_status").and_then(Value::as_str),
                    parsed.get("to_status").and_then(Value::as_str),
                ) else {
                    continue;
                };
                let (Ok(from), Ok(to)) = (StatusId::new(from), StatusId::new(to)) else {
                    continue;
                };
                match (
                    self.config.status_position(&from),
                    self.config.status_position(&to),
                ) {
                    (Some(from_pos), Some(to_pos)) if to_pos < from_pos => returns += 1,
                    _ => {}
                }
            }
        }
        transaction.commit()?;
        Ok(returns)
    }

    fn apply_status_change(
        &self,
        task_id: TaskId,
        intent: StatusIntent,
        reason: Option<&str>,
        actor: &ActorContext,
    ) -> Result<Task, StoreError> {
        let requested = match &intent {
            StatusIntent::Explicit(target) => {
                Some(json!({"status_id": target.as_str(), "reason": reason}).to_string())
            }
            StatusIntent::Synonym(outcome) => Some(
                json!({"outcome": outcome_as_str(Some(*outcome)), "reason": reason}).to_string(),
            ),
            StatusIntent::Reopen { target } => Some(
                json!({
                    "target_status_id": target.as_ref().map(StatusId::as_str).unwrap_or("auto"),
                    "reason": reason,
                })
                .to_string(),
            ),
        };
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&transaction, task_id)?;
        let previous = match load_task(&transaction, task_id) {
            Ok(task) => task,
            Err(error @ StoreError::TaskNotFound(_)) => {
                drop(transaction);
                return self.reject_operation(
                    None,
                    actor,
                    "task.status.set",
                    "task_not_found",
                    requested,
                    error,
                );
            }
            Err(error) => return Err(error),
        };

        if previous.archived_at.is_some() {
            drop(transaction);
            return self.reject_operation(
                Some(task_id),
                actor,
                "task.status.set",
                "task_archived",
                requested,
                StoreError::TaskArchived,
            );
        }
        if !matches!(intent, StatusIntent::Reopen { .. }) && previous.outcome.is_some() {
            drop(transaction);
            return self.reject_operation(
                Some(task_id),
                actor,
                "task.status.set",
                "task_terminal",
                requested,
                StoreError::TaskTerminal,
            );
        }

        // Resolve the concrete target (D1 synonym resolution, D4 landing rule).
        let target = match &intent {
            StatusIntent::Explicit(target)
            | StatusIntent::Reopen {
                target: Some(target),
            } => {
                if !self.status_enabled(target) {
                    drop(transaction);
                    return self.reject_operation(
                        Some(task_id),
                        actor,
                        "task.status.set",
                        "invalid_status",
                        requested,
                        StoreError::InvalidStatus(format!(
                            "'{}' is missing or disabled. Configured statuses: {}",
                            target,
                            self.configured_status_list()
                        )),
                    );
                }
                if matches!(intent, StatusIntent::Reopen { .. })
                    && self.config.outcome_for_status(target.as_str()).is_some()
                {
                    drop(transaction);
                    return self.reject_operation(
                        Some(task_id),
                        actor,
                        "task.status.set",
                        "target_status_unavailable",
                        requested,
                        StoreError::TargetStatusUnavailable {
                            message: format!(
                                "The reopen target '{}' carries a terminal outcome. Enabled statuses: {}. \
                                 Reopen targets must carry none; add one, e.g. \
                                 [[statuses]] id = \"backlog\" label = \"Backlog\"",
                                target,
                                self.configured_status_list()
                            ),
                            hint: format!(
                                "Reopen targets must carry no outcome. Enabled statuses: {}. \
                                 Add one to .todoing/config.toml: [[statuses]] id = \"backlog\" label = \"Backlog\"",
                                self.configured_status_list()
                            ),
                        },
                    );
                }
                target.clone()
            }
            StatusIntent::Synonym(outcome) => {
                match self.config.first_enabled_status_with_outcome(*outcome) {
                    Some(target) => target,
                    None => {
                        drop(transaction);
                        let (message, hint) = self.unavailable_target_message(Some(*outcome));
                        return self.reject_operation(
                            Some(task_id),
                            actor,
                            "task.status.set",
                            "target_status_unavailable",
                            requested,
                            StoreError::TargetStatusUnavailable { message, hint },
                        );
                    }
                }
            }
            StatusIntent::Reopen { target: None } => {
                match self.config.first_enabled_status_without_outcome() {
                    Some(target) => target,
                    None => {
                        drop(transaction);
                        let (message, hint) = self.unavailable_target_message(None);
                        return self.reject_operation(
                            Some(task_id),
                            actor,
                            "task.status.set",
                            "target_status_unavailable",
                            requested,
                            StoreError::TargetStatusUnavailable { message, hint },
                        );
                    }
                }
            }
        };

        let outcome_after = match &intent {
            StatusIntent::Reopen { .. } => None,
            _ => self.config.outcome_for_status(target.as_str()),
        };
        let retry = match &intent {
            StatusIntent::Reopen { .. } => {
                format!("todoing reopen {} --reason \"...\"", task_id.get())
            }
            _ => format!(
                "todoing status {} {} --reason \"...\"",
                task_id.get(),
                target
            ),
        };
        let trimmed_reason =
            match self.check_status_reason(&previous, &target, outcome_after, reason, &retry) {
                Ok(trimmed) => trimmed,
                Err(error) => {
                    drop(transaction);
                    return self.reject_operation(
                        Some(task_id),
                        actor,
                        "task.status.set",
                        "reason_required",
                        requested,
                        error,
                    );
                }
            };

        let mut updated = previous.clone();
        updated.status_id = target.clone();
        updated.outcome = outcome_after;
        let mut row = serde_json::Map::new();
        row.insert("from_status".into(), json!(previous.status_id.as_str()));
        row.insert("to_status".into(), json!(target.as_str()));
        if let Some(reason) = trimmed_reason.as_deref() {
            row.insert("reason".into(), json!(reason));
        }
        let revision = self.config_revision()?;
        let result = persist_task_change(
            &transaction,
            &previous,
            updated,
            actor,
            "task.status.set",
            Some(&Value::Object(row).to_string()),
            Some(&revision),
        )?;
        // D7: persist_task_change re-read the row inside this transaction; a
        // divergence from the intent rolls the write back.
        if result.status_id != target || result.outcome != outcome_after {
            drop(transaction);
            return Err(StoreError::StateMismatch(format!(
                "stored status '{}' (outcome {:?}), intended '{}' (outcome {:?})",
                result.status_id, result.outcome, target, outcome_after
            )));
        }
        if self.api_idempotency.is_some() {
            let response = json!({"task": api_task_value(&transaction, &result)?});
            self.persist_api_response(&transaction, &response)?;
        }
        transaction.commit()?;
        Ok(result)
    }

    /// The single reason rule (D3): mandatory for backward moves (a), for moves
    /// that remove or change a terminal outcome (b, reopen only in practice),
    /// and for cancelled-outcome targets while `require_cancel_reason` is
    /// enabled (c). The policy never waives (a) or (b). Returns the trimmed
    /// reason, or `None` when no reason was given and none is required.
    fn check_status_reason(
        &self,
        previous: &Task,
        target: &StatusId,
        outcome_after: Option<TaskOutcome>,
        reason: Option<&str>,
        retry: &str,
    ) -> Result<Option<String>, StoreError> {
        let mut causes: Vec<String> = Vec::new();
        if let (Some(from_pos), Some(to_pos)) = (
            self.config.status_position(&previous.status_id),
            self.config.status_position(target),
        ) && to_pos < from_pos
        {
            causes.push(format!("moving backward from '{}'", previous.status_id));
        }
        if let Some(before) = previous.outcome
            && outcome_after != Some(before)
        {
            causes.push(format!(
                "clearing the '{}' outcome",
                outcome_as_str(Some(before)).unwrap_or("unknown")
            ));
        }
        if outcome_after == Some(TaskOutcome::Cancelled) && self.config.policy.require_cancel_reason
        {
            causes.push(format!(
                "'{}' carries the cancelled outcome and require_cancel_reason is enabled",
                target
            ));
        }
        if causes.is_empty() {
            return Ok(reason
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned));
        }
        match reason.map(str::trim).filter(|value| !value.is_empty()) {
            None => Err(StoreError::ReasonRequired {
                message: format!(
                    "A reason is required ({}). Pass --reason (CLI) or reason (API) with a \
                     non-empty text.",
                    causes.join("; ")
                ),
                retry: Some(retry.to_owned()),
            }),
            Some(value) if value.chars().count() > self.config.policy.max_cancel_reason_len => {
                Err(StoreError::ReasonRequired {
                    message: format!(
                        "The reason exceeds the configured limit of {} characters. Shorten it.",
                        self.config.policy.max_cancel_reason_len
                    ),
                    retry: Some(retry.to_owned()),
                })
            }
            Some(value) => Ok(Some(value.to_owned())),
        }
    }

    /// `target_status_unavailable` message and hint (D4): both name the
    /// enabled statuses and the exact `[[statuses]]` entry that would make
    /// the operation succeed.
    fn unavailable_target_message(&self, outcome: Option<TaskOutcome>) -> (String, String) {
        let enabled = self.configured_status_list();
        let entry = match outcome {
            Some(TaskOutcome::Completed) => {
                "[[statuses]] id = \"done\" label = \"Done\" outcome = \"completed\"".to_owned()
            }
            Some(TaskOutcome::Cancelled) => {
                "[[statuses]] id = \"cancelled\" label = \"Cancelled\" outcome = \"cancelled\""
                    .to_owned()
            }
            None => "[[statuses]] id = \"backlog\" label = \"Backlog\"".to_owned(),
        };
        let problem = match outcome {
            Some(TaskOutcome::Completed) => {
                "No enabled status carries the 'completed' outcome.".to_owned()
            }
            Some(TaskOutcome::Cancelled) => {
                "No enabled status carries the 'cancelled' outcome.".to_owned()
            }
            None => "No enabled status is free of a terminal outcome.".to_owned(),
        };
        (
            format!(
                "{problem} Enabled statuses: {enabled}. Add one to .todoing/config.toml: {entry}"
            ),
            format!("Enabled statuses: {enabled}. Add an enabled {entry} to .todoing/config.toml"),
        )
    }

    /// Single enforcement point for the cancellation-reason policy on task
    /// creation: whenever the created task carries a cancelled outcome, a
    /// non-empty reason within the configured limit is required.
    fn ensure_cancel_reason(
        &self,
        outcome: Option<TaskOutcome>,
        reason: Option<&str>,
        guidance: &str,
    ) -> Result<(), StoreError> {
        if outcome != Some(TaskOutcome::Cancelled) || !self.config.policy.require_cancel_reason {
            return Ok(());
        }
        match reason.map(str::trim) {
            None | Some("") => Err(StoreError::ReasonRequired {
                message: format!("A cancellation reason is required. {guidance}"),
                retry: None,
            }),
            Some(value) if value.chars().count() > self.config.policy.max_cancel_reason_len => {
                Err(StoreError::ReasonRequired {
                    message: format!(
                        "Cancellation reason exceeds the configured limit of {} characters.",
                        self.config.policy.max_cancel_reason_len
                    ),
                    retry: None,
                })
            }
            Some(_) => Ok(()),
        }
    }

    fn reject_operation<T>(
        &self,
        task_id: Option<TaskId>,
        actor: &ActorContext,
        operation: &str,
        error_code: &str,
        requested_json: Option<String>,
        error: StoreError,
    ) -> Result<T, StoreError> {
        self.record_rejection(
            task_id,
            actor,
            operation,
            error_code,
            requested_json.as_deref(),
        )?;
        Err(error)
    }

    fn config_revision(&self) -> Result<String, StoreError> {
        let serialized = self
            .config
            .to_toml()
            .map_err(|error| StoreError::InvalidConfig(error.to_string()))?;
        Ok(hex::encode(Sha256::digest(serialized.as_bytes())))
    }

    pub fn add_dependency(
        &self,
        task_id: TaskId,
        depends_on: TaskId,
        actor: &ActorContext,
    ) -> Result<(), StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&transaction, task_id)?;
        let previous = match load_task(&transaction, task_id) {
            Ok(task) => task,
            Err(error @ StoreError::TaskNotFound(_)) => {
                drop(transaction);
                return self.reject_operation(
                    None,
                    actor,
                    "task.dependency.add",
                    "task_not_found",
                    Some(serde_json::json!({"depends_on": depends_on}).to_string()),
                    error,
                );
            }
            Err(error) => return Err(error),
        };
        if previous.archived_at.is_some() {
            drop(transaction);
            return self.reject_operation(
                Some(task_id),
                actor,
                "task.dependency.add",
                "task_archived",
                Some(serde_json::json!({"depends_on": depends_on}).to_string()),
                StoreError::TaskArchived,
            );
        }
        match load_task(&transaction, depends_on) {
            Ok(_) => {}
            Err(StoreError::TaskNotFound(_)) => {
                drop(transaction);
                return self.reject_operation(
                    Some(task_id),
                    actor,
                    "task.dependency.add",
                    "dependency_not_found",
                    Some(serde_json::json!({"depends_on": depends_on}).to_string()),
                    StoreError::DependencyNotFound(depends_on.get()),
                );
            }
            Err(error) => return Err(error),
        }

        if task_id == depends_on {
            drop(transaction);
            return self.reject_operation(
                Some(task_id),
                actor,
                "task.dependency.add",
                "dependency_cycle",
                Some(serde_json::json!({"depends_on": depends_on}).to_string()),
                StoreError::DependencyCycle,
            );
        }

        let exists: bool = transaction.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM task_dependencies
                WHERE task_id = ?1 AND depends_on_task_id = ?2
             )",
            params![task_id.get(), depends_on.get()],
            |row| row.get(0),
        )?;
        if exists {
            if self.api_idempotency.is_some() {
                let response = json!({"task": api_task_value(&transaction, &previous)?});
                self.persist_api_response(&transaction, &response)?;
                transaction.commit()?;
            } else {
                drop(transaction);
            }
            return Ok(());
        }

        let creates_cycle: bool = transaction.query_row(
            "WITH RECURSIVE reachable(task_id) AS (
                SELECT depends_on_task_id
                FROM task_dependencies
                WHERE task_id = ?1
                UNION
                SELECT dependency.depends_on_task_id
                FROM task_dependencies dependency
                JOIN reachable current ON dependency.task_id = current.task_id
             )
             SELECT EXISTS(SELECT 1 FROM reachable WHERE task_id = ?2)",
            params![depends_on.get(), task_id.get()],
            |row| row.get(0),
        )?;
        if creates_cycle {
            drop(transaction);
            return self.reject_operation(
                Some(task_id),
                actor,
                "task.dependency.add",
                "dependency_cycle",
                Some(serde_json::json!({"depends_on": depends_on}).to_string()),
                StoreError::DependencyCycle,
            );
        }

        let previous_snapshot = snapshot_json(&transaction, &previous)?;
        let now = now_string();
        transaction.execute(
            "INSERT INTO task_dependencies(task_id, depends_on_task_id, created_at)
             VALUES (?1, ?2, ?3)",
            params![task_id.get(), depends_on.get(), now],
        )?;
        let updated = load_task(&transaction, task_id)?;
        let updated_snapshot = snapshot_json(&transaction, &updated)?;
        let version_no = next_version_no(&transaction, task_id)?;
        insert_version(
            &transaction,
            task_id,
            version_no,
            &updated_snapshot,
            &now,
            actor.actor_id().as_str(),
        )?;
        insert_history(
            &transaction,
            Some(task_id),
            actor.actor_id().as_str(),
            &now,
            "task.dependency.add",
            Some(&previous_snapshot),
            Some(&updated_snapshot),
            HistoryOutcome::Succeeded,
            None,
            None,
            None,
        )?;
        if self.api_idempotency.is_some() {
            let response = json!({"task": api_task_value(&transaction, &updated)?});
            self.persist_api_response(&transaction, &response)?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn remove_dependency(
        &self,
        task_id: TaskId,
        depends_on: TaskId,
        actor: &ActorContext,
    ) -> Result<(), StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&transaction, task_id)?;
        let previous = match load_task(&transaction, task_id) {
            Ok(task) => task,
            Err(error @ StoreError::TaskNotFound(_)) => {
                drop(transaction);
                return self.reject_operation(
                    None,
                    actor,
                    "task.dependency.remove",
                    "task_not_found",
                    Some(serde_json::json!({"depends_on": depends_on}).to_string()),
                    error,
                );
            }
            Err(error) => return Err(error),
        };

        if previous.archived_at.is_some() {
            drop(transaction);
            return self.reject_operation(
                Some(task_id),
                actor,
                "task.dependency.remove",
                "task_archived",
                Some(serde_json::json!({"depends_on": depends_on}).to_string()),
                StoreError::TaskArchived,
            );
        }
        let previous_snapshot = snapshot_json(&transaction, &previous)?;
        let changed = transaction.execute(
            "DELETE FROM task_dependencies
             WHERE task_id = ?1 AND depends_on_task_id = ?2",
            params![task_id.get(), depends_on.get()],
        )?;
        if changed == 0 {
            drop(transaction);
            return self.reject_operation(
                Some(task_id),
                actor,
                "task.dependency.remove",
                "dependency_not_found",
                Some(serde_json::json!({"depends_on": depends_on}).to_string()),
                StoreError::DependencyNotFound(depends_on.get()),
            );
        }

        let updated = load_task(&transaction, task_id)?;
        let updated_snapshot = snapshot_json(&transaction, &updated)?;
        let now = now_string();
        let version_no = next_version_no(&transaction, task_id)?;
        insert_version(
            &transaction,
            task_id,
            version_no,
            &updated_snapshot,
            &now,
            actor.actor_id().as_str(),
        )?;
        insert_history(
            &transaction,
            Some(task_id),
            actor.actor_id().as_str(),
            &now,
            "task.dependency.remove",
            Some(&previous_snapshot),
            Some(&updated_snapshot),
            HistoryOutcome::Succeeded,
            None,
            None,
            None,
        )?;
        if self.api_idempotency.is_some() {
            let response = json!({"task": api_task_value(&transaction, &updated)?});
            self.persist_api_response(&transaction, &response)?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn list_dependencies(&self, task_id: TaskId) -> Result<Vec<TaskId>, StoreError> {
        Ok(self.get(task_id)?.dependencies)
    }

    pub fn list_dependency_states(
        &self,
        task_id: TaskId,
    ) -> Result<Vec<DependencyState>, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let ids = {
            let mut statement = transaction.prepare(
                "SELECT depends_on_task_id FROM task_dependencies
                 WHERE task_id = ?1 ORDER BY depends_on_task_id ASC",
            )?;
            let rows = statement.query_map(params![task_id.get()], |row| row.get::<_, i64>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut states = Vec::with_capacity(ids.len());
        for raw_id in ids {
            let dependency_id =
                TaskId::new(raw_id).map_err(|error| StoreError::InvalidTask(error.to_string()))?;
            let task = load_task(&transaction, dependency_id)?;
            states.push(DependencyState {
                task_id: dependency_id,
                status_id: Some(task.status_id),
                outcome: task.outcome,
                archived: Some(task.archived_at.is_some()),
                locked: is_task_locked(&transaction, dependency_id)?,
                satisfied: matches!(task.outcome, Some(TaskOutcome::Completed)),
            });
        }
        transaction.commit()?;
        Ok(states)
    }

    pub fn list_versions(&self, task_id: TaskId) -> Result<Vec<TaskVersion>, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let versions = {
            let mut statement = transaction.prepare(
                "SELECT version_id, task_id, version_no, snapshot_json, created_at, actor_id
                 FROM task_versions WHERE task_id = ?1 ORDER BY version_no ASC",
            )?;
            let rows = statement.query_map(params![task_id.get()], map_version)?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        transaction.commit()?;
        Ok(versions)
    }

    pub fn get_version(&self, task_id: TaskId, version_no: i64) -> Result<TaskVersion, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let version = transaction
            .query_row(
                "SELECT version_id, task_id, version_no, snapshot_json, created_at, actor_id
                 FROM task_versions WHERE task_id = ?1 AND version_no = ?2",
                params![task_id.get(), version_no],
                map_version,
            )
            .optional()?
            .ok_or(StoreError::VersionNotFound {
                task_id: task_id.get(),
                version_no,
            })?;
        transaction.commit()?;
        Ok(version)
    }

    pub fn get_history(&self, task_id: TaskId) -> Result<Vec<HistoryEntry>, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let history = {
            let mut statement = transaction.prepare(
                "SELECT event_id, task_id, actor_id, occurred_at, operation,
                        previous_json, requested_json, outcome, error_code,
                        details_json, config_revision, fencing_generation
                 FROM operation_history WHERE task_id = ?1 ORDER BY event_id ASC",
            )?;
            let rows = statement.query_map(params![task_id.get()], map_history)?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        transaction.commit()?;
        Ok(history)
    }

    pub fn get_store_history(&self) -> Result<Vec<HistoryEntry>, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let entries = {
            let mut statement = transaction.prepare(
                "SELECT event_id, task_id, actor_id, occurred_at, operation,
                        previous_json, requested_json, outcome, error_code,
                        details_json, config_revision, fencing_generation
                 FROM operation_history ORDER BY event_id ASC",
            )?;
            let rows = statement.query_map([], map_history)?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        transaction.commit()?;
        Ok(entries)
    }

    pub fn approve_baseline(
        &self,
        task_id: TaskId,
        version_no: i64,
        actor: &ActorContext,
    ) -> Result<TaskBaseline, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&transaction, task_id)?;
        let task = match load_task(&transaction, task_id) {
            Ok(task) => task,
            Err(error @ StoreError::TaskNotFound(_)) => {
                drop(transaction);
                return self.reject_operation(
                    None,
                    actor,
                    "task.version.approve",
                    "task_not_found",
                    None,
                    error,
                );
            }
            Err(error) => return Err(error),
        };
        if task.archived_at.is_some() {
            drop(transaction);
            return self.reject_operation(
                Some(task_id),
                actor,
                "task.version.approve",
                "task_archived",
                Some(serde_json::json!({"version_no": version_no}).to_string()),
                StoreError::TaskArchived,
            );
        }
        let version_id = transaction
            .query_row(
                "SELECT version_id FROM task_versions WHERE task_id = ?1 AND version_no = ?2",
                params![task_id.get(), version_no],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let Some(version_id) = version_id else {
            drop(transaction);
            self.record_rejection(
                None,
                actor,
                "task.version.approve",
                "version_not_found",
                Some(&format!(r#"{{"version_no":{version_no}}}"#)),
            )?;
            return Err(StoreError::VersionNotFound {
                task_id: task_id.get(),
                version_no,
            });
        };

        let approved_at = now_string();
        transaction.execute(
            "INSERT INTO task_baselines(task_id, version_id, approved_at, approved_by)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(task_id) DO UPDATE SET
                 version_id = excluded.version_id,
                 approved_at = excluded.approved_at,
                 approved_by = excluded.approved_by",
            params![
                task_id.get(),
                version_id,
                approved_at,
                actor.actor_id().as_str()
            ],
        )?;
        insert_history(
            &transaction,
            Some(task_id),
            actor.actor_id().as_str(),
            &approved_at,
            "task.version.approve",
            None,
            Some(&format!(r#"{{"version_no":{version_no}}}"#)),
            HistoryOutcome::Succeeded,
            None,
            None,
            None,
        )?;
        let baseline = TaskBaseline {
            task_id,
            version_id,
            version_no,
            approved_at,
            approved_by: actor.actor_id().clone(),
        };
        if self.api_idempotency.is_some() {
            let response = json!({"baseline": baseline});
            self.persist_api_response(&transaction, &response)?;
        }
        transaction.commit()?;
        Ok(baseline)
    }

    pub fn get_baseline(&self, task_id: TaskId) -> Result<Option<TaskBaseline>, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let baseline = transaction
            .query_row(
                "SELECT b.task_id, b.version_id, v.version_no, b.approved_at, b.approved_by
                 FROM task_baselines b
                 JOIN task_versions v
                   ON v.task_id = b.task_id AND v.version_id = b.version_id
                 WHERE b.task_id = ?1",
                params![task_id.get()],
                |row| {
                    let raw_task_id: i64 = row.get(0)?;
                    let approved_by: String = row.get(4)?;
                    Ok((
                        raw_task_id,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        approved_by,
                    ))
                },
            )
            .optional()?
            .map(
                |(raw_task_id, version_id, version_no, approved_at, approved_by)| {
                    Ok::<TaskBaseline, StoreError>(TaskBaseline {
                        task_id: TaskId::new(raw_task_id)
                            .map_err(|error| StoreError::InvalidTask(error.to_string()))?,
                        version_id,
                        version_no,
                        approved_at,
                        approved_by: ActorId::new(approved_by)
                            .map_err(|error| StoreError::InvalidTask(error.to_string()))?,
                    })
                },
            )
            .transpose()?;
        transaction.commit()?;
        Ok(baseline)
    }

    pub fn compare_versions(
        &self,
        task_id: TaskId,
        from_version: i64,
        to_version: i64,
    ) -> Result<TaskVersionDiff, StoreError> {
        let before = self.load_snapshot(task_id, from_version)?;
        let after = self.load_snapshot(task_id, to_version)?;
        let mut changes = Vec::new();

        push_change(&mut changes, "title", &before.title, &after.title)?;
        push_change(
            &mut changes,
            "status_id",
            &before.status_id,
            &after.status_id,
        )?;
        push_change(&mut changes, "outcome", &before.outcome, &after.outcome)?;
        push_change(&mut changes, "body", &before.body, &after.body)?;
        push_change(&mut changes, "labels", &before.labels, &after.labels)?;
        push_change(
            &mut changes,
            "commit_refs",
            &before.commit_refs,
            &after.commit_refs,
        )?;
        push_change(
            &mut changes,
            "dependencies",
            &before.dependencies,
            &after.dependencies,
        )?;
        push_change(
            &mut changes,
            "archived_at",
            &before.archived_at,
            &after.archived_at,
        )?;
        push_change(
            &mut changes,
            "archived_by",
            &before.archived_by,
            &after.archived_by,
        )?;
        push_change(
            &mut changes,
            "revision_count",
            &before.revision_count,
            &after.revision_count,
        )?;
        push_change(
            &mut changes,
            "final_commit_sha",
            &before.final_commit_sha,
            &after.final_commit_sha,
        )?;
        push_change(
            &mut changes,
            "external_references",
            &before.external_references,
            &after.external_references,
        )?;
        push_change(&mut changes, "reviews", &before.reviews, &after.reviews)?;

        Ok(TaskVersionDiff {
            task_id,
            from_version,
            to_version,
            changes,
        })
    }

    pub fn record_rejection(
        &self,
        task_id: Option<TaskId>,
        actor: &ActorContext,
        operation: &str,
        error_code: &str,
        requested_json: Option<&str>,
    ) -> Result<(), StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_string();
        insert_history(
            &transaction,
            task_id,
            actor.actor_id().as_str(),
            &now,
            operation,
            None,
            requested_json,
            HistoryOutcome::Rejected,
            Some(error_code),
            None,
            None,
        )
        .map_err(|error| StoreError::HistoryRecordFailed(error.to_string()))?;
        transaction
            .commit()
            .map_err(|error| StoreError::HistoryRecordFailed(error.to_string()))
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    fn load_snapshot(&self, task_id: TaskId, version_no: i64) -> Result<TaskSnapshot, StoreError> {
        let version = self.get_version(task_id, version_no)?;
        let snapshot: TaskSnapshot =
            serde_json::from_str(&version.snapshot_json).map_err(|error| {
                StoreError::InvalidTask(format!("Invalid task version snapshot: {error}"))
            })?;
        if snapshot.task_id != task_id {
            return Err(StoreError::InvalidTask(
                "Task version snapshot identity mismatch".into(),
            ));
        }
        Ok(snapshot)
    }

    pub fn external_reference_add(
        &self,
        task_id: TaskId,
        namespace: &str,
        value: &str,
        relation: &str,
        scope: &str,
        actor: &ActorContext,
    ) -> Result<Value, StoreError> {
        let requested =
            json!({"namespace":namespace,"value":value,"relation":relation,"scope":scope})
                .to_string();
        match self.external_reference_add_inner(task_id, namespace, value, relation, scope, actor) {
            Ok(value) => Ok(value),
            Err(error) => {
                if is_expected_extension_rejection(&error) {
                    return Err(error);
                }
                let code = extension_error_code(&error);
                let target = if matches!(&error, StoreError::TaskNotFound(_)) {
                    None
                } else {
                    Some(task_id)
                };
                self.reject_operation(
                    target,
                    actor,
                    "task.external-ref.add",
                    code,
                    Some(requested),
                    error,
                )
            }
        }
    }

    pub fn external_reference_remove(
        &self,
        task_id: TaskId,
        reference_id: &str,
        actor: &ActorContext,
    ) -> Result<Value, StoreError> {
        let requested = json!({"reference_id":reference_id}).to_string();
        match self.external_reference_remove_inner(task_id, reference_id, actor) {
            Ok(value) => Ok(value),
            Err(error) => {
                if is_expected_extension_rejection(&error) {
                    return Err(error);
                }
                let code = extension_error_code(&error);
                let target = if matches!(&error, StoreError::TaskNotFound(_)) {
                    None
                } else {
                    Some(task_id)
                };
                self.reject_operation(
                    target,
                    actor,
                    "task.external-ref.remove",
                    code,
                    Some(requested),
                    error,
                )
            }
        }
    }

    // The review fields are a coherent group, but bundling them into a struct would change
    // this public method's signature and require updating every call site for a marginal
    // readability gain. The parameters remain individually meaningful and validated.
    #[allow(clippy::too_many_arguments)]
    pub fn review_add(
        &self,
        task_id: TaskId,
        review_id: &str,
        version_no: i64,
        reviewer: &str,
        outcome: &str,
        comments: &[Value],
        actor: &ActorContext,
    ) -> Result<Value, StoreError> {
        let requested = json!({"review_id":review_id,"version_no":version_no,"reviewer":reviewer,
            "outcome":outcome,"comments":comments})
        .to_string();
        match self.review_add_inner(
            task_id, review_id, version_no, reviewer, outcome, comments, actor,
        ) {
            Ok(value) => Ok(value),
            Err(error) => {
                if is_expected_extension_rejection(&error) {
                    return Err(error);
                }
                let code = extension_error_code(&error);
                let target = if matches!(&error, StoreError::TaskNotFound(_)) {
                    None
                } else {
                    Some(task_id)
                };
                self.reject_operation(
                    target,
                    actor,
                    "task.review.add",
                    code,
                    Some(requested),
                    error,
                )
            }
        }
    }

    pub fn set_final_commit(
        &self,
        task_id: TaskId,
        sha: &str,
        actor: &ActorContext,
    ) -> Result<Value, StoreError> {
        let requested = json!({"final_commit_sha":sha}).to_string();
        match self.set_final_commit_inner(task_id, sha, actor) {
            Ok(value) => Ok(value),
            Err(error) => {
                if is_expected_extension_rejection(&error) {
                    return Err(error);
                }
                let code = extension_error_code(&error);
                let target = if matches!(&error, StoreError::TaskNotFound(_)) {
                    None
                } else {
                    Some(task_id)
                };
                self.reject_operation(
                    target,
                    actor,
                    "task.commit.finalize",
                    code,
                    Some(requested),
                    error,
                )
            }
        }
    }

    fn external_reference_add_inner(
        &self,
        task_id: TaskId,
        namespace: &str,
        value: &str,
        relation: &str,
        scope: &str,
        actor: &ActorContext,
    ) -> Result<Value, StoreError> {
        if namespace.trim().is_empty()
            || namespace.chars().count() > 128
            || value.trim().is_empty()
            || value.chars().count() > 512
            || relation.trim().is_empty()
            || relation.chars().count() > 128
            || !matches!(scope, "task" | "project")
        {
            return Err(StoreError::InvalidTask(
                "Invalid external reference fields".into(),
            ));
        }
        let mut connection = self.store.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&tx, task_id)?;
        let task = load_task(&tx, task_id)?;
        if task.archived_at.is_some() {
            return Err(StoreError::TaskArchived);
        }
        let mut statement = tx.prepare(
            "SELECT reference_id, task_id, relation, scope FROM task_external_references
             WHERE namespace = ?1 AND value = ?2 AND removed_at IS NULL",
        )?;
        let existing = statement
            .query_map(params![namespace.trim(), value.trim()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        for (reference_id, existing_task, existing_relation, existing_scope) in existing {
            if existing_task == task_id.get() {
                if existing_relation == relation.trim() && existing_scope == scope {
                    record_extension_noop(
                        &tx,
                        task_id,
                        actor,
                        "task.external-ref.add",
                        &json!({"reference_id": reference_id, "no_op": true}).to_string(),
                    )?;
                    let response = json!({"reference_id": reference_id, "task_id": task_id,
                        "namespace": namespace.trim(), "value": value.trim(),
                        "relation": relation.trim(), "scope": scope, "no_op": true});
                    self.persist_api_response(&tx, &response)?;
                    tx.commit()?;
                    return Ok(response);
                }
                return Err(StoreError::InvalidTask("external_ref_conflict".into()));
            }
            if scope == "project" || existing_scope == "project" {
                return Err(StoreError::InvalidTask("external_ref_conflict".into()));
            }
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|e| StoreError::InvalidTask(format!("Cannot generate reference ID: {e}")))?;
        let reference_id = hex::encode(bytes);
        let now = now_string();
        let before = snapshot_json(&tx, &task)?;
        tx.execute(
            "INSERT INTO task_external_references(reference_id, task_id, namespace, value, relation, scope, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![reference_id, task_id.get(), namespace.trim(), value.trim(), relation.trim(), scope, now],
        )?;
        record_extension_change(&tx, task_id, actor, "task.external-ref.add", &before, &now)?;
        let response = json!({"reference_id": reference_id, "task_id": task_id,
            "namespace": namespace.trim(), "value": value.trim(),
            "relation": relation.trim(), "scope": scope, "no_op": false});
        self.persist_api_response(&tx, &response)?;
        tx.commit()?;
        Ok(response)
    }

    pub fn external_reference_list(
        &self,
        task_id: TaskId,
        include_removed: bool,
    ) -> Result<Value, StoreError> {
        let mut connection = self.store.connection()?;
        let tx = connection.transaction()?;
        let sql = if include_removed {
            "SELECT reference_id, namespace, value, relation, scope, created_at, removed_at, removed_by
             FROM task_external_references WHERE task_id = ?1 ORDER BY created_at, reference_id"
        } else {
            "SELECT reference_id, namespace, value, relation, scope, created_at, removed_at, removed_by
             FROM task_external_references WHERE task_id = ?1 AND removed_at IS NULL ORDER BY created_at, reference_id"
        };
        let _task = load_task(&tx, task_id)?;
        let mut statement = tx.prepare(sql)?;
        let rows = statement.query_map(params![task_id.get()], |row| Ok(json!({
            "reference_id": row.get::<_, String>(0)?, "namespace": row.get::<_, String>(1)?,
            "value": row.get::<_, String>(2)?, "relation": row.get::<_, String>(3)?,
            "scope": row.get::<_, String>(4)?, "created_at": row.get::<_, String>(5)?,
            "removed_at": row.get::<_, Option<String>>(6)?, "removed_by": row.get::<_, Option<String>>(7)?
        })))?.collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        tx.commit()?;
        Ok(json!({"references": rows}))
    }

    fn external_reference_remove_inner(
        &self,
        task_id: TaskId,
        reference_id: &str,
        actor: &ActorContext,
    ) -> Result<Value, StoreError> {
        let mut connection = self.store.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&tx, task_id)?;
        let task = load_task(&tx, task_id)?;
        if task.archived_at.is_some() {
            return Err(StoreError::TaskArchived);
        }
        let state: Option<Option<String>> = tx.query_row(
            "SELECT removed_at FROM task_external_references WHERE reference_id = ?1 AND task_id = ?2",
            params![reference_id, task_id.get()], |row| row.get(0)
        ).optional()?;
        let removed_at =
            state.ok_or_else(|| StoreError::InvalidTask("external_ref_not_found".into()))?;
        if removed_at.is_some() {
            record_extension_noop(
                &tx,
                task_id,
                actor,
                "task.external-ref.remove",
                &json!({"reference_id": reference_id, "no_op": true}).to_string(),
            )?;
            let response = json!({"reference_id": reference_id, "no_op": true});
            self.persist_api_response(&tx, &response)?;
            tx.commit()?;
            return Ok(response);
        }
        let now = now_string();
        let before = snapshot_json(&tx, &task)?;
        tx.execute(
            "UPDATE task_external_references SET removed_at = ?1, removed_by = ?2
             WHERE reference_id = ?3 AND task_id = ?4",
            params![now, actor.actor_id().as_str(), reference_id, task_id.get()],
        )?;
        record_extension_change(
            &tx,
            task_id,
            actor,
            "task.external-ref.remove",
            &before,
            &now,
        )?;
        let response = json!({"reference_id": reference_id, "no_op": false});
        self.persist_api_response(&tx, &response)?;
        tx.commit()?;
        Ok(response)
    }

    // Private helper called only by review_add; a struct would add no reuse benefit.
    #[allow(clippy::too_many_arguments)]
    fn review_add_inner(
        &self,
        task_id: TaskId,
        review_id: &str,
        version_no: i64,
        reviewer: &str,
        outcome: &str,
        comments: &[Value],
        actor: &ActorContext,
    ) -> Result<Value, StoreError> {
        if review_id.trim().is_empty()
            || review_id.chars().count() > 128
            || reviewer.trim().is_empty()
            || reviewer.chars().count() > 256
            || version_no <= 0
            || !matches!(outcome, "approved" | "changes_requested")
        {
            return Err(StoreError::InvalidTask("Invalid review fields".into()));
        }
        let comments_json = serde_json::to_string(comments)
            .map_err(|e| StoreError::InvalidTask(format!("Invalid review comments: {e}")))?;
        let mut connection = self.store.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&tx, task_id)?;
        let task = load_task(&tx, task_id)?;
        if task.archived_at.is_some() {
            return Err(StoreError::TaskArchived);
        }
        let existing: Option<(i64, String, String, String, String, String)> = tx.query_row(
            "SELECT version_no, reviewer, outcome, comments_json, actor_id, created_at FROM task_reviews
             WHERE task_id = ?1 AND review_id = ?2",
            params![task_id.get(), review_id.trim()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
        ).optional()?;
        if let Some((v, r, o, c, a, created_at)) = existing {
            if v == version_no
                && r == reviewer.trim()
                && o == outcome
                && c == comments_json
                && a == actor.actor_id().as_str()
            {
                record_extension_noop(
                    &tx,
                    task_id,
                    actor,
                    "task.review.add",
                    &json!({"review_id": review_id, "no_op": true}).to_string(),
                )?;
                let revision_count: i64 = tx.query_row(
                    "SELECT revision_count FROM tasks WHERE task_id = ?1",
                    params![task_id.get()],
                    |row| row.get(0),
                )?;
                let task_version_no: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(version_no), 0) FROM task_versions WHERE task_id = ?1",
                    params![task_id.get()],
                    |row| row.get(0),
                )?;
                let response = json!({"review_id": review_id, "task_id": task_id, "reviewed_version_no": version_no,
                    "task_version_no": task_version_no, "revision_count": revision_count,
                    "reviewer": reviewer.trim(), "outcome": outcome, "comments": comments,
                    "actor_id": a, "created_at": created_at, "no_op": true});
                self.persist_api_response(&tx, &response)?;
                tx.commit()?;
                return Ok(response);
            }
            return Err(StoreError::InvalidTask("review_id_conflict".into()));
        }
        let version_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_versions WHERE task_id = ?1 AND version_no = ?2)",
            params![task_id.get(), version_no],
            |row| row.get(0),
        )?;
        if !version_exists {
            return Err(StoreError::InvalidTask("review_version_not_found".into()));
        }
        let now = now_string();
        let before = snapshot_json(&tx, &task)?;
        tx.execute(
            "INSERT INTO task_reviews(task_id, review_id, version_no, reviewer, outcome, comments_json, actor_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![task_id.get(), review_id.trim(), version_no, reviewer.trim(), outcome,
                comments_json, actor.actor_id().as_str(), now],
        )?;
        if outcome == "changes_requested" {
            tx.execute(
                "UPDATE tasks SET revision_count = revision_count + 1 WHERE task_id = ?1",
                params![task_id.get()],
            )?;
        }
        record_extension_change(&tx, task_id, actor, "task.review.add", &before, &now)?;
        let task_version_no = next_version_no(&tx, task_id)? - 1;
        let revision_count: i64 = tx.query_row(
            "SELECT revision_count FROM tasks WHERE task_id = ?1",
            params![task_id.get()],
            |row| row.get(0),
        )?;
        let response = json!({"review_id": review_id, "task_id": task_id, "reviewed_version_no": version_no,
            "task_version_no": task_version_no, "revision_count": revision_count,
            "reviewer": reviewer.trim(), "outcome": outcome, "comments": comments,
            "actor_id": actor.actor_id().as_str(), "created_at": now, "no_op": false});
        self.persist_api_response(&tx, &response)?;
        tx.commit()?;
        Ok(response)
    }

    pub fn review_list(
        &self,
        task_id: TaskId,
        before_record_id: Option<i64>,
        limit: Option<usize>,
    ) -> Result<Value, StoreError> {
        let limit = limit.unwrap_or(100).min(i64::MAX as usize);
        if limit == 0 {
            return Err(StoreError::InvalidTask(
                "limit must be a positive integer".into(),
            ));
        }
        if before_record_id.is_some_and(|value| value <= 0) {
            return Err(StoreError::InvalidTask(
                "before_record_id must be a positive integer".into(),
            ));
        }
        let mut connection = self.store.connection()?;
        let tx = connection.transaction()?;
        let _task = load_task(&tx, task_id)?;
        let mut statement = tx.prepare(
            "SELECT review_record_id, review_id, version_no, reviewer, outcome, comments_json, actor_id, created_at
             FROM task_reviews WHERE task_id = ?1 AND (?2 IS NULL OR review_record_id < ?2)
             ORDER BY review_record_id DESC LIMIT ?3"
        )?;
        let rows = statement.query_map(params![task_id.get(), before_record_id, limit as i64], |row| {
            let comments: String = row.get(5)?;
            let comments: Value = serde_json::from_str(&comments).map_err(|e|
                rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e)))?;
            Ok(json!({"record_id": row.get::<_, i64>(0)?, "review_id": row.get::<_, String>(1)?,
                "version_no": row.get::<_, i64>(2)?, "reviewer": row.get::<_, String>(3)?,
                "outcome": row.get::<_, String>(4)?, "comments": comments,
                "actor_id": row.get::<_, String>(6)?, "created_at": row.get::<_, String>(7)?}))
        })?.collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        tx.commit()?;
        Ok(json!({"reviews": rows}))
    }

    fn set_final_commit_inner(
        &self,
        task_id: TaskId,
        sha: &str,
        actor: &ActorContext,
    ) -> Result<Value, StoreError> {
        if !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(StoreError::InvalidTask(
                "Invalid full Git commit SHA".into(),
            ));
        }
        let sha = sha.to_ascii_lowercase();
        let mut connection = self.store.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.check_lock(&tx, task_id)?;
        let task = load_task(&tx, task_id)?;
        if task.archived_at.is_some() {
            return Err(StoreError::TaskArchived);
        }
        let current: Option<String> = tx.query_row(
            "SELECT final_commit_sha FROM tasks WHERE task_id = ?1",
            params![task_id.get()],
            |row| row.get(0),
        )?;
        if current.as_deref() == Some(sha.as_str()) {
            record_extension_noop(
                &tx,
                task_id,
                actor,
                "task.commit.finalize",
                &json!({"final_commit_sha": sha, "no_op": true}).to_string(),
            )?;
            let task_version_no: i64 = tx.query_row(
                "SELECT COALESCE(MAX(version_no), 0) FROM task_versions WHERE task_id = ?1",
                params![task_id.get()],
                |row| row.get(0),
            )?;
            let response = json!({"task_id": task_id, "final_commit_sha": sha,
                "task_version_no": task_version_no, "no_op": true});
            self.persist_api_response(&tx, &response)?;
            tx.commit()?;
            return Ok(response);
        }
        if task.outcome.is_some() {
            return Err(StoreError::TaskTerminal);
        }
        if current.is_some() {
            let last_set: Option<i64> = tx.query_row(
                "SELECT MAX(event_id) FROM operation_history WHERE task_id = ?1 AND operation = 'task.commit.finalize' AND outcome = 'succeeded' AND details_json IS NULL",
                params![task_id.get()], |row| row.get(0)
            )?;
            let reopened_after_set: bool = match last_set {
                // Reopens are recorded as `task.status.set` since the unified
                // status operation; legacy `task.reopen` rows still count.
                Some(event_id) => tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM operation_history WHERE task_id = ?1
                     AND operation IN ('task.reopen', 'task.status.set')
                     AND outcome = 'succeeded' AND event_id > ?2)",
                    params![task_id.get(), event_id],
                    |row| row.get(0),
                )?,
                None => false,
            };
            if !reopened_after_set {
                return Err(StoreError::TaskTerminal);
            }
        }
        let now = now_string();
        let before = snapshot_json(&tx, &task)?;
        tx.execute(
            "UPDATE tasks SET final_commit_sha = ?1 WHERE task_id = ?2",
            params![sha, task_id.get()],
        )?;
        record_extension_change(&tx, task_id, actor, "task.commit.finalize", &before, &now)?;
        let task_version_no = next_version_no(&tx, task_id)? - 1;
        let response = json!({"task_id": task_id, "final_commit_sha": sha,
            "task_version_no": task_version_no, "no_op": false});
        self.persist_api_response(&tx, &response)?;
        tx.commit()?;
        Ok(response)
    }

    pub fn extension_metadata(&self, task_id: TaskId) -> Result<Value, StoreError> {
        let mut connection = self.store.connection()?;
        let tx = connection.transaction()?;
        let (revision_count, final_commit_sha): (i64, Option<String>) = tx.query_row(
            "SELECT revision_count, final_commit_sha FROM tasks WHERE task_id = ?1",
            params![task_id.get()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let mut statement = tx.prepare(
            "SELECT reference_id, namespace, value, relation, scope, created_at
             FROM task_external_references WHERE task_id = ?1 AND removed_at IS NULL
             ORDER BY created_at, reference_id",
        )?;
        let external_references = statement
            .query_map(params![task_id.get()], |row| {
                Ok(json!({
                    "reference_id": row.get::<_, String>(0)?, "namespace": row.get::<_, String>(1)?,
                    "value": row.get::<_, String>(2)?, "relation": row.get::<_, String>(3)?,
                    "scope": row.get::<_, String>(4)?, "created_at": row.get::<_, String>(5)?
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        tx.commit()?;
        Ok(
            json!({"revision_count": revision_count, "final_commit_sha": final_commit_sha,
            "external_references": external_references}),
        )
    }
}

fn api_task_value(transaction: &Transaction<'_>, task: &Task) -> Result<Value, StoreError> {
    let (revision_count, final_commit_sha): (i64, Option<String>) = transaction.query_row(
        "SELECT revision_count,final_commit_sha FROM tasks WHERE task_id=?1",
        params![task.id.get()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut statement = transaction.prepare(
        "SELECT reference_id,namespace,value,relation,scope,created_at
         FROM task_external_references WHERE task_id=?1 AND removed_at IS NULL
         ORDER BY created_at,reference_id",
    )?;
    let external_references = statement
        .query_map(params![task.id.get()], |row| {
            Ok(json!({
                "reference_id": row.get::<_, String>(0)?,
                "namespace": row.get::<_, String>(1)?,
                "value": row.get::<_, String>(2)?,
                "relation": row.get::<_, String>(3)?,
                "scope": row.get::<_, String>(4)?,
                "created_at": row.get::<_, String>(5)?
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut value = serde_json::to_value(task)
        .map_err(|error| StoreError::InvalidConfig(format!("Cannot serialize task: {error}")))?;
    let object = value.as_object_mut().expect("Task serializes as an object");
    object.insert("revision_count".into(), json!(revision_count));
    object.insert("final_commit_sha".into(), json!(final_commit_sha));
    object.insert("external_references".into(), json!(external_references));
    Ok(value)
}

fn record_extension_noop(
    tx: &Transaction<'_>,
    task_id: TaskId,
    actor: &ActorContext,
    operation: &str,
    details: &str,
) -> Result<(), StoreError> {
    let now = now_string();
    insert_history(
        tx,
        Some(task_id),
        actor.actor_id().as_str(),
        &now,
        operation,
        None,
        None,
        HistoryOutcome::Succeeded,
        None,
        Some(details),
        None,
    )
}

fn is_expected_extension_rejection(error: &StoreError) -> bool {
    matches!(error, StoreError::InvalidTask(message) if matches!(
        message.as_str(),
        "external_ref_conflict" | "external_ref_not_found" |
        "review_id_conflict" | "review_version_not_found"
    ))
}

fn extension_error_code(error: &StoreError) -> &'static str {
    match error {
        StoreError::TaskNotFound(_) => "task_not_found",
        StoreError::TaskTerminal => "task_terminal",
        StoreError::TaskArchived => "task_archived",
        StoreError::TaskLocked => "task_locked",
        StoreError::LockCredentialRequired => "task_locked",
        StoreError::LockExpired => "lock_expired",
        StoreError::StaleLock => "stale_lock",
        StoreError::InvalidTask(message) if message == "external_ref_conflict" => {
            "external_ref_conflict"
        }
        StoreError::InvalidTask(message) if message == "external_ref_not_found" => {
            "external_ref_not_found"
        }
        StoreError::InvalidTask(message) if message == "review_id_conflict" => "review_id_conflict",
        StoreError::InvalidTask(message) if message == "review_version_not_found" => {
            "review_version_not_found"
        }
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
            if code.code == rusqlite::ErrorCode::DatabaseBusy
                || code.code == rusqlite::ErrorCode::DatabaseLocked =>
        {
            "store_busy"
        }
        StoreError::Io(_) => "io_error",
        _ => "invalid_request",
    }
}

fn record_extension_change(
    tx: &Transaction<'_>,
    task_id: TaskId,
    actor: &ActorContext,
    operation: &str,
    previous: &str,
    now: &str,
) -> Result<(), StoreError> {
    tx.execute(
        "UPDATE tasks SET updated_at = ?1 WHERE task_id = ?2",
        params![now, task_id.get()],
    )?;
    let updated_task = load_task(tx, task_id)?;
    let requested = snapshot_json(tx, &updated_task)?;
    let version_no = next_version_no(tx, task_id)?;
    insert_version(
        tx,
        task_id,
        version_no,
        &requested,
        now,
        actor.actor_id().as_str(),
    )?;
    insert_history(
        tx,
        Some(task_id),
        actor.actor_id().as_str(),
        now,
        operation,
        Some(previous),
        Some(&requested),
        HistoryOutcome::Succeeded,
        None,
        None,
        None,
    )?;
    Ok(())
}

fn persist_task_change(
    transaction: &Transaction<'_>,
    previous: &Task,
    mut updated: Task,
    actor: &ActorContext,
    operation: &str,
    details_json: Option<&str>,
    config_revision: Option<&str>,
) -> Result<Task, StoreError> {
    let now = now_string();
    updated.updated_at = now.clone();
    transaction.execute(
        "UPDATE tasks
         SET title = ?1, status_id = ?2, outcome = ?3, body = ?4, updated_at = ?5,
             archived_at = ?6, archived_by = ?7
         WHERE task_id = ?8",
        params![
            updated.title.trim(),
            updated.status_id.as_str(),
            outcome_as_str(updated.outcome),
            updated.body,
            now,
            updated.archived_at,
            updated.archived_by.as_ref().map(ActorId::as_str),
            updated.id.get()
        ],
    )?;
    transaction.execute(
        "DELETE FROM task_labels WHERE task_id = ?1",
        params![updated.id.get()],
    )?;
    transaction.execute(
        "DELETE FROM task_commit_refs WHERE task_id = ?1",
        params![updated.id.get()],
    )?;
    insert_labels(transaction, updated.id, &updated.labels)?;
    insert_commit_refs(transaction, updated.id, &updated.commit_refs)?;

    let persisted = load_task(transaction, updated.id)?;
    let previous_snapshot = snapshot_json(transaction, previous)?;
    let requested_snapshot = snapshot_json(transaction, &persisted)?;
    let version_no = next_version_no(transaction, persisted.id)?;
    insert_version(
        transaction,
        persisted.id,
        version_no,
        &requested_snapshot,
        &now,
        actor.actor_id().as_str(),
    )?;
    insert_history(
        transaction,
        Some(persisted.id),
        actor.actor_id().as_str(),
        &now,
        operation,
        Some(&previous_snapshot),
        Some(&requested_snapshot),
        HistoryOutcome::Succeeded,
        None,
        details_json,
        config_revision,
    )?;
    Ok(persisted)
}

fn same_task_state(current: &Task, requested: &Task) -> bool {
    current.title == requested.title.trim()
        && current.status_id == requested.status_id
        && current.outcome == requested.outcome
        && current.body == requested.body
        && current.labels
            == requested
                .labels
                .iter()
                .map(|label| label.trim().to_owned())
                .collect::<Vec<_>>()
        && current.commit_refs == requested.commit_refs
        && current.dependencies == requested.dependencies
        && current.archived_at == requested.archived_at
        && current.archived_by == requested.archived_by
}

fn load_task(connection: &Connection, id: TaskId) -> Result<Task, StoreError> {
    let row = connection
        .query_row(
            "SELECT t.title, t.status_id, t.outcome, t.body, t.created_at, t.updated_at,
                     t.archived_at, t.archived_by, m.group_id
             FROM tasks t LEFT JOIN task_group_members m ON m.task_id = t.task_id
             WHERE t.task_id = ?1",
            params![id.get()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            },
        )
        .optional()?
        .ok_or(StoreError::TaskNotFound(id.get()))?;

    let labels = {
        let mut statement = connection
            .prepare("SELECT label FROM task_labels WHERE task_id = ?1 ORDER BY position ASC")?;
        let rows = statement.query_map(params![id.get()], |row| row.get(0))?;
        rows.collect::<Result<Vec<String>, _>>()?
    };
    let commit_refs = {
        let mut statement = connection
            .prepare("SELECT sha FROM task_commit_refs WHERE task_id = ?1 ORDER BY position ASC")?;
        let rows = statement.query_map(params![id.get()], |row| row.get(0))?;
        rows.collect::<Result<Vec<String>, _>>()?
    };

    let dependencies = {
        let mut statement = connection.prepare(
            "SELECT depends_on_task_id FROM task_dependencies
             WHERE task_id = ?1 ORDER BY depends_on_task_id ASC",
        )?;
        let rows = statement.query_map(params![id.get()], |row| row.get::<_, i64>(0))?;
        rows.map(|row| {
            let raw_id = row?;
            TaskId::new(raw_id).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Integer,
                    Box::new(error),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?
    };

    let outcome = match row.2.as_deref() {
        None => None,
        Some("completed") => Some(TaskOutcome::Completed),
        Some("cancelled") => Some(TaskOutcome::Cancelled),
        Some(value) => {
            return Err(StoreError::InvalidTask(format!(
                "Task #{} has unknown outcome '{}'",
                id.get(),
                value
            )));
        }
    };

    Ok(Task {
        id,
        title: row.0,
        status_id: StatusId::new(row.1)
            .map_err(|error| StoreError::InvalidTask(error.to_string()))?,
        outcome,
        body: row.3,
        created_at: row.4,
        updated_at: row.5,
        archived_at: row.6,
        archived_by: row
            .7
            .map(ActorId::new)
            .transpose()
            .map_err(|error| StoreError::InvalidTask(error.to_string()))?,
        labels,
        commit_refs,
        dependencies,
        group_id: row.8,
    })
}

fn snapshot_json(connection: &Connection, task: &Task) -> Result<String, StoreError> {
    let revision_count: i64 = connection.query_row(
        "SELECT revision_count FROM tasks WHERE task_id = ?1",
        params![task.id.get()],
        |row| row.get(0),
    )?;
    let final_commit_sha: Option<String> = connection.query_row(
        "SELECT final_commit_sha FROM tasks WHERE task_id = ?1",
        params![task.id.get()],
        |row| row.get(0),
    )?;
    let external_references = {
        let mut statement = connection.prepare(
            "SELECT reference_id, namespace, value, relation, scope, created_at, removed_at, removed_by
             FROM task_external_references WHERE task_id = ?1 ORDER BY created_at, reference_id"
        )?;
        let rows = statement.query_map(params![task.id.get()], |row| Ok(json!({
            "reference_id": row.get::<_, String>(0)?, "namespace": row.get::<_, String>(1)?,
            "value": row.get::<_, String>(2)?, "relation": row.get::<_, String>(3)?,
            "scope": row.get::<_, String>(4)?, "created_at": row.get::<_, String>(5)?,
            "removed_at": row.get::<_, Option<String>>(6)?, "removed_by": row.get::<_, Option<String>>(7)?
        })))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let reviews = {
        let mut statement = connection.prepare(
            "SELECT review_record_id, review_id, version_no, reviewer, outcome, comments_json, actor_id, created_at
             FROM task_reviews WHERE task_id = ?1 ORDER BY review_record_id"
        )?;
        let rows = statement
            .query_map(params![task.id.get()], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(
                |(
                    record_id,
                    review_id,
                    version_no,
                    reviewer,
                    outcome,
                    comments_json,
                    actor_id,
                    created_at,
                )| {
                    let comments =
                        serde_json::from_str::<Value>(&comments_json).map_err(|error| {
                            StoreError::InvalidTask(format!(
                                "Invalid stored review comments: {error}"
                            ))
                        })?;
                    Ok(json!({
                        "record_id": record_id, "review_id": review_id, "version_no": version_no,
                        "reviewer": reviewer, "outcome": outcome, "comments": comments,
                        "actor_id": actor_id, "created_at": created_at
                    }))
                },
            )
            .collect::<Result<Vec<_>, StoreError>>()?
    };
    let snapshot = TaskSnapshot {
        task_id: task.id,
        title: task.title.clone(),
        status_id: task.status_id.clone(),
        outcome: task.outcome,
        body: task.body.clone(),
        created_at: task.created_at.clone(),
        updated_at: task.updated_at.clone(),
        archived_at: task.archived_at.clone(),
        archived_by: task.archived_by.clone(),
        labels: task.labels.clone(),
        commit_refs: task.commit_refs.clone(),
        dependencies: task.dependencies.clone(),
        revision_count,
        final_commit_sha,
        external_references,
        reviews,
    };
    serde_json::to_string(&snapshot).map_err(|error| {
        StoreError::InvalidTask(format!("Cannot serialize task snapshot: {error}"))
    })
}

fn insert_version(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    version_no: i64,
    snapshot_json: &str,
    created_at: &str,
    actor_id: &str,
) -> Result<(), StoreError> {
    transaction.execute(
        "INSERT INTO task_versions(task_id, version_no, snapshot_json, created_at, actor_id)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            task_id.get(),
            version_no,
            snapshot_json,
            created_at,
            actor_id
        ],
    )?;
    Ok(())
}

fn next_version_no(transaction: &Transaction<'_>, task_id: TaskId) -> Result<i64, StoreError> {
    let current: i64 = transaction.query_row(
        "SELECT COALESCE(MAX(version_no), 0) FROM task_versions WHERE task_id = ?1",
        params![task_id.get()],
        |row| row.get(0),
    )?;
    Ok(current + 1)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn insert_history(
    transaction: &Transaction<'_>,
    task_id: Option<TaskId>,
    actor_id: &str,
    occurred_at: &str,
    operation: &str,
    previous_json: Option<&str>,
    requested_json: Option<&str>,
    outcome: HistoryOutcome,
    error_code: Option<&str>,
    details_json: Option<&str>,
    config_revision: Option<&str>,
) -> Result<(), StoreError> {
    transaction.execute(
        "INSERT INTO operation_history(
            task_id, actor_id, occurred_at, operation, previous_json,
            requested_json, outcome, error_code, details_json, config_revision
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            task_id.map(TaskId::get),
            actor_id,
            occurred_at,
            operation,
            previous_json,
            requested_json,
            outcome.as_str(),
            error_code,
            details_json,
            config_revision
        ],
    )?;
    Ok(())
}

fn map_version(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskVersion> {
    let version_id = row.get(0)?;
    let raw_task_id: i64 = row.get(1)?;
    let version_no = row.get(2)?;
    let snapshot_json = row.get(3)?;
    let created_at = row.get(4)?;
    let actor_raw: String = row.get(5)?;
    let task_id = TaskId::new(raw_task_id).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Integer,
            Box::new(error),
        )
    })?;
    let actor_id = ActorId::new(actor_raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(error))
    })?;

    Ok(TaskVersion {
        version_id,
        task_id,
        version_no,
        snapshot_json,
        created_at,
        actor_id,
    })
}

fn map_history(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    let raw_task_id: Option<i64> = row.get(1)?;
    let actor_raw: String = row.get(2)?;
    let outcome_raw: String = row.get(7)?;
    let task_id = raw_task_id.map(TaskId::new).transpose().map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Integer,
            Box::new(error),
        )
    })?;
    let actor_id = ActorId::new(actor_raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let outcome = HistoryOutcome::parse(&outcome_raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(error))
    })?;

    Ok(HistoryEntry {
        event_id: row.get(0)?,
        task_id,
        actor_id,
        occurred_at: row.get(3)?,
        operation: row.get(4)?,
        previous_json: row.get(5)?,
        requested_json: row.get(6)?,
        outcome,
        error_code: row.get(8)?,
        details_json: row.get(9)?,
        config_revision: row.get(10)?,
        fencing_generation: row.get(11)?,
    })
}

fn validate_task_input(
    title: &str,
    labels: &[String],
    commit_refs: &[String],
) -> Result<(), StoreError> {
    if title.trim().is_empty() {
        return Err(StoreError::InvalidTask(
            "Task title must contain a non-whitespace character".into(),
        ));
    }

    let mut label_keys = HashSet::new();
    for label in labels {
        if label.trim().is_empty() {
            return Err(StoreError::InvalidTask(
                "Task labels must contain a non-whitespace character".into(),
            ));
        }
        let key = label.trim().to_lowercase();
        if !label_keys.insert(key) {
            return Err(StoreError::InvalidTask(
                "Task labels must be unique after normalization".into(),
            ));
        }
    }

    let mut commits = HashSet::new();
    for sha in commit_refs {
        let valid_length = sha.len() == 40 || sha.len() == 64;
        if !valid_length
            || !sha
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(StoreError::InvalidTask(format!(
                "Invalid Git commit SHA '{sha}'"
            )));
        }
        if !commits.insert(sha) {
            return Err(StoreError::InvalidTask(
                "Git commit references must be unique".into(),
            ));
        }
    }

    Ok(())
}

fn insert_labels(
    connection: &Connection,
    task_id: TaskId,
    labels: &[String],
) -> Result<(), StoreError> {
    for (position, label) in labels.iter().enumerate() {
        connection.execute(
            "INSERT INTO task_labels(task_id, position, label, label_key)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                task_id.get(),
                position as i64,
                label.trim(),
                label.trim().to_lowercase()
            ],
        )?;
    }
    Ok(())
}

fn insert_commit_refs(
    connection: &Connection,
    task_id: TaskId,
    commit_refs: &[String],
) -> Result<(), StoreError> {
    for (position, sha) in commit_refs.iter().enumerate() {
        connection.execute(
            "INSERT INTO task_commit_refs(task_id, position, sha)
             VALUES (?1, ?2, ?3)",
            params![task_id.get(), position as i64, sha],
        )?;
    }
    Ok(())
}

fn outcome_as_str(outcome: Option<TaskOutcome>) -> Option<&'static str> {
    match outcome {
        None => None,
        Some(TaskOutcome::Completed) => Some("completed"),
        Some(TaskOutcome::Cancelled) => Some("cancelled"),
    }
}

fn push_change<T: Serialize + PartialEq>(
    changes: &mut Vec<TaskFieldChange>,
    field: &str,
    before: &T,
    after: &T,
) -> Result<(), StoreError> {
    if before != after {
        changes.push(TaskFieldChange {
            field: field.to_owned(),
            before: serde_json::to_value(before)
                .map_err(|error| StoreError::InvalidTask(error.to_string()))?,
            after: serde_json::to_value(after)
                .map_err(|error| StoreError::InvalidTask(error.to_string()))?,
        });
    }
    Ok(())
}

pub(super) fn now_string() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}
