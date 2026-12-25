# Tasks: add task groups

Test-first order. Every test task MUST be written and observed failing before the matching
implementation task starts. Nothing here is executed yet; the whole change is blocked until the
open questions in `design.md` are answered and the human approves the proposal.

## 0. Preconditions (blocking)

- [x] 0.1 Q1 resolved in review: `groups` is a new top-level envelope property next to `data`;
      `data` keeps its task-array shape, `groups` appears only when groups exist. Written into
      `proposal.md`, `design.md`, and the `task-cli` delta.
- [x] 0.2 Resolve Q3, Q4, Q5, Q6 (and Q7–Q10 raised during the session). Stop criterion met: every
      question is answered in `design.md` and `proposal.md`.
- [x] 0.2a Q2 resolved in review: `group.create` needs no reason, `group.update` requires one.
- [x] 0.2b Q3 resolved in review: the two-required-links cap is checked only in the repository, and
      the unenforced case is recorded as a documented limitation.
- [x] 0.2c Q4 resolved in review: group changes are recorded in `operation_history`.
- [x] 0.2d Q5 resolved in review: the filter selects groups and never trims them.
- [x] 0.2e Q6 resolved in review: `task.list` reports `groups` alongside `tasks`; `task.get` does not.
- [x] 0.2f Q7 resolved in review: one task belongs to at most one group; two goals mean two tasks.
- [x] 0.2g Q8 resolved in review: group operations require no task lock; SQLite write transactions
      serialize concurrent group edits.
- [x] 0.2h Q9 resolved in review: the client supplies `group_id`; a duplicate is `group_already_exists`
      with a hint to list groups, never a second group.
- [x] 0.2i Q10 resolved in review: plain `todoing ls` output stays unchanged; groups are read through
      `todoing group ls`.
- [x] 0.2j Review pass 2 (Q11, Q12): `done` requires all members completed, `partial` and `stalled`
      states added, terminality comes from the outcome not the archive flag, counts added to the
      projection, archived tasks rejected as members, terminal tasks accepted.
- [x] 0.3 Confirm the change name `add-task-groups` and the matching Todoing task title.
      Stop criterion met: change directory and task #22 are both `add-task-groups`.

## 1. Storage: schema version 4

- [x] 1.1 Write failing tests in `src/storage/tests.rs`: a fresh store reports `schema_version == 4`;
      four checksum rows exist; a v3 store upgrades to v4 with tasks, versions, history, locks,
      dependencies, archive metadata, external references, and reviews byte-identical.
      Stop criterion: `cargo test --lib storage::tests` fails on the new tests before 1.2.
- [x] 1.2 Write failing tests for protection: a v4 store missing `task_group_members` or one of the
      group indexes is rejected on open; a store reporting version 5 fails with
      `unsupported_schema_version`.
      Stop criterion: both tests fail before 1.3.
- [x] 1.3 Write a failing test that a failed migration 4 leaves no group table, index, trigger,
      metadata change, or checksum row behind (mirror of
      `failed_archive_schema_migration_rolls_back_all_ddl_and_version_changes`).
      Stop criterion: test fails before 1.4.
- [x] 1.4 Add `migrations/0004_task_groups.sql`; add the `include_str!` constant, bump
      `SCHEMA_VERSION` to 4, extend `initialize()`, `migrate_schema()`, `validate_schema()`, and
      `REQUIRED_SCHEMA_OBJECTS`.
      Stop criterion: tasks 1.1–1.3 pass; `cargo test --lib` passes.
- [x] 1.5 Update the two hard-coded `schema_version == 3` assertions in `tests/cli.rs:670` and
      `tests/cli.rs:727` to 4.
      Stop criterion: `cargo test --test cli` passes.

## 2. Storage: groups, members, links

- [x] 2.1 Write failing tests in the new `src/storage/group_tests.rs`: create/read a group; a group
      with no members reports `empty` and `next_task_id == null`.
      Stop criterion: `cargo test --lib storage::group_tests` fails before 2.2.
- [x] 2.2 Write failing tests for ordering: add at head/middle/tail keeps positions dense `0..n-1`;
      move rewrites positions; remove closes the gap; order is stable after reopening the store.
      Stop criterion: tests fail before 2.3.
