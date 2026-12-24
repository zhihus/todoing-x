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

`store.info` MUST include `todoing_version`, the version of the binary serving the request, and `config`, the effective project configuration, in addition to the existing fields. `config` MUST match the `todoing config --json` shape: `format_version`, `statuses` (id, label, enabled, outcome when set), `transitions`, `policy`, and `locking`. The fields MUST be additive: `api_version` stays 1 and no existing field changes meaning.

#### Scenario: An API-only consumer learns the binary version and project configuration

- **WHEN** a client sends `store.info` to a project whose `.todoing/config.toml` defines custom statuses, transitions, policy, and locking
- **THEN** the result contains `todoing_version` equal to the serving binary's version
- **AND** `config` reports exactly the configured statuses (with labels, enabled flags, and outcomes), transitions, policy settings, and locking settings

#### Scenario: The API config never drifts from the CLI

- **WHEN** a client compares the `config` object of a `store.info` result with the `data` object of `todoing config --json` for the same project
- **THEN** the two JSON values are equal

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
