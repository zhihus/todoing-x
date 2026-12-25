# Task groups with ordered membership and document links

**Status:** designed, not implemented. Implementation starts only after explicit human approval.

## Why

Agents choose the next task from a flat list. `task.list` and `todoing ls` return
tasks ordered by recency, with dependencies expressed only as pairwise edges
(`task_dependencies`, `migrations/0001_initial.sql:47-53`). Nothing in the store
records *why* a task should be done before another one inside a larger objective,
and nothing records which documents a reader must consult before working on that
objective. Per-task external references exist only through the JSON API
(`task.external-ref.add`, `src/api.rs:458-460`), carry a free-form
`namespace`/`value`/`relation` triple (`migrations/0003_task_references_reviews.sql:6-17`),
and have no CLI command at all.

The repository contains no group, goal, or ordered-queue concept: a case-insensitive
search for `group`, `goal`, and `цель` over `PRODUCT.md` returns no match, and `grep -i group`
over `src/` finds only an unrelated comment in `src/storage/task_repository.rs:1823`.

## What Changes

- Add a first-class entity **group** with `title`, `goal`, and `done_when`. A group has no
  status column and no stored lifecycle state; its observable state is computed at read
  time from its members.
- Add **ordered membership**: every member row stores `position` and `reason` ("why this
  task is here"). Agents insert a task at any position and move members with a stated reason.
  Order is persisted, so a new session reconstructs the queue from data alone.
- Add **structured link cards** on a group: `kind` (`document`, `specification`, `url`),
  `path`, `answers` ("what the file answers"), `open_when` ("when to open it"), optional
  `anchor`, and a `required` flag. At most two links in a group may be `required`.
  Document contents never enter the reading path; a client reads cards and opens a file
  only when needed.
- Expose membership on the task read projection as `group_id` only. Membership is derived
  from the membership table, not stored twice on the task row.
- Extend the `todoing ls --json` SQLite response with a `groups` block: group title, goal,
  `done_when`, ordered members with their reasons, and link cards. `groups` is a new top-level
  envelope property that sits next to `data`, is emitted only when at least one group exists,
  and leaves `data` as the unchanged task array. The shape of each task object is unchanged
  except for the additive `group_id` field.
- Add API v1 operations `group.create`, `group.update`, `group.list`, `group.get`,
  `group.member.add`, `group.member.move`, `group.member.remove`, `group.link.add`, and
  `group.link.remove`, plus CLI commands under `todoing group`.
- Require a non-empty reason on every membership mutation, every link mutation, and every group
  metadata update, and record each of them in `operation_history`. Creating a group needs no
  reason: its goal and completion criterion carry the intent.
- Add SQLite migration `0004_task_groups.sql` and raise the schema version from 3 to 4.

## Accepted product decisions

These come from the task statement and are treated as settled:

- A group is a separate entity, not a task. A group has no status; state is computed from
  members when read.
- Members are ordinary tasks with their own status, their own OpenSpec change, and their own
  locks. "One task — one change" is unchanged.
- Ordering and the per-member reason are stored data, not agent memory.
- Link cards are structured, and at most two per group may be required.
- The OpenSpec link stays one-way: a change references a task, never the reverse, and no
  specification link is attached to a task.
- Mutating operations require a reason for membership and link changes. A group metadata update
  requires a reason as well, because it can silently redefine the completion criterion; group
  creation does not. Accepted in review; see Q2 in the change report.
- The `groups` block is a new top-level property of the JSON envelope, next to `data`. `data`
  keeps its current task-array shape on the SQLite path, and `groups` is emitted only when the
  store contains at least one group. Accepted in review; see Q1 in the change report.
  Consequence accepted with it: the envelope in `docs/api/v1/response.schema.json:25-29` and
  `:106` must be widened to allow this property, because it currently forbids unknown properties.

## Design decisions settled in review

Every item below was put to the human reviewer as a numbered question (Q1–Q10) and answered. The
questions and the reasoning are summarised in the change report.

- P2. Membership is stored only in `task_group_members`; `group_id` on a task is a join-derived read
  field, so joining or leaving a group does not create a task version and does not require a task
  lock.
- P3. A task belongs to at most one group, enforced by `UNIQUE(task_id)`; work that serves two goals
  is split into two tasks instead of joining two groups.
- P4. Positions are dense integers `0..n-1` per group and are renumbered inside one transaction on
  every mutation; the position column has no uniqueness constraint.
- P5. Group mutations are recorded in the existing `operation_history` table with `task_id = NULL`
  and `details_json.group_id`; there is no per-group version counter and no group history table.
- P6. `group.create` takes a client-supplied `group_id`. A duplicate id fails with
  `group_already_exists` and a hint to list existing groups; it never creates a second group.
- P7. The two required links per group are enforced by the repository only. The database carries no
  counting trigger, and this limitation is stated in the `task-storage` delta.
- P8. Group operations take no task lock. Concurrent group edits serialize on the SQLite write
  transaction.
- P9. The `ls` filter selects groups but never trims them, and `task.list` reports `groups` under the
  same rule: a group appears only when at least one member matches, and a reported group carries its
  complete member list. `task.get` reports no groups; `reverse`/`limit` affect only the task array.
- P10. Plain `todoing ls` output is unchanged; groups are read through `todoing group ls`.
- P11. Computed state distinguishes a reached goal from a closed one. `done` requires every member
  to be `completed`; a group whose members are all terminal with at least one `cancelled` is
  `partial`, and a group whose only remaining work is archived is `stalled`. Terminality comes from
  the stored outcome, never from the archive flag, so archiving the last open task cannot silently
  complete a group. The projection reports `total`, `completed`, `cancelled`, `archived`, and `open`.
- P12. An archived task cannot join a group (`task_archived`); a terminal task can, and it affects
  the computed state immediately.

## Out of scope

- Group status, group-level lifecycle transitions, group archive/restore.
- Nested groups, group ordering among themselves, cross-project groups.
- Reading, indexing, or inlining document contents; validating that a link path exists.
- Per-group locks, group versioning, and group-level review records.
- Any change to the legacy Markdown backend. Groups exist only for the SQLite store.
- Any change to the Kanban UI (`src/ui_server.rs`, `ui/`).
- Bidirectional task/specification links.

## Impact

- Affected specs: new capability `task-groups`; deltas to `task-storage`, `task-json-api`,
  and `task-cli`.
- Storage: new migration, new required schema objects, schema version 3 → 4. A 2.0.4 binary
  refuses a v4 store with `unsupported_schema_version` (`src/storage/store.rs:643-645`).
- API: new operation names must be added to `OPERATIONS` (`src/api.rs:425-464`) and to the
  operation enum in `docs/api/v1/request.schema.json:34-73`; new error codes must be added to
  `docs/api/v1/response.schema.json:59-92`, `api_exit_code` (`src/api.rs:1247-1277`), and the
  HTTP mapping (`src/api.rs:1346-1368`).
- CLI: new `group` command tree, new help text, and updates to `.agents/skills/todoing/SKILL.md`.
- Compatibility: `todoing ls --json` gains one top-level envelope property `groups` on the SQLite
  path. `data` stays the task array, so readers of `data` are unaffected; a consumer that validates
  the response against a strict envelope schema must accept the new optional property. The
  repository's own envelope schema forbids unknown properties today and must be widened by this
  change.
