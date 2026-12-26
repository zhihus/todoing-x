use super::{NewTask, Store, StoreError, TaskRepository};
use crate::{
    config::{ProjectConfig, StatusDefinition, StatusTransition},
    domain::{ActorContext, ActorId, ProjectId, StatusId, TaskOutcome},
};
use tempfile::tempdir;

fn actor() -> ActorContext {
    ActorContext::new(ActorId::new("agent:status-tests").unwrap())
}

fn repository(config: ProjectConfig) -> (tempfile::TempDir, TaskRepository) {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), ProjectId::new("status-tests").unwrap()).unwrap();
    (root, TaskRepository::new(store, config).unwrap())
}

fn new_task(title: &str) -> NewTask {
    NewTask {
        title: title.into(),
        status_id: StatusId::new("todo").unwrap(),
        outcome: None,
        body: String::new(),
        labels: vec![],
        commit_refs: vec![],
        cancel_reason: None,
    }
}

/// Default board extended with a cancelled-outcome status so terminal
/// operations have somewhere to land.
fn four_status_config() -> ProjectConfig {
    ProjectConfig {
        statuses: vec![
            StatusDefinition::new("todo", "To Do"),
            StatusDefinition::new("in_progress", "In Progress"),
            StatusDefinition::with_outcome("done", "Done", TaskOutcome::Completed),
            StatusDefinition::with_outcome("cancelled", "Cancelled", TaskOutcome::Cancelled),
        ],
        transitions: vec![
            StatusTransition::new("todo", "in_progress"),
            StatusTransition::new("in_progress", "done"),
            StatusTransition::new("todo", "cancelled"),
            StatusTransition::new("in_progress", "cancelled"),
        ],
        ..ProjectConfig::default()
    }
}

#[test]
fn configured_transition_changes_status_and_records_config_revision() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository.create(new_task("workflow"), &actor()).unwrap();

    let updated = repository
        .set_status(
            task.id,
            StatusId::new("in_progress").unwrap(),
            None,
            &actor(),
        )
        .unwrap();

    assert_eq!(updated.status_id.as_str(), "in_progress");
    assert_eq!(updated.outcome, None);
    let history = repository.get_history(task.id).unwrap();
    assert_eq!(history[1].operation, "task.status.set");
    assert!(history[1].config_revision.is_some());
}

#[test]
fn entering_a_status_with_completed_outcome_sets_task_outcome() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository.create(new_task("workflow"), &actor()).unwrap();
    let in_progress = repository
        .set_status(
            task.id,
            StatusId::new("in_progress").unwrap(),
            None,
            &actor(),
        )
        .unwrap();

    let completed = repository
        .set_status(
            in_progress.id,
            StatusId::new("done").unwrap(),
            None,
            &actor(),
        )
        .unwrap();

    assert_eq!(completed.status_id.as_str(), "done");
    assert_eq!(completed.outcome, Some(TaskOutcome::Completed));
}

#[test]
fn terminal_task_cannot_use_normal_status_transition_or_update() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository.create(new_task("workflow"), &actor()).unwrap();
    repository.complete(task.id, &actor()).unwrap();

    assert!(matches!(
        repository.set_status(
            task.id,
            StatusId::new("in_progress").unwrap(),
            None,
            &actor()
        ),
        Err(StoreError::TaskTerminal)
    ));

    let mut edited = repository.get(task.id).unwrap();
    edited.status_id = StatusId::new("in_progress").unwrap();
    assert!(matches!(
        repository.update(&edited, &actor()),
        Err(StoreError::TaskTerminal)
    ));
}

#[test]
fn complete_from_todo_and_in_progress_lands_in_completed_outcome_status() {
    let (_root, repository) = repository(four_status_config());
    let task = repository.create(new_task("from todo"), &actor()).unwrap();

    let completed = repository.complete(task.id, &actor()).unwrap();
    assert_eq!(completed.status_id.as_str(), "done");
    assert_eq!(completed.outcome, Some(TaskOutcome::Completed));

    let other = repository
        .create(new_task("from in_progress"), &actor())
        .unwrap();
    let in_progress = repository
        .set_status(
            other.id,
            StatusId::new("in_progress").unwrap(),
            None,
            &actor(),
        )
        .unwrap();
    let completed = repository.complete(in_progress.id, &actor()).unwrap();
    assert_eq!(completed.status_id.as_str(), "done");
    assert_eq!(completed.outcome, Some(TaskOutcome::Completed));
}

