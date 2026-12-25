# Design: task groups with ordered membership and document links

## Design constraints

- Todoing remains an independent, local-first Rust CLI with no Manifest, OpenSpec, or harness
  concepts in the core (`openspec/config.yaml:5-7`).
- Existing API v1 clients must keep working: new operations are additive, and the task object
  only gains fields.
- Existing task data, immutable versions, and history must remain intact across the migration.
- SQLite schema changes use numbered, checksummed migrations and must be reflected in
  `REQUIRED_SCHEMA_OBJECTS` (`src/storage/store.rs:20-57`).
- Windows and Unix-like behavior must be covered by the existing CI matrix
  (`.github/workflows/ci.yml:13-40`).
- A group is not a task: it must not reuse `task_versions`, `task_locks`, or the task status
  workflow.

## Data model

Migration `migrations/0004_task_groups.sql`, schema version 4. Three tables, four indexes, no
triggers.

```sql
CREATE TABLE task_groups (
    group_id    TEXT PRIMARY KEY CHECK (length(trim(group_id)) BETWEEN 1 AND 128),
    title       TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 256),
    goal        TEXT NOT NULL CHECK (length(trim(goal)) BETWEEN 1 AND 4096),
    done_when   TEXT NOT NULL CHECK (length(trim(done_when)) BETWEEN 1 AND 4096),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    created_by  TEXT NOT NULL CHECK (length(trim(created_by)) > 0)
);

CREATE TABLE task_group_members (
    group_id    TEXT NOT NULL REFERENCES task_groups(group_id) ON DELETE RESTRICT,
    task_id     INTEGER NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
    position    INTEGER NOT NULL CHECK (position >= 0),
    reason      TEXT NOT NULL CHECK (length(trim(reason)) BETWEEN 1 AND 2048),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (group_id, task_id),
    UNIQUE (task_id)
);

CREATE TABLE task_group_links (
    link_id     TEXT PRIMARY KEY CHECK (length(trim(link_id)) BETWEEN 1 AND 128),
    group_id    TEXT NOT NULL REFERENCES task_groups(group_id) ON DELETE RESTRICT,
    kind        TEXT NOT NULL CHECK (kind IN ('document', 'specification', 'url')),
    path        TEXT NOT NULL CHECK (length(trim(path)) BETWEEN 1 AND 1024),
    anchor      TEXT CHECK (anchor IS NULL OR length(trim(anchor)) BETWEEN 1 AND 256),
    answers     TEXT NOT NULL CHECK (length(trim(answers)) BETWEEN 1 AND 2048),
    open_when   TEXT NOT NULL CHECK (length(trim(open_when)) BETWEEN 1 AND 2048),
    required    INTEGER NOT NULL CHECK (required IN (0, 1)),
    position    INTEGER NOT NULL CHECK (position >= 0),
    created_at  TEXT NOT NULL
);

CREATE INDEX idx_group_members_task ON task_group_members(task_id);
CREATE INDEX idx_group_members_order ON task_group_members(group_id, position);
CREATE INDEX idx_group_links_order ON task_group_links(group_id, position);
CREATE INDEX idx_groups_updated ON task_groups(updated_at);
```

The required-link limit is validated in the repository inside the same transaction, following the
accepted decision in Q3: a third `required` link, or promoting an optional link to required when two
already exist, is rejected with `group_required_link_limit` before any write. The database does not
carry a counting trigger, so a direct SQL write can exceed the limit; that limitation is recorded in
the `task-storage` delta. Group deletion is not provided in this change, so `ON DELETE RESTRICT`
stays consistent with the rest of the schema (`migrations/0001_initial.sql:47-53`,
`migrations/0003_task_references_reviews.sql:6-17`).

`group_id` is a domain text id supplied by the client, like `reference_id` and `review_id`; it is
validated against the same 1..128 trimmed-length rule. Ids are never derived from row numbers, so
they stay stable across snapshots and restore. A duplicate id is an explicit error, never a silent
second group: `group.create` with an existing id fails with `group_already_exists`, and the message
and `details.hint` tell the caller to list existing groups first (`group.list` or
`todoing group ls`).

### Why membership is not a column on `tasks`

