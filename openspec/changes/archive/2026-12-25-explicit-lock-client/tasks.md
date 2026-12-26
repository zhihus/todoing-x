# Tasks: explicit lock client identity

Test-first order. Every test task in section 1 MUST be written and observed
failing (for the expected behavioral reason, not a compile error) before the
matching implementation task starts.

## 1. Failing tests first (`tests/cli.rs`)

- [x] 1.1 `session_id_unset_or_empty_keeps_legacy_owner_identity`: with
      `TODOING_SESSION_ID` unset, and again set to an empty string,
      `lock acquire 1 --json` reports an `owner_id` equal to the legacy
      deterministic value derived from OS user and canonical project root.
      Backward-compatibility guard. Stop criterion: test compiles and passes
      against current code (it must not start failing after implementation).
- [x] 1.2 `distinct_session_ids_yield_distinct_owners_and_block_cross_client_use`:
      client A (`TODOING_SESSION_ID=alpha`) acquires task 1; client B
      (`TODOING_SESSION_ID=beta`) (a) gets a different `owner_id` when acquiring
      task 2, (b) is refused on a credential-free write to task 1 with
      `task_locked` and the message "Task is locked by another client" (not the
      self-held credential message), (c) sees `lock.is_me == false` in
      `task.get` while A sees `true`, and (d) A's own write with its token still
      succeeds. Stop criterion: `cargo test --test cli distinct_session_ids`
      fails against current code.
- [x] 1.3 `lock_acquire_refusal_hint_names_session_id_env_var`: the live-lock
      acquire refusal hint names `TODOING_SESSION_ID` on both surfaces — JSON
      `error.hint` and CLI stderr `Hint:` — while keeping the recovery command
      and wait window. Stop criterion: `cargo test --test cli session_id_env_var`
      fails against current code.
- [x] 1.4 `lock_recover_refuses_other_session_before_lease_and_grace`: with A's
      lock live, B's `lock recover 1` is refused with `task_locked` (exit 4);
      recovery stays impossible before lease plus grace regardless of identity.
      Stop criterion: test compiles; it is a guard that must not regress.

## 2. Implementation

- [x] 2.1 Extend the owner-id derivation in `src/storage/lock.rs`
      (`owner_id_for_root`): read `TODOING_SESSION_ID`, trim it, and mix a
      non-empty value into the existing domain-separated digest input; unset,
      empty, and whitespace-only keep the current digest unchanged. Export
      unchanged so CLI and API share one derivation.
- [x] 2.2 Extend `task_locked_refusal_hint` in `src/storage/error.rs` with one
      sentence naming `TODOING_SESSION_ID` on both surfaces, keeping the
      existing recovery-command and wait-window wording verbatim.
      Stop criterion: section 1 tests pass.

## 3. Gates

- [x] 3.1 `cargo fmt` exits 0.
- [x] 3.2 `cargo clippy --all-targets -- -D warnings` exits 0 with no warnings.
- [x] 3.3 `cargo test` exits 0 with zero failures, including the new tests;
      `todoing version` and `todoing --version` outputs are unchanged.
- [x] 3.4 `openspec validate explicit-lock-client --strict` exits 0.
- [x] 3.5 Record executed commands and verbatim output in the Execution record.

## Execution record

Test-first evidence (commit dd610b8, before implementation), `cargo test
--test cli session_id` → exit 101: `1 passed; 2 failed`, the failure being
`assertion left != right failed: distinct session ids must yield distinct
owner ids`.

Implementation commit d9dc4e2. Gates executed after it:

```
cargo fmt --check → exit 0 (no output)
cargo clippy --all-targets -- -D warnings → exit 0 (Finished `dev` profile ...)
cargo test → exit 0
  running 277 tests → test result: ok. 277 passed; 0 failed
  running 3 tests → test result: ok. 3 passed; 0 failed
  running 91 tests → test result: ok. 91 passed; 0 failed
  running 0 tests → test result: ok. 0 passed; 0 failed
openspec validate --all → exit 0 (Totals: 19 passed, 0 failed)
todoing version → 2.2.0
todoing --version → todoing 2.2.0 (commit in parentheses)
```