#[test]
fn cancel_lands_in_cancelled_outcome_status_and_requires_reason() {
    let (_root, repository) = repository(four_status_config());
    let task = repository.create(new_task("cancel me"), &actor()).unwrap();

    let cancelled = repository
        .cancel(task.id, Some("no longer needed"), &actor())
        .unwrap();
    assert_eq!(cancelled.status_id.as_str(), "cancelled");
    assert_eq!(cancelled.outcome, Some(TaskOutcome::Cancelled));

    let other = repository.create(new_task("no reason"), &actor()).unwrap();
    assert!(matches!(
        repository.cancel(other.id, None, &actor()),
        Err(StoreError::ReasonRequired { .. })
    ));
    let untouched = repository.get(other.id).unwrap();
    assert_eq!(untouched.status_id.as_str(), "todo");
    assert_eq!(untouched.outcome, None);
}

#[test]
fn backward_move_without_reason_is_rejected_with_reason_required_and_hint() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository.create(new_task("backward"), &actor()).unwrap();
    repository
        .set_status(
            task.id,
            StatusId::new("in_progress").unwrap(),
            None,
            &actor(),
        )
        .unwrap();

    let error = repository
        .set_status(task.id, StatusId::new("todo").unwrap(), None, &actor())
        .unwrap_err();
    assert!(
        matches!(error, StoreError::ReasonRequired { .. }),
        "a backward move without a reason must fail with reason_required, got {error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("--reason"),
        "the refusal must name the --reason flag: {message}"
    );

    let unchanged = repository.get(task.id).unwrap();
    assert_eq!(unchanged.status_id.as_str(), "in_progress");
    assert_eq!(unchanged.outcome, None);
    let history = repository.get_history(task.id).unwrap();
    let rejection = history.last().unwrap();
    assert_eq!(rejection.operation, "task.status.set");
    assert_eq!(rejection.outcome, super::HistoryOutcome::Rejected);
    assert_eq!(rejection.error_code.as_deref(), Some("reason_required"));
}

#[test]
fn backward_move_with_reason_succeeds_and_increments_returns() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository.create(new_task("returns"), &actor()).unwrap();
    assert_eq!(repository.returns_count(task.id).unwrap(), 0);

    repository
        .set_status(
            task.id,
            StatusId::new("in_progress").unwrap(),
            None,
            &actor(),
        )
        .unwrap();
    // Forward moves never count as returns.
    assert_eq!(repository.returns_count(task.id).unwrap(), 0);

    repository
        .set_status(
            task.id,
            StatusId::new("todo").unwrap(),
            Some("rework after review"),
            &actor(),
        )
        .unwrap();
    assert_eq!(repository.returns_count(task.id).unwrap(), 1);
}

#[test]
fn same_status_move_does_not_increment_returns() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository
        .create(new_task("same position"), &actor())
        .unwrap();

    // Moving into the current status is not a return: from and to share a
    // board position, so the counter stays at 0.
    repository
        .set_status(task.id, StatusId::new("todo").unwrap(), None, &actor())
        .unwrap();
    assert_eq!(repository.returns_count(task.id).unwrap(), 0);

    repository
        .set_status(
            task.id,
            StatusId::new("in_progress").unwrap(),
            None,
            &actor(),
        )
        .unwrap();
    repository
        .set_status(
            task.id,
            StatusId::new("todo").unwrap(),
            Some("rework after review"),
            &actor(),
        )
        .unwrap();
    assert_eq!(repository.returns_count(task.id).unwrap(), 1);

    // Repeating a move at the same position, then a forward move, keep the
    // counter stable at 1.
    repository
        .set_status(task.id, StatusId::new("todo").unwrap(), None, &actor())
        .unwrap();
    assert_eq!(repository.returns_count(task.id).unwrap(), 1);
    repository
        .set_status(task.id, StatusId::new("done").unwrap(), None, &actor())
        .unwrap();
    assert_eq!(repository.returns_count(task.id).unwrap(), 1);
}

#[test]
fn complete_without_completed_outcome_status_fails_with_target_status_unavailable() {
    let config = ProjectConfig {
        statuses: vec![
            StatusDefinition::new("todo", "To Do"),
            StatusDefinition::new("in_progress", "In Progress"),
        ],
        transitions: vec![],
        ..ProjectConfig::default()
    };
    let (_root, repository) = repository(config);
    let task = repository
        .create(new_task("nowhere to complete"), &actor())
        .unwrap();

    let error = repository.complete(task.id, &actor()).unwrap_err();
    assert!(
        matches!(error, StoreError::TargetStatusUnavailable { .. }),
        "complete without a completed-outcome status must fail with target_status_unavailable, got {error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("todo, in_progress"),
        "message must list the enabled statuses: {message}"
    );
    assert!(
        message.contains("[[statuses]]"),
        "message must name the config entry to add: {message}"
    );
    assert_eq!(repository.get(task.id).unwrap().outcome, None);
}

