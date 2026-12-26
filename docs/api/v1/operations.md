# Todoing JSON API v1 — Operation Contract

**Status:** Normative operation-level contract for MVP implementation.
**Envelope schemas:** request.schema.json and response.schema.json.
**Transport:** One JSON request read from stdin and one JSON response written to stdout by one todoing api process.

**Binary-side discovery:** `todoing api --describe` prints every operation below with its required/optional args, error codes, and the response envelope (the normative schemas are embedded in the binary; `--describe --json` prints the structured form). This document remains the normative operation contract.

## 1. Common rules

- Every request includes api_version, project_id, actor_id, operation, and args.
- request_id is optional and is echoed unchanged when supplied.
- project_id must match the current store metadata.
- actor_id is required for v1 envelope compatibility but does not select the audit/idempotency principal. Todoing derives the local process principal from the OS (effective UID on Unix-like systems; SID on Windows) and namespaces it by client type. The supplied actor_id is not remote-user authentication or application authorization.
- Unknown operation names, unknown envelope properties, invalid types, and unsupported API versions are rejected.
- Successful responses use the v1 success envelope. Failed operations use the v1 error envelope.
- JSON responses, including errors, are written to stdout. Diagnostics are written to stderr.
- A non-zero process exit code accompanies an error response.
- Task locks protect writes only. Reads hold no invariant and are never refused or filtered by a lock: task.get, task.list/search (a locked task is returned with its fields and ID), task.version.list/get/compare, task.history.list, task.dependency.list, task.review.list, task.external-ref.list, and store operation history are always readable. A lock credential supplied to a read is ignored and cannot cause stale_lock or lock_expired.
- Task locks are opt-in. When a task has an active lock, every write is restricted to the current lock owner's credential (fencing generation plus the SHA-256 token hash). The credential is supplied through the top-level lock_token request field or, for the `todoing api` stdin transport, the TODOING_LOCK_TOKEN environment variable; the explicit envelope field wins. The embedded UI server never reads the environment. When no active lock exists, writes do not require a token. The raw token is never accepted in command-line arguments or inside `args`.
- Every successful task-state save creates a new immutable task version and a successful operation-history event in the same transaction.
- A rejected task operation that reaches the application operation layer is recorded in operation history after the attempted mutation is rolled back. If the store cannot accept the rejection event, the response reports history_record_failed.
- Lock acquisition/heartbeat/release/recovery and baseline approval append history events but do not create task versions unless task state also changes.


### Operation-specific response data

The transport envelope remains operation-neutral: the successful response contains `data`, while the operation name belongs to the originating request. The `properties` object in `operation-responses.schema.json` maps every operation name to a `$ref` for its matching definition in that registry. Clients MUST validate `data` against that linked schema using the original request operation. The response registry describes all 62 operations, including the variant `needs_input` data shapes for recurrence operations. The transport envelope in `response.schema.json` remains compatible and does not add an operation field.

## 2. Store operations

| Operation | Required args | Optional args | Result |
|---|---|---|---|
| store.init | none | none | project_id, schema_version, API version; initializes a new store using the envelope project_id. |
| store.info | none | none | project_id, schema_version, API version, task count, todoing_version, config, timezone/system-region status and installed holiday dataset coverage/version metadata. |
| store.verify | none | deep (boolean, default true) | integrity status and structured diagnostics. |
| store.migrate | none | dry_run (boolean, default false) | migration report, imported count, warnings; requires legacy store and no active target DB. |
| store.snapshot | output_path (non-empty string) | overwrite (boolean, default false) | verified snapshot path, byte size, checksum. |
| store.snapshot.verify | snapshot_path (non-empty string) | expected_sha256 | snapshot integrity, project/schema compatibility, byte size and SHA-256. |
| store.snapshot.restore | snapshot_path (non-empty string) | expected_sha256 | restored integrity report and retained pre-restore safety snapshot. |

`store.snapshot` requires `output_path` as a non-empty string identifying the destination file. `overwrite` is a boolean and defaults to false; an existing destination is preserved unless it is explicitly set to true.

store.init creates a new project-local store only when no database exists. It validates and preserves an existing config.toml, or creates the generic default configuration when absent. It refuses to initialize over legacy Markdown task files or index.json; use store.migrate for those projects. A repeated or concurrent initialization that loses the no-clobber database activation returns store_already_initialized. The CLI may generate a project ID when --project-id is omitted; JSON API callers must supply project_id in the request envelope.

