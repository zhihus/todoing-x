# Tasks: agent-first status contract

Test-first order. Every test task in section 1 MUST be written and observed failing before the
matching implementation task starts. The human assigned this job with D1–D8 already approved; do
not re-litigate them.

## 1. Failing tests first

### 1.1 Config layer (`src/config/tests.rs`) — rewrite the pinned transition-validation tests

- [x] 1.1.1 Rewrite `rejects_unknown_transition_endpoints` (:84) as
      `loads_config_with_unknown_transition_endpoints`: `validate()` returns `Ok` and the
      transitions survive a `from_toml` round trip.
- [x] 1.1.2 Rewrite `rejects_transitions_into_disabled_statuses` (:96) as
      `loads_config_with_transitions_into_disabled_statuses`: `validate()` returns `Ok`.
- [x] 1.1.3 Rewrite `rejects_duplicate_transitions` (:106) as
      `loads_config_with_self_and_duplicate_transitions`: self-transitions and duplicate pairs both
      load with `Ok`.
- [x] 1.1.4 Add `config_serialization_keeps_deprecated_transitions_key`: `to_toml()` and the config
      JSON still contain `[[transitions]]` with its entries (compatibility serialization).
      Stop criterion: `cargo test --lib config::tests` fails on 1.1.1–1.1.4 before section 2.

### 1.2 Status pipeline (`src/storage/status_workflow_tests.rs`)

- [x] 1.2.1 `complete_from_todo_and_in_progress_lands_in_completed_outcome_status`: from `todo` and
      from `todo+in_progress`, `complete` lands in the first enabled completed-outcome status and
      sets outcome `completed`. (Rewrites the intent of `terminal_operation_moves_task_into_configured_outcome_status`
      :185 without the transition gate.)
- [x] 1.2.2 `cancel_lands_in_cancelled_outcome_status_and_requires_reason`: `cancel` with a
      non-empty reason lands in the first enabled cancelled-outcome status; without a reason it is
      rejected.
- [x] 1.2.3 `backward_move_without_reason_is_rejected_with_reason_required_and_hint`: moving from
      `in_progress` back to `todo` with no reason fails with code `reason_required` (exit 2) and a
      hint naming `--reason`; no state change; the rejection is recorded in history.
- [x] 1.2.4 `backward_move_with_reason_succeeds_and_increments_returns`: the same move with a
      non-empty reason succeeds and `returns` on the task reads as 1 (0 before).
- [x] 1.2.5 `complete_without_completed_outcome_status_fails_with_target_status_unavailable`: a
      config with no enabled completed-outcome status makes `complete` fail with
      `target_status_unavailable` (exit 2); the message lists the enabled statuses and the exact
      `[[statuses]]` entry to add.
- [x] 1.2.6 `cancel_without_cancelled_outcome_status_fails_with_target_status_unavailable`: same
      for `cancel`; `reopen_without_nonterminal_status_fails_with_target_status_unavailable`: same
      when no enabled status lacks an outcome.
- [x] 1.2.7 `repeat_complete_on_terminal_task_is_rejected_with_task_terminal`: completing an
      already-terminal task still fails with `task_terminal` (exit 4) and a hint naming
      `todoing reopen <ID> --reason`.
- [x] 1.2.8 `status_change_on_archived_task_is_rejected_with_task_archived`: archived tasks still
      fail with `task_archived` (exit 4) and a hint naming `todoing restore <ID>`.
- [x] 1.2.9 `reopen_without_reason_is_rejected_and_with_reason_clears_outcome`: `reopen` on a
      terminal task without a reason fails with `reason_required`; with a reason it succeeds,
      clears the outcome, lands in the first enabled status without an outcome, records the reason
      in history; an explicit non-outcome target is honored and an outcome-carrying target is
      rejected with `target_status_unavailable`.
- [x] 1.2.10 `stale_transitions_do_not_block_movement_between_enabled_statuses`: with a config
      whose `[[transitions]]` reference unknown/disabled statuses plus self and duplicate entries,
      any enabled-to-enabled move succeeds.
- [x] 1.2.11 `status_change_history_row_records_from_to_reason_actor_and_timestamp`: the history
      row of a successful `status` move (and of a synonym call) carries operation
      `task.status.set`, from-status, to-status, reason, actor, timestamp in details.
- [x] 1.2.12 `update_status_path_enforces_the_same_status_rules`: `update` changing `status_id`
      obeys the reason rule, the `target_status_unavailable` rule, and writes the same history.
