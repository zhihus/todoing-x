# Task JSON API delta

## MODIFIED Requirements

### Requirement: Report group errors with stable codes

Group operations MUST report the codes `group_not_found`, `group_member_not_found`,
`group_link_not_found`, `group_reason_required`, `group_member_conflict`, `group_already_exists`, and
`group_required_link_limit`. The codes MUST appear in the response schema error enum and MUST map to
documented exit codes and HTTP statuses.

#### Scenario: Reject a duplicate group id through the API

- **WHEN** a client calls `group.create` with an existing group id
- **THEN** the operation fails with `group_already_exists`
- **AND** the error details carry a hint to list existing groups first
- **AND** no state changes

#### Scenario: Map group errors to exit codes

- **WHEN** a group operation fails
- **THEN** not-found codes exit with code 3
- **AND** reason, validation, and `group_member_conflict` codes exit with code 2
- **AND** duplicate-id and limit codes exit with code 4

#### Scenario: Map group errors to HTTP statuses

- **WHEN** a group error fails through the embedded HTTP server
- **THEN** not-found codes return 404
- **AND** validation codes return 400
- **AND** conflict, duplicate-id, and limit codes return 409

#### Scenario: Preserve error envelope strictness

- **WHEN** a group error response is produced
- **THEN** it uses the unchanged API v1 error envelope
- **AND** no new envelope property is introduced

## ADDED Requirements

### Requirement: Name the operation field when a request says method

A request whose top-level object carries `method` instead of `operation` MUST be rejected as
`invalid_request` with exit code 2 and MUST carry a hint telling the caller to use `operation`.
`method` MUST NOT be accepted as a synonym.

#### Scenario: Send a request with method

- **WHEN** a client sends a request with a `method` field and no `operation` field
- **THEN** the response is `invalid_request` with exit code 2
- **AND** `error.hint` names `operation`

### Requirement: Accept a target group on a member move

`group.member.move` MUST accept an optional `target_group_id`. With it, the operation moves the task
from its current group to the target group as one transaction; without it, the operation is the
existing position move.

#### Scenario: Move a member to another group

- **WHEN** a client calls `group.member.move` with a `target_group_id` other than the current group
- **THEN** the task is a member of the target group only
- **AND** positions in both groups are dense

#### Scenario: Move without a target group

- **WHEN** a client calls `group.member.move` without `target_group_id`
- **THEN** the operation behaves as before