store.info additionally reports todoing_version, the version of the binary that serves the request, and config, the effective project configuration. The config object has the same shape as the `todoing config --json` result: format_version, statuses (id, label, enabled, and outcome when set), transitions, policy, locking, and the additive `status_hint` object. Both fields are additive; an older consumer that ignores unknown response fields keeps working unchanged.

store.migrate is non-destructive. It refuses to overwrite an existing database. A dry run validates sources and reports expected actions without activating a database.

store.snapshot uses SQLite Online Backup API. It is rejected while any task lock is active. The destination must not resolve to the active database path. Existing destination files are not overwritten unless overwrite=true. The snapshot is reopened and integrity-checked before success is returned.

store.snapshot.verify opens the supplied snapshot independently and checks project identity, the exact supported schema, SQLite integrity, foreign keys and SHA-256. Relative paths are resolved from the project root. When expected_sha256 is supplied, it must match the computed digest.

store.snapshot.restore restores the complete store from a verified snapshot using SQLite Online Backup API into the existing database connection; it does not replace the database file. The operation rejects the active database as its source and rejects active task locks. It acquires an exclusive SQLite database lock before checking lock state and capturing the verified pre-restore safety snapshot under .todoing/backups/, then retains that lock through restore. The safety snapshot therefore represents the exact database state immediately before mutation and is retained after success. If restore or post-restore verification fails, Todoing attempts to restore the safety snapshot before returning the original error. Supplying expected_sha256 is recommended and rejects a mismatched snapshot before any mutation with `snapshot_checksum_mismatch`. Restore requires a snapshot with the same project ID and currently supported schema version; automatic downgrade/upgrade is not performed. All Todoing processes must allow the exclusive database lock to be acquired; open readers/writers are blocked by SQLite during restore.

## 3. Task operations

### task.create

Required:
- title: non-empty string.

Optional:
- status_id: enabled status ID; defaults to the first enabled status in configuration. An unknown or disabled status_id is rejected with `invalid_status`.
- body: string; defaults to empty. Long bodies need no special API support: `body` is a JSON string in the request. The human CLI `add` command can read it from a file or stdin (`--body-file <PATH>`, `-` = stdin) and sends the content as this string; the API contract is unchanged.
- labels: array of non-empty strings; defaults to empty.
- reason: cancellation reason; required when status_id maps to the cancelled outcome and the cancellation policy (`require_cancel_reason`, default on) is enabled, optional otherwise. A missing, blank, or over-limit reason is rejected with `reason_required`. A non-empty reason is recorded in the `task.create` operation-history details as `{"reason": "<trimmed text>"}`.

Result: the created task, version 1, and event ID. The ID is allocated transactionally and never reused.

Note (2.0.1 behavior, fixed in 2.0.2): on a store without a `todo` status, the CLI `add` sent the hardcoded `todo` default to `task.create`, which rejected the call with `invalid_status_transition` and a misleading message instead of using the first enabled configured status. Verbatim: `Error: Invalid status transition: Status 'todo' is missing or disabled` and the JSON error code `invalid_status_transition`; no task was created, and the rejection was recorded in history under that wrong code. Since 2.0.2 the default resolves to the first enabled configured status, and an explicit unknown or disabled status_id fails with `invalid_status`.

### task.list

Optional:
- status_id: exact status ID filter.
- outcome: active, completed, or cancelled.
- labels: array of labels; multiple labels use AND semantics and case-insensitive comparison.
- query: case-insensitive substring across title, body, and labels; exact match against status ID.
- limit: positive integer; omitted means no limit.
- reverse: boolean; default false. Default order is descending task ID; reverse=true is ascending.
- archive_state: active (default), archived, or all.

Locks do not gate reads: a locked task is returned in list/search results with its fields and ID, like any other task. Every listed task object carries the `lock` field described under task.get.

When the store contains groups, the task.list response data carries `groups` next to `tasks`. Without filters every group is returned, including a group whose members have all been archived out of the default view and a group that has no members yet. When a filter is applied — `status_id`, `outcome`, `labels`, `query`, or `archive_state: archived` — a group appears when at least one of its members survives the filters, and a selected group is never trimmed: it always carries its complete member list and links. Filters and limit/reverse shape `tasks` only. `task.get` never carries `groups`. Task objects in both responses are otherwise unchanged apart from one additive field, `group_id`: the owning group's id, or `null` when the task belongs to no group.