- [x] 1.2.13 `contradictory_task_row_and_legacy_history_rows_do_not_break_reads`: a store holding a
      task with a non-terminal status and a terminal outcome, plus history rows lacking from/to
      details, opens, lists, reads, and counts `returns` without failing (skips uninterpretable
      rows).
- [x] 1.2.14 Rewrite `terminal_operation_keeps_status_without_a_matching_outcome_status` (:229) as
      `terminal_operation_without_outcome_status_is_unreachable`: `cancel` in the default config
      (no cancelled status) fails with `target_status_unavailable` instead of keeping status `todo`.
      Stop criterion: `cargo test --lib storage::status_workflow_tests` fails on the new/rewritten
      tests before section 3.

### 1.3 API (`src/api.rs` contract tests)

- [x] 1.3.1 `task_status_set_base_operation_and_synonym_operations_share_one_path`:
      `task.complete`, `task.cancel`, `task.reopen`, and `task.status.set` all write history under
      `task.status.set` and produce identical state transitions.
- [x] 1.3.2 Rewrite the `cancel_reason_required` expectations (~:3955-4050:
      `task_cancel_requires_non_empty_reason`,
      `task_status_set_to_cancelled_status_requires_reason`,
      `task_create_in_cancelled_status_requires_and_records_reason`) to expect
      `reason_required` with a hint naming the `reason` field; `cancel_reason_required` is never
      emitted.
- [x] 1.3.3 `task_complete_without_completed_status_is_rejected_with_target_status_unavailable`
      and the API twin for `reopen`.
- [x] 1.3.4 `task_reopen_accepts_reason_and_requires_it_for_terminal_tasks`: `task.reopen` with
      `reason` succeeds and clears the outcome; without `reason` fails with `reason_required`.
- [x] 1.3.5 `store_info_config_includes_status_hint`: the `store.info` `config` object contains
      `status_hint` with ordered statuses, resolved synonym targets, and `next`.
- [x] 1.3.6 `task_objects_carry_returns_integer`: `task.get`/`task.list` task objects always carry
      `returns` as an integer, including 0.
- [x] 1.3.7 `status_pipeline_errors_carry_optional_hint`: error objects for `reason_required`,
      `target_status_unavailable`, `task_terminal`, `task_archived`, `invalid_status` carry `hint`.
      Stop criterion: `cargo test --lib api` fails on the new tests before sections 3–6.

### 1.4 CLI (`tests/cli.rs`)

- [x] 1.4.1 `status_synonym_help_texts_name_resolution`: `todoing status --help`,
      `complete --help`, `cancel --help`, `reopen --help` describe the synonyms and their concrete
      resolution (first enabled status with outcome completed / cancelled / without outcome).
- [x] 1.4.2 `config_json_exposes_status_hint`: `todoing config --json` data carries `status_hint`
      with the exact shape from `design.md` D6.
- [x] 1.4.3 `config_human_output_prints_status_hint_after_toml`: plain `todoing config` prints the
      TOML followed by the same status-hint lines.
- [x] 1.4.4 `status_backward_without_reason_fails_with_hint_on_stderr_and_envelope`: exit 2,
      envelope `error.code == "reason_required"`, `error.hint` names `--reason`, stderr contains
      `Hint:`.
- [x] 1.4.5 `see_json_carries_returns_and_frontmatter_line_only_when_positive`: `see --json` always
      carries integer `returns`; plain `see` prints `returns: N` only when N > 0.
- [x] 1.4.6 Extend `store_info_config_matches_cli_config_json` (:748): both payloads include the
      identical `status_hint` object.
      Stop criterion: `cargo test --test cli` fails on the new tests before sections 4–6.

## 2. Config layer (D2)

- [x] 2.1 Remove the transition validation block from `ProjectConfig::validate()`
      (`src/config/mod.rs:109-135`); keep status id/label/duplicate, enabled, policy, locking, and
      format-version checks. Keep `transitions` parseable and serialized (deprecated doc comment on
      the field).
- [x] 2.2 Add board-order helpers: position index of a status id in the declared list (disabled
      entries keep their position), `first_enabled_status_with_outcome(outcome)`,
      `first_enabled_status_without_outcome`. Remove or retire the pipeline callers of
      `is_transition_allowed`/`allowed_transition_targets`.
      Stop criterion: section 1.1 tests pass.

## 3. Repository status pipeline (D1, D3, D4, D7)