- [x] 2.3 Write failing tests for invariants: a second group for one task yields
      `group_member_conflict`; re-adding an existing member is a no-op; an archived task is rejected
      with `task_archived`; a terminal task is accepted and affects state immediately; a third
      required link and a promotion of a third link to required are both rejected with
      `group_required_link_limit`; a duplicate group id is rejected with `group_already_exists` and a
      hint to list groups.
      Stop criterion: tests fail before 2.4.
- [x] 2.4 Write failing tests for reasons: blank or missing reason on add/move/remove/link add/link rm
      and on `group.update` yields `group_reason_required` with no state change and a rejected
      history row; `group.create` succeeds without a reason.
      Stop criterion: tests fail before 2.5.
- [x] 2.5 Write failing tests that a membership change creates no task version and needs no lock:
      join, move, and leave a group while another client holds the task lock.
      Stop criterion: tests fail before 2.4/2.6 implementation.
- [x] 2.6 Implement the group repository: create, update, list, get, member add/move/remove, link
      add/remove, dense renumbering, derived `group_id` on task reads, and `operation_history`
      rows with reason and previous/requested position.
      Stop criterion: tasks 2.1–2.5 pass.
- [x] 2.7 Verify `TaskSnapshot` is unchanged and old snapshots still load (`load_snapshot`).
      Stop criterion: an existing v3 snapshot fixture deserializes without error.

## 3. Computed group state

- [x] 3.1 Write failing tests for state derivation: `empty`, `pending`, `in_progress`, `partial`
      (a cancelled member), `stalled` (every open member archived), and `done` (all members
      completed), plus the `total`/`completed`/`cancelled`/`archived`/`open` counts, using the project
      status configuration from `.todoing/config.toml`. Archiving the last open member must yield
      `stalled`, not `done`.
      Stop criterion: tests fail before 3.2.
- [x] 3.2 Implement state and `next_task_id` computation in the read projection.
      Stop criterion: task 3.1 passes; no status value is written to any table.

## 4. API v1

- [x] 4.1 Write failing tests in `src/api.rs` `contract_tests`: all nine `group.*` operations answer
      with the documented payload; missing group/member/link ids return the documented codes and
      exit codes; `group_id` appears in `task.get` and `task.list` objects.
      Stop criterion: tests fail before 4.2.
- [x] 4.2 Add the nine names to `OPERATIONS`, the args structs with `deny_unknown_fields`, the
      dispatch arms, the seven error codes in `store_error`, `api_exit_code`, and the HTTP mapping.
      Stop criterion: task 4.1 passes.
- [x] 4.3 Write a failing test that a `group.*` request from a 2.0.4 binary yields `invalid_request`
      with exit code 2.
      Stop criterion: the test documents the observed old-binary behavior and passes on the new
      binary's rejection path for unknown names.
- [x] 4.4 Write failing tests that `task.list` returns `groups` next to `tasks` only when groups
      exist, that every `task.list` filter selects groups without trimming them, and that `limit`
      and `reverse` affect only the task array.
      Stop criterion: tests fail before 4.5.
- [x] 4.5 Add the `groups` sibling to the `task.list` response and keep `task.get` unchanged.
      Stop criterion: task 4.4 passes and the existing `task.list` tests still pass.

## 5. CLI

- [x] 5.1 Write failing tests in `tests/cli.rs`: `group add`, `group ls`, `group show`, `group set`,
      `member add/mv/rm`, `link add/ls/rm`, human and `--json` output, exit codes for every new
      error code.
      Stop criterion: `cargo test --test cli` fails on the new tests before 5.2.
- [x] 5.2 Add the `Group` command tree with `about` strings, the `run_sqlite` match arms, the
      `forced_sqlite()` entry, and the legacy-backend refusal.
      Stop criterion: task 5.1 passes.
- [x] 5.3 Extend `help_preserves_original_command_surface_and_adds_only_commit_extension`
      (`tests/cli.rs:869-891`) with the `group` command and keep all old commands asserted.
      Stop criterion: the updated test passes.

## 6. JSON projection of `ls --json`