### task.get

Required:
- task_id: positive integer.

Result: current task fields, labels, commit references, dependency IDs, active external references, current outcome, current version number, baseline version number if one exists, revision_count, final_commit_sha, and `lock`.

A locked task is readable by any client; locks do not gate reads, and a lock credential supplied to task.get is ignored. Archived tasks remain readable by ID, but are omitted from the default task.list result.

`lock` reports the task's lock row to every client without needing a credential: `null` when the task was never locked or the row is released, otherwise an object with `state` (`active` while the lease has not lapsed, `expired` once it has), `owner_id`, `is_me`, `expires_at` (epoch milliseconds, or null when absent), and `fencing_generation`. `is_me` is a convenience flag — true only when the stored owner matches the deterministic local identity of the requesting process — not an authentication result. The lock token and its hash are never included. The field appears only in the task objects of task.get and task.list.

### task.archive

Required:
- task_id.

Moves a task into the archive without changing workflow status or terminal outcome. The task and all its history, versions, dependencies, labels, and commit references are retained. The operation is idempotent; an already archived task returns no_op=true without creating a task version.

### task.restore

Required:
- task_id.

Restores an archived task to the active list without changing workflow status or terminal outcome. The operation is idempotent; an already active task returns no_op=true without creating a task version.

Archived tasks are read-only until restored. Ordinary mutations and new lock acquisition are rejected with task_archived. Archive and restore obey existing lock ownership rules. Archiving does not cascade to dependent or prerequisite tasks.

### task.update

Required:
- task_id.
- patch: object containing one or more of title and body.

Optional fields not present in patch are unchanged. Empty patch is rejected. Status, labels, commits, dependencies, and outcome are changed through their dedicated operations; cancellation is only recorded via task.cancel with a reason, never through this operation.

Like `task.create`, `patch.body` is a JSON string, so long bodies need no file support at the API level. The human CLI `body` and `append` commands (the CLI surface of body replacement and body appending) can read the text from a file or stdin (`--body-file <PATH>`, `-` = stdin) and send the content as `patch.body`; the API contract is unchanged.

Result: updated task and new version.

### task.status.set

The base status operation. `task.complete`, `task.cancel`, and `task.reopen` are synonyms of it: each resolves to a configured status and records its operation history under `task.status.set`.

Required:
- task_id.
- status_id: enabled configured status. An unknown or disabled status is rejected with `invalid_status`.

Optional:
- reason: string; non-empty. The single reason rule makes it mandatory for backward moves (a target earlier in board order), for moves that clear or change a terminal outcome, and for cancelled-outcome targets while `require_cancel_reason` is enabled; the policy never waives the first two. A missing, blank, or over-limit reason is rejected with `reason_required` (exit 2). The reason is recorded in the operation history.

Movement between enabled statuses is free: the deprecated `[[transitions]]` configuration is not validated and no longer gates anything. A task with a terminal outcome must be reopened first (`task_terminal`); archived tasks are rejected with `task_archived`. When the status a synonym resolves to does not exist among the enabled statuses, the refusal is `target_status_unavailable` (exit 2) and names the `[[statuses]]` entry to add. Stored-state conflicts return `state_mismatch` (exit 70). Every status-pipeline refusal carries an optional `hint` naming the exact next command or field.

Result: updated task and new version.

### task.complete

Required:
- task_id.

Synonym of `task.status.set` to the first enabled status whose outcome is `completed`. Rejects a task that already has a terminal outcome. When no enabled status carries the completed outcome, the refusal is `target_status_unavailable`.

### task.cancel

Required:
- task_id.
- reason: string; non-empty cancellation reason, at most policy.max_cancel_reason_len characters (default 2000).

Synonym of `task.status.set` to the first enabled status whose outcome is `cancelled`. A missing or blank reason is rejected with `reason_required`, as is an over-limit reason. The reason is recorded in operation-history details. When no enabled status carries the cancelled outcome, the refusal is `target_status_unavailable`. With [policy] require_cancel_reason = false the reason becomes optional again.

### task.reopen

Required:
- task_id.

Optional:
- target_status_id: enabled configured status that carries no terminal outcome.
- reason: string; mandatory while the task is terminal (single reason rule).

