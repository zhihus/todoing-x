# Tasks: lock refusal hints

Test-first order. Every test task in section 1 MUST be written and observed failing before the
matching implementation task starts.

## 1. Failing tests first (`tests/cli.rs`)

- [x] 1.1 `lock_acquire_refusal_names_recover_and_wait_window`: with the default locking config
      (lease 300 s, grace 60 s), a second `lock acquire 1 --json` against the live lock fails
      with `task_locked` (exit 4, `retryable: true`); `error.hint` names `todoing lock recover 1`
      and the 360 s wait window; the non-JSON run prints `Hint:` after `Error:` on stderr with
      the same content. Stop criterion: `cargo test --test cli lock_acquire_refusal` fails.
- [x] 1.2 `api_lock_acquire_refusal_hint_names_recover_operation`: the same refusal through
      `task.lock.acquire` carries `error.hint` naming `task.lock.recover` and the 360 s window.
      Stop criterion: `cargo test --test cli api_lock_acquire_refusal_hint` fails.
- [x] 1.3 `lock_help_documents_recovery_after_lease_and_grace`: `todoing lock --help` states
      that a live lock is not taken over and that `lock recover` takes it over once the lease plus
      the recovery grace has elapsed. Stop criterion: `cargo test --test cli lock_help` fails.

## 2. Implementation

- [x] 2.1 Add the shared hint builder next to `HintSurface` in `src/storage/error.rs` (CLI
      phrasing names `todoing lock recover <ID>`, API phrasing names `task.lock.recover`; both
      carry lease + grace seconds); export it from `src/storage/mod.rs`.
- [x] 2.2 `src/main.rs`: the `lock acquire` handler routes a `TaskLocked` refusal through
      `cli_failure_with_hint` with the new hint (code `task_locked`, exit 4, retryable true
      unchanged); add the recovery line to `todoing lock` help.
- [x] 2.3 `src/api.rs`: the `task.lock.acquire` arm attaches the API hint to a `task_locked`
      error before returning it.
      Stop criterion: section 1 tests pass.

## 3. Gates

- [x] 3.1 `cargo fmt` exits 0.
- [x] 3.2 `cargo clippy --all-targets -- -D warnings` exits 0 with no warnings.
- [x] 3.3 `cargo test` exits 0 with zero failures, including the new tests.
- [x] 3.4 `openspec validate --all` exits 0.
- [x] 3.5 Record executed commands and verbatim output in the Execution record below.

## Execution record

Implemented 2026-12-25 on branch `fix/add-default-status` (HEAD `41af20c`). Not committed; not
pushed. The live `.todoing/todoing.db` store was never locked: backlog task #26 was created with
plain `todoing add` (no lock involved), and every lock experiment ran in throwaway temp
directories.

Test-first order observed: the three section-1 tests were written first and observed failing:

- `cargo test --test cli lock_acquire_refusal_names_recover_and_wait_window` —
  `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 86 filtered out`
  (panic at the `error.hint` assertion, `tests\cli.rs:3069`).
- `cargo test --test cli api_lock_acquire_refusal_hint_names_recover_operation` —
  `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 86 filtered out`
  (panic at `tests\cli.rs:3131`).
- `cargo test --test cli lock_help_documents_recovery_after_lease_and_grace` —
  `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 86 filtered out`
  (panic at `tests\cli.rs:3153`).

After sections 2–3 (gates run from `C:\WorkProjects\todoing-x`):

- `cargo fmt` — exit 0 (no diff left after formatting).
- `cargo clippy --all-targets -- -D warnings` — exit 0, tail:
  `    Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 1.92s`
  (one intermediate clippy failure on `return fail_store(...)` — a diverging sub-expression —
  was fixed by restructuring `fail_lock_acquire` into an if/else; not bypassed).
- `cargo test` — exit 0:
  `test result: ok. 277 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 10.08s`
  `test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s`
  `test result: ok. 87 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.57s`
  `test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s`
- `openspec validate --all` — exit 0, `Totals: 19 passed, 0 failed (19 items)`; the printed
  warnings are pre-existing length warnings in unrelated main specs.
- `openspec validate lock-refusal-hints --strict` — exit 0, `Change 'lock-refusal-hints' is valid`.

Manual smoke in a throwaway temp project (default locking config):

- `todoing lock acquire 1` against the live lock — exit 4, stderr:
  `Error: Task is locked by another client`
  `Hint: A live lock is never taken over by acquire. Wait 360 s (lease 300 s + recovery grace 60 s), then run: todoing lock recover 1`
- `todoing lock acquire 1 --json` — `error.code == "task_locked"`, `retryable: true`,
  `error.hint` identical to the stderr hint.
- `todoing lock --help` — `acquire`/`recover` lines plus the after-help line:
  `A refused acquire means the lock is live: acquire never takes one over. After the lease plus the recovery grace elapses, run \`lock recover <ID>\` to take it over.`

Not verified: CI on the remote — pushing is forbidden by the repository rules.