The alternative — `ALTER TABLE tasks ADD COLUMN group_id` — would make every membership change a
task mutation. By the current repository rule, every task mutation calls `check_lock`
(`src/storage/task_repository.rs:219-231`) and writes a new task version plus a history event
(`persist_task_change`, `src/storage/task_repository.rs:2449-2457`). Joining a group is not a change
to the task's content, so it must not create a version, must not fail on a locked task, and must not
require the lock credential. Deriving `group_id` from `task_group_members` at read time keeps the
task write path untouched and keeps a single source of truth for membership.

Consequence: the `Task` struct gains `group_id: Option<String>` populated by a `LEFT JOIN` in the
read query, and `TaskSnapshot` is **not** extended. Extending `TaskSnapshot`
(`src/storage/task_repository.rs:143-167`) would otherwise require `#[serde(default)]` on the new
field, because snapshots written by earlier versions lack it and `load_snapshot`
(`src/storage/task_repository.rs:1743-1754`) deserializes them without defaults for later fields.

### Positions

`position` is dense `0..n-1` per group and is maintained by the write path, not by the caller's raw
number:

- `group.member.add` accepts `position` in `0..=len` (append when `len`). The transaction shifts
  every row with `position >= requested` by `+1` in descending order, then inserts.
- `group.member.move` accepts `position` in `0..=len-1` and rewrites every position of the group in
  a single `UPDATE`, ordered by `(position, task_id)` with the moved task removed and reinserted.
- `group.member.remove` closes the gap by renumbering the remaining rows.

No unique constraint exists on `(group_id, position)`: SQLite cannot defer uniqueness to commit, and
a two-step shift would need temporary sentinel positions that would then be observable if a process
died mid-transaction. Dense renumbering inside one `Immediate` transaction is simpler and gives a
deterministic total order; read order is `(position, created_at, task_id)` so even a hand-edited
database produces a stable order.

## Read projection

### Group object

```json
{
  "id": "g-01J8...",
  "title": "Ship local-first task groups",
  "goal": "Agents can follow an ordered queue toward one objective.",
  "done_when": "All members are done and the last link is verified.",
  "state": {
    "status": "in_progress",
    "total": 4,
    "completed": 1,
    "cancelled": 0,
    "archived": 0,
    "open": 3,
    "next_task_id": 12
  },
  "members": [
    { "task_id": 12, "position": 0, "reason": "Schema first: everything else depends on it.",
      "status_id": "todo", "outcome": null, "archived": false }
  ],
  "links": [
    { "id": "l-01J8...", "kind": "document", "path": "docs/architecture/decisions.md",
      "anchor": "sqlite-migrations", "answers": "How migrations are versioned.",
      "open_when": "Before writing migration 0004.", "required": true }
  ],
  "created_at": "2026-12-25T09:00:00Z",
  "updated_at": "2026-12-25T09:10:00Z"
}
```

`state.status` is computed, never stored (accepted in review, Q11). Terminality is taken from the
member's stored `outcome`
(`completed` or `cancelled`, derived from the project status configuration in `src/config/mod.rs`
and `.todoing/config.toml`); archiving does not change a task's outcome, so it cannot change a
member's terminality either. With `open` = members without a terminal outcome:

- `empty` — no members;
- `done` — at least one member and every member has outcome `completed`;
- `partial` — every member is terminal and at least one is `cancelled`; the group is closed but the
  goal was not fully reached, so a client MUST NOT read `partial` as success;
- `stalled` — not `done` and not `partial`, and every `open` member is archived, so no member can be
  worked on until one is restored;
- `in_progress` — not `stalled`, at least one non-archived `open` member is beyond the first enabled
  status;
- `pending` — not `stalled`, and every non-archived `open` member is still in the first enabled
  status.

Counts always describe the whole group: `total` members, `completed`, `cancelled`, `archived`
(currently archived, whatever their outcome), and `open` (no terminal outcome, archived or not).

Archived members keep their place, reason, and position. Archiving the single open member therefore
turns the group into `stalled`, never into `done`, and an archived member whose outcome was already
`completed` keeps the group on track. Member status is read from `tasks.status_id`/`tasks.outcome`;
an archived task reports `archived: true`.