- [x] 6.1 Write failing tests in `tests/cli.rs`: with no groups the envelope has no `groups`
      property and `data` is the unchanged task array; with a group present the envelope carries a
      top-level `groups` array with goal, criterion, ordered members with reasons, and link cards,
      while `data` stays the task array; filtering selects groups (a group appears only when at
      least one member matches) and never trims a selected group's member list.
      Stop criterion: tests fail before 6.2.
- [x] 6.2 Implement the projection in the SQLite `ls` path only, adding the optional envelope
      property; leave the legacy path untouched.
      Stop criterion: task 6.1 passes and `tests/cli.rs:55-58` still passes.

## 7. Documentation

- [x] 7.1 `docs/api/v1/operations.md`: new `group.*` section plus HTTP mapping rows.
- [x] 7.2 `docs/api/v1/request.schema.json`: nine operation names in the enum.
- [x] 7.3 `docs/api/v1/response.schema.json`: seven error codes in the enum, plus the optional
      top-level `groups` property (with its object definition) in the success branch, because the
      envelope currently forbids unknown properties.
- [x] 7.4 `docs/integrations/consumer-contract.md`: group paragraph.
- [x] 7.5 `.agents/skills/todoing/SKILL.md`: "Groups" section and one agent rule; document the state
      words so an agent does not read them as success — `done` means every member is `completed`,
      `partial` means closed with a cancelled member, `stalled` means all remaining work is archived.
- [x] 7.6 `README.md`: command table row if the table lists commands.
      Stop criterion for 7.1–7.6: `openspec validate add-task-groups --strict` passes and `ajv
      compile --spec=draft2020 -s docs/api/v1/request.schema.json` (and response) succeeds.

## 8. Acceptance

- [x] 8.1 `cargo fmt --check` exits 0.
- [x] 8.2 `cargo clippy --all-targets -- -D warnings` exits 0 with no warnings.
- [x] 8.3 `cargo test --release` reports zero failures, including the new group tests.
- [ ] 8.4 CI is NOT verified — pushing to the remote is forbidden by the project policy; locally
      `fmt`, `clippy`, tests, and `validate` were run. No ubuntu-latest/windows-latest run exists,
      and the local Windows results in the execution record are not a substitute. This box stays
      open.
- [x] 8.5 Manual compatibility check: 2.0.4 binary against a v4 store fails with
      `unsupported_schema_version`; new binary against a v3 store upgrades and leaves data intact.
      Verified on 2026-12-25 in `temp/compat-85/`: installed 2.0.4 binary against a fresh v4 store
      prints `Error: Unsupported Todoing schema version: 4` and exits 5 (2.0.4 reports the JSON code
      `store_corrupt` with that message); the new binary against a v3 store created by 2.0.4 upgrades
      `store_metadata.schema_version` from `3` to `4` and keeps the task row (`keep me`) and
      `created_at` intact.
- [x] 8.6 Record the executed commands and their output in this file, following the pattern of
      `openspec/changes/archive/2026-12-24-protect-private-project-data/tasks.md`. Recorded below.

## Execution record (2026-12-25, local Windows machine)

```text
$ cargo fmt --check
(exit 0, no output)

$ cargo clippy --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2.41s
(exit 0, no warnings)

$ cargo test
test result: ok. 253 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.00s
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
test result: ok. 64 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.45s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
(exit 0)

$ cargo test --release
test result: ok. 253 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.44s
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
test result: ok. 64 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.76s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
(exit 0)

$ openspec validate add-task-groups --strict
Change 'add-task-groups' is valid
(exit 0)

$ npx --no-install ajv-cli compile --spec=draft2020 -s docs/api/v1/request.schema.json
schema docs/api/v1/request.schema.json is valid
(exit 0)

$ npx --no-install ajv-cli compile --spec=draft2020 -s docs/api/v1/response.schema.json
schema docs/api/v1/response.schema.json is valid
(exit 0)
```

Smoke check on a copy of the repository's own 22-task v3 store (never the live `.todoing/todoing.db`):

