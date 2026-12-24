# Tasks: expose lock state

Test-first order; tests were written and observed failing before the implementation.

- [x] Write failing tests: unlocked and released tasks report `lock: null` in task.get and task.list; a lock held by the local owner reports `state: "active"`, `is_me: true`, fencing generation and expiry, and never leaks the token; a foreign lock keeps reads succeeding with `is_me: false`; a lapsed lease reports `state: "expired"`.
- [x] Implement: `TaskLockService::status()` returns a serializable `LockStatus` without token or hash; `TaskRepository::lock_status()` fills `is_me` from the recorded local owner identity.
- [x] Wire the `lock` field into the `task.get` and `task.list` responses only (`task_value_with_lock`).
- [x] Update `docs/api/v1/operations.md` §3 (task.list, task.get).
- [x] Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --release`; all green.
- [x] `openspec validate expose-lock-state --strict` passes.