`next_task_id` is the first member in position order that is neither terminal nor archived, so a
fresh session can resume without recomputing anything. It is null when the group is `done`,
`partial`, `empty`, or `stalled`.

### Membership admissibility

Accepted in review (Q12): an archived task MUST NOT join a group; `group.member.add` rejects it with
the existing `task_archived` code, and the caller restores the task first. A terminal task (outcome
`completed` or `cancelled`) MAY join a group: it records a step that is already finished, appears in
position order, and immediately affects `state` — one `cancelled` member is enough to make the group
`partial` once every member is terminal.

### `todoing ls --json`

Current SQLite path (`src/main.rs:1421-1477`) serializes the task array into `data`:

```rust
let data = serde_json::to_value(&tasks).unwrap();
cli_success(json_output, data, human);
```

Accepted decision (Q1): `groups` becomes a sibling of `data` in the envelope, and `data` keeps its
current array type.

```json
{ "api_version": 1, "ok": true,
  "data": [ ... tasks ... ],
  "groups": [ ... groups ... ] }
```

`groups` is present only when the store contains at least one group, so a store without groups
produces byte-for-byte the same envelope as today. `cli_success` (`src/main.rs:977-990`) currently
builds the envelope with `serde_json::json!`; it gains a variant that accepts an optional `groups`
value and inserts the key only when it is `Some` and non-empty. The legacy Markdown path
(`src/main.rs:730-761`) is untouched and never emits `groups`.

Consequence to implement: the envelope in `docs/api/v1/response.schema.json:25-29` and `:106` sets
`additionalProperties: false`, so `groups` must be added to both branches (success and, for
symmetry of the schema, only success) with the group object definition. This is a strict-schema
change, so `docs/integrations/consumer-contract.md` gains one sentence stating that `groups` is a
new optional envelope property.

### Filtering selects groups, never trims them

Accepted in review (Q5). When `ls` is filtered by status, label, query, or the archive flag, the
`groups` block contains only the groups that have at least one member matching the filter, and each
of those groups is reported with its **complete** member list, reasons, positions, and links.
Without any filter every group is reported, including an empty group and a group whose members are
all archived out of the default task view, so a goal never disappears before its first member joins.
`--limit` and `--reverse` shape `data` only; they never select or trim groups.

- A group with no matching member is omitted entirely, so `ls --status todo` does not drag in the
  whole board.
- A selected group keeps members that the filter excluded, because position, reason, and progress
  only make sense for the whole queue.
- `groups` is therefore never a filtered subset of members; it is a filtered set of groups with
  unfiltered contents.

`group.list` and `group.get` are never filtered.

Human-readable output is unchanged (accepted in review, Q10): plain `todoing ls` keeps printing only
the task list, and groups are readable through `todoing group ls`, which prints a nested block
(title, goal, criterion, ordered members with reasons, link cards). The `group` command's `about`
line in `--help` is the discovery path.

### API

`task.get`/`task.list` keep their current success payloads (`{"task": ...}` and `{"tasks": [...]}`);
`group_id` appears inside each task object automatically because `task_value`
(`src/api.rs:1193-1214`) serializes the whole `Task` struct. `group.list` and `group.get` return
`{"groups": [...]}` and `{"group": {...}}`.

Accepted in review (Q6): `task.list` also gains a `groups` sibling in its data object, so it returns
`{"tasks": [...], "groups": [...]}` when the store holds at least one group, and `{"tasks": [...]}`
otherwise. `task.list` already applies `archive_state`, `status_id`, `outcome`, `labels`, `query`,
`reverse`, and `limit` (`src/api.rs:629-696`); the Q5 rule applies unchanged — the filter predicate
selects which groups appear (at least one member must match), a selected group is never trimmed, and
without filters every group appears, including an empty one. `limit`/`reverse` order or truncate only
the `tasks` array, never the group selection. `task.get` stays single-task and does not carry
groups.

## Operations

All mutating `group.*` operations require a non-empty `reason` except `group.create` (see Open
Question Q4). Empty or whitespace-only reasons are rejected with `group_reason_required`.

