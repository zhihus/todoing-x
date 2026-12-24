## MODIFIED Requirements

### Requirement: Distinguish workflow status from terminal outcome

The task model MUST represent `completed` and `cancelled` as distinct nullable outcomes independently from workflow status. A configured status MAY map to a terminal outcome. Explicit cancellation MUST NOT require a dedicated workflow status and MUST require a non-empty reason unless the cancellation policy is disabled. A terminal operation MUST move the task into a reachable configured status carrying the same outcome when one exists. Reopening MUST clear the terminal outcome.

#### Scenario: Preserve distinct terminal outcomes

- **WHEN** a task reaches a completed or cancelled outcome
- **THEN** clients can distinguish which outcome occurred
- **AND** the system does not infer an outcome solely from an arbitrary status name

#### Scenario: Cancel without a dedicated workflow status

- **WHEN** a client cancels a task from its current workflow status with a reason
- **THEN** its outcome becomes cancelled
- **AND** the task moves into the configured cancelled-outcome status when one is enabled and reachable through a configured transition
- **AND** the workflow status is retained only when no such status is reachable

#### Scenario: Move to a cancelled status without a reason

- **WHEN** a client moves a task to a status mapped to the cancelled outcome without a reason
- **THEN** the operation is rejected with a clear error
- **AND** the task outcome and workflow status remain unchanged

#### Scenario: Reject a status change on a terminal task

- **WHEN** a client attempts to change the workflow status of a terminal task without reopening it
- **THEN** the operation is rejected
- **AND** task state and version history remain unchanged

## ADDED Requirements

### Requirement: Cancellation policy configuration

The project configuration MUST support an optional `[policy]` section with `require_cancel_reason` (default `true`) and `max_cancel_reason_len` (default `2000`). Configurations written without `[policy]` MUST load unchanged. `max_cancel_reason_len` MUST be greater than zero.

#### Scenario: Load an old configuration

- **WHEN** a project configuration without a `[policy]` section is loaded
- **THEN** cancellation requires a reason (policy defaults apply)
- **AND** no migration or file rewrite is required

#### Scenario: Reject an over-limit reason

- **WHEN** a cancellation reason exceeds `max_cancel_reason_len` characters
- **THEN** the operation is rejected with a clear error
- **AND** the task outcome remains unchanged

#### Scenario: Disable the policy

- **WHEN** `require_cancel_reason` is set to `false`
- **THEN** cancellation succeeds without a reason, restoring the pre-2.0.0 behavior