# Tasks: agent ergonomics

One change, one Todoing group (`g-agent-ergonomics`), ten tasks. The order below is the
implementation order; each numbered section is one Todoing task and ends with one commit linked to
that task (`todoing commit <id> <sha>`). Test-first per task: the test of the task MUST be written
and observed failing before its implementation starts; paste the verbatim red and green runs into
the execution record of that task.

## A — #38 Show the group and dependencies on the task

- [x] A.1 Test first: `see` text card of a grouped task with dependencies shows `group:` and
      `depends:`; an ungrouped task without dependencies shows neither line; `ls` text shows the
      group id of grouped tasks and nothing extra for ungrouped ones; `see --json` and `ls --json`
      keys are unchanged.
- [x] A.2 Implement; update SKILL.md where `see` and `ls` are described.

## B — #39 `next_task_id` prefers `in_progress`

- [x] B.1 Test first: a group whose position-0 member is open in the first status and whose
      position-2 member is `in_progress` reports `next_task_id` of the `in_progress` member; a
      group without an `in_progress` member keeps the first open member by position; `done`,
      `stalled`, and `empty` groups still report null.
- [x] B.2 Implement in the group projection; both `group show --json` and `group.get` agree.

## C — #40 `depends list` reports status, outcome, and done-ness

- [x] C.1 Test first: `depends list --json` keeps `data` as task numbers and adds the detailed
      objects (`task_id`, `status_id`, `outcome`, `satisfied`); `satisfied` is true for `completed`
      and false for open and `cancelled`; text output shows the same data and a done mark.
- [x] C.2 Implement; update SKILL.md.

## D — #41 Group errors carry a hint; `--reason` is documented as required

- [x] D.1 Test first: `group member add|mv|rm`, `link add|rm`, and `group set` without `--reason`
      print `Hint:` with the ready-to-run command; `group_not_found`, `group_member_not_found`,
      `group_link_not_found`, `group_already_exists`, and `group_required_link_limit` carry a hint
      on CLI and API; help of every reason-taking command marks `--reason` required and has an
      example.
- [x] D.2 Implement; update SKILL.md.

## E — #42 Aliases and the `method` hint

- [x] E.1 Test first: `group member move` behaves as `member mv`; `group update` behaves as
      `group set`; `mv` and `set` still work; a request with `method` instead of `operation` is
      rejected with `invalid_request` and a hint naming `operation`.
- [x] E.2 Implement.

## F — #43 Lock help

- [x] F.1 Test first: `lock release --help` shows an example with `TODOING_LOCK_TOKEN`;
      `lock acquire --help` describes `<ID>`.
- [x] F.2 Implement.

## G — #44 Move a task between groups in one command

- [x] G.1 Test first: `group member mv <from> <task> --to-group <to> --reason "..."` removes the
      task from the source, inserts it into the target (at `--position`, else at the end), compacts
      both groups, and appends one history row; `--to-group` equal to the current group is a plain
      move; unknown target → `group_not_found`; archived task → `task_archived`; the API
      `group.member.move` with `target_group_id` behaves the same.
- [x] G.2 Implement; update SKILL.md and `docs/api/v1/operations.md`.

## H — #45 Group help states that no lock is needed

- [x] H.1 Test first: `todoing group --help` states that changing order and membership does not
      require a task lock.
- [x] H.2 Implement.

## I — #46 `group_member_conflict` exits with code 2

- [x] I.1 Test first: adding a task that belongs to another group exits with 2 on the CLI and
      through the API; HTTP status stays 409.
- [x] I.2 Implement; update the docs that state exit 4 for this code.

## J — #47 `history` prints events without `--json`

- [x] J.1 Test first: `todoing history <id>` prints one line per event with operation, actor, and
      time; `--json` is unchanged.
- [x] J.2 Implement.

## Gates

- [x] G.1 `cargo fmt` exits 0.
- [x] G.2 `cargo clippy --all-targets -- -D warnings` exits 0.
- [x] G.3 `cargo test` exits 0.
- [x] G.4 `openspec validate --all` and `openspec validate agent-ergonomics --strict` exit 0. Open: the
      strict validation of this change passes; `--all` reports 1 failed item, the unrelated change
      `add-time-events-recurrence-reminders` (two requirements without scenarios), untouched here.
      Update 2026-12-26: `--all` now passes (Totals: 22 passed, 0 failed); both commands exit 0.

## Execution record