#[test]
fn complete_with_only_disabled_completed_status_fails_with_target_status_unavailable() {
    let mut disabled_done = StatusDefinition::with_outcome("done", "Done", TaskOutcome::Completed);
    disabled_done.enabled = false;
    let config = ProjectConfig {
        statuses: vec![
            StatusDefinition::new("todo", "To Do"),
            StatusDefinition::new("in_progress", "In Progress"),
            disabled_done,
        ],
        transitions: vec![],
        ..ProjectConfig::default()
    };
    let (_root, repository) = repository(config);
    let task = repository
        .create(new_task("completed only while disabled"), &actor())
        .unwrap();

    let error = repository.complete(task.id, &actor()).unwrap_err();
    assert!(
        matches!(error, StoreError::TargetStatusUnavailable { .. }),
        "a disabled completed-outcome status must not resolve, got {error:?}"
    );
    assert_eq!(repository.get(task.id).unwrap().outcome, None);
}

#[test]
fn cancel_without_cancelled_outcome_status_fails_with_target_status_unavailable() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository
        .create(new_task("no cancelled status"), &actor())
        .unwrap();

    let error = repository
        .cancel(task.id, Some("still cancelled"), &actor())
        .unwrap_err();
    assert!(
        matches!(error, StoreError::TargetStatusUnavailable { .. }),
        "cancel without a cancelled-outcome status must fail with target_status_unavailable, got {error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("todo, in_progress, done"),
        "message must list the enabled statuses: {message}"
    );
    assert!(
        message.contains("[[statuses]]"),
        "message must name the config entry to add: {message}"
    );
    let untouched = repository.get(task.id).unwrap();
    assert_eq!(untouched.status_id.as_str(), "todo");
    assert_eq!(untouched.outcome, None);
}

#[test]
fn reopen_without_nonterminal_status_fails_with_target_status_unavailable() {
    let config = ProjectConfig {
        statuses: vec![
            StatusDefinition::with_outcome("todo", "To Do", TaskOutcome::Completed),
            StatusDefinition::with_outcome("in_progress", "In Progress", TaskOutcome::Completed),
        ],
        transitions: vec![],
        ..ProjectConfig::default()
    };
    let (_root, repository) = repository(config);
    let mut task = new_task("always terminal");
    task.status_id = StatusId::new("todo").unwrap();
    task.outcome = Some(TaskOutcome::Completed);
    let task = repository.create(task, &actor()).unwrap();

    let error = repository
        .reopen(task.id, None, None, &actor())
        .unwrap_err();
    assert!(
        matches!(error, StoreError::TargetStatusUnavailable { .. }),
        "reopen without any outcome-free status must fail with target_status_unavailable, got {error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("[[statuses]]"),
        "message must name the config entry to add: {message}"
    );
}

#[test]
fn repeat_complete_on_terminal_task_is_rejected_with_task_terminal() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository.create(new_task("twice"), &actor()).unwrap();
    repository.complete(task.id, &actor()).unwrap();

    let error = repository.complete(task.id, &actor()).unwrap_err();
    assert!(
        matches!(error, StoreError::TaskTerminal),
        "completing a terminal task must fail with task_terminal, got {error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("todoing reopen <ID> --reason"),
        "message must hint the reopen command: {message}"
    );
}

#[test]
fn status_change_on_archived_task_is_rejected_with_task_archived() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository.create(new_task("archived"), &actor()).unwrap();
    repository.archive(task.id, &actor()).unwrap();

    let error = repository
        .set_status(
            task.id,
            StatusId::new("in_progress").unwrap(),
            None,
            &actor(),
        )
        .unwrap_err();
    assert!(
        matches!(error, StoreError::TaskArchived),
        "status changes on archived tasks must fail with task_archived, got {error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("todoing restore <ID>"),
        "message must hint the restore command: {message}"
    );
}

