# Task JSON API

## Purpose

Describe the versioned machine-readable interface provided by the Todoing CLI and SQLite task repository.

## Requirements

### Requirement: Versioned single-request interface

The system MUST provide a documented JSON API v1. Each `todoing api` process MUST read one request object from stdin and emit exactly one response object to stdout.

Every request MUST include `api_version`, `project_id`, `actor_id`, `operation`, and `args`. `request_id` is optional and MUST be echoed unchanged when supplied. Unknown envelope properties, unknown operation names, invalid argument properties, and unsupported API versions MUST be rejected.

#### Scenario: Process a valid API v1 request

- **WHEN** a client submits a valid request with API version 1 and a matching project ID
- **THEN** the process executes the requested operation
- **AND** emits exactly one response with `api_version: 1` and `ok: true`
- **AND** echoes `request_id` when supplied

#### Scenario: Reject an unsupported API version

- **WHEN** a client submits an unsupported API version
- **THEN** the process returns an `unsupported_api_version` error
- **AND** no operation is executed

#### Scenario: Reject a mismatched project ID

- **WHEN** a client submits a project ID that differs from the current store
- **THEN** the operation is rejected with `project_id_mismatch`
- **AND** no task data is returned or changed

### Requirement: Deterministic JSON and error output

JSON responses, including errors, MUST be written to stdout. Diagnostics MUST be written to stderr and MUST NOT be mixed into the JSON response. Failed operations MUST return non-zero process exit codes mapped to stable error classes.

#### Scenario: Handle a rejected operation

- **WHEN** an operation is rejected because of invalid input, a missing task, a lock conflict, or a storage failure
- **THEN** the response contains a stable machine-readable error code
- **AND** the process returns the documented exit code

### Requirement: Expose task operations

The API MUST treat `task.status.set` as the single base status operation; `task.complete`,
`task.cancel`, and `task.reopen` remain documented synonyms resolving to the first enabled status
with outcome `completed`, `cancelled`, or none. `task.reopen` accepts optional `reason` and an
optional `target_status_id`; when the target is given it MUST be enabled and carry no outcome, and
it is never silently ignored. `task.create` keeps its status defaults,
`invalid_status` rejection, and cancelled-status reason rule. Status changes require `reason` for
backward moves, outcome-changing moves, and cancelled targets under `require_cancel_reason`, else
`reason_required` (exit 2); `cancel_reason_required` is never emitted. `task.update` never records
cancellation.

#### Scenario: Migrate through the API

- **WHEN** a client invokes `store.migrate`
- **THEN** the API returns a migration report
- **AND** supports a non-mutating dry run

#### Scenario: Create a snapshot through the API

- **WHEN** a client invokes `store.snapshot`
- **THEN** the API returns the verified snapshot path, size, and SHA-256 checksum

#### Scenario: Cancel a task through the API

- **WHEN** a client submits a cancellation request with a non-empty reason
- **THEN** the task lands in the first enabled cancelled-outcome status
- **AND** its outcome becomes cancelled
- **AND** history records the actor and the reason

#### Scenario: Cancel without a reason through the API

- **WHEN** a client submits `task.cancel` without a reason, or `task.status.set` backward or to a
  cancelled-outcome status without a mandatory reason
- **THEN** the request fails with error code `reason_required` (exit 2)
- **AND** the error carries a hint naming the `reason` field
- **AND** the rejected attempt is recorded in history
- **AND** the task outcome is unchanged

#### Scenario: Complete through a synonym operation

- **WHEN** a client submits `task.complete`
- **THEN** the task lands in the first enabled completed-outcome status
- **AND** the history event is written under `task.status.set`

#### Scenario: Reopen through the API

- **WHEN** a client submits `task.reopen` with a non-empty `reason` for a terminal task
- **THEN** the terminal outcome is cleared and the task lands in the first enabled status without an
  outcome, or in the requested enabled `target_status_id` that carries no outcome
- **AND** without the reason the request fails with `reason_required`

#### Scenario: Synonym without a resolvable target

- **WHEN** no enabled status carries the outcome a synonym resolves to
- **THEN** the request fails with `target_status_unavailable` (exit 2)
- **AND** the message and hint list the enabled statuses and the exact `[[statuses]]` entry to add

#### Scenario: Create a task in a cancelled-outcome status through the API

- **WHEN** a client submits `task.create` with a cancelled-outcome `status_id` and a non-empty
  reason
- **THEN** the task is created with outcome cancelled and the trimmed reason in the `task.create`
  history details
- **AND** omitting or blanking the `reason` fails with `reason_required` and creates no task

#### Scenario: Create with an unknown or disabled status through the API

- **WHEN** a client submits `task.create` with a `status_id` that is missing from or disabled in the
  configuration
- **THEN** the request fails with error code `invalid_status`
- **AND** no task is created