Filled in by the implementer: per task the verbatim red run, the verbatim green run, the commit
SHA, and any existing test assertion edited because its text changed.

### A — #38 (2026-12-26, one subagent session; accepted by the main agent)

Formats: `see` card gains `group: <id>` and a block-style `depends:` list; `ls` appends
`[group:<id>]` after the title of a grouped task.

Red, before implementation (`cargo test --test cli see_and_ls_text_show_group_and_dependencies`):

```
thread 'see_and_ls_text_show_group_and_dependencies' panicked at tests\cli.rs:4289:5:
group line missing: --- ... title: alpha ---
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 91 filtered out; finished in 10.17s
```

Green after implementation (same command, run by the main agent):

```
test see_and_ls_text_show_group_and_dependencies ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 91 filtered out; finished in 14.76s
```

Gates run by the main agent: `cargo fmt --check` exit 0; `cargo clippy --all-targets -- -D warnings`
exit 0; `openspec validate agent-ergonomics --strict` valid. `cargo test` reported by the
implementer: 419 + 17 + 92 passed, 0 failed; the main agent's own full run is deferred to the end
of the change. No existing assertion edited.

### B — #39 (2026-12-26, one subagent session)

No format or message changes: `next_task_id` now prefers the first open, non-archived member
whose status is `in_progress`, falling back to the first open non-archived member by position.
commit: added by the main agent

Red, before implementation (`cargo test --test cli group_show_next_task_id`); the first run had
only `prefers_in_progress_member` failing (`test result: FAILED. 2 passed; 1 failed; ... 92
filtered out`), so `picks_first_in_progress_by_position` was strengthened (an extra open `todo`
member at position 0) and the run repeated against the old behaviour:

```
---- group_show_next_task_id_picks_first_in_progress_by_position stdout ----

thread 'group_show_next_task_id_picks_first_in_progress_by_position' (13924) panicked at tests\cli.rs:3725:5:
assertion `left == right` failed
  left: Number(1)
 right: 2

failures:
    group_show_next_task_id_picks_first_in_progress_by_position
    group_show_next_task_id_prefers_in_progress_member

test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 92 filtered out; finished in 13.60s
```

Green after implementation (same command):

```
test group_show_next_task_id_falls_back_to_first_open_member ... ok
test group_show_next_task_id_prefers_in_progress_member ... ok
test group_show_next_task_id_picks_first_in_progress_by_position ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 92 filtered out; finished in 13.50s
```

Existing tests: `cargo test --test cli group_` 10 passed, 0 failed; `cargo test --lib
storage::group_tests` 28 passed, 0 failed; `cargo test --lib group` 35 passed, 0 failed.
One existing assertion edited: `state_is_pending_then_in_progress` in `src/storage/group_tests.rs`
now expects `next_task_id == Some(second)` after the second member moves to `in_progress` (the old
expectation encoded the previous first-open-by-position behaviour). Gates: `cargo fmt --check`
exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `openspec validate agent-ergonomics
--strict` valid. `done`/`stalled`/`empty` null `next_task_id` reuses the existing unit tests
(`done_requires_every_member_completed`, `archiving_the_last_open_member_yields_stalled_not_done`,
`group_without_members_is_empty_with_no_next_task`), all passing unchanged.

### C — #40 (2026-12-26, one subagent session)

`depends list --json` keeps `data` as the dependency id array and adds an envelope key `details`
beside `data` (same pattern as `groups` in `ls --json`): one object per dependency in the order of
`data`, carrying the repository's `DependencyState` shape plus the new `satisfied` field (true only
for outcome `completed`). Text output prints one line per dependency: `✓ (#2) status:done
outcome:completed`; without dependencies the old line is kept verbatim. `task.dependency.list`
reports `satisfied` in each `states` object; no key renamed. commit: added by the main agent

Red, before implementation (`cargo test --test cli depends_list_`):

```
thread 'depends_list_json_keeps_data_and_adds_satisfied_details' panicked at tests\cli.rs:4520:5:
details key missing: {"api_version":1,"data":[2,3,4],"ok":true}
thread 'depends_list_text_shows_status_outcome_and_done_mark' panicked at tests\cli.rs:4555:5:
one line per dependency: Task #1 dependencies: 2, 3
  left: 1
 right: 3
thread 'depends_list_without_dependencies_keeps_current_output' panicked at tests\cli.rs:4581:5:
  left: Null
 right: Array []

test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 96 filtered out; finished in 13.94s
```