#[test]
fn reopen_without_reason_is_rejected_and_with_reason_clears_outcome() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository.create(new_task("reopen"), &actor()).unwrap();
    repository.complete(task.id, &actor()).unwrap();

    assert!(matches!(
        repository.reopen(task.id, None, None, &actor()),
        Err(StoreError::ReasonRequired { .. })
    ));

    let reopened = repository
        .reopen(task.id, None, Some("back to work"), &actor())
        .unwrap();
    assert_eq!(reopened.status_id.as_str(), "todo");
    assert_eq!(reopened.outcome, None);
    let history = repository.get_history(task.id).unwrap();
    let reopen_row = history.last().unwrap();
    assert_eq!(reopen_row.operation, "task.status.set");
    let details: serde_json::Value =
        serde_json::from_str(reopen_row.details_json.as_deref().unwrap()).unwrap();
    assert_eq!(details["from_status"], "done");
    assert_eq!(details["to_status"], "todo");
    assert_eq!(details["reason"], "back to work");

    // An explicit non-outcome target is honored.
    let other = repository
        .create(new_task("explicit target"), &actor())
        .unwrap();
    repository.complete(other.id, &actor()).unwrap();
    let reopened = repository
        .reopen(
            other.id,
            Some(StatusId::new("in_progress").unwrap()),
            Some("specific column"),
            &actor(),
        )
        .unwrap();
    assert_eq!(reopened.status_id.as_str(), "in_progress");
    assert_eq!(reopened.outcome, None);

    // An outcome-carrying target is rejected, never silently ignored.
    let third = repository.create(new_task("bad target"), &actor()).unwrap();
    repository.complete(third.id, &actor()).unwrap();
    assert!(matches!(
        repository.reopen(
            third.id,
            Some(StatusId::new("done").unwrap()),
            Some("nope"),
            &actor()
        ),
        Err(StoreError::TargetStatusUnavailable { .. })
    ));
}

#[test]
fn stale_transitions_do_not_block_movement_between_enabled_statuses() {
    let mut config = ProjectConfig::default();
    config.statuses.push(StatusDefinition {
        id: "paused".into(),
        label: "Paused".into(),
        enabled: false,
        outcome: None,
    });
    config
        .transitions
        .push(StatusTransition::new("todo", "nowhere"));
    config
        .transitions
        .push(StatusTransition::new("done", "paused"));
    config
        .transitions
        .push(StatusTransition::new("todo", "todo"));
    // Stale entries load without blocking; movement is free.
    let (_root, repository) = repository(config);
    let task = repository.create(new_task("stale map"), &actor()).unwrap();

    repository
        .set_status(
            task.id,
            StatusId::new("in_progress").unwrap(),
            None,
            &actor(),
        )
        .unwrap();
    repository
        .set_status(
            task.id,
            StatusId::new("todo").unwrap(),
            Some("review feedback"),
            &actor(),
        )
        .unwrap();
    assert!(matches!(
        repository.set_status(task.id, StatusId::new("paused").unwrap(), None, &actor()),
        Err(StoreError::InvalidStatus(_))
    ));
}

#[test]
fn status_change_history_row_records_from_to_reason_actor_and_timestamp() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository.create(new_task("audit"), &actor()).unwrap();
    repository
        .set_status(
            task.id,
            StatusId::new("in_progress").unwrap(),
            Some("kicking off"),
            &actor(),
        )
        .unwrap();

    let history = repository.get_history(task.id).unwrap();
    let row = &history[1];
    assert_eq!(row.operation, "task.status.set");
    assert_eq!(row.actor_id.as_str(), "agent:status-tests");
    assert!(!row.occurred_at.is_empty());
    let details: serde_json::Value =
        serde_json::from_str(row.details_json.as_deref().unwrap()).unwrap();
    assert_eq!(details["from_status"], "todo");
    assert_eq!(details["to_status"], "in_progress");
    assert_eq!(details["reason"], "kicking off");

    // Synonym calls write history under the same base operation.
    repository.complete(task.id, &actor()).unwrap();
    let history = repository.get_history(task.id).unwrap();
    let row = history.last().unwrap();
    assert_eq!(row.operation, "task.status.set");
    let details: serde_json::Value =
        serde_json::from_str(row.details_json.as_deref().unwrap()).unwrap();
    assert_eq!(details["from_status"], "in_progress");
    assert_eq!(details["to_status"], "done");
}

#[test]
fn update_status_path_enforces_the_same_status_rules() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository
        .create(new_task("update path"), &actor())
        .unwrap();

    let mut edited = repository.get(task.id).unwrap();
    edited.status_id = StatusId::new("in_progress").unwrap();
    repository.update(&edited, &actor()).unwrap();
    let history = repository.get_history(task.id).unwrap();
    let row = history.last().unwrap();
    assert_eq!(row.operation, "task.status.set");
    let details: serde_json::Value =
        serde_json::from_str(row.details_json.as_deref().unwrap()).unwrap();
    assert_eq!(details["from_status"], "todo");
    assert_eq!(details["to_status"], "in_progress");

    // update carries no reason, so a backward move is refused.
    let mut edited = repository.get(task.id).unwrap();
    edited.status_id = StatusId::new("todo").unwrap();
    assert!(matches!(
        repository.update(&edited, &actor()),
        Err(StoreError::ReasonRequired { .. })
    ));

    let mut edited = repository.get(task.id).unwrap();
    edited.status_id = StatusId::new("ghost").unwrap();
    assert!(matches!(
        repository.update(&edited, &actor()),
        Err(StoreError::InvalidStatus(_))
    ));
}

