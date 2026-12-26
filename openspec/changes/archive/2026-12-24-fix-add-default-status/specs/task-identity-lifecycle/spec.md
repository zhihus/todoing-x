## MODIFIED Requirements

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