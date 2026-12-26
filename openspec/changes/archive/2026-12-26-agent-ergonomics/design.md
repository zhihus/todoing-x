# Design: agent ergonomics

## Surfaces and compatibility

Every item adds to an existing surface; nothing is renamed or removed.

| Surface | Change | Compatibility |
| --- | --- | --- |
| `see` (text) | `group:` and `depends:` lines | Printed only when there is a value, like `returns:` |
| `ls` (text) | group id marker for grouped tasks | Ungrouped tasks print as before |
| `see`/`ls --json` | none | `group_id`, `dependencies`, `groups` stay as they are |
| `group show --json`, `group.get` | `next_task_id` rule | Key unchanged, value becomes more useful |
| `depends list --json` | new envelope key with detailed objects | `data` stays the array of task numbers |
| `depends list` (text) | status, outcome, done mark | Line format is free text, not a contract |
| `history` (text) | one line per event | `--json` unchanged |
| group errors | `Hint:` on stderr, `error.hint` in JSON | Codes unchanged; `group_member_conflict` exit 4 → 2 |
| `todoing api` | hint on the `method` unknown-field error | Request still rejected, `invalid_request`, exit 2 |
| `group member mv` | optional `--to-group`; alias `member move` | Old form unchanged |
| `group` | alias `update` for `set` | `set` unchanged |
| `group.member.move` | optional `target_group_id` | Old requests unchanged |
| help text | D, F, H | No behaviour change |

## Key decisions

- **Hints** reuse the existing `HintSurface` convention (`Cli` / `Api`): CLI hints name a full
  `todoing ...` command, API hints name an operation. Group errors are raised in the repository, so
  the hint builder takes the failed command's arguments and is attached where the CLI and API
  handlers map `StoreError` to output, as `task_locked` already does.
- **`next_task_id`**: among open, non-archived members, prefer status `in_progress`; fall back to
  position order. `in_progress` is matched by status id; a project without such a status keeps the
  old behaviour. All other `next_task_id` rules (null for `done`, `stalled`, `empty`) are unchanged.
- **`satisfied`** means outcome `completed`.
- **Transfer (G)** is one repository transaction: delete the `(from_group, task_id)` row, insert into
  the target at the requested position (default: end), compact both groups, append one history row
  naming both groups. Target rules equal `member add`: unknown group → `group_not_found`,
  archived task → `task_archived`. A locked task may be transferred (same as every membership
  change). Transferring to the group the task already belongs to is an ordinary position move.
- **Exit code of `group_member_conflict`**: it is an input error ("this task cannot be added here"),
  so exit 2 on CLI and API. The HTTP status of the embedded UI server stays 409; HTTP conflict
  semantics are unchanged.
- **`method` hint**: the request struct keeps `deny_unknown_fields`; when the decoded error is the
  unknown-field error for `method`, the handler appends a hint naming `operation`. The request is
  still rejected.

## Windows and Unix

Text-only changes. New lines follow the existing `\n` output of the CLI; paths are not involved.

## Migration, recovery, data

No schema migration. The transfer uses existing tables and rows. A crash mid-transfer rolls back
with the transaction, leaving the task in its original group.

## Tests

Integration tests in `tests/cli.rs` drive the binary in a temporary store, one failing test per
item before the implementation. Existing tests stay unchanged unless they assert the exact text
that changes (`ls` and `see` text lines, group exit code 4); each such edit is listed in the
execution record.
