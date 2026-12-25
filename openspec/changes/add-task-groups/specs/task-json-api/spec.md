# Task JSON API delta

## ADDED Requirements

### Requirement: Expose group membership on the task read projection

Task objects returned by `task.get`, `task.list`, and `todoing ls --json` MUST include an additive
`group_id` field that is the identifier of the group the task belongs to, or `null` when the task
is in no group. `group_id` MUST be derived from stored membership; no other task field, task
version, or lock behavior may change.

#### Scenario: Read a task in a group

- **WHEN** a client reads a task that is a member of a group
- **THEN** the task object reports the `group_id` of that group
- **AND** the task's `status_id`, `outcome`, `updated_at`, and version count are unchanged by
  membership

#### Scenario: Read a task outside any group

- **WHEN** a client reads a task that is not a member of any group
- **THEN** the task object reports `group_id` as null

#### Scenario: Keep membership out of task versions

- **WHEN** a task is added to or removed from a group
- **THEN** no task version is written
- **AND** previously stored task snapshots remain readable without a new field

### Requirement: Provide group operations in API v1

The API MUST accept the group operations listed in `docs/api/v1/operations.md` and MUST reject
unknown operation names as before. Group reads MUST NOT be gated by task locks.

#### Scenario: List groups

- **WHEN** a client calls `group.list` on a store with groups
- **THEN** the response data contains `groups`, each with title, goal, `done_when`, computed state,
  ordered members with reasons, and link cards
- **AND** each computed state carries the `total`, `completed`, `cancelled`, `archived`, and `open`
  counts
- **AND** the response requires no lock

#### Scenario: Read one group

- **WHEN** a client calls `group.get` with a group id that exists
- **THEN** the response data contains `group` with the same fields as in `group.list`

#### Scenario: Read a missing group

- **WHEN** a client calls `group.get` with an unknown group id
- **THEN** the operation fails with `group_not_found`
- **AND** the process exit code is 3

#### Scenario: Reject an operation on a task that is not a member

- **WHEN** a client moves or removes a task that is not a member of the given group
- **THEN** the operation fails with `group_member_not_found`
- **AND** positions are unchanged

#### Scenario: Reject an operation on a missing link

- **WHEN** a client removes a link id that does not belong to the given group
- **THEN** the operation fails with `group_link_not_found`
- **AND** links are unchanged

#### Scenario: Answer a new group operation from an older binary

- **WHEN** a 2.0.4 binary receives a `group.*` request
- **THEN** it fails with `invalid_request` and exit code 2
- **AND** no partial state is created

### Requirement: Report groups alongside tasks in task.list

`task.list` MUST report a `groups` array in its response data when the store contains at least one
group, and MUST omit the property otherwise. The `tasks` array and the task object shape MUST NOT
change, apart from the additive `group_id` field. `task.get` MUST NOT include groups.

#### Scenario: List tasks and groups together

- **WHEN** a client calls `task.list` on a store with groups
- **THEN** the response data contains `tasks` and `groups`
- **AND** each group carries goal, completion criterion, computed state, ordered members with
  reasons, and link cards

#### Scenario: List tasks without groups

- **WHEN** a client calls `task.list` on a store with no groups
- **THEN** the response data contains `tasks` only
- **AND** no `groups` property is emitted

#### Scenario: Report an empty group without filters

- **WHEN** a client calls `task.list` without filters and the store contains a group without members
- **THEN** that group appears in `groups`
- **AND** its state is `empty` and its member list is empty

#### Scenario: Apply filters to group selection only

- **WHEN** a client calls `task.list` with any combination of archive state, status, outcome, label,
  or query filters
- **THEN** only groups with at least one matching member appear in `groups`
- **AND** every reported group carries its complete member list
- **AND** `reverse` and `limit` affect only `tasks`, never the group selection or member order

#### Scenario: Read groups without a lock

- **WHEN** a client calls `task.list` while another client holds a lock on some member task
- **THEN** the request succeeds
- **AND** the group data is returned unchanged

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
- **AND** reason and validation codes exit with code 2
- **AND** conflict, duplicate-id, and limit codes exit with code 4

#### Scenario: Map group errors to HTTP statuses

- **WHEN** a group operation fails through the embedded HTTP server
- **THEN** not-found codes return 404
- **AND** validation codes return 400
- **AND** conflict, duplicate-id, and limit codes return 409

#### Scenario: Preserve error envelope strictness

- **WHEN** a group error response is produced
- **THEN** it uses the unchanged API v1 error envelope
- **AND** no new envelope property is introduced