| Operation | Args | Reason required | Result |
|---|---|---|---|
| `group.create` | `group_id`, `title`, `goal`, `done_when` | no (create) | created group |
| `group.update` | `group_id`, any of `title`/`goal`/`done_when`, `reason` | yes when anything changes | updated group |
| `group.list` | none | no | all groups with members and links |
| `group.get` | `group_id` | no | one group |
| `group.member.add` | `group_id`, `task_id`, `position`, `reason` | yes | updated group |
| `group.member.move` | `group_id`, `task_id`, `position`, `reason` | yes | updated group |
| `group.member.remove` | `group_id`, `task_id`, `reason` | yes | updated group |
| `group.link.add` | `group_id`, `kind`, `path`, `answers`, `open_when`, optional `anchor`, optional `link_id`, `required`, `position` | yes | updated group |
| `group.link.remove` | `group_id`, `link_id`, `reason` | yes | updated group |

New error codes, mapped to the existing exit-code classes
(`src/domain/error.rs:55-73`, `src/api.rs:1247-1277`):

- `group_already_exists` — `group.create` with an existing id — 4, with a hint to list groups first;
- `group_not_found` — 3, same class as `task_not_found`;
- `group_member_not_found`, `group_link_not_found` — 3;
- `group_reason_required` — 2, same class as the existing `cancel_reason_required`;
- `group_member_conflict` — a task already belongs to another group — 4;
- `group_required_link_limit` — a third required link — 4.

`group.member.add` on a task that is already a member of the same group is a no-op with
`no_op: true`, mirroring the `task.dependency.add` precedent
(`src/storage/task_repository.rs:1245-1248`). A task already member of a *different* group is
rejected with `group_member_conflict`. `group.link.add` with the `link_id` of an existing link of the
same group updates that link in place — the promotion path for a second required link — and an id
owned by another group is reported as `group_link_not_found`.

## Concurrency and history

Every mutating `group.*` transaction uses `TransactionBehavior::Immediate`, like task mutations
(`src/storage/task_repository.rs:1180-1307`), so two concurrent membership edits serialize on the
SQLite write lock and the 10-second `busy_timeout` (`src/storage/store.rs:16`). No group lock is
introduced (accepted in review, Q8):

- a group is not a task, and the existing lock model is keyed by `task_id`
  (`migrations/0001_initial.sql:95-119`);
- group mutations do not change task rows, so the "mutate a locked task" rule
  (`openspec/specs/task-locking/spec.md:9-11`) does not apply;
- the invariants at risk (dense positions, the two-required-links cap, one group per task) are
  checked inside the same `Immediate` transaction, so two concurrent membership edits cannot both
  pass the check; the one-group-per-task rule additionally has a `UNIQUE(task_id)` constraint.

Each mutating operation appends one row to `operation_history` with `task_id = NULL`,
`operation = 'group.member.add'` (and so on), and `details_json` carrying `group_id`, the affected
`task_id`/`link_id`, the previous and requested position, and the reason. This reuses the
precedent used for lock events (`src/storage/lock.rs:321-329`) and avoids a fourth table plus a
per-group version counter. `operation_history` is append-only (`task_history_versions` spec), so the
trail cannot be rewritten. Rejected mutations with `group_reason_required` are recorded with
`outcome = 'rejected'`, matching the cancel-reason precedent.

## Migration

`migrations/0004_task_groups.sql` is added to the constants block
(`src/storage/store.rs:17-19`), `SCHEMA_VERSION` becomes 4 (`src/storage/store.rs:15`), and the new
objects are appended to `REQUIRED_SCHEMA_OBJECTS` (`src/storage/store.rs:20-57`): three tables and
four indexes.

`initialize()` (`src/storage/store.rs:128-149`) applies `0001` + `0002` + `0003` + `0004` in order and
records four checksum rows; `migrate_schema()` (`src/storage/store.rs:638-698`) gains a `version <= 3`
step that verifies the `0003` checksum, applies `0004` in an `EXCLUSIVE` transaction, updates
`store_metadata.schema_version` to `'4'`, and inserts the checksum row. `validate_schema()` gains
`verify_migration_checksum(connection, 4, ...)` (`src/storage/store.rs:718-743`).