#[test]
fn contradictory_task_row_and_legacy_history_rows_do_not_break_reads() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository
        .create(new_task("contradiction"), &actor())
        .unwrap();
    repository.complete(task.id, &actor()).unwrap();

    // A non-terminal status carrying a terminal outcome, written behind the
    // repository's back, must stay readable.
    let connection = repository.store().connection().unwrap();
    connection
        .execute(
            "UPDATE tasks SET status_id = 'todo', outcome = 'completed' WHERE task_id = ?1",
            [task.id.get()],
        )
        .unwrap();

    // Legacy and uninterpretable history rows are skipped silently.
    let legacy = [
        ("task.complete", None),
        ("task.status.set", Some(r#"{"from_status":"todo"}"#)),
        (
            "task.status.set",
            Some(r#"{"from_status":"nowhere","to_status":"todo"}"#),
        ),
        (
            "task.status.set",
            Some(r#"{"from_status":"done","to_status":"todo"}"#),
        ),
    ];
    for (operation, details) in legacy {
        connection
            .execute(
                "INSERT INTO operation_history(
                    task_id, actor_id, occurred_at, operation, outcome, details_json
                 ) VALUES (?1, ?2, ?3, ?4, 'succeeded', ?5)",
                rusqlite::params![
                    task.id.get(),
                    "agent:legacy",
                    "2026-01-01T00:00:00Z",
                    operation,
                    details
                ],
            )
            .unwrap();
    }

    let loaded = repository.get(task.id).unwrap();
    assert_eq!(loaded.status_id.as_str(), "todo");
    assert_eq!(loaded.outcome, Some(TaskOutcome::Completed));
    assert!(repository.list().unwrap().iter().any(|t| t.id == task.id));
    // Only the interpretable backward row (done -> todo) counts.
    assert_eq!(repository.returns_count(task.id).unwrap(), 1);
}

#[test]
fn terminal_operation_without_outcome_status_is_unreachable() {
    let (_root, repository) = repository(ProjectConfig::default());
    let task = repository
        .create(new_task("no cancelled status"), &actor())
        .unwrap();

    assert!(matches!(
        repository.cancel(task.id, Some("still cancelled"), &actor()),
        Err(StoreError::TargetStatusUnavailable { .. })
    ));
    let untouched = repository.get(task.id).unwrap();
    assert_eq!(untouched.status_id.as_str(), "todo");
    assert_eq!(untouched.outcome, None);
}

#[test]
fn complete_cancel_and_reopen_preserve_distinct_outcomes_and_reason() {
    let (_root, repository) = repository(four_status_config());
    let task = repository.create(new_task("outcomes"), &actor()).unwrap();

    let completed = repository.complete(task.id, &actor()).unwrap();
    assert_eq!(completed.status_id.as_str(), "done");
    assert_eq!(completed.outcome, Some(TaskOutcome::Completed));

    let reopened = repository
        .reopen(task.id, None, Some("needs another pass"), &actor())
        .unwrap();
    assert_eq!(reopened.outcome, None);

    let cancelled = repository
        .cancel(task.id, Some("No longer required"), &actor())
        .unwrap();
    assert_eq!(cancelled.status_id.as_str(), "cancelled");
    assert_eq!(cancelled.outcome, Some(TaskOutcome::Cancelled));

    let history = repository.get_history(task.id).unwrap();
    assert!(history.iter().any(|entry| {
        entry.operation == "task.status.set"
            && entry
                .details_json
                .as_deref()
                .unwrap_or("")
                .contains("No longer required")
    }));
}

#[test]
fn disabled_status_cannot_be_assigned_to_a_task() {
    let mut config = ProjectConfig::default();
    config.statuses.push(crate::config::StatusDefinition {
        id: "paused".into(),
        label: "Paused".into(),
        enabled: false,
        outcome: None,
    });
    let (_root, repository) = repository(config);
    let task = repository.create(new_task("disabled"), &actor()).unwrap();

    let error = repository
        .set_status(task.id, StatusId::new("paused").unwrap(), None, &actor())
        .unwrap_err();
    assert!(
        matches!(error, StoreError::InvalidStatus(_)),
        "a disabled status must be rejected as invalid_status, got {error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains("Configured statuses: todo, in_progress, done"),
        "message must list the configured statuses: {message}"
    );
}
