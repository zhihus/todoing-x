## MODIFIED Requirements

### Requirement: Create tasks

The CLI MUST provide an `add` command that creates a task with a title and optional labels, status, and description body.

A title and every supplied label MUST contain a non-whitespace character. In the legacy backend, accepted statuses are `todo`, `in_progress`, `done`, and `cancelled`, case-insensitively, and the default status is `todo`. In the SQLite backend, the initial status MUST be enabled in the project's `.todoing/config.toml`; when `--status` is omitted it defaults to the first enabled status in configuration order. An explicitly supplied status that is missing from or disabled in the configuration MUST be rejected with the stable code `invalid_status`, not `invalid_status_transition`. When the target status maps to the cancelled outcome, `--reason` MUST be supplied under the cancellation policy and the trimmed reason MUST be recorded in the `task.create` history details.

#### Scenario: Create a valid task

- **WHEN** the user creates a task with a valid title and supported optional values
- **THEN** the system assigns a stable identifier and creation timestamp
- **AND** persists the task in the selected backend

#### Scenario: Reject invalid task input

- **WHEN** the title, a supplied label, or the selected status is invalid
- **THEN** the command fails
- **AND** the invalid task is not persisted

#### Scenario: Default to the first enabled status

- **WHEN** the user runs `add` without `--status` in a SQLite project whose first enabled status is not `todo`
- **THEN** the task is created in that first enabled status
- **AND** no status-configuration error is reported

#### Scenario: Reject an unknown or disabled status

- **WHEN** the user supplies `--status` with a status that is missing from or disabled in the configuration
- **THEN** the command fails with exit code 2 and the stable code `invalid_status`
- **AND** no task is created

#### Scenario: Create directly in a cancelled status with a reason

- **WHEN** the user runs `add --status <cancelled-outcome status> --reason "obsolete"`
- **THEN** the task is created with outcome cancelled and the status recorded
- **AND** the trimmed reason appears in the `task.create` history details

#### Scenario: Create directly in a cancelled status without a reason

- **WHEN** the cancellation policy requires a reason and the user omits `--reason`
- **THEN** the command fails with `cancel_reason_required`
- **AND** no task is created