### Requirement: Archive and restore tasks

The API MUST expose `task.archive` and `task.restore`, each requiring `task_id`. `task.list` MUST accept `archive_state` values `active` (default), `archived`, and `all`. Task records MUST include archive metadata. Repeated archive/restore requests MUST return `no_op=true`, append a no-op history event, and MUST NOT create a task version.

#### Scenario: Filter and restore archived tasks

- **WHEN** a client archives a task and requests `task.list` with `archive_state=archived`
- **THEN** the task is returned only in the archive view
- **AND** `task.restore` returns it to the default active list without changing workflow status or outcome

#### Scenario: Reject mutation of an archived task

- **WHEN** a client attempts an ordinary mutation or new lock acquisition for an archived task
- **THEN** the API returns `task_archived`

### Requirement: Enforce project-local task access

The project ID MUST match the active store metadata. Actor identity MUST be supplied for reads and writes and recorded for attribution; actor identity is not an authentication mechanism.

#### Scenario: Attribute an operation

- **WHEN** a client submits a valid request with an actor ID
- **THEN** successful and applicable rejected operation events record that actor

### Requirement: Expose external references, Review history, and final commit operations

The API MUST expose `task.external-ref.add`, `task.external-ref.list`, `task.external-ref.remove`, `task.review.add`, `task.review.list`, and `task.commit.finalize`. Task reads MUST include active external references, `revision_count`, and `final_commit_sha`. The finalization operation MUST resolve a Git revision to a full commit SHA before persistence.

#### Scenario: Manage external references

- **WHEN** a client adds, lists, or removes an external reference
- **THEN** the API returns the reference identifier and documented reference fields
- **AND** applies task-lock ownership and stable conflict/not-found errors

#### Scenario: Record and inspect Review history

- **WHEN** a client adds or lists Review records
- **THEN** the API returns immutable records linked to task versions
- **AND** exposes the persisted `revision_count` on task reads

#### Scenario: Finalize a Git commit

- **WHEN** a client supplies a valid Git revision to `task.commit.finalize`
- **THEN** the API resolves it with Git to a full commit SHA
- **AND** persists the SHA as the task's distinct final commit marker

### Requirement: Expose generic external-reference operations

The JSON API v1 MUST expose task.external-ref.add, task.external-ref.list, and
task.external-ref.remove. Add accepts task_id, namespace, value, relation, and
optional scope (task by default, or project). Remove accepts task_id and
reference_id. Requests MUST use the standard envelope and task lock rules.
Responses MUST identify the reference and report no-op behavior.

#### Scenario: Add and list an external reference

- **WHEN** a lock owner adds a valid reference and then lists references for the task
- **THEN** the API returns the stored namespace, value, relation, and reference ID

### Requirement: Expose Review-history operations

The JSON API v1 MUST expose task.review.add and task.review.list. Add accepts
task_id, review_id, version_no, reviewer, outcome, and ordered comments. List
accepts task_id and bounded cursor/limit pagination. Review creation MUST return
the Review record, task revision_count, resulting task version, and no-op indicator.

#### Scenario: Add a Review record

- **WHEN** a lock owner adds a valid Review record for an existing task version
- **THEN** the API returns the record and updated revision_count

### Requirement: Expose final commit assignment

The JSON API v1 MUST expose task.commit.finalize. It accepts task_id and revision,
MUST resolve the supplied revision to a full SHA, and return the final commit marker.

#### Scenario: Set a final commit marker

- **WHEN** a lock owner assigns a valid final commit revision
- **THEN** the API returns the resolved SHA and resulting task version

### Requirement: Return stable extension error codes

The API MUST return the stable codes external_ref_conflict, external_ref_not_found,
review_id_conflict, and review_version_not_found for the corresponding failures.
Final-commit mutation on a terminal task MUST use the existing task_terminal error.
The response schema MUST enumerate all extension codes.

#### Scenario: Return a stable extension error

- **WHEN** an extension operation fails because of a duplicate external reference,
  an unknown external reference, a conflicting review ID, or an unknown reviewed version
- **THEN** the API returns the corresponding stable error code
- **AND** the response conforms to the error response schema

#### Scenario: Reject final-commit mutation on a terminal task

- **WHEN** a client attempts to change the final commit marker on a terminal task
- **THEN** the API returns task_terminal

### Requirement: Include extension state in task responses

Task responses MUST include revision_count, final_commit_sha, and active external
references. Review history is retrieved through task.review.list.

#### Scenario: Read task extension fields

- **WHEN** a client reads an unlocked task
- **THEN** the response includes revision_count, final_commit_sha, and active external references

### Requirement: Expose SQLite snapshot verification and restore

