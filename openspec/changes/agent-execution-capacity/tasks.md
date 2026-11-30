# Implementation plan

## Execution rules for the implementing agent

- Work only in this OpenSpec change and the approved scope. Do not edit unrelated capabilities or refactor unrelated code.
- Read the complete proposal, design, delta spec, repository contribution instructions, current API contracts, migrations, lock implementation, and test conventions before coding.
- Treat the design and delta spec as binding. If code contradicts them, stop and report the exact contradiction; do not silently weaken a requirement.
- Execute one checkbox at a time in order. Complete and verify it before starting the next. Do not mark a task complete based on code inspection alone.
- Before each implementation task, identify the exact files and existing abstractions to reuse. Prefer minimal changes over new frameworks or duplicate infrastructure.
- Tests come first. Add a failing test, run it to prove it detects the missing behavior, then implement the smallest change and rerun the test.
- Never start external agent work before successful admission. Never infer origin from actor IDs, OS users, process names, environment variables, CLI arguments, headers, or JSON.
- Do not use task status or generic edit locks as execution occupancy. Do not limit ordinary GUI task administration.
- Do not claim Todoing can kill an arbitrary external process. Operator abort/takeover requires confirmation that the old worker has stopped.
- Preserve API v1 envelopes, existing store data, existing lock generations, unrelated TOML keys, and cross-platform behavior.
- After every meaningful group, run the narrowest relevant tests. At the end run all required validation and tests. Record exact commands and results.
- If a command fails, diagnose and fix the cause. Do not skip, weaken, delete, or mark the check passed without evidence.

## 1. Baseline and contract inventory

- [ ] Read repository instructions and record the current branch, HEAD, worktree status, Rust toolchain, Node version, and OpenSpec CLI version.
- [ ] Run `openspec validate --all` before edits; save the complete output as the baseline.
- [ ] Read the existing API v1 request/response schemas, operation registry, error enum, handler dispatch, and CLI error mapping.
- [ ] Trace every CLI/API ingress and the embedded UI ingress to the shared handler; record where trusted internal context can be attached.
- [ ] Trace task-lock schema, token hashing, lease defaults, heartbeat, expiry, recovery grace, fencing, and migration conventions.
- [ ] Trace configuration loading/writing and identify existing TOML preservation, fsync, atomic rename, backup, and error-handling helpers.
- [ ] Search all execution-start/resume paths and identify every path that could launch or resume external agent work.
- [ ] Record the existing test fixtures and multi-process test patterns on Windows and Linux.

**Gate 1:** No implementation begins until the inventory identifies the exact ingress, lock, config, migration, API, and execution-start paths. If a design assumption is false, update the design/spec/tasks first.

## 2. Tests first: origin and GUI boundary

- [ ] Add unit tests for the internal request-origin type; prove it cannot be deserialized from JSON.
- [ ] Add tests proving CLI/API ingress assigns `cli` regardless of actor_id, OS account, environment, process name, CLI arguments, or JSON fields.
- [ ] Add tests proving the current unauthenticated UI ingress assigns `untrusted_local`.
- [ ] Add tests proving an unauthenticated local/UI request cannot call execution admission.
- [ ] Add regression tests proving current UI task list/read/create/edit/status/metadata/label operations remain available at full CLI capacity.
- [ ] Add tests proving no current UI request is accidentally classified as trusted `gui`.
- [ ] Implement the typed, non-serializable internal context at the shared service boundary.
- [ ] Wire CLI/API and UI adapters to assign their fixed origins before request handling.
- [ ] Run the focused origin/UI tests and confirm all pass.

**Gate 2:** Every ingress has an explicit origin; caller-controlled data cannot change it; ordinary UI administration remains unrestricted.

## 3. Tests first: configuration contract

- [ ] Add tests for missing setting => effective value 1 without rewriting legacy TOML.
- [ ] Add tests for valid positive integer overrides, including the largest supported value.
- [ ] Add tests rejecting zero, negative, fractional, string, overflow, malformed TOML, and duplicate/ambiguous values.
- [ ] Add tests proving unrelated TOML keys/comments/settings survive updates according to existing repository conventions.
- [ ] Add tests for external edits and fingerprint mismatch returning `config_invalid`.
- [ ] Add crash/failure-injection tests before temp-file sync, after sync, after rename, before SQLite commit, and after commit.
- [ ] Add tests proving setter and admission serialize on the same SQLite write boundary.
- [ ] Implement strict config parsing and effective default 1 using existing config abstractions.
- [ ] Implement `store.execution-config.set` using the documented staged publication and reconciliation protocol.
- [ ] Verify temporary-file cleanup, same-directory rename, file sync, directory sync where supported, and Windows replacement behavior.
- [ ] Ensure capacity query and admission fail closed on config fingerprint mismatch; setter is the only repair path.
- [ ] Run focused config tests on Linux and Windows.

**Gate 3:** There is one effective value, no silent external-edit adoption, no cross-resource atomicity claim, and every injected crash fails safely or recovers through the setter.

## 4. Tests first: persistence and migration