(`cargo test --test cli api_task_dependency_list_reports_satisfied`):

```
thread 'api_task_dependency_list_reports_satisfied_per_state' (14316) panicked at tests\cli.rs:4611:51:
called `Option::unwrap()` on a `None` value
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 98 filtered out; finished in 14.58s
```

Green after implementation (same commands):

```
test depends_list_json_keeps_data_and_adds_satisfied_details ... ok
test depends_list_text_shows_status_outcome_and_done_mark ... ok
test depends_list_without_dependencies_keeps_current_output ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 96 filtered out; finished in 14.29s
```

```
test api_task_dependency_list_reports_satisfied_per_state ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 98 filtered out; finished in 12.83s
```

Existing tests after implementation: `cargo test --test cli depend` 5 passed, 0 failed (includes
`see_and_ls_text_show_group_and_dependencies`); `cargo test --lib depend` 11 passed, 0 failed
(includes `dependency_state_reports_archived_and_locked_references_with_real_fields`);
`cargo test --lib locked_task_read_operations` 1 passed; `cargo test --lib
api_archive_restore_and_archive` 2 passed. No existing assertion edited. Gates: `cargo fmt --check`
exit 0 (after `cargo fmt` rewrapped two new-test spots and one handler expression); `cargo clippy
--all-targets -- -D warnings` exit 0; `openspec validate agent-ergonomics --strict` valid. Full
`cargo test` is left to the main agent.

### D — #41 (2026-12-26, one subagent session)

Formats introduced (CLI stderr prints `Error:` then `Hint:`; `--json` and the JSON API add
`error.hint`): reason refusals repeat the failed call with `--reason "<why>"` and the real
arguments; `group_member_conflict` names `todoing group member mv <current> <task> --to-group
<target> --reason "..."` or `todoing group member rm <current> <task> --reason "..."`;
`group_not_found`/`group_already_exists` name `todoing group ls` / `group.list`;
`group_member_not_found` names `todoing group show <group>` / `group.get`;
`group_link_not_found` and `group_required_link_limit` name `todoing group link ls <group>` /
`group.get` (no `group.link.list` operation exists). Help of `group set`, `member add|mv|rm`, and
`link add|rm` marks `--reason` required and gains an `Examples:` section. Exit codes unchanged
(2/3/4). commit: added by the main agent

Red, before implementation (`cargo test --test cli group_`; the 9 new hint/help tests failed on
the missing `error.hint` / missing `(required` + `Examples:` in help):

```
test result: FAILED. 10 passed; 9 failed; 0 ignored; 0 measured; 89 filtered out; finished in 40.41s
```

Green after implementation (same command):

```
test result: ok. 19 passed; 0 failed; 0 ignored; 0 measured; 89 filtered out; finished in 39.04s
```

Existing tests: `cargo test --test cli lock_` 13 passed, 0 failed; `cargo test --test cli hint`
13 passed, 0 failed. No existing assertion edited. Gates: `cargo fmt --check` exit 0 (after
`cargo fmt`); `cargo clippy --all-targets -- -D warnings` exit 0; `openspec validate
agent-ergonomics --strict` valid. Docs: SKILL.md groups paragraph and operations.md §11 intro
gained one hint sentence each. Full `cargo test` is left to the main agent.

### E — #42 (2026-12-26, one subagent session)

Formats introduced: `group --help` lists `[alias: update]` next to `set` and `group member --help`
lists `[alias: move]` next to `mv` (clap `visible_alias`, both names in help); a `todoing api`
request carrying `method` and no `operation` keeps the serde message `Invalid JSON request: unknown
field `method`, expected one of ...` (exit 2 unchanged) and adds `error.hint`
`"Use 'operation' instead of 'method'."`; with both `method` and `operation` the plain unknown-field
error stands, no hint. commit: added by the main agent

Red, before implementation (`cargo test --test cli -- group_member_move_alias_moves_like_mv
group_update_alias_updates_like_set group_help_lists_long_aliases_next_to_short_names
api_method_field_is_rejected_with_an_operation_hint`):

