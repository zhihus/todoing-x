# Task identity and lifecycle

## Purpose

Describe stable task identity and terminal task outcomes in the SQLite task model.

## Requirements

### Requirement: Stable task identifiers

The system MUST assign each task a stable identifier that is unique within its project store. An identifier MUST NOT be reused after completion, cancellation, or removal from active work.

#### Scenario: Create a task after another task becomes terminal

- **WHEN** a new task is created after another task has completed or been cancelled
- **THEN** the new task receives a different identifier
- **AND** references to the earlier task remain unambiguous

### Requirement: Prohibit physical task deletion

The supported Todoing interfaces MUST NOT physically delete task records. Completion and cancellation MUST NOT physically delete task data, relationships, versions, or history.

#### Scenario: Request physical deletion

- **WHEN** a client requests deletion of a task
- **THEN** Todoing rejects the request
- **AND** the task record and related data remain intact

### Requirement: Keep archive state independent of task outcome

The SQLite task model MUST represent archive state independently from workflow status and terminal outcome. Archiving MUST retain task identity, history, versions, dependencies, labels, and Git commit references. Restoring MUST clear archive metadata without changing workflow status or terminal outcome.

#### Scenario: Archive a terminal task

- **WHEN** a completed or cancelled task is archived
- **THEN** its terminal outcome remains unchanged

### Requirement: Represent terminal outcomes explicitly

The SQLite task model MUST represent `completed` and `cancelled` as distinct nullable outcomes independent of workflow status. A task with a terminal outcome MUST be reopened before ordinary status changes. Cancellation MUST record a non-empty reason in history unless the cancellation policy is disabled, whether it happens through a cancel operation or by creating the task directly in a cancelled-outcome status. A terminal operation MUST move the task into a reachable configured status carrying the same outcome when one exists.

#### Scenario: Complete a task

- **WHEN** an active task is completed
- **THEN** its outcome becomes `completed`
- **AND** the task moves into the configured completed-outcome status when one is enabled and reachable, otherwise its workflow status is retained

#### Scenario: Cancel a task

- **WHEN** an active task is cancelled with a reason
- **THEN** its outcome becomes `cancelled`
- **AND** the task moves into the configured cancelled-outcome status when one is enabled and reachable, otherwise its workflow status is retained
- **AND** the cancellation reason is recorded in history

#### Scenario: Create a task directly in a cancelled state

- **WHEN** a task is created in a status mapped to the cancelled outcome with a reason
- **THEN** its outcome is `cancelled` from creation
- **AND** the trimmed reason is recorded in the `task.create` history details

#### Scenario: Reopen a task

- **WHEN** a completed or cancelled task is explicitly reopened
- **THEN** its outcome is cleared
- **AND** any requested workflow status transition is validated against project configuration