Synonym of `task.status.set` back to a non-terminal status: `target_status_id` when given, otherwise the first enabled status without an outcome. A target that carries a terminal outcome, or a project without any outcome-less enabled status, is rejected with `target_status_unavailable` (exit 2), naming the `[[statuses]]` entry to add. Clears the terminal outcome; the history is recorded under `task.status.set`.

Result: updated task and new version.

## 4. Labels and Git references

### task.label.add / task.label.remove

Required:
- task_id.
- label: non-empty string.

The operation is idempotent. Label matching for duplicate prevention is case-insensitive; the original display spelling is preserved for the first stored label.

Result: updated task and new version when state changes. A no-op does not create a new version.

### task.commit.add

Required:
- task_id.
- revision: Git revision expression resolvable in the project repository.

Todoing resolves the revision to a full commit SHA and stores the SHA. Commit references are traceability metadata, not proof of completion.

Result: updated task and new version when a new reference is added. Re-adding an existing SHA is a no-op.

## 5. External references, Review history, and final commit

### task.external-ref.add

Required:
- task_id
- namespace: non-empty string, up to 128 characters.
- value: non-empty string, up to 512 characters.
- relation: non-empty string, up to 128 characters.

Optional:
- scope: task (default) or project.

Honors task lock ownership; when the task is locked, the caller must supply its valid lock token. Active namespace/value pairs are unique within a task for task scope and across the project for project scope. An identical active reference on the same task is a no-op. Reusing an active pair with different relation/scope on the same task returns external_ref_conflict. A project-scoped pair conflicts with any active reference using that pair anywhere in the project; task-scoped pairs may be reused on different tasks. Successful changes create a version and history event atomically.

### task.external-ref.list

Required:
- task_id.

Optional:
- include_removed: boolean, default false.

Not gated by locks: references are returned regardless of the task's lock state, and a lock credential is ignored. Returns references ordered by creation time. Removed references are included only when include_removed=true.

### task.external-ref.remove

Required:
- task_id
- reference_id

Honors active task-lock ownership: an unlocked task may be modified without a token; when locked, only the owner with a valid token may remove the reference. Removal is soft: removed_at and removed_by are retained. Repeated removal is a no-op; an unknown reference_id returns external_ref_not_found. A successful removal creates a task version and history event atomically.

### task.review.add

Required:
- task_id
- review_id: stable non-empty ID, up to 128 characters.
- version_no: existing version number of the same task.
- reviewer: non-empty reviewer label, up to 256 characters.
- outcome: approved or changes_requested.

Optional:
- comments: ordered JSON array of JSON values (any valid JSON value is allowed as an array element), default empty.

Honors active task-lock ownership: an unlocked task may be modified without a token; when locked, only the owner with a valid token may add a Review. Review records are append-only and linked to the reviewed immutable version. Repeating review_id with the same canonical payload is a no-op; a different payload returns review_id_conflict. A missing version returns review_version_not_found. Each newly accepted changes_requested review increments revision_count exactly once. Approval does not change workflow status or revision_count. Record, counter, task version, and history event are committed atomically. Result: the Review record, reviewed_version_no, task_version_no, revision_count, and no_op.

### task.review.list

Required:
- task_id.

Optional:
- before_record_id: pagination cursor; returns records with smaller IDs.
- limit: positive integer; default 100.

Not gated by locks: review records are returned regardless of the task's lock state, and a lock credential is ignored. Returns immutable review records newest-first, including record_id for pagination.

### task.commit.finalize

Required:
- task_id
- revision: Git revision expression resolvable to a commit in the project repository.

Honors active task-lock ownership: an unlocked task may be modified without a token; when locked, only the owner with a valid token may set the marker. Todoing resolves the revision to a full Git SHA. Repeating the current SHA is a no-op. Replacing an existing SHA requires the task to have been explicitly reopened after the previous assignment; otherwise task_terminal is returned. A terminal task must be reopened before changing the marker. The prior SHA remains in immutable task versions and operation history. The marker cannot be cleared. Result: task_id, resolved final_commit_sha, task_version_no, and no_op.

## 6. Dependencies

### task.dependency.add

Required:
- task_id.
- depends_on_task_id.

Both tasks must exist in the same project store. Self-dependencies and direct/indirect cycles are rejected. The cycle check and edge insert occur in one transaction.

Result: updated task, new version, and event ID.