The JSON API v1 MUST expose `store.snapshot.verify` and
`store.snapshot.restore`. Both accept a non-empty `snapshot_path`; an optional
`expected_sha256` binds the operation to a caller-known digest. Verification
returns project/schema compatibility, integrity diagnostics, file size, and
SHA-256. An expected checksum mismatch MUST return the stable
`snapshot_checksum_mismatch` error code. Restore returns the restored integrity
report and retained safety snapshot metadata.

#### Scenario: Verify a snapshot through the API

- **WHEN** a client invokes `store.snapshot.verify` for a valid snapshot
- **THEN** the API returns the integrity report and SHA-256
- **AND** returns `snapshot_checksum_mismatch` for an expected checksum mismatch

#### Scenario: Restore a snapshot through the API

- **WHEN** a client invokes `store.snapshot.restore` with a verified same-project
  snapshot and no active task locks
- **THEN** the API restores the complete store and returns safety snapshot metadata

### Requirement: Map API error codes to HTTP statuses in the embedded UI server

The embedded UI server MUST map stable API error codes to HTTP statuses: client errors to 400
(invalid request, `reason_required`, `target_status_unavailable`, `invalid_status`,
`project_id_mismatch`, `config_invalid`), missing resources to 404, and state conflicts
(terminal/archived task, lock conflicts) to 409; `state_mismatch` and all other failures MUST remain
500. Error bodies MUST keep the `error` message and add the machine `code`.

#### Scenario: Cancel without a reason over HTTP

- **WHEN** a client PATCHes a task status to a cancelled-outcome status without a reason through the
  UI server
- **THEN** the response is HTTP 400
- **AND** the body contains `code` `reason_required` and the `error` message

#### Scenario: Create with an unknown status over HTTP

- **WHEN** a client POSTs a task with an unknown or disabled `status_id` through the UI server
- **THEN** the response is HTTP 400
- **AND** the body contains `code` `invalid_status`

#### Scenario: Internal failure stays 500

- **WHEN** the store or an internal operation fails
- **THEN** the response is HTTP 500 with the `error` message and `code`

### Requirement: Accept lock credentials from the envelope or the environment

The `todoing api` stdin transport MUST accept the lock credential from the top-level envelope field `lock_token` or from the `TODOING_LOCK_TOKEN` environment variable; an explicit envelope field MUST win. The embedded UI server MUST NOT read the environment. `task.lock.acquire`, `task.lock.recover`, `store.init`, and `store.migrate` MUST ignore the environment fallback and MUST reject only an explicit envelope `lock_token`.

#### Scenario: Drive a locked write through the stdin transport

- **WHEN** a client sends `task.status.set` for a task it holds through `todoing --json api` with the credential in the top-level `lock_token` field, or with `TODOING_LOCK_TOKEN` set and no envelope field
- **THEN** the write succeeds
- **AND** when both are present, the envelope value is used

#### Scenario: Complete a lock cycle through the API alone

- **WHEN** a client runs lock.acquire → task.status.set → task.commit.add → task.status.set → lock.release entirely through `todoing --json api`
- **THEN** every operation succeeds using the envelope field or the environment credential

#### Scenario: Reject a token inside args

- **WHEN** a client places `lock_token` inside `args`
- **THEN** the request is rejected with `invalid_request` and a message naming the top-level field and the TODOING_LOCK_TOKEN environment variable

#### Scenario: The UI server ignores the environment

- **WHEN** `TODOING_LOCK_TOKEN` is set in the environment of a process serving the embedded UI
- **THEN** requests handled by the UI server receive no credential from the environment

### Requirement: Report binary version and project configuration in store info

`store.info` MUST include `todoing_version`, the serving binary's version, and `config`, the
effective project configuration matching `todoing config --json`: `format_version`, `statuses`,
`transitions` (deprecated, serialized unchanged), `policy`, `locking`, and `status_hint`. The fields
are additive: `api_version` stays 1 and no existing field changes meaning.

#### Scenario: An API-only consumer learns the binary version and project configuration

- **WHEN** a client sends `store.info` to a project whose `.todoing/config.toml` defines custom
  statuses, transitions, policy, and locking
- **THEN** the result contains `todoing_version` equal to the serving binary's version
- **AND** `config` reports exactly the configured statuses, transitions, policy settings, locking
  settings, and a `status_hint` with resolved synonym targets

#### Scenario: The API config never drifts from the CLI

- **WHEN** a client compares the `config` object of a `store.info` result with the `data` object of
  `todoing config --json` for the same project
- **THEN** the two JSON values are equal, `status_hint` included

### Requirement: Report task lock state in task reads

Task objects returned by `task.get` and `task.list` MUST include a `lock` field: `null` when the task has no lock row or the row is released, otherwise an object with `state` (`active` or `expired`), `owner_id`, `is_me`, `expires_at`, and `fencing_generation`. `is_me` is a convenience flag, not an authentication result. The lock token and its hash MUST NOT be exposed, and no other operation's task object gains the field.

