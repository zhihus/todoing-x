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
- **AND** workflow status remains unchanged
- **AND** history records the actor and the reason

#### Scenario: Cancel without a reason through the API

- **WHEN** a client submits `task.cancel` without a reason, or `task.status.set` to a cancelled-outcome status without a reason
- **THEN** the request fails with error code `cancel_reason_required`
- **AND** the rejected attempt is recorded in history
- **AND** the task outcome is unchanged