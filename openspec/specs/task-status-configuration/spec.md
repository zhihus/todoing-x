# Task status configuration

## Purpose

Describe project-configurable workflow statuses and the separation between workflow status and terminal task outcome.

## Requirements

### Requirement: User-configurable statuses

Each SQLite project MUST be able to define its task statuses and permitted transitions in `.todoing/config.toml`. Todoing MUST NOT impose Manifest-specific status names.

#### Scenario: Use a project-defined status set

- **WHEN** a project provides a valid status configuration
- **THEN** Todoing uses that configuration as the source of available statuses
- **AND** does not impose consumer-specific statuses

### Requirement: Validate status transitions

The system MUST reject a requested transition that is not permitted by the active project configuration. Disabled statuses MUST NOT be used for new transitions. A request targeting a status that is missing from or disabled in the configuration MUST be rejected with the stable code `invalid_status` (exit 2), not `invalid_status_transition`. A genuine transition violation MUST keep `invalid_status_transition` (exit 4).

#### Scenario: Reject a disallowed transition

- **WHEN** a client requests a transition not permitted by configuration
- **THEN** the operation is rejected with `invalid_status_transition` (exit 4) and a message listing the allowed targets or `none`
- **AND** committed task state remains unchanged

#### Scenario: Reject a missing or disabled target status

- **WHEN** a client targets a status that is missing from or disabled in the configuration
- **THEN** the operation is rejected with `invalid_status` (exit 2), not `invalid_status_transition`
- **AND** the message lists the enabled configured status IDs and the transitions allowed from the current status

#### Scenario: Reject creation in a missing or disabled status

- **WHEN** a client creates a task targeting a status that is missing from or disabled in the configuration, or no `--status`/`status_id` was supplied and the first enabled status cannot be resolved
- **THEN** the operation is rejected with `invalid_status` (or a configuration error when no status is enabled at all)
- **AND** no task is created and the workflow configuration is unchanged

#### Scenario: Default to the first enabled configured status

- **WHEN** the user runs `add` without `--status` in a project whose first enabled configured status differs from the built-in names
- **THEN** the task is created in that first enabled configured status
- **AND** no status-configuration error is reported

### Requirement: Preserve historical disabled statuses

Disabling a status MUST NOT invalidate historical task records or immutable versions that already contain that status.

#### Scenario: Read a task with a disabled historical status

- **WHEN** a task or version contains a status that has since been disabled
- **THEN** the historical record remains readable
- **AND** the disabled status cannot be selected for a new transition

### Requirement: Distinguish workflow status from terminal outcome

The task model MUST represent `completed` and `cancelled` as distinct nullable outcomes independently from workflow status. A configured status MAY map to a terminal outcome. Explicit cancellation MUST NOT require a dedicated workflow status and MUST require a non-empty reason unless the cancellation policy is disabled. A terminal operation MUST move the task into a reachable configured status carrying the same outcome when one exists. Reopening MUST clear the terminal outcome. Creating a task directly in a cancelled-outcome status MUST pass the same cancellation gate: the reason is required under the policy and the trimmed reason is recorded in the `task.create` history details.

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

#### Scenario: Create directly in a cancelled-outcome status

- **WHEN** a client creates a task in a status mapped to the cancelled outcome with a non-empty reason
- **THEN** the task is created with outcome cancelled
- **AND** the trimmed reason is recorded in the `task.create` history details
- **AND** a missing, blank, or over-limit reason is rejected with `cancel_reason_required` and creates no task

#### Scenario: Reject a status change on a terminal task

- **WHEN** a client attempts to change the workflow status of a terminal task without reopening it
- **THEN** the operation is rejected
- **AND** task state and version history remain unchanged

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
