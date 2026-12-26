# task-groups Specification

## Purpose

TBD - created by archiving change add-task-groups. Update Purpose after archive.

## Requirements

### Requirement: Represent a group as a separate entity without a status

A group MUST be stored as its own entity with a client-supplied `group_id`, a `title`, a `goal`,
and a `done_when` completion criterion. A group MUST NOT have a status column, a lifecycle
transition table, or a version counter. A group's observable state MUST be computed from its
members at read time.

#### Scenario: Create a group

- **WHEN** a client creates a group with a title, a goal, and a non-empty completion criterion
- **THEN** the group is persisted with a unique group id and creation/update timestamps
- **AND** no task row, task version, or lock row is created

#### Scenario: Reject a duplicate group id

- **WHEN** a client creates a group with an id that already exists
- **THEN** the operation is rejected with `group_already_exists`
- **AND** the existing group is unchanged and no second group is created
- **AND** the error tells the caller to list existing groups first

### Requirement: Compute group state from member outcomes

The computed state MUST be one of `empty`, `pending`, `in_progress`, `partial`, `stalled`, or
`done`. Terminality MUST be taken from the member's stored outcome and MUST NOT depend on the
archive flag, so archiving a task MUST NOT change a member's terminality. The projection MUST report
`total`, `completed`, `cancelled`, `archived`, and `open` counts for the whole group.

#### Scenario: Read the computed state of a group

- **WHEN** a client reads a group whose open members are all in the first enabled status
- **THEN** the reported state is `pending`
- **AND** the reported `next_task_id` is the first member in position order that is neither
  terminal nor archived

#### Scenario: Read a completed group

- **WHEN** every member of a group has outcome `completed`
- **THEN** the reported state is `done`
- **AND** `next_task_id` is null

#### Scenario: Read a group with a cancelled member

- **WHEN** every member of a group is terminal and at least one member outcome is `cancelled`
- **THEN** the reported state is `partial`, never `done`
- **AND** the counts report at least one `cancelled` member

#### Scenario: Read a group whose only open work is archived

- **WHEN** at least one member is not terminal and every such member is archived
- **THEN** the reported state is `stalled`, never `done`
- **AND** `next_task_id` is null

#### Scenario: Archive the last open member

- **WHEN** the only open member of a group is archived
- **THEN** the group state becomes `stalled`
- **AND** the member keeps its position, reason, and place in the projection

#### Scenario: Keep an already completed archived member on track

- **WHEN** a member whose outcome is already `completed` is archived
- **THEN** the member still counts as completed
- **AND** the group state is unchanged

#### Scenario: Read a group without members

- **WHEN** a group has no members
- **THEN** the reported state is `empty`
- **AND** `next_task_id` is null

### Requirement: Keep group membership ordered with a stored reason

Membership MUST be stored in a dedicated table keyed by `(group_id, task_id)` and MUST carry a
dense `position` and a non-empty `reason`. Members MUST be ordinary tasks that keep their own
status, versions, and locks. A task MUST belong to at most one group; work that serves two goals
MUST be split into two tasks instead of joining two groups.

#### Scenario: Add a member at an explicit position

- **WHEN** a client adds a task to a group at position `k` with a reason
- **THEN** the task occupies position `k` and every member at or after `k` shifts by one
- **AND** positions remain dense `0..n-1`
- **AND** no task version is created and no task lock is required

#### Scenario: Move a member with a reason

- **WHEN** a client moves an existing member to a new position with a reason
- **THEN** the member occupies the requested position and the remaining members are renumbered
- **AND** the move reason is recorded in operation history while the stored membership reason — why
  the task is in the group — stays as supplied when the task joined

#### Scenario: Remove a member

- **WHEN** a client removes a member with a reason
- **THEN** the member row is deleted and the remaining positions close the gap
- **AND** the task itself is unchanged and its versions are untouched

#### Scenario: Reject an archived task as a member

