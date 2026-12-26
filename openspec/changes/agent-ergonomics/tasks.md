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

- [ ] E.1 Test first: `group member move` behaves as `member mv`; `group update` behaves as
      `group set`; `mv` and `set` still work; a request with `method` instead of `operation` is
      rejected with `invalid_request` and a hint naming `operation`.
- [ ] E.2 Implement.

## F — #43 Lock help

- [ ] F.1 Test first: `lock release --help` shows an example with `TODOING_LOCK_TOKEN`;
      `lock acquire --help` describes `<ID>`.
- [ ] F.2 Implement.

## G — #44 Move a task between groups in one command

- [ ] G.1 Test first: `group member mv <from> <task> --to-group <to> --reason "..."` removes the
      task from the source, inserts it into the target (at `--position`, else at the end), compacts
      both groups, and appends one history row; `--to-group` equal to the current group is a plain
      move; unknown target → `group_not_found`; archived task → `task_archived`; the API
      `group.member.move` with `target_group_id` behaves the same.
- [ ] G.2 Implement; update SKILL.md and `docs/api/v1/operations.md`.

## H — #45 Group help states that no lock is needed

- [ ] H.1 Test first: `todoing group --help` states that changing order and membership does not
      require a task lock.
- [ ] H.2 Implement.

## I — #46 `group_member_conflict` exits with code 2

- [ ] I.1 Test first: adding a task that belongs to another group exits with 2 on the CLI and
      through the API; HTTP status stays 409.
- [ ] I.2 Implement; update the docs that state exit 4 for this code.

## J — #47 `history` prints events without `--json`

- [ ] J.1 Test first: `todoing history <id>` prints one line per event with operation, actor, and
      time; `--json` is unchanged.
- [ ] J.2 Implement.

## Gates

- [ ] G.1 `cargo fmt` exits 0.
- [ ] G.2 `cargo clippy --all-targets -- -D warnings` exits 0.
- [ ] G.3 `cargo test` exits 0.
- [ ] G.4 `openspec validate --all` and `openspec validate agent-ergonomics --strict` exit 0.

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