### task.dependency.remove

Required:
- task_id.
- depends_on_task_id.

Result: updated task and new version when an edge is removed. Removing a missing edge returns dependency_not_found.

### task.dependency.list

Required:
- task_id.

Not gated by locks: the requested task is readable regardless of its lock state. Returns dependency IDs and a parallel `states` array in which each dependency reports its real status, outcome, and archive state plus `locked: true` when an active lock row exists for it, regardless of the caller's credential or lease expiry. Each state also reports `satisfied: true` only when the dependency's outcome is `completed`; a cancelled dependency is terminal but never satisfied.

## 7. History and versions

### task.history.list

Required:
- task_id.

Optional:
- before_event_id: pagination cursor; returns events with smaller IDs.
- limit: positive integer; default 100.

Returns newest-first operation events with actor, timestamp, operation, previous/requested values, outcome, and error code where applicable.

### task.version.list

Required:
- task_id.

Optional:
- before_version_no: pagination cursor.
- limit: positive integer; default 100.

Returns immutable version metadata, newest first.

### task.version.get

Required:
- task_id.
- version_no.

Returns the complete immutable task snapshot.

### task.version.compare

Required:
- task_id.
- from_version_no.
- to_version_no.

Returns deterministic field-level differences between two versions of the same task.

### task.version.approve

Required:
- task_id.
- version_no.

Sets the user-approved baseline to an existing version belonging to that task. Appends an operation-history event. Does not create a task version. There is no CLI command for this operation. Todoing does not authenticate a human actor; Manifest MUST call this JSON operation only after explicit user approval.

## 8. Task locks

### task.lock.acquire

Required:
- task_id.

The caller supplies actor_id in the envelope. Todoing derives a deterministic owner/session ID per OS user and canonical project root (`session-<32 hex>`), identical in the CLI and the JSON API, so a lock acquired on one surface is recognised as self-held on the other. Todoing generates a 256-bit random lock token. The token is returned once and must be kept secret by the client. Only its SHA-256 hash is stored.

Locks gate writes only. When a write reaches a task whose active lock is held by this same client (same derived owner ID) but no credential was supplied, the write is refused with the stable code `task_locked` and a message stating that this client holds the lock and the credential is missing, naming `TODOING_LOCK_TOKEN` (CLI) and the top-level `lock_token` request field (JSON API). A write from a different client without a valid credential is refused with `task_locked` and the message "Task is locked by another client"; a stale token returns `stale_lock` and an expired lease returns `lock_expired`.

Returns owner_id, lock_token, fencing_generation, acquired_at, heartbeat_at, and expires_at.

Acquisition uses a short SQLite EXCLUSIVE transaction. An active unexpired lock causes task_locked. An expired lock continues to block a new acquire and returns task_locked. The caller must invoke task.lock.recover explicitly after the configured recovery grace; acquire never performs implicit takeover.

### task.lock.heartbeat

Required:
- task_id.
- owner_id.
- fencing_generation.
- the lock credential: the top-level `lock_token` request field, or — for the `todoing api` stdin transport — the `TODOING_LOCK_TOKEN` environment variable when the envelope field is absent. The explicit envelope field wins.

Renews the lease only if owner, token, generation, and lease state all match. An expired lease cannot be renewed.

Returns the new heartbeat_at and expires_at.

### task.lock.release

Required:
- task_id.
- owner_id.
- fencing_generation.
- the lock credential, using the same channels and precedence as heartbeat.

Releases only the current owner's lock. The lock row is retained with state=released so the fencing generation is never reset.

Returns released_at and fencing_generation.

### task.lock.recover

Required:
- task_id.

No lock token is accepted: an explicit envelope `lock_token` is rejected, and `task.lock.acquire` and `task.lock.recover` ignore the `TODOING_LOCK_TOKEN` environment fallback (as do `store.init` and `store.migrate`). A `lock_token` inside `args` is rejected as an unknown field with a message explaining that it is a top-level request field or the `TODOING_LOCK_TOKEN` environment variable. Recovery succeeds only after lease expiry plus the configured recovery grace. Todoing creates a new owner/session ID and token, increments fencing_generation, and records the recovery event.

Returns the new owner_id, lock_token, fencing_generation, and expires_at. There is no automatic takeover and no force-recovery operation in the MVP.

## 9. Alarm operations

### alarm.create / alarm.update