```
test api_method_field_is_rejected_with_an_operation_hint ... FAILED
test group_help_lists_long_aliases_next_to_short_names ... FAILED
test group_update_alias_updates_like_set ... FAILED
test group_member_move_alias_moves_like_mv ... FAILED

---- api_method_field_is_rejected_with_an_operation_hint stdout ----

thread 'api_method_field_is_rejected_with_an_operation_hint' (12748) panicked at tests\cli.rs:5873:5:
assertion `left == right` failed
  left: None
 right: Some("Use 'operation' instead of 'method'.")
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

---- group_help_lists_long_aliases_next_to_short_names stdout ----

thread 'group_help_lists_long_aliases_next_to_short_names' (6284) panicked at tests\cli.rs:4128:5:
missing update alias in:   set     Update a group's title, goal, or done-when.

---- group_update_alias_updates_like_set stdout ----

thread 'group_update_alias_updates_like_set' (14600) panicked at tests\cli.rs:3487:9:
expected JSON from todoing ["group", "update", "g-1", "--title", "Renamed", "--goal", "Move schema to v5", "--reason", "scope grew", "--json"]: EOF while parsing a value at line 1 column 0: 

---- group_member_move_alias_moves_like_mv stdout ----

thread 'group_member_move_alias_moves_like_mv' (4376) panicked at tests\cli.rs:3487:9:
expected JSON from todoing ["group", "member", "move", "g-1", "3", "--position", "0", "--reason", "to the front", "--json"]: EOF while parsing a value at line 1 column 0: 


test result: FAILED. 0 passed; 4 failed; 0 ignored; 0 measured; 108 filtered out; finished in 9.67s
```

Green after implementation (same command):

```
test api_method_field_is_rejected_with_an_operation_hint ... ok
test group_help_lists_long_aliases_next_to_short_names ... ok
test group_update_alias_updates_like_set ... ok
test group_member_move_alias_moves_like_mv ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 108 filtered out; finished in 12.58s
```

Existing tests: `cargo test --test cli group_` 22 passed, 0 failed; `cargo test --test cli api_`
17 passed, 0 failed. No existing assertion edited. Gates: `cargo fmt --check` exit 0 (after
`cargo fmt` rewrapped one new-test assert); `cargo clippy --all-targets -- -D warnings` exit 0;
`openspec validate agent-ergonomics --strict` valid. Docs: SKILL.md gained the alias sentence in
the groups paragraph and the `method` clause in the JSON interface section; `docs/api-v1.md`
request envelope gained the `method` bullet; `docs/api/v1/operations.md` unchanged (it already
rejects unknown envelope properties). Full `cargo test` is left to the main agent.

### F — #43 (2026-12-26, one subagent session)

Formats introduced: `lock --help` lists `heartbeat  Renew the lease of a lock you hold.` and
`release  Release a lock you hold.`; `lock acquire/recover/heartbeat/release --help` describe
`<ID>` as `Task ID, e.g. #1 or 1`, `<OWNER_ID>` as `Owner ID returned by acquire`, and
`<FENCING_GENERATION>` as `Fencing generation returned by acquire`; `lock release --help` gains
`Examples:\n  TODOING_LOCK_TOKEN=<token> todoing lock release <ID> <OWNER_ID>
<FENCING_GENERATION>` plus the line `The lock token is read from TODOING_LOCK_TOKEN and is never
passed as an argument.` commit: added by the main agent

Red, before implementation (`cargo test --test cli -- lock_help_describes_heartbeat_and_release
lock_release_help_shows_token_env_example lock_acquire_help_describes_id_argument
lock_heartbeat_help_describes_positional_arguments`):

```
thread 'lock_release_help_shows_token_env_example' panicked: release help lacks a TODOING_LOCK_TOKEN example
thread 'lock_help_describes_heartbeat_and_release' panicked at tests\cli.rs:3207:9:
`lock --help` leaves heartbeat without a description
thread 'lock_acquire_help_describes_id_argument' panicked at tests\cli.rs:3262:5:
acquire help describes <ID> like the other task-id arguments
thread 'lock_heartbeat_help_describes_positional_arguments' FAILED

test result: FAILED. 0 passed; 4 failed; 0 ignored; 0 measured; 112 filtered out; finished in 3.83s
```

Green after implementation (same command):

```
test lock_heartbeat_help_describes_positional_arguments ... ok
test lock_help_describes_heartbeat_and_release ... ok
test lock_release_help_shows_token_env_example ... ok
test lock_acquire_help_describes_id_argument ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 112 filtered out; finished in 3.40s
```