#### Scenario: Read an unlocked task

- **WHEN** a client reads a task that was never locked or whose lock row is released through task.get or task.list
- **THEN** the task object reports `lock` as null

#### Scenario: Read a task the local client holds

- **WHEN** a client reads through task.get or task.list a task it has locked itself
- **THEN** `lock` reports `state` `active`, `is_me` true, the owner id, the lease expiry in epoch milliseconds, and the fencing generation
- **AND** neither the lock token nor its hash appears in the response

#### Scenario: Read a task another client holds

- **WHEN** client B reads through task.get or task.list a task client A has locked
- **THEN** the read succeeds and the task is returned unfiltered
- **AND** `lock` reports `state` `active` and `is_me` false with client A's owner id

#### Scenario: Read a task whose lease has lapsed

- **WHEN** a client reads through task.get or task.list a task whose lock row is active but past its expiry
- **THEN** `lock` reports `state` `expired` and the read succeeds

#### Scenario: Other operations keep the plain task shape

- **WHEN** a client creates or updates a task while it is locked
- **THEN** the returned task object does not include a `lock` field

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

### Requirement: Carry return counts in task objects

Task objects returned by `task.get` and `task.list` MUST include `returns`: the number of successful
status changes whose target is earlier than the source by the current board order, derived from the
operation history at read time. The field MUST always be present as an integer, 0 included. No
storage column and no backfill MAY be introduced for it.

#### Scenario: Read an untouched task

- **WHEN** a client reads a task that was never moved backward
- **THEN** the task object reports `returns` as 0

#### Scenario: Read a task after a backward move

- **WHEN** a client moves a task to an earlier board-order status with a reason and reads it again
- **THEN** the task object reports `returns` incremented by one

### Requirement: Attach hints to status pipeline errors

API error objects for status-pipeline rejections (`reason_required`,
`target_status_unavailable`, `state_mismatch`, `task_terminal`, `task_archived`, `invalid_status`)
MAY carry an optional `hint` string naming the exact next command or field. The field is additive:
errors without a hint and clients that ignore `hint` MUST keep working.

#### Scenario: A reason refusal names the field

- **WHEN** `task.status.set` fails with `reason_required`
- **THEN** the error object carries a `hint` naming the `reason` field

#### Scenario: An unavailable target names the config entry

- **WHEN** a terminal operation fails with `target_status_unavailable`
- **THEN** the `hint` lists the enabled statuses and the exact `[[statuses]]` entry to add

### Requirement: Verify stored state after a status change

After writing a status change, the same transaction MUST re-read the task and compare its status and
outcome with the requested intent. A mismatch MUST roll the transaction back and fail with the
stable code `state_mismatch` (exit 70) and a hint to run `todoing verify`.

#### Scenario: A verified write commits

- **WHEN** a status change commits and the re-read state matches the intent
- **THEN** the operation reports success

#### Scenario: A divergent write is rejected

- **WHEN** the re-read state diverges from the requested status or outcome
- **THEN** the operation fails with `state_mismatch` (exit 70)
- **AND** the hint tells the caller to run `todoing verify`
- **AND** the divergent write is not committed

### Requirement: Discover API operations from the binary

The binary MUST embed the normative v1 request and response schemas. `todoing api
--describe` MUST print every operation of the embedded request-schema operation enum
with its required args, optional args, and stable error codes, plus the request and
response envelopes. `todoing api --describe --json` MUST print the same information as
structured JSON. `--describe` MUST NOT require a store and MUST NOT emit a response
envelope.

#### Scenario: List the operations

- **WHEN** the user runs `todoing api --describe`
- **THEN** the output lists every operation of the embedded request schema
- **AND** each entry names its required args, optional args, and error codes
- **AND** the envelope fields of the request and of the success and error responses are described

#### Scenario: Emit the structured form

- **WHEN** the user runs `todoing api --describe --json`
- **THEN** stdout is one JSON object whose operations array matches the embedded schema enum
- **AND** the envelope section matches the embedded response schema

### Requirement: Keep the describe output in step with the embedded schema

Every operation of the embedded request-schema enum MUST appear in the `--describe`
output, and every described operation MUST exist in that enum; automated tests MUST
fail when the two drift apart.

#### Scenario: Detect drift

- **WHEN** the embedded schema enum and the describe output diverge
- **THEN** the automated test suite fails

### Requirement: Name known operations on an unknown operation

When a request names an operation outside the embedded schema enum, the rejection MUST
list the known operations in the error message and in `details.operations`, in addition
to the unknown name.

#### Scenario: Reject an unknown operation with a listing

- **WHEN** a client submits an operation name that is not in the embedded schema enum
- **THEN** the response carries `invalid_request` with exit code 2
- **AND** the message and `details.operations` list every known operation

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