- [x] 3.1 Rewrite `set_status` (`src/storage/task_repository.rs:757-881`) as the single base
      operation: archived/terminal gates keep their codes and gain hints; target existence/enabled
      check keeps `invalid_status`; delete the transition gate; apply the D3 reason rule (a/b/c,
      trimmed, `max_cancel_reason_len`, code `reason_required`); apply the D4 outcome gate
      (`target_status_unavailable` with the enabled-status list and the exact `[[statuses]]`
      entry); write history details `{"reason", "from_status", "to_status"}` under operation
      `task.status.set`; re-read and compare inside the transaction (D7, `state_mismatch`, hint
      `todoing verify`).
- [x] 3.2 Reroute `complete`, `cancel`, `reopen` (:883-1065) and the API `task.complete` /
      `task.cancel` / `task.reopen` dispatch (:909-940) through the base operation with the D1
      resolution; `task.reopen` args gain optional `reason` and keep `target_status_id` honored when
      present (enabled, no outcome; never silently ignored); delete `set_terminal_outcome`'s
      keep-status fallback (:1119-1136).
- [x] 3.3 Apply the same rules to the status-changing path of `update` (:570-738, status branch
      :656-714).
- [x] 3.4 Add the storage/domain error variants and mappings: `reason_required` (2),
      `target_status_unavailable` (2), `state_mismatch` (70) in `src/domain/error.rs`,
      `src/storage/error.rs`, `fail_store`/`cli_failure` (`src/main.rs:1155-1225`), `store_error`
      and `api_exit_code` (`src/api.rs:414-479`, `:1509-1546`), UI server HTTP mapping
      (`reason_required`/`target_status_unavailable` -> 400, `state_mismatch` -> 500). Stop
      `cancel_reason_required` from being emitted anywhere; keep reading it from old rows.
      Stop criterion: sections 1.2 and 1.3 tests pass.

## 4. History and `returns` projection (D5, D8)

- [x] 4.1 Implement read-time `returns` counting per `design.md` "Return counting": scan the
      task's `operation_history` rows, count successful `task.status.set` rows with recoverable
      from/to positions under the current board order, skip everything else silently.
- [x] 4.2 Expose `returns` on the read projections: `see --json` and the API `task.get`/`task.list`
      task objects always carry the integer.
      Stop criterion: 1.2.4, 1.2.11, 1.2.13, 1.3.6 pass.

## 5. CLI surface (D1, D5, D6)

- [x] 5.1 `cli_failure` gains the optional `hint`: `error.hint` in the JSON envelope and
      `Hint: ...` on stderr; wire hints for every status-pipeline refusal.
- [x] 5.2 `StatusArgs` (:212-222) help text and the `complete`/`cancel`/`reopen` subcommand help
      state the synonym resolution; `reopen` gains `--reason`; `build_cli_command`
      (:2546-2567) keeps deriving the enabled-status list and appends the synonym resolution note.
- [x] 5.3 `status_hint` builder on the config; `todoing config --json` carries it in `data`, plain
      `todoing config` prints the same as plain lines after the TOML; `store.info` keeps reusing the
      CLI serialization so both match.
- [x] 5.4 `format_sqlite_see` (:1392-1410) prints `returns: N` only when N > 0.
      Stop criterion: section 1.4 tests pass.

## 6. API surface (D6)

- [x] 6.1 API error object gains the optional `hint`; `store_error` populates it for every
      status-pipeline code; `store.info` `config` includes `status_hint` through the shared CLI
      serialization.
      Stop criterion: 1.3.5 and 1.3.7 pass.

## 7. Docs and help

- [x] 7.1 `todoing status --help`, `complete --help`, `cancel --help`, `reopen --help`: synonyms of
      `status <ID> <STATUS_ID> [--reason]` naming the concrete resolution.
- [x] 7.2 `.agents/skills/todoing/SKILL.md`: one base operation, synonyms, reason rule, `returns`,
      `status_hint`, and the hint-on-failure rule for agents.
- [x] 7.3 `docs/api/v1/operations.md`: `task.status.set` as the base operation; `task.complete`,
      `task.cancel`, `task.reopen` documented as synonyms; new codes `reason_required`,
      `target_status_unavailable`, `state_mismatch`; `cancel_reason_required` removed from the
      emitted set.
- [x] 7.4 `docs/api/v1/response.schema.json`: add the three codes to the error enum, allow the
      optional `hint` property; `docs/api/v1/request.schema.json` unchanged (no new operation
      names).
- [x] 7.5 `docs/integrations/consumer-contract.md`: additive `status_hint`, `hint`, `returns`
      fields; the `cancel_reason_required` -> `reason_required` code change.
- [x] 7.6 Version bump: `Cargo.toml` 2.1.0 -> 2.2.0.
      Stop criterion: `openspec validate agent-first-status-contract --strict` passes.

## 8. Gates