Existing tests: `cargo test --test cli lock_` 17 passed, 0 failed. No existing assertion edited.
Gates: `cargo fmt --check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0;
`openspec validate agent-ergonomics --strict` valid. SKILL.md unchanged (its lock section already
states the token goes via TODOING_LOCK_TOKEN and that heartbeat/release need owner id and fencing
generation). Full `cargo test` is left to the main agent.

### G — #44 (2026-12-26, one subagent session)

Formats introduced: `group member mv` gains `--to-group <GROUP_ID>` (`--position` stays required
unless `--to-group` is present; with `--to-group` it defaults to the last position); a transfer
prints `Task #<id> moved from <from> to <to>.` and its `--json` `data` is the target group object
plus a new `source_group` object (no existing key removed); the API `group.member.move` accepts an
optional `target_group_id` and its transfer data is `{"group": <target>, "source_group": <source>}`;
one history row `group.member.move` per transfer with details
`{"group_id", "target_group_id", "task_id", "position", "previous_position", "reason"}`. Rejections
reuse the existing codes and exit codes (`group_not_found` 3, `task_archived` 4,
`group_reason_required` 2, `group_member_not_found` 3) and change nothing. commit: added by the
main agent

Red, before implementation (`cargo test --test cli -- group_member_transfer group_member_mv_help
group_member_mv_still group_api_member_move_target`); the five CLI transfer tests failed because
clap rejected the unknown `--to-group` (`expected JSON from todoing [...]: EOF while parsing a
value at line 1 column 0`), the help test found no `--to-group`, and the API test failed with exit
2 and the serde message "Invalid operation arguments: unknown field `target_group_id`, expected
one of `group_id`, `task_id`, `position`, `reason`"; `group_member_mv_still_requires_position_without_to_group` is a
backward-compat guard and passed before implementation, as expected for a guard:

```
test result: FAILED. 1 passed; 7 failed; 0 ignored; 0 measured; 116 filtered out; finished in 24.59s
error: test failed, to rerun pass `--test cli`
```

Green after implementation (same command):

```
test group_member_mv_help_describes_to_group_transfer ... ok
test group_member_mv_still_requires_position_without_to_group ... ok
test group_member_transfer_with_position_inserts_at_position ... ok
test group_member_transfer_to_current_group_is_a_plain_move ... ok
test group_member_transfer_moves_a_locked_task ... ok
test group_member_transfer_moves_task_between_groups ... ok
test group_api_member_move_target_group_id_transfers ... ok
test group_member_transfer_rejections_leave_both_groups_unchanged ... ok

test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 116 filtered out; finished in 30.33s
```

Existing tests: `cargo test --test cli group_` 30 passed, 0 failed; `cargo test --test cli api_`
18 passed, 0 failed; `cargo test --lib group_tests` 28 passed, 0 failed. No existing assertion
edited. Gates: `cargo fmt --check` exit 0 (after `cargo fmt` rewrapped two new spots in `src/main.rs`
and `tests/cli.rs`); `cargo clippy --all-targets -- -D warnings` exit 0; `openspec validate
agent-ergonomics --strict` valid. `docs/api/v1/request.schema.json` needs no change (it enumerates
operation names only, and no operation was added). Full `cargo test` is left to the main agent.

### H — #45 (2026-12-26, one subagent session)

Format introduced: `group --help` gains one after-help line after the command list: `Changing the
order or the membership of a group does not require a task lock. Membership and link changes are
not gated by locks; they only need --reason.` No behaviour change; the subcommand helps (`member
add|mv|rm`, `link add|rm`) were left unchanged — the optional mention did not fit naturally next to
their examples. commit: added by the main agent

Red, before implementation (`cargo test --test cli group_help_states_order_and_membership_changes_need_no_lock`;
the panic message carries the full help output, elided here):

```
thread 'group_help_states_order_and_membership_changes_need_no_lock' (7480) panicked at tests\cli.rs:4726:5:
group help does not say order/membership changes need no lock: Manage task groups.
...
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 124 filtered out; finished in 0.96s
```

Green after implementation (same command):

```
test group_help_states_order_and_membership_changes_need_no_lock ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 124 filtered out; finished in 0.95s
```

Existing tests: `cargo test --test cli group_` 31 passed, 0 failed. No existing assertion edited.
Gates: `cargo fmt --check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `openspec
validate agent-ergonomics --strict` valid. Docs: the SKILL.md groups paragraph gained one sentence
("None of them is gated by a task lock: reordering, membership, and link changes succeed while a
member task is locked."). Full `cargo test` is left to the main agent.

### I — #46 (2026-12-26, one subagent session)

No format or message changes: `group_member_conflict` keeps its code, message, hint, and
`retryable`; only the exit code changes 4 → 2 (CLI `store_failure` in `src/main.rs` and
`api_exit_code` in `src/api.rs`). The HTTP status stays 409 (`api::handle` untouched). commit:
added by the main agent

Red, before implementation (`cargo test --test cli group_member_conflict`):

```
---- group_member_conflict_hint_names_move_and_remove stdout ----

