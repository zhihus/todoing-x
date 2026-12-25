# Lock refusal hints: name `lock recover` and the wait window

## Why

Found while analyzing closed backlog task #24 (an expired lock of a dead client blocked a task
forever). The lock protocol is sound: `acquire` never takes over a live lock, and recovery
becomes possible only after the lease plus the recovery grace elapse (`src/storage/lock.rs`).
The failure text, however, does not say any of this:

1. **The refusal does not name the way out.** `lock acquire` against a live lock fails with
   `task_locked` and `retryable: true` ("Task is locked by another client"), with no hint
   (`StoreError::refusal_hint` returns `None` for `TaskLocked`, `src/storage/error.rs`). An
   agent retries `acquire`, which by design can never succeed against a live lock, and gets
   stuck. The only effective next step is `lock recover`, and nothing says so.
2. **The refusal does not name the wait window.** Recovery is possible only after the current
   lease plus the recovery grace (defaults: 300 s + 60 s = 360 s, `src/config/mod.rs`). Neither
   the CLI output nor the JSON error carries that number, so an agent cannot tell "wait and
   recover" from "keep hammering acquire".
3. **The help does not document recovery.** `todoing lock --help` says nothing about the
   lease-plus-grace rule or about `lock recover` being the takeover path after it elapses.

## What Changes

- A `task_locked` refusal produced by `lock acquire` against a live lock gains the D6 hint on
  both surfaces, phrased per surface like every other refusal hint:
  - CLI: a `Hint: ...` line on stderr after `Error: ...` (and `error.hint` in the `--json`
    envelope) naming `todoing lock recover <ID>` as the next command and the wait window in
    seconds (lease + recovery grace, from the effective project configuration).
  - JSON API: `error.hint` on the `task.lock.acquire` failure naming the `task.lock.recover`
    operation and the same wait window.
- `todoing lock --help` gains a line stating that a live lock is never taken over by `acquire`
  and that `lock recover` takes it over once the lease plus the recovery grace has elapsed.
- Codes, exit codes, retryable flags, ownership rules, and the lease/grace defaults are
  unchanged; only refusal text, hints, and help change.

## Out of scope

- Any change to lock semantics: who owns a lock, when `recover` is allowed, default lease /
  heartbeat / grace values, error codes, exit codes, `retryable` flags.
- Hints for `task_locked` refusals raised outside `lock acquire` (guarded writes from the
  status pipeline, `store_busy`), and for `lock recover` called too early.
- The embedded UI server and the legacy Markdown backend.
- `docs/api/v1/operations.md`: the wire contract is unchanged; the `hint` property is already
  documented as optional on error objects.

## Decisions

- Accepted: the hint follows the existing `HintSurface` convention (`HintSurface::Cli` /
  `HintSurface::Api`), so CLI and JSON phrasing differ the way every other refusal hint differs.
- Accepted: the wait window is computed from the effective configuration (`lease_seconds +
  recovery_grace_seconds`), not hardcoded, so custom `[locking]` configs report their own
  numbers.
- Preliminary: the shared hint builder lives next to `HintSurface` in `src/storage/error.rs` so
  the CLI binary and the API module cannot drift apart.