```text
$ todoing ls --json            # new binary in temp/accept-real-store-1798185660
ok True, tasks 22, groups 0; store_metadata.schema_version = '4'; schema_migrations rows = 4
task 22 preserved: add-task-groups, body length 2961

$ todoing group add ... ; group member add 1/2 ; group link add + promote
groups 1, state pending, next_task_id 1, members [(1,0),(2,1)], links [(l-opt, required)]

$ todoing ls --json            # g-empty created, no members
unfiltered groups ['g-smoke', 'g-empty']

$ todoing ls -q discoverable --json   # matches task 1 only
filtered tasks 1, groups ['g-smoke'], members 2

$ todoing api task.list        # {"project_id": "<store id>"}
ok True, tasks 22, groups ['g-smoke', 'g-empty']

$ todoing api group.member.add without reason
exit 2, error code group_reason_required

$ todoing complete 1 ; todoing cancel 2 --reason "no longer relevant" ; todoing group show g-smoke
state: partial (1/2 completed, 0 open) — a cancellation never reports done

$ todoing verify              # new binary on the v4 copy
SQLite integrity check passed.

$ todoing verify              # installed 2.0.4 binary on the same v4 copy
Error: Unsupported Todoing schema version: 4
(exit 5)
```

## Acceptance review (2026-12-25)

A line-by-line acceptance pass over the implementation found and fixed these deviations. Each one
has a test except where it is documentation only.

1. **`group.link.add` on an existing link corrupted link positions.** The update path shifted other
   rows and then set only its own position, producing duplicates or gaps. It now rebuilds the order
   list, removes and re-inserts the id, and renumbers every row; covered by
   `updating_an_existing_link_reorders_in_place_and_keeps_positions_dense`.
2. **`load_link` could panic** on a database error (`expect`). It returns `Result` now.
3. **Link promotion was unreachable from clients.** The storage layer and the spec supported
   promoting an optional link to required, but neither surface passed a link id. `group.link.add`
   now accepts an optional `link_id` (API) and `--link-id` (CLI); a promotion is checked against the
   two-required limit. Covered by `group_link_cli_promotes_an_existing_link_by_id` and the API
   promotion path in `group_operations_are_available_through_json_api`.
4. **Empty groups were invisible without filters.** The filter rule was applied unconditionally, so
   `ls --json` and `task.list` hid a goal that had no members yet. Both surfaces now report every
   group when no filter is applied (including empty and all-archived ones) and apply the Q5 rule only
   when a filter is present. Covered by `ls_json_reports_groups_beside_data_and_filters_select_them`
   and `task_list_reports_groups_only_when_groups_exist_and_filters_select_them`.
5. **`response.schema.json` rejected `ls --json`.** The success branch allowed only an object in
   `data`, while `ls` has always returned an array; the schema now accepts both via `anyOf` (also
   clean under ajv strict types) and the `groups` property is described.
6. **Documentation drift.** `operations.md`, `consumer-contract.md`, and `SKILL.md` said groups
   appear only when a member matches a filter and that `limit` is a group filter; both statements
   contradicted the Q5 decision. They now state the unfiltered rule, that `limit`/`reverse` shape only
   tasks, and that task objects carry the additive `group_id`. The `group.link.add` args list the
   optional `link_id`, the design's link DDL no longer declares two primary keys, and the design
   counts seven new error codes.
7. **Legacy-backend refusal ignored `--json`.** `todoing group ... --json` outside a SQLite store
   printed a plain error; it now emits the standard JSON error envelope with exit code 2.
8. **Human message for link add.** `Link attached` was wrong for an in-place update; it now says
   `Link saved in group <id>.`
9. **Move reason wording.** The `task-groups` delta said a move replaces the stored membership
   reason, contradicting the design and the user's "why it is here" intent: a move would overwrite
   the join rationale. The scenario now states that the move reason goes to operation history and
   the membership reason is preserved; `move_rewrites_positions` asserts the stored reason stays
   `append` after two moves.
10. **Trigger wording in the storage delta.** The delta claimed group triggers exist; the adopted
    design and the migration create none. The scenario now says the tables and indexes exist with no
    group triggers.
11. **Omitted `reason` in the API returned the wrong code.** The group args structs required
    `reason`, so a missing field failed deserialization with `invalid_request`, while the delta
    requires `group_reason_required` for a missing or blank reason. The field now defaults to an
    empty string, so the repository reports `group_reason_required`; covered in
    `group_operations_are_available_through_json_api` for `group.member.add` and `group.update`.