thread 'group_member_conflict_hint_names_move_and_remove' (13084) panicked at tests\cli.rs:5187:5:
assertion `left == right` failed: the exit code is the input-error code 2
  left: 4
 right: 2

---- group_member_conflict_exits_with_input_error_code stdout ----

thread 'group_member_conflict_exits_with_input_error_code' (17880) panicked at tests\cli.rs:5283:5:
assertion `left == right` failed
  left: 4
 right: 2

failures:
    group_member_conflict_exits_with_input_error_code
    group_member_conflict_hint_names_move_and_remove

test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 124 filtered out; finished in 7.95s
```

The lib-side unit assertion `api_exit_code("group_member_conflict") == 4` in
`group_operations_are_available_through_json_api` was flipped to 2 in the same red step
(`cargo test --lib group_operations_are_available_through_json_api` FAILED before the change).
The new HTTP case in `group_errors_map_to_http_statuses` (conflict → 409) passed before the
change as well — it pins the unchanged 409, so it is not a test-first red.

Green after implementation (same command):

```
test group_member_conflict_hint_names_move_and_remove ... ok
test group_member_conflict_exits_with_input_error_code ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 124 filtered out; finished in 9.72s
```

Existing tests: `cargo test --test cli group_` 32 passed, 0 failed; `cargo test --test cli api_`
18 passed, 0 failed; `cargo test --lib group_` 33 passed, 0 failed. Three existing assertions
edited: `group_member_cli_tracks_positions_and_error_codes` and
`group_member_conflict_hint_names_move_and_remove` now expect exit 2 for the conflict (the old
expectations encoded exit 4), and the lib unit test above expects `api_exit_code == 2`. Gates:
`cargo fmt --check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `openspec validate
agent-ergonomics --strict` valid. Docs: `docs/api/v1/operations.md` now says exit 2 for
`group_member_conflict` (and notes the HTTP server still reports 409); no other document stated
exit 4 for this code (`api --describe` lists error codes only, never exit codes). Full
`cargo test` is left to the main agent.

### J — #47 (2026-12-26, one subagent session; commit: added by the main agent)

Text form of `todoing history <id>` now prints one line per event — `occurred_at`, `actor_id`,
`operation`, the `✓`/`×` outcome mark (succeeded/rejected), and `reason: <text>` when the event's
`details_json` carries a reason — in the same order as the JSON list, keeping the existing
`Task #<id>: N history events` summary line. `--json` is untouched.

Red, before implementation (`cargo test --test cli history_text_prints_one_line_per_event`):

```
thread 'history_text_prints_one_line_per_event' (14944) panicked at tests\cli.rs:6624:5:
assertion `left == right` failed
  left: 1
 right: 5
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

failures:
    history_text_prints_one_line_per_event

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 126 filtered out; finished in 8.47s
```

Green after implementation (same command):

```
test history_text_prints_one_line_per_event ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 126 filtered out; finished in 7.39s
```

Existing tests: `cargo test --test cli history` 1 passed (the new test); `cargo test --test cli
version` 5 passed; `cargo test --test cli -- cancellation_reason_is_enforced_in_sqlite_mode
explicit_migration_switches_human_cli_to_sqlite_lifecycle
add_default_status_and_cancelled_create_follow_project_config` 3 passed — all assert on
`history --json` and were not edited. No existing test assertion was changed. Gates: `cargo fmt
--check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `openspec validate
agent-ergonomics --strict` valid. Docs: `.agents/skills/todoing/SKILL.md` now states that the text
form lists the events. Full `cargo test` is left to the main agent.

### Final gates (run by the main agent after task J)

```
cargo test
test result: ok. 419 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 386.32s
test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 8.96s
test result: ok. 127 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 128.24s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
cargo_test_exit=0

openspec validate --all
Totals: 21 passed, 1 failed (22 items)
Details: openspec validate add-time-events-recurrence-reminders --type change

openspec validate agent-ergonomics --strict
Change 'agent-ergonomics' is valid
```

`cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` exited 0 at the acceptance of
every task. Not verified: CI on the remote — pushing is forbidden.