- [x] 8.1 `cargo fmt --check` exits 0.
- [x] 8.2 `cargo clippy --all-targets -- -D warnings` exits 0 with no warnings.
- [x] 8.3 `cargo test` exits 0 with zero failures, including all new tests.
- [x] 8.4 `openspec validate --all` exits 0.
- [x] 8.5 Record the executed commands and their verbatim output in the Execution record below.

## Execution record (filled during implementation)

Wave 1 completed 2026-12-25. Scope: tasks 1.1, 1.2, 2, 3, 4.1. Sections 1.3/1.4, 4.2, 5, 6, 7
deferred to wave 2. Not committed; not pushed.

Gates (run from `C:\WorkProjects\todoing-x`):

- `cargo fmt --check` — exit 0, no output.
- `cargo clippy --all-targets -- -D warnings` — exit 0, tail:
  `    Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 0.36s`
- `cargo test` — exit 0:
  `test result: ok. 265 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 12.55s`
  `test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s`
  `test result: ok. 64 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.10s`
  `test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s`

Test-first order observed: the rewritten 1.1/1.2 tests were written first and compiled with 20
errors (E0599/E0061) before the implementation tasks were executed.

Wave 2 completed 2026-12-25. Scope: tasks 1.3, 1.4, 4.2, 5, 6, 7, 8. Not committed; not pushed.
The live `.todoing/` store was never touched; CLI smoke checks ran in throwaway temp directories.

Test-first order observed: `cargo test --lib status_contract_tests` failed with 15 compile errors
(E0609, no field `hint`) and `cargo test --test cli` on the six new filters reported
`test result: FAILED. 0 passed; 6 failed` before the implementation tasks were executed. Three
test-side corrections were needed while going green: history includes the `task.create` row (the
one-path test now filters it), a backward move out of a terminal status is `task_terminal` before
`reason_required` can apply (the hint test now moves backward from `in_progress`), and a task born
in an outcome-only config is already terminal (the reopen test drops the redundant `complete`).

Gates (run from `C:\WorkProjects\todoing-x`):

- `cargo fmt --check` — exit 0, no output (after `cargo fmt` reformatted five files touched above).
- `cargo clippy --all-targets -- -D warnings` — exit 0, tail:
  `    Checking todoing v2.2.0 (C:\WorkProjects\todoing-x)`
  `    Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 5.89s`
- `cargo test` — exit 0:
  `test result: ok. 273 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 8.47s`
  `test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s`
  `test result: ok. 69 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.34s`
  `test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s`
- `openspec validate --all` — exit 0, `Totals: 19 passed, 0 failed (19 items)`; the printed warnings
  are pre-existing overview/length warnings in unrelated specs.
- `openspec validate agent-first-status-contract --strict` (7.6 stop criterion) — exit 0,
  `Change 'agent-first-status-contract' is valid`.
Acceptance pass 2026-12-25 (main agent, after both waves). Verified personally:

- Committed waves: `dda7816` (surfaces, on top of `eeddd89`), `d49004d` (docs), `a09865e` (2.2.0).
- Manual smoke in throwaway stores: `complete` from `backlog` lands in `done` with outcome
  `completed` although `[[transitions]]` points at a nonexistent status; `cancel` lands in the
  cancelled-outcome status; `reopen` without a reason fails with `reason_required` and the hint
  `Retry with: todoing reopen 1 --reason "..."`; a backward move without a reason fails with the
  exact `todoing status 1 backlog --reason "..."` hint; a repeat `complete` fails with
  `task_terminal` and the exact `todoing reopen 1 --reason "..."` hint; the completed-outcome-less
  config fails with `target_status_unavailable` naming the `[[statuses]]` entry; plain
  `todoing config` prints the board order and the synonym resolution; `status --help` names the
  synonyms, their resolution and the full reason rule.
- Fixes made during acceptance: hints now carry the exact command including the task id
  (`StoreError::ReasonRequired { message, retry }`, `fail_store_for_task`,
  `store_error_for_task`); the duplicated `Next: ...` sentence left the message; `status --help`
  and its `--reason` text state the full reason rule; the CLI tests now assert the exact hint
  commands and the synonym line in `status --help`.
- Final gates after those fixes (verbatim, from `C:\WorkProjects\todoing-x`):
  `cargo fmt --check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0,
  `    Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 0.64s`;
  `cargo test` exit 0 with `273 passed`, `3 passed`, `69 passed`, `0 passed` (four targets, zero
  failures); `openspec validate --all` exit 0, `Totals: 19 passed, 0 failed (19 items)`.
- Not verified: CI on the remote — pushing is forbidden (rule 8.4 stays unticked by design).