- **WHEN** a client adds an archived task to a group
- **THEN** the operation is rejected with `task_archived`
- **AND** membership and positions are unchanged

#### Scenario: Accept a terminal task as a member

- **WHEN** a client adds a task whose outcome is already `completed` or `cancelled`
- **THEN** the member is stored at the requested position
- **AND** the group state reflects the terminal outcome immediately

#### Scenario: Reject a second group for one task

- **WHEN** a client adds a task that already belongs to a different group
- **THEN** the operation is rejected with `group_member_conflict`
- **AND** membership is unchanged

#### Scenario: Change membership while a member task is locked

- **WHEN** a client adds, moves, or removes a member while another client holds the work lock of
  that task
- **THEN** the membership change succeeds
- **AND** the task row, its versions, and its lock are untouched

#### Scenario: Reconstruct order in a new session

- **WHEN** a new process reads a group after a restart
- **THEN** members are returned in stored position order with their stored reasons
- **AND** no ordering state is reconstructed from memory or from task recency

### Requirement: Attach structured link cards to a group

A group MUST support ordered link cards with `kind` in `document`, `specification`, `url`; a
`path`; an `answers` description; an `open_when` description; an optional `anchor`; and a
`required` flag. At most two links in one group MUST be `required`. Link contents MUST NOT be read,
parsed, or inlined by Todoing.

#### Scenario: Add a required link card

- **WHEN** a client adds a link card with `required = true` to a group that has fewer than two
  required links
- **THEN** the card is stored and returned in the group read projection
- **AND** only the card fields are stored, not the file contents

#### Scenario: Reject a third required link

- **WHEN** a client adds a third `required` link to the same group
- **THEN** the operation is rejected with `group_required_link_limit`
- **AND** no link is stored

#### Scenario: Promote a link beyond the limit

- **WHEN** a client marks an existing optional link as required in a group that already has two
  required links
- **THEN** the operation is rejected with `group_required_link_limit`
- **AND** the existing flag is unchanged

#### Scenario: Reject an unknown link kind

- **WHEN** a client submits a link kind outside `document`, `specification`, `url`
- **THEN** the operation is rejected with `invalid_request`
- **AND** no link is stored

### Requirement: Require a reason for group changes

Every membership mutation (add, move, remove), every link mutation (add, remove), and every group
metadata update (title, goal, `done_when`) MUST carry a non-empty reason. A missing or
whitespace-only reason MUST be rejected before any state changes. Creating a group MUST NOT require
a reason.

#### Scenario: Reject a membership change without a reason

- **WHEN** a client adds, moves, or removes a member without a reason or with a blank reason
- **THEN** the operation is rejected with `group_reason_required`
- **AND** positions and membership are unchanged
- **AND** the rejection is recorded in operation history

#### Scenario: Reject a link change without a reason

- **WHEN** a client adds or removes a link without a reason or with a blank reason
- **THEN** the operation is rejected with `group_reason_required`
- **AND** links are unchanged

#### Scenario: Reject a goal change without a reason

- **WHEN** a client changes a group's title, goal, or completion criterion without a reason
- **THEN** the operation is rejected with `group_reason_required`
- **AND** the stored goal and criterion are unchanged

#### Scenario: Create a group without a reason

- **WHEN** a client creates a group with a title, a goal, and a completion criterion, and supplies no
  reason
- **THEN** the group is created
- **AND** the operation history records the creation with the supplied goal as its justification

### Requirement: Preserve group mutation history

Every accepted group mutation MUST append one row to the append-only operation history with the
actor, the operation name, the group id, the affected task or link id, and the stated reason.
Group mutations MUST NOT create task versions.

#### Scenario: Record an accepted membership move

- **WHEN** a member is moved with a reason
- **THEN** one operation history row is appended with the previous and requested positions and the
  reason
- **AND** the task version count is unchanged

#### Scenario: Preserve history immutability

- **WHEN** any client attempts to update or delete an operation history row
- **THEN** the database rejects the statement
