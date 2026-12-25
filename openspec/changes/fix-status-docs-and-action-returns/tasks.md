# Tasks: fix status docs gaps and expose returns on action responses

Test-first order: every test task in section 2 is written and observed before the matching
implementation task in section 3. Doc tasks in section 1 are independent.

## 1. Documentation alignment

- [x] 1.1 `.agents/skills/todoing/SKILL.md`: replaced "Cancellation always requires a non-empty
      `--reason`" with the policy-governed rule (D3(c): mandatory only while
      `[policy] require_cancel_reason` is enabled, the default) and aligned the reason-rule
      paragraph in the same file (evidence: both sentences now carry the policy caveat; consistent
      with `docs/api/v1/operations.md` task.status.set/task.cancel).
- [x] 1.2 Fixed the same unconditional wording where it is a real contradiction: `README.md`
      (:92), `docs/api/v1/operations.md` (:60, task.create reason),
      `docs/integrations/consumer-contract.md` (:112, 2.2.0 reason rule). Documents that already
      carry the policy caveat (`docs/architecture/*`, `task-status-configuration` spec) untouched.

## 2. Failing tests first

- [x] 2.1 `src/storage/status_workflow_tests.rs`:
      `same_status_move_does_not_increment_returns` — moving a task into its current status (and
      repeating a backward move at the same position) leaves `returns_count` unchanged; a real
      backward move still counts once. Evidence: passes on current code; mutation (a) below kills it.
- [x] 2.2 `src/config/tests.rs`: `synonym_resolution_prefers_enabled_status_over_earlier_disabled`
      and `synonym_resolution_yields_none_when_outcome_exists_only_in_disabled_status`. Evidence:
      pass on current code; mutation (b) below kills both.
- [x] 2.3 `src/storage/status_workflow_tests.rs`:
      `complete_with_only_disabled_completed_status_fails_with_target_status_unavailable`. Evidence:
      passes on current code; mutation (b) below kills it (`unwrap_err()` on an `Ok` value).
- [x] 2.4 `tests/cli.rs`: `action_json_responses_carry_returns` — `complete`, `cancel`, `reopen`,
      and `status` with `--json` carry an integer `returns` on the task in `data`, equal to
      `see --json`. Evidence: observed failing before section 3 (`left: Null, right: 0` on
      `complete`), passing after.

## 3. Implementation

- [x] 3.1 `src/main.rs`: one helper `cli_task_value` builds the CLI task value with `returns`
      (same shape as the `see` handler); `See`, `Complete`, `Cancel`, `Reopen`, and `Status` use it
      for their `cli_success` data; human output unchanged. Evidence: 2.4 passes; full `cargo test`
      green (277 lib + 3 doc + 70 cli).

## 4. Verification

- [x] 4.1 Mutation check (a): `to_pos < from_pos` changed to `to_pos <= from_pos` in `returns_count`
      (`src/storage/task_repository.rs`); `same_status_move_does_not_increment_returns` failed
      (`assertion left == right failed: left: 1, right: 0`); reverted (git diff clean).
- [x] 4.2 Mutation check (b): dropped `status.enabled &&` in `first_enabled_status_satisfying`
      (`src/config/mod.rs`); 2.2 tests failed (`left: Some("done"), right: Some("done2")` and
      `left: Some(StatusId("done")), right: None`) and 2.3 failed (`unwrap_err()` on `Ok`);
      reverted (git diff clean).
- [x] 4.3 Gates: `cargo fmt --check` (exit 0), `cargo clippy --all-targets -- -D warnings`
      (exit 0), `cargo test` (exit 0, 277+3+70 passed, 0 failed), `openspec validate --all`
      (exit 0, 19 passed / 0 failed; warnings pre-existing in main specs). Outputs recorded in the
      task report.