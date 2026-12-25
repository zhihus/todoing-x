# task-groups delta

## MODIFIED Requirements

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

#### Scenario: Move a member to another group

- **WHEN** a client moves an existing member to another existing group with a reason
- **THEN** the task leaves the source group and joins the target group in one transaction
- **AND** the task occupies the requested position in the target group, or the last position when
  none is requested
- **AND** positions in both groups remain dense
- **AND** one operation history row names the source and the target group
- **AND** the task still belongs to at most one group

#### Scenario: Reject a move to a missing group

- **WHEN** a client moves a member to a group that does not exist
- **THEN** the operation is rejected with `group_not_found`
- **AND** membership in the source group is unchanged

#### Scenario: Move to the current group

- **WHEN** a client moves a member naming the group it already belongs to
- **THEN** the operation is an ordinary position move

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
- **AND** the rejection carries a hint naming how to move the task to the other group or how to
  remove it from its current group

#### Scenario: Change membership while a member task is locked

- **WHEN** a client adds, moves, or removes a member while another client holds the work lock of
  that task
- **THEN** the membership change succeeds
- **AND** the task row, its versions, and its lock are untouched

#### Scenario: Reconstruct order in a new session

- **WHEN** a new process reads a group after a restart
- **THEN** members are returned in stored position order with their stored reasons
- **AND** no ordering state is reconstructed from memory or from task recency

## ADDED Requirements

### Requirement: Carry a usable hint on every group error

Every group error (`group_not_found`, `group_member_not_found`, `group_link_not_found`,
`group_reason_required`, `group_member_conflict`, `group_already_exists`,
`group_required_link_limit`) MUST carry a hint that names the next command for the surface (a full
`todoing` command on the CLI, an operation name in the API). The hint MUST be built from the
arguments of the failed call, so it can be run as printed.

#### Scenario: Missing reason

- **WHEN** a client changes membership, a link, or group metadata without a reason
- **THEN** the rejection hint repeats the same command with `--reason` (CLI) or names the `reason`
  argument (API)

#### Scenario: Unknown group

- **WHEN** a client addresses a group that does not exist
- **THEN** the rejection hint names `todoing group ls` (CLI) or `group.list` (API)

### Requirement: Prefer an in-progress member as the next task

`next_task_id` MUST be the first open, non-archived member that is in the project's `in_progress`
status. When the group has no such member, `next_task_id` MUST be the first open, non-archived
member in position order. A group that reports `next_task_id` as null MUST keep doing so.

#### Scenario: Prefer a member that is in progress

- **WHEN** a client reads a group whose first open member by position is not `in_progress` and
  a later member is open and `in_progress`
- **THEN** the reported `next_task_id` is the first `in_progress` member in position order

#### Scenario: No member is in progress

- **WHEN** a client reads a group with open members and none of them is `in_progress`
- **THEN** the reported `next_task_id` is the first open member in position order
