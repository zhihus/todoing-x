# Expose lock state in task reads

## Why

Agents currently learn about a lock only when a write fails with `task_locked`. `task.get` and `task.list` return task objects without any lock information, so a client cannot discover an existing lock, its owner, or its lease before attempting a write. The lock state is already computed inside the lock service; exposing it to reads is additive and needs no credential changes.

## What Changes

- Every task object returned by `task.get` and `task.list` gains one additive field `lock`: `null` when the task has no lock row or the row is released, otherwise `{state, owner_id, is_me, expires_at, fencing_generation}`. `state` is `active` while the stored lease has not lapsed and `expired` once it has, decided with the lock service's clock. `is_me` is true only when the stored owner equals the deterministic local identity (`owner_id_for_root`); it is a convenience flag, not authentication.
- The lock token and its hash are never exposed. No other operation (task.create/update/status/etc.) changes its task shape, and reads stay lock-agnostic: a foreign lock never makes `task.get`/`task.list` fail or filter tasks.
- `docs/api/v1/operations.md` §3 updated: the `task.list` and `task.get` sections document the `lock` field and its semantics.

## Out of scope

- No request/response schema changes (`data` is a free-form object in `response.schema.json`).
- No changes to `task.lock.acquire/heartbeat/release/recover` behaviour, no new operations, no changes to the `task-locking` capability.

## Impact

- Affected spec: `task-json-api` (the task object shape returned by reads). Lock semantics remain owned by `task-locking`, which is unchanged.
- Backward compatible: additive response field only; previously accepted requests and previously returned fields are unchanged.