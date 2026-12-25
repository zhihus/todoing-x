# Design: sync the local line with develop

## Merge shape

- Integration branch `integrate/online-develop` starts at `fix/add-default-status`.
- `git merge origin/develop` — a merge commit, no rebase: 73 local commits keep their SHAs and
  the local line is the first parent.
- `fix/add-default-status` and `develop` are then fast-forwarded to the merge commit.

## Conflict policy

| Area | Winner | Reason |
|---|---|---|
| `task-json-api`, `task-cli`, `task-locking`, `task-status-configuration` contract text and code | local line | it is the published 2.x contract |
| Scheduling, recurrence, alarm delivery, ACL/actors, request idempotency code and operations | `develop`, added whole | the local line has no counterpart |
| `src/storage/store.rs` migration chain | merged by hand | see below |
| `README.md`, `docs/api/v1/*.md`, schemas | both: local contract paragraphs plus `develop` operations | additive |
| `Cargo.toml` | local version and provenance plus `develop` dependencies | the scheduler code needs them |
| `ui/README.md`, `src/ui_server.rs` | local | `develop` changes there are formatting and tests |

No `develop` fix commit (idempotency v16, OS actors/security, schema asserts v13–v16) may be
dropped when the local side wins a hunk.

## Schema: migration 17

- `develop` keeps 0004–0016 unchanged.
- The group migration is renamed `0017_task_groups.sql`; `SCHEMA_VERSION = 17`.
- The migration registry lists 1–17 with their checksums; `store.verify` covers all of them.

### Stores created by the local line at version 4

Such a store has `schema_version = 4` and row 4 of `schema_migrations` carries the group
migration checksum, while no calendar object exists. It cannot be opened by plain checksum
verification, because version 4 now means the calendar migration.

Reconciliation, before the regular migration run:

1. Recognize the store: `schema_version = 4`, row 4 checksum equals the group checksum, and the
   calendar tables are absent.
2. In one exclusive transaction: replace row 4 with the calendar migration checksum, apply
   migrations 0005–0016 in order with their checksum rows, then apply `0017_task_groups.sql` and
   record row 17. The group migration is written so that applying it over existing group tables
   is a no-op.
3. Any other checksum mismatch keeps failing as today.

Store data (tasks, versions, history, locks, groups) is not rewritten. A snapshot is taken under
`.todoing/backups/` before reconciliation when the snapshot API allows it without blocking.

### Stores from `develop` at version 16

Regular migration: apply 17, record the checksum row.

## Publication order

1. `backup/pre-merge-20261225`, `feat/require-cancel-reason`, `backup/pre-integration-20261124-185146`.
2. `fix/add-default-status` and `develop` — both are fast-forwards of their online counterparts
   (`develop` is the second parent of the merge commit), so no force push is needed.
3. Local `main` fast-forwards to `origin/main`.

## Personal data

`.zcode/`, `demo-*.png` and `.todoing/` stay untracked; `.zcode/` is added to `.gitignore`.
The unpublished commits are audited before step 1.

## Accepted deviations found during the merge

- Windows private-store ACL (`src/security.rs`): `develop` removed inherited entries before any
  explicit grant, which leaves the directory without a traversing ACE and fails every recursive
  `icacls` step with "access denied" on Windows. The merged code resets, grants the current
  principal and SYSTEM on the tree, then strips inheritance and re-grants the directory with
  inheritable flags. The verification accepts the `SY` abbreviation of the SYSTEM SID. The end
  state is the same owner-only ACL.
- An unregistered operation name skips the ACL check and is answered with `invalid_request`, as
  the local line always did; ACL is enforced for every registered operation.
- The UI server generates a `request_id` for its mutations, because the merged API requires one
  for every idempotent write.
