# Task JSON API delta

## MODIFIED Requirements

### Requirement: Expose task operations

The API MUST treat `task.status.set` as the single base status operation; `task.complete`,
`task.cancel`, and `task.reopen` remain documented synonyms resolving to the first enabled status
with outcome `completed`, `cancelled`, or none. `task.reopen` accepts optional `reason` and an
optional `target_status_id`; when the target is given it MUST be enabled and carry no outcome, and
it is never silently ignored. `task.create` keeps its status defaults,
`invalid_status` rejection, and cancelled-status reason rule. Status changes require `reason` for
backward moves, outcome-changing moves, and cancelled targets under `require_cancel_reason`, else
`reason_required` (exit 2); `cancel_reason_required` is never emitted. `task.update` never records
cancellation.

#### Scenario: Migrate through the API

- **WHEN** a client invokes `store.migrate`
- **THEN** the API returns a migration report
- **AND** supports a non-mutating dry run

#### Scenario: Create a snapshot through the API

- **WHEN** a client invokes `store.snapshot`
- **THEN** the API returns the verified snapshot path, size, and SHA-256 checksum

#### Scenario: Cancel a task through the API

- **WHEN** a client submits a cancellation request with a non-empty reason
- **THEN** the task lands in the first enabled cancelled-outcome status
- **AND** its outcome becomes cancelled
- **AND** history records the actor and the reason

#### Scenario: Cancel without a reason through the API

- **WHEN** a client submits `task.cancel` without a reason, or `task.status.set` backward or to a
  cancelled-outcome status without a mandatory reason
- **THEN** the request fails with error code `reason_required` (exit 2)
- **AND** the error carries a hint naming the `reason` field
- **AND** the rejected attempt is recorded in history
- **AND** the task outcome is unchanged

#### Scenario: Complete through a synonym operation

- **WHEN** a client submits `task.complete`
- **THEN** the task lands in the first enabled completed-outcome status
- **AND** the history event is written under `task.status.set`

#### Scenario: Reopen through the API

- **WHEN** a client submits `task.reopen` with a non-empty `reason` for a terminal task
- **THEN** the terminal outcome is cleared and the task lands in the first enabled status without an
  outcome, or in the requested enabled `target_status_id` that carries no outcome
- **AND** without the reason the request fails with `reason_required`

#### Scenario: Synonym without a resolvable target

- **WHEN** no enabled status carries the outcome a synonym resolves to
- **THEN** the request fails with `target_status_unavailable` (exit 2)
- **AND** the message and hint list the enabled statuses and the exact `[[statuses]]` entry to add

#### Scenario: Create a task in a cancelled-outcome status through the API

- **WHEN** a client submits `task.create` with a cancelled-outcome `status_id` and a non-empty
  reason
- **THEN** the task is created with outcome cancelled and the trimmed reason in the `task.create`
  history details
- **AND** omitting or blanking the `reason` fails with `reason_required` and creates no task

#### Scenario: Create with an unknown or disabled status through the API

- **WHEN** a client submits `task.create` with a `status_id` that is missing from or disabled in the
  configuration
- **THEN** the request fails with error code `invalid_status`
- **AND** no task is created

### Requirement: Report binary version and project configuration in store info

`store.info` MUST include `todoing_version`, the serving binary's version, and `config`, the
effective project configuration matching `todoing config --json`: `format_version`, `statuses`,
`transitions` (deprecated, serialized unchanged), `policy`, `locking`, and `status_hint`. The fields
are additive: `api_version` stays 1 and no existing field changes meaning.

#### Scenario: An API-only consumer learns the binary version and project configuration

- **WHEN** a client sends `store.info` to a project whose `.todoing/config.toml` defines custom
  statuses, transitions, policy, and locking
- **THEN** the result contains `todoing_version` equal to the serving binary's version
- **AND** `config` reports exactly the configured statuses, transitions, policy settings, locking
  settings, and a `status_hint` with resolved synonym targets

#### Scenario: The API config never drifts from the CLI

- **WHEN** a client compares the `config` object of a `store.info` result with the `data` object of
  `todoing config --json` for the same project
- **THEN** the two JSON values are equal, `status_hint` included

### Requirement: Map API error codes to HTTP statuses in the embedded UI server

The embedded UI server MUST map stable API error codes to HTTP statuses: client errors to 400
(invalid request, `reason_required`, `target_status_unavailable`, `invalid_status`,
`project_id_mismatch`, `config_invalid`), missing resources to 404, and state conflicts
(terminal/archived task, lock conflicts) to 409; `state_mismatch` and all other failures MUST remain
500. Error bodies MUST keep the `error` message and add the machine `code`.

#### Scenario: Cancel without a reason over HTTP

- **WHEN** a client PATCHes a task status to a cancelled-outcome status without a reason through the
  UI server
- **THEN** the response is HTTP 400
- **AND** the body contains `code` `reason_required` and the `error` message

#### Scenario: Create with an unknown status over HTTP

- **WHEN** a client POSTs a task with an unknown or disabled `status_id` through the UI server
- **THEN** the response is HTTP 400
- **AND** the body contains `code` `invalid_status`

#### Scenario: Internal failure stays 500

- **WHEN** the store or an internal operation fails
- **THEN** the response is HTTP 500 with the `error` message and `code`

## ADDED Requirements

### Requirement: Carry return counts in task objects

Task objects returned by `task.get` and `task.list` MUST include `returns`: the number of successful
status changes whose target is earlier than the source by the current board order, derived from the
operation history at read time. The field MUST always be present as an integer, 0 included. No
storage column and no backfill MAY be introduced for it.

#### Scenario: Read an untouched task

- **WHEN** a client reads a task that was never moved backward
- **THEN** the task object reports `returns` as 0

#### Scenario: Read a task after a backward move

- **WHEN** a client moves a task to an earlier board-order status with a reason and reads it again
- **THEN** the task object reports `returns` incremented by one

### Requirement: Attach hints to status pipeline errors

API error objects for status-pipeline rejections (`reason_required`,
`target_status_unavailable`, `state_mismatch`, `task_terminal`, `task_archived`, `invalid_status`)
MAY carry an optional `hint` string naming the exact next command or field. The field is additive:
errors without a hint and clients that ignore `hint` MUST keep working.

#### Scenario: A reason refusal names the field

- **WHEN** `task.status.set` fails with `reason_required`
- **THEN** the error object carries a `hint` naming the `reason` field

#### Scenario: An unavailable target names the config entry

- **WHEN** a terminal operation fails with `target_status_unavailable`
- **THEN** the `hint` lists the enabled statuses and the exact `[[statuses]]` entry to add

### Requirement: Verify stored state after a status change

After writing a status change, the same transaction MUST re-read the task and compare its status and
outcome with the requested intent. A mismatch MUST roll the transaction back and fail with the
stable code `state_mismatch` (exit 70) and a hint to run `todoing verify`.

#### Scenario: A verified write commits

- **WHEN** a status change commits and the re-read state matches the intent
- **THEN** the operation reports success

#### Scenario: A divergent write is rejected

- **WHEN** the re-read state diverges from the requested status or outcome
- **THEN** the operation fails with `state_mismatch` (exit 70)
- **AND** the hint tells the caller to run `todoing verify`
- **AND** the divergent write is not committed