Required:
- alarm_id: stable non-empty ID, up to 128 characters.
- Exactly one source: task_id, event_id, or occurrence_id.
- trigger_type: absolute, before_start, or before_end.
- For absolute: trigger_at (RFC3339); offset_seconds is omitted.
- For before_start/before_end: offset_seconds (non-negative); trigger_at is omitted.
- recipients: non-empty array of unique recipient_key and recipient_snapshot pairs. recipient_snapshot is an opaque JSON object, maximum 16 KiB.

Optional:
- enabled: boolean, default true.
- busy_policy: deliver_anyway (default), skip, or defer_until_free.

Updating an alarm replaces its recipient routing set for future delivery planning. Existing delivery rows retain their immutable recipient snapshot and idempotency key. Disabling an alarm cancels its pending unsent deliveries. A source must exist and be active. Todoing stores routing data opaquely; it does not interpret provider-specific fields.

### alarm.get

Required:
- alarm_id.

Returns the alarm configuration and its current recipient snapshots. Unknown IDs return alarm_not_found.

### alarm.list

Optional filters:
- alarm_id
- task_id
- event_id
- occurrence_id

With no filters, returns all alarms ordered by creation time and ID. Recipient snapshots are returned as opaque JSON values.

### delivery.acknowledge / delivery.complete / delivery.snooze / delivery.skip

User lifecycle operations on a single delivery. All require `delivery_id`, are idempotent writes (a UUID `request_id` is required), and append one immutable audit row per effective action. Repeating an already effective action returns `changed: false` without a second audit row. Unknown deliveries return `delivery_not_found`; actions impossible in the current delivery state return `delivery_not_actionable`.

- `delivery.acknowledge` marks a `pending`, `sending` or `delivered` reminder as seen by the recipient (`acknowledged_at`). It never completes a task or event.
- `delivery.complete` marks a `delivered` reminder as completed (`completed_at`). It changes the delivery record only and never infers completion of an underlying task.
- `delivery.snooze` requires a future RFC3339 `snooze_until` and an optional `reason`. It creates a one-off child delivery (`delivery_kind: snooze`) linked to the source delivery and scheduled at the requested time; the recurrence rule, the original alarm trigger and the occurrence set stay unchanged. A second snooze while the child is pending returns `delivery_not_actionable`.
- `delivery.skip` marks a `pending` or `sending` reminder as `skipped` (`skipped_at`). The optional `reason` defaults to `user_skip`, distinct from the busy-policy reason.

## 10. Schedule queries

### schedule.agenda / schedule.busy

Both operations require RFC3339 `start_at` and `end_at` query bounds. The range is half-open `[start_at,end_at)`; start must precede end.

- `schedule.agenda` returns active calendar events, scheduled active tasks, and materialized active occurrences in the range. Deadline-only tasks are included when the deadline falls in the range.
- `schedule.busy` returns only active calendar events and tasks/occurrences marked `time_blocking=true`.
- Tasks default to `time_blocking=false`; events are always busy.
- All-day ranges are converted from local dates to UTC using the entity timezone and shared DST resolver.
- Results are sorted by start instant, then kind and stable ID.

### schedule.overlaps

Requires either `start_at`/`end_at` or `start_date`/`end_date`, plus `timezone_id` for all-day ranges. Optional `task_id`, `event_id`, and `occurrence_id` exclude the entity being edited. Returns all intersecting busy intervals.

### Mutation conflict warnings

`task.temporal.set` accepts optional `time_blocking`. If omitted, the current value is preserved. Setting it to true requires a complete interval. `calendar.event.create`, `calendar.event.update`, and blocking `task.temporal.set` always persist valid mutations, even when overlaps exist. Responses include `warning: "schedule_overlap"` and all matching `conflicts[]`; no conflict is a write rejection.

## 11. Groups

Groups bundle tasks under one goal with an ordered membership and link cards to supporting
artifacts. Group operations need the SQLite store, never take a task lock, and record their
reason in group history (group.create is exempt). Every group refusal carries an optional
`error.hint` naming the next call: a repeat of the failed request with `reason`, the
`group.member.remove`/`group.member.move` pair for a membership conflict, or the read
operation (`group.list`, `group.get`) that shows the ids to use. Group state words describe
membership, not success: `empty` = no members, `partial` = closed with a cancelled member,
`stalled` = all remaining work archived, `done` = every member completed.

