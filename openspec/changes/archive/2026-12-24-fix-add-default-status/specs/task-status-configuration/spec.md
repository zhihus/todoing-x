## MODIFIED Requirements

### Requirement: Validate status transitions

The system MUST reject a requested transition that is not permitted by the active project configuration. Disabled statuses MUST NOT be used for new transitions. A creation or default-status request targeting a status that is missing from or disabled in the configuration MUST be rejected with the stable code `invalid_status`, distinct from transition violations.

#### Scenario: Reject a disallowed transition

- **WHEN** a client requests a transition not permitted by configuration
- **THEN** the operation is rejected
- **AND** committed task state remains unchanged

#### Scenario: Reject creation in a missing or disabled status

- **WHEN** a client creates a task targeting a status that is missing from or disabled in the configuration, or no `--status`/`status_id` was supplied and the first enabled status cannot be resolved
- **THEN** the operation is rejected with `invalid_status` (or a configuration error when no status is enabled at all)
- **AND** no task is created and the workflow configuration is unchanged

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