- [ ] Add migration tests for an empty store and each supported historical schema version.
- [ ] Add migration tests with active legacy edit locks, expired locks, history, task versions, and non-default fencing generations.
- [ ] Assert every pre-existing lock migrates with purpose `edit`; none becomes an execution lock.
- [ ] Add schema tests for unique execution IDs, one active execution per task, lock/reservation linkage, and foreign-key enforcement.
- [ ] Add tests proving occupancy is derived from active reservation rows and no free-slot counter is persisted.
- [ ] Add backup/rollback tests using the repository's existing migration conventions.
- [ ] Implement the additive reservation/config schema and lock-purpose discriminator.
- [ ] Implement migration and rollback without deleting or rewriting unrelated task data.
- [ ] Run migration tests against copies of representative old stores.

**Gate 4:** Old data and lock semantics are preserved; reservation/lock consistency is enforceable in SQLite.

## 5. Tests first: capacity query and atomic admission

- [ ] Add capacity-query tests for empty, partially occupied, full, and over-limit-after-lowering stores.
- [ ] Assert the query uses one consistent read snapshot and has no write side effects.
- [ ] Assert the query redacts secrets, hashes, tokens, actor IDs, task descriptions, and unrelated task data.
- [ ] Add admission tests for trusted CLI origin, valid task, default capacity, and configured capacity.
- [ ] Add tests proving archived tasks and tasks with conflicting active locks/reservations are rejected.
- [ ] Add tests proving lock creation, reservation creation, and admission history commit or roll back together.
- [ ] Add idempotency tests for a lost response using the same execution ID, secret, and task.
- [ ] Add conflict tests for reuse of an execution ID with another task or secret.
- [ ] Add multi-process race tests with many independent processes competing for the final slot; assert exactly one winner and occupancy never exceeds the limit.
- [ ] Add tests distinguishing `capacity_exceeded` from SQLite busy/timeout.
- [ ] Implement `agent.capacity.get` and `agent.execution.acquire` using one serialized SQLite write transaction.
- [ ] Ensure external work can start only after the admission commit has succeeded.
- [ ] Run focused query/admission/idempotency/race tests repeatedly to expose nondeterminism.

**Gate 5:** Capacity cannot be exceeded under concurrent processes; rejected or failed admissions leave no partial lock/reservation/history state.

## 6. Tests first: execution lifecycle and fencing

- [ ] Define and test reservation states: `active`, `released`, and `aborted`; only `active` consumes capacity.
- [ ] Test that lease expiry does not make an active reservation terminal or free its slot.
- [ ] Test heartbeat renews reservation and execution lock together without changing occupancy.
- [ ] Test owner release changes state and releases lock atomically.
- [ ] Test generic lock heartbeat/release/recover reject execution-purpose locks.
- [ ] Test recovery transfers the same reservation, rotates the secret, increments fencing generation, and is idempotent after a lost response.
- [ ] Test former owners cannot heartbeat, mutate Todoing task state, release, or reuse the slot after recovery.
- [ ] Test operator takeover without the previous secret requires dedicated CLI interactive confirmation that the former worker has stopped.
- [ ] Test abort requires the same explicit stopped-worker confirmation and records the operator action.
- [ ] Test Todoing never claims to kill an arbitrary process; document that fencing does not prevent external side effects.
- [ ] Implement heartbeat, release, recovery, and abort as explicit execution lifecycle operations.
- [ ] Ensure terminal reservations cannot be reactivated; a new run requires a new execution ID and admission.
- [ ] Run lifecycle, lease-expiry, crash/restart, recovery, and stale-owner tests.

**Gate 6:** Every lifecycle transition preserves one reservation/one execution lock; expired slots remain occupied; operator actions cannot falsely imply process termination.

## 7. API and CLI integration

- [ ] Add operation definitions for `agent.capacity.get`, `store.execution-config.set`, and all `agent.execution.*` operations.
- [ ] Add request schemas with exact required/optional fields, types, bounds, and additional-property policy.
- [ ] Add response schemas for capacity snapshots, admission, lifecycle results, and structured refusal details.
- [ ] Add stable errors `capacity_exceeded`, `execution_conflict`, `execution_secret_invalid`, and `config_invalid`; map store-busy separately as retryable.
- [ ] Update the centralized error enum, handler dispatch, operation docs, CLI output, and consumer docs together.
- [ ] Verify every existing API v1 request/response remains backward compatible.
- [ ] Verify no API field can assert GUI origin or operator confirmation.
- [ ] Implement dedicated CLI commands for config changes and operator-confirmed recovery/abort; keep raw JSON API unable to forge interactive confirmation.
- [ ] Compile both JSON schemas with the repository's pinned AJV command and run API contract tests.

**Gate 7:** All API surfaces agree; old clients remain compatible; sensitive credentials never appear in output or logs.

## 8. Cross-platform and full verification

- [ ] Run `openspec validate --all` with the repository-pinned OpenSpec CLI version.
- [ ] Run `cargo fmt --check`.
- [ ] Run `cargo clippy --all-targets -- -D warnings`.
- [ ] Run the complete `cargo test` suite.
- [ ] Run the SQLite locking spike tests.
- [ ] Run Linux and Windows CI, including multi-process races, migration, config crash injection, and recovery.
- [ ] Verify the embedded UI still performs ordinary administration at full capacity and cannot execute.
- [ ] Verify store-wide aggregation is independent of actor ID and OS account.
- [ ] Verify no unapproved files or unrelated capabilities changed; inspect the final diff.
- [ ] Record exact command lines, tool versions, test counts, platform results, and any skipped checks.
- [ ] Mark a checkbox complete only when its corresponding evidence exists.

**Gate 8:** Do not archive this change or sync it into main capability specs until all required validation and implementation checks pass.