### group.create

Args: `group_id` (client-chosen, 1..=128), `title` (1..=256), `goal` (1..=4096), `done_when`
(1..=4096). Data: `{"group": ...}`. A duplicate id fails with `group_already_exists` (exit 4);
`details` carries `group_id` and a `hint` that names `group.list`.

### group.update

Args: `group_id`, optional `title`/`goal`/`done_when`, `reason`. Supplying no change returns the
current group; any change requires a non-empty `reason` (else `group_reason_required`, exit 2).
Data: `{"group": ...}`.

### group.list / group.get

`group.list` takes no arguments and returns `{"groups": [...]}`. `group.get` takes `group_id` and
returns `{"group": ...}`. A missing group fails with `group_not_found` (exit 3).

### group.member.add / group.member.move / group.member.remove

Args: `group_id`, `task_id`, `reason` (non-empty, else `group_reason_required`), and for
add/move `position` (0-based; add shifts later members right, move reorders and renumbers).
Data: `{"group": ...}`; `group.member.add` adds `no_op` (true when the task is already a member;
a no-op writes no history). A task already in another group fails with `group_member_conflict`
(exit 2; the embedded HTTP server still reports 409); an archived task is refused with
`task_archived` while a terminal task is accepted.

`group.member.move` also accepts an optional `target_group_id`: the task transfers to that group
in one transaction — removed from the source, inserted into the target at `position` (default:
the last position), both groups stay dense, and one history row names both groups. The target
follows the `group.member.add` rules: an unknown group fails with `group_not_found`, an archived
task with `task_archived`, and a task that is not a member of `group_id` fails with
`group_member_not_found`; a rejection changes nothing. Naming the current group (or omitting
`target_group_id`) performs the ordinary position move. Transfer data is the target group object
plus a sibling `source_group`: `{"group": ..., "source_group": ...}`.

### group.link.add / group.link.remove

`group.link.add` args: `group_id`, `kind` (`document` | `specification` | `url`), `path`,
`answers`, `open_when`, optional `anchor`, `required` (default false), `position` (default
append), optional `link_id`, `reason`. Passing the `link_id` of an existing link of the same group
updates that link in place instead of creating one — this is how an optional link is promoted to
required — while an id owned by another group fails with `group_link_not_found`. A group holds at
most two required links; a third, whether created or promoted, fails with
`group_required_link_limit` (exit 4). `group.link.remove` args: `group_id`, `link_id`, `reason`.
Data: `{"group": ...}`; unknown ids fail with `group_link_not_found` (exit 3).

## 12. No-op semantics

A successful request that does not change task state (for example, adding an already-present label or commit reference) returns the current task and no_op=true. The accepted operation is recorded in operation history, but no task version is created because no task state was saved.

Lock heartbeat is not a task save. Lock events are recorded in operation history but do not create task versions.

## 13. Contract test requirements

For every operation, tests must cover:
- Valid request and exact response schema.
- Missing/invalid required fields.
- Unknown fields and unsupported operation.
- Project ID mismatch.
- Actor attribution.
- Lock owner and non-owner behavior.
- Stable error code and process exit code.
- stdout contains exactly one JSON response; stderr contains diagnostics only.
- Atomic state/version/history behavior for mutations.
- No-op behavior where applicable.

## 14. Embedded UI server (HTTP transport)

`todoing ui` serves the same operations over HTTP on 127.0.0.1, reusing the in-process JSON API. Error responses map the stable API error code to an HTTP status and keep the human-readable message in `error` alongside the machine code in `code`:

- 400: invalid_request, unsupported_api_version, project_id_mismatch, config_invalid, migration_required, reason_required, target_status_unavailable, group_reason_required, invalid_status.
- 404: task_not_found, version_not_found, dependency_not_found, external_ref_not_found, review_version_not_found, group_not_found, group_member_not_found, group_link_not_found.
- 409: task_terminal, task_archived, task_locked, lock_expired, stale_lock, invalid_status_transition, dependency_cycle, external_ref_conflict, review_id_conflict, group_already_exists, group_member_conflict, group_required_link_limit.
- 500: any other failure (store, I/O, internal errors).

Error body shape: `{"error": "<message>", "code": "<code>"}`.

The legacy markdown backend has no operation history: a cancellation reason is persisted in the task frontmatter as `cancel_reason` and shown by `todoing see`.
