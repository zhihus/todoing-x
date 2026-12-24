## MODIFIED Requirements

### Requirement: Expose task operations

The API MUST expose store info, integrity verification, migration, snapshots, task create/list/get/update/status, complete/cancel/reopen, labels, Git commit references, dependencies, history, versions, baseline approval, and task lock operations. `task.cancel` MUST require a non-empty `reason`. `task.status.set` MUST require `reason` when the target status maps to the cancelled outcome. `task.update` MUST NOT record cancellation.

#### Scenario: Migrate through the API

- **WHEN** a client invokes `store.migrate`
- **THEN** the API returns a migration report
- **AND** supports a non-mutating dry run

#### Scenario: Create a snapshot through the API

- **WHEN** a client invokes `store.snapshot`
- **THEN** the API returns the verified snapshot path, size, and SHA-256 checksum

#### Scenario: Cancel a task through the API

- **WHEN** a client submits a cancellation request with a non-empty reason
- **THEN** the task outcome becomes cancelled
- **AND** the task moves into the configured cancelled-outcome status when one is enabled and reachable through a configured transition, otherwise the workflow status is retained
- **AND** history records the actor and the reason

#### Scenario: Cancel without a reason through the API

- **WHEN** a client submits `task.cancel` without a reason, or `task.status.set` to a cancelled-outcome status without a reason
- **THEN** the request fails with error code `cancel_reason_required`
- **AND** the rejected attempt is recorded in history
- **AND** the task outcome is unchanged
## ADDED Requirements

### Requirement: Map API error codes to HTTP statuses in the embedded UI server

The embedded UI server MUST map stable API error codes to HTTP statuses: client errors to 400 (invalid request, `cancel_reason_required`, `project_id_mismatch`, `config_invalid`), missing resources to 404, and state conflicts (terminal/archived task, lock conflicts, invalid transition) to 409; all other failures MUST remain 500. Error bodies MUST keep the `error` message and add the machine `code`.

#### Scenario: Cancel without a reason over HTTP

- **WHEN** a client PATCHes a task status to a cancelled-outcome status without a reason through the UI server
- **THEN** the response is HTTP 400
- **AND** the body contains `code` `cancel_reason_required` and the `error` message

#### Scenario: Internal failure stays 500

- **WHEN** the store or an internal operation fails
- **THEN** the response is HTTP 500 with the `error` message and `code`
