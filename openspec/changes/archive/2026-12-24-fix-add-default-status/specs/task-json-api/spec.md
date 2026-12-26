## MODIFIED Requirements

### Requirement: Expose task operations

The API MUST expose store info, integrity verification, migration, snapshots, task create/list/get/update/status, complete/cancel/reopen, labels, Git commit references, dependencies, history, versions, baseline approval, and task lock operations. `task.create` MUST default `status_id` to the first enabled status in configuration when omitted, MUST reject an unknown or disabled `status_id` with the stable code `invalid_status`, and MUST accept an optional `reason` that is required when the target status maps to the cancelled outcome; an accepted reason MUST be recorded in the `task.create` history details. `task.cancel` MUST require a non-empty `reason`. `task.status.set` MUST require `reason` when the target status maps to the cancelled outcome. `task.update` MUST NOT record cancellation.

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

#### Scenario: Create a task in a cancelled-outcome status through the API

- **WHEN** a client submits `task.create` with a cancelled-outcome `status_id` and a non-empty `reason`
- **THEN** the task is created with outcome cancelled and the trimmed reason in the `task.create` history details
- **AND** omitting or blanking the `reason` fails with `cancel_reason_required` and creates no task

#### Scenario: Create with an unknown or disabled status through the API

- **WHEN** a client submits `task.create` with a `status_id` that is missing from or disabled in the configuration
- **THEN** the request fails with error code `invalid_status`
- **AND** no task is created

### Requirement: Map API error codes to HTTP statuses in the embedded UI server

The embedded UI server MUST map stable API error codes to HTTP statuses: client errors to 400 (invalid request, `cancel_reason_required`, `invalid_status`, `project_id_mismatch`, `config_invalid`), missing resources to 404, and state conflicts (terminal/archived task, lock conflicts, invalid transition) to 409; all other failures MUST remain 500. Error bodies MUST keep the `error` message and add the machine `code`.

#### Scenario: Cancel without a reason over HTTP

- **WHEN** a client PATCHes a task status to a cancelled-outcome status without a reason through the UI server
- **THEN** the response is HTTP 400
- **AND** the body contains `code` `cancel_reason_required` and the `error` message

#### Scenario: Create with an unknown status over HTTP

- **WHEN** a client POSTs a task with an unknown or disabled `status_id` through the UI server
- **THEN** the response is HTTP 400
- **AND** the body contains `code` `invalid_status`

#### Scenario: Internal failure stays 500

- **WHEN** the store or an internal operation fails
- **THEN** the response is HTTP 500 with the `error` message and `code`