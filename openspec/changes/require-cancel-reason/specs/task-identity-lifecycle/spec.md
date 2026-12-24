## MODIFIED Requirements

### Requirement: Represent terminal outcomes explicitly

The SQLite task model MUST represent `completed` and `cancelled` as distinct nullable outcomes independent of workflow status. A task with a terminal outcome MUST be reopened before ordinary status changes. Cancellation MUST record a non-empty reason in history unless the cancellation policy is disabled. A terminal operation MUST move the task into a reachable configured status carrying the same outcome when one exists.

#### Scenario: Complete a task

- **WHEN** an active task is completed
- **THEN** its outcome becomes `completed`
- **AND** the task moves into the configured completed-outcome status when one is enabled and reachable, otherwise its workflow status is retained

#### Scenario: Cancel a task

- **WHEN** an active task is cancelled with a reason
- **THEN** its outcome becomes `cancelled`
- **AND** the task moves into the configured cancelled-outcome status when one is enabled and reachable, otherwise its workflow status is retained
- **AND** the cancellation reason is recorded in history

#### Scenario: Reopen a task

- **WHEN** a completed or cancelled task is explicitly reopened
- **THEN** its outcome is cleared
- **AND** any requested workflow status transition is validated against project configuration