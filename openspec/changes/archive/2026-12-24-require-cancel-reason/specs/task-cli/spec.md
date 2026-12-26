## MODIFIED Requirements

### Requirement: Manage task lifecycle

The CLI MUST provide `complete`, `cancel`, and `reopen` operations in SQLite mode. Cancellation MUST require a non-empty reason (via `--reason`) and MUST NOT require a dedicated workflow status. `status <id> <cancelled-status>` and `add --status <cancelled-status>` MUST also require `--reason`. In the legacy Markdown backend, cancellation without a reason MUST be rejected with a clear error, and the accepted reason MUST be persisted in task frontmatter.

#### Scenario: Complete a task

- **WHEN** the user completes an active task
- **THEN** its outcome becomes `completed`
- **AND** the task moves into the configured completed-outcome status when one is enabled and reachable, otherwise its workflow status is retained

#### Scenario: Cancel a task

- **WHEN** the user cancels an active task with a non-empty `--reason`
- **THEN** its outcome becomes `cancelled`
- **AND** the task moves into the configured cancelled-outcome status when one is enabled and reachable, otherwise its workflow status is retained
- **AND** the reason is recorded in the operation history

#### Scenario: Cancel through the legacy backend

- **WHEN** the user cancels a legacy Markdown task with `--reason`
- **THEN** the reason is persisted in the task frontmatter as `cancel_reason`
- **AND** `see <id>` prints `cancel_reason: <reason>`
- **AND** tasks written before the field existed load unchanged

#### Scenario: Cancel without a reason

- **WHEN** the user cancels a task, moves it to a cancelled status, or adds it in a cancelled status without `--reason`
- **THEN** the operation fails with a clear error and a non-zero exit code
- **AND** the task outcome is unchanged
- **AND** the rejected attempt is recorded in the operation history

#### Scenario: Reopen a terminal task

- **WHEN** the user reopens a completed or cancelled task
- **THEN** its terminal outcome is cleared
- **AND** any requested status transition is validated against project configuration