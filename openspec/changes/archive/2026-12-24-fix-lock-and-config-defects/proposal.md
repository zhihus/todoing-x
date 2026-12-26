# Fix lock and configuration defects

## Why

Four defects in the shipped 2.0.2 behavior contradicted the intended contract. Verbatim "before" outputs (store under `temp/repro-defects/`, HEAD b5f4833):

### D1 — read-only operations refused while a task was locked

```text
$ todoing --actor orchestrator lock acquire 1 --json
{"api_version":1,"data":{"acquired_at":1798103251819,"expires_at":1798103971819,"fencing_generation":1,"heartbeat_at":1798103251819,"lock_token":"423a547f...","owner_id":"session-e5e14a8189fe6a37c9170a2294e10733"},"ok":true}

$ printf '%s' '{"api_version":1,"project_id":"11111111-2222-3333-4444-555555555555","actor_id":"orchestrator","operation":"task.get","args":{"task_id":1}}' | todoing --json api
todoing api: Task is locked by another client
{"api_version":1,"ok":false,"error":{"code":"task_locked","message":"Task is locked by another client","retryable":true,"details":{}}}
```

Locks were specified to protect writes, but every read path (get, list/search, versions, history, dependencies, external refs, reviews) enforced lock ownership and list/search omitted locked tasks.

### D2 — no documented environment channel and no shared identity for the JSON API

```text
$ printf '%s' '{"api_version":1,...,"operation":"task.status.set","args":{"task_id":1,"status_id":"in_progress","lock_token":"423a547f..."}}' | todoing --json api
todoing api: Invalid operation arguments: unknown field `lock_token`, expected one of `task_id`, `status_id`, `reason`
{"api_version":1,"ok":false,"error":{"code":"invalid_request","message":"Invalid operation arguments: unknown field `lock_token`, expected one of `task_id`, `status_id`, `reason`,"retryable":false,"details":{}}}

$ ... args {"task_id":1,"status_id":"in_progress"} (no token)
{"api_version":1,"ok":false,"error":{"code":"task_locked","message":"Task is locked by another client","retryable":true,"details":{}}}
```

The `todoing api` stdin transport accepted the credential only through the top-level envelope `lock_token`; the documented `TODOING_LOCK_TOKEN` channel was not read, and a `lock_token` inside `args` was rejected with an unhelpful unknown-field message. Because lock owner IDs were random per process and never shared between the CLI and the API, a CLI-acquired lock was indistinguishable from a foreign lock to the API, so a client that followed the documented protocol could not complete the cycle.

The reported repro places the credential inside `args`, which is not the documented channel; after the fix that request is still rejected, now with guidance to the top-level field or the environment variable. The documented channels — the envelope `lock_token` and `TODOING_LOCK_TOKEN` — now both work for every guarded write, and the shared deterministic owner identity makes a CLI-acquired lock recognisable to the API.

### D3 — status help and default status ignored the project configuration

```text
$ todoing status --help
Arguments:
  <ID>
  <NEW_STATUS>  New status: todo, in_progress, done, cancelled
```

The project config declared `backlog, in_progress, completed, cancelled`. The help text was hardcoded; an unknown or disabled target was also misreported as `invalid_status_transition` instead of `invalid_status`, and no regression test guarded the `add` default against configs whose IDs differ from the built-in names.

### D4 — a missing credential on a self-held lock was reported as "another client"

```text
$ todoing status 1 in_progress --json        # lock held by this same cwd/session
Error: Task is locked by another client
{"api_version":1,"error":{"code":"task_locked","details":{},"message":"Task is locked by another client","retryable":true},"ok":false}

$ TODOING_LOCK_TOKEN=<correct> todoing status 1 in_progress --json
{"api_version":1,"data":{...,"status_id":"in_progress",...},"ok":true}
```

Owner IDs were random per process, so the CLI could not recognize that the lock was held by the same client, and the refusal message misdirected the caller to look for a foreign owner.

## What Changes

- Task locks now protect writes only. All reads (`task.get`, `task.list/search` including archived/all views, `task.version.*`, `task.history.list`, `task.dependency.list`, `task.review.list`, `task.external-ref.list`, store operation history) are never refused or filtered by a lock; a credential supplied to a read is ignored. `task.dependency.list` reports each dependency's real status/outcome/archived plus `locked: true` when an active lock row exists. Commit d953779.
- Lock owner IDs are deterministic per OS user and canonical project root (`session-<32 hex>`), identical in the CLI and the JSON API. When the same client holds the lock and only the credential is missing, the write is refused with the stable code `task_locked` and a message naming `TODOING_LOCK_TOKEN` (CLI) and the top-level `lock_token` field (JSON API); a different client still gets "Task is locked by another client". Commit 1591472.
- The `todoing api` stdin transport accepts the credential from the top-level envelope field `lock_token` OR `TODOING_LOCK_TOKEN`; the explicit envelope field wins. The embedded UI server never reads the environment. `task.lock.acquire`/`task.lock.recover`/`store.init`/`store.migrate` ignore the environment fallback. A `lock_token` inside `args` stays rejected, with a message explaining the top-level field/environment channel. Commit 34f6ff6.
- `todoing status --help` derives "New status: <enabled ids in config order>" from `.todoing/config.toml` when a SQLite store exists; the hardcoded list remains only as the legacy/unreadable-config fallback. An unknown or disabled target is `invalid_status` (exit 2) with a message listing enabled configured IDs and allowed transitions from the current status; a real transition violation keeps `invalid_status_transition` (exit 4) and lists allowed targets (or `none`). Commit d19ebda.
- Documentation and main specs updated to the implemented behavior; no request/response schema or wire-format changes.

## Impact

- Affected specs: `task-locking`, `task-json-api`, `task-cli`, `task-status-configuration`. Also corrected stale read-exclusion statements in `task-history-versions`, `task-dependencies`, `task-external-references`, and `task-review-history` main specs, plus current-behavior docs (`docs/api/v1/operations.md`, `docs/integrations/consumer-contract.md`, `PRODUCT.md`, `README.md`, architecture documents).
- Backward compatible: previously accepted requests keep their behavior; previously refused reads now succeed. Error codes stay stable; only messages and read availability changed.
- `store.snapshot`/`store.snapshot.restore` keep rejecting active task locks (unchanged).