Failure recovery: the migration runs in a single transaction, so a crash or a failed DDL statement
rolls back all four objects and leaves version 3 intact — the same guarantee already tested for the
v2 → v3 step (`failed_archive_schema_migration_rolls_back_all_ddl_and_version_changes`,
`src/storage/tests.rs:881`). No backup file is written before schema migration; the existing
pre-mutation safety net is the explicit `snapshot` command (`src/storage/store.rs:227-336`), and the
change does not alter that. Known limitation to record in the delta: an operator who wants a
rollback point must run `todoing snapshot` before the first 2.1 invocation against a 2.0.x store.

Downgrade: a 2.0.4 binary opening a v4 store fails with `unsupported_schema_version`
(`src/storage/store.rs:643-645`, text in `src/storage/error.rs:86-88`). That behavior is deliberate
and unchanged; the migration does not add an escape hatch.

## CLI

New two-level command, following the existing `depends`/`lock` structure
(`src/main.rs:268-312`):

```
todoing group add --id <GROUP_ID> <TITLE> --goal <TEXT> --done-when <TEXT>
todoing group ls
todoing group show <GROUP_ID>
todoing group set <GROUP_ID> [--title ...] [--goal ...] [--done-when ...] --reason <TEXT>
todoing group member add <GROUP_ID> <TASK_ID> --position <N> --reason <TEXT>
todoing group member mv  <GROUP_ID> <TASK_ID> --position <N> --reason <TEXT>
todoing group member rm  <GROUP_ID> <TASK_ID> --reason <TEXT>
todoing group link add <GROUP_ID> --kind <KIND> --path <PATH> --answers <TEXT> --open-when <TEXT> [--anchor <A>] [--required] [--position <N>]
todoing group link ls <GROUP_ID>
todoing group link rm <GROUP_ID> <LINK_ID> --reason <TEXT>
```

`--json` is already global (`src/main.rs:33-34`), so every command gains machine output without new
flags. `about` strings must be one short sentence ending with a period, matching
`src/main.rs:47-109`. The `group` branch is added to `forced_sqlite()` (`src/main.rs:2065-2083`) and
the legacy match arm rejects it with the existing "not supported" message
(`src/main.rs:949-961`). Human-readable output for `group ls` is a nested list
(`title → goal → ordered members with reasons → link cards`).

## Documentation

- `docs/api/v1/operations.md`: new section for `group.*`, following the
  `Required:/Optional:/Result:` pattern, plus rows in the HTTP mapping table.
- `docs/api/v1/request.schema.json`: nine names appended to the operation enum.
- `docs/api/v1/response.schema.json`: seven error codes appended to the enum.
- `docs/integrations/consumer-contract.md`: one paragraph under "JSON API v1".
- `.agents/skills/todoing/SKILL.md`: a "Groups" section under "Common commands" and one rule in
  "Agent operating rules" telling the agent to read group cards instead of loading whole documents.
- `README.md`: the command table, if it lists commands.

## Testing strategy

See `tasks.md` for the test-first ordering. Storage tests live in a new
`src/storage/group_tests.rs` (pattern: `src/storage/dependency_tests.rs:12`); API tests in
`src/api.rs` `mod tests`/`mod contract_tests`; CLI tests in `tests/cli.rs` (pattern:
`tests/cli.rs:45-69`), which also carries the two hard-coded `schema_version == 3` assertions
(`tests/cli.rs:670`, `tests/cli.rs:727`) that must become 4.

## Decisions settled in review

Q1. **Resolved in review:** `groups` is a new top-level envelope property next to `data`; `data`
stays the task array and `groups` appears only when groups exist.
Q2. **Resolved in review:** `group.create` needs no reason; `group.update` requires one, because it
  can redefine the goal or the completion criterion.
Q3. **Resolved in review:** the two-required-links cap is validated only in the repository; the
database carries no counting trigger, and that limitation is recorded in the `task-storage` delta.
Q4. **Resolved in review:** group changes are recorded in the existing `operation_history` table;
  no separate group history table is introduced.
Q5. **Resolved in review:** the filter selects groups but never trims them — a group is reported
only when at least one member matches the filter, and a reported group carries its complete member
list.
Q6. **Resolved in review:** `task.list` reports `groups` alongside `tasks` under the same
  filter-selects-groups rule; `task.get` does not.
