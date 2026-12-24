# Task status configuration delta

## MODIFIED Requirements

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
