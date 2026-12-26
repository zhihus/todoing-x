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

### Requirement: Preserve historical disabled statuses

Disabling a status MUST NOT invalidate historical task records or immutable versions that already contain that status.

#### Scenario: Read a task with a disabled historical status

- **WHEN** a task or version contains a status that has since been disabled
- **THEN** the historical record remains readable
- **AND** the disabled status cannot be selected for a new transition

### Requirement: Distinguish workflow status from terminal outcome

The task model MUST represent `completed` and `cancelled` as distinct nullable outcomes independent
of workflow status; a configured status MAY map to a terminal outcome. A terminal operation MUST
land in a status carrying its outcome, failing with `target_status_unavailable` (exit 2) when none
exists. Reopening MUST clear the outcome and land in an enabled status without one. Cancellation
needs no dedicated workflow status. Creating directly in a cancelled-outcome status passes the same
cancellation gate.

#### Scenario: Preserve distinct terminal outcomes

- **WHEN** a task reaches a completed or cancelled outcome
- **THEN** clients can distinguish which outcome occurred
- **AND** the system does not infer an outcome solely from an arbitrary status name

#### Scenario: Terminal operation lands in the outcome status

- **WHEN** a client completes or cancels a task and an enabled status carries the outcome
- **THEN** the task lands in that status with the matching outcome
- **AND** the workflow status is never retained while the outcome is set

#### Scenario: Terminal operation without a matching enabled status

- **WHEN** no enabled status carries the outcome a terminal operation needs
- **THEN** the operation fails with `target_status_unavailable` (exit 2)
- **AND** the message and hint list the enabled statuses and the exact `[[statuses]]` entry to add
- **AND** the task status and outcome remain unchanged

#### Scenario: Reopen lands in a non-outcome status

- **WHEN** a client reopens a terminal task
- **THEN** the terminal outcome is cleared
- **AND** the task lands in the first enabled status without an outcome, or in the explicitly
  requested enabled status that carries no outcome

#### Scenario: Cancel without a dedicated workflow status

- **WHEN** a client cancels a task from its current workflow status with a reason
- **THEN** its outcome becomes cancelled
- **AND** the task moves into the first enabled configured cancelled-outcome status

#### Scenario: Move to a cancelled status without a reason

- **WHEN** a client moves a task to a status mapped to the cancelled outcome without a reason and
  the reason is mandatory for that move
- **THEN** the operation is rejected with `reason_required`
- **AND** the task outcome and workflow status remain unchanged

#### Scenario: Create directly in a cancelled-outcome status

- **WHEN** a client creates a task in a status mapped to the cancelled outcome with a non-empty
  reason
- **THEN** the task is created with outcome cancelled
- **AND** the trimmed reason is recorded in the `task.create` history details
- **AND** a missing, blank, or over-limit reason is rejected with `reason_required` and creates no
  task

#### Scenario: Reject a status change on a terminal task

- **WHEN** a client attempts to change the workflow status of a terminal task without reopening it
- **THEN** the operation is rejected with `task_terminal`
- **AND** task state and version history remain unchanged

### Requirement: Cancellation policy configuration

The project configuration MUST support an optional `[policy]` section with `require_cancel_reason`
(default `true`) and `max_cancel_reason_len` (default `2000`). Configurations without `[policy]`
MUST load unchanged. `max_cancel_reason_len` MUST be greater than zero and bound every reason.
`require_cancel_reason` governs only cancelled-outcome targets; it MUST NOT waive reasons for
backward or outcome-changing moves.

#### Scenario: Load an old configuration

- **WHEN** a project configuration without a `[policy]` section is loaded
- **THEN** cancellation requires a reason (policy defaults apply)
- **AND** no migration or file rewrite is required

#### Scenario: Reject an over-limit reason

- **WHEN** a reason accepted by the status pipeline exceeds `max_cancel_reason_len` characters
- **THEN** the operation is rejected with `reason_required`
- **AND** the task outcome remains unchanged

#### Scenario: Disable the policy

- **WHEN** `require_cancel_reason` is set to `false` and the cancelled-outcome target is not earlier
  than the source status and no outcome is removed or changed
- **THEN** cancellation succeeds without a reason
- **AND** backward moves and outcome-clearing moves still require a reason

### Requirement: Allow free movement between enabled statuses

Status movement is free between enabled statuses: any enabled status may move to any other enabled
status. `[[transitions]]` MUST NOT restrict movement; it stays parseable and serialized as
deprecated and MUST never block loading. Board order is the declaration order of `[[statuses]]`;
disabled entries keep their position. A missing or disabled target is rejected with `invalid_status`
(exit 2); `invalid_status_transition` is never emitted. Creation defaults to the first enabled
status.

#### Scenario: Move freely between enabled statuses

- **WHEN** a client moves a task from any enabled status to any other enabled status
- **THEN** the operation is accepted without consulting `[[transitions]]`
- **AND** committed task state changes as requested

#### Scenario: Load a configuration with stale transitions

- **WHEN** a configuration declares `[[transitions]]` entries that reference unknown or disabled
  statuses, repeat a pair, or point a status to itself
- **THEN** the configuration loads without error
- **AND** status movement between enabled statuses works

#### Scenario: Keep the deprecated key serialized

- **WHEN** a configuration containing `[[transitions]]` is read back as TOML or JSON
- **THEN** the transitions appear unchanged, documented as deprecated and ignored

#### Scenario: Reject a missing or disabled target status

- **WHEN** a client targets a status that is missing from or disabled in the configuration
- **THEN** the operation is rejected with `invalid_status` (exit 2)
- **AND** the message lists the enabled configured status IDs

#### Scenario: Default to the first enabled configured status

- **WHEN** the user runs `add` without `--status` in a project whose first enabled configured status
  differs from the built-in names
- **THEN** the task is created in that first enabled configured status
- **AND** no status-configuration error is reported

### Requirement: Require a reason for backward and outcome-changing moves

A status change MUST require a non-empty reason, trimmed and bounded by `max_cancel_reason_len`,
when (a) the target is earlier than the source by board order, (b) the move removes or changes an
existing terminal outcome, or (c) the target carries the `cancelled` outcome under
`require_cancel_reason`. Otherwise the reason is optional. Mandatory-case refusals MUST use
`reason_required` (exit 2) with a hint naming `--reason` (CLI) or `reason` (API);
`cancel_reason_required` MUST NOT be emitted.

#### Scenario: Backward move without a reason

- **WHEN** a client moves a task to an earlier board-order status without a reason
- **THEN** the operation is rejected with `reason_required` (exit 2)
- **AND** the hint names `--reason` (CLI) or `reason` (API)
- **AND** committed task state remains unchanged

#### Scenario: Backward move with a reason

- **WHEN** a client moves a task to an earlier board-order status with a non-empty reason
- **THEN** the operation succeeds and records the reason in the history event

#### Scenario: Reopen without a reason

- **WHEN** a client reopens a task that has a terminal outcome without a reason
- **THEN** the operation is rejected with `reason_required`
- **AND** the outcome remains set

#### Scenario: Forward move to a non-cancelled status without a reason

- **WHEN** a client moves a task forward to a later status without an outcome and not cancelled
- **THEN** the operation succeeds without a reason

#### Scenario: The cancellation policy never waives rules (a) and (b)

- **WHEN** `require_cancel_reason` is `false` and a move is backward or clears an existing outcome
- **THEN** the reason is still mandatory
