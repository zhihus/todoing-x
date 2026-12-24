# Design: lock and configuration defect fixes

## Reads are ungated

A lock represents exclusive write ownership for an agent session, not confidentiality. Every read path (task.get, list/search in all archive views, versions, history, dependencies, external refs, reviews, operation history) now returns data regardless of lock state, and lists include locked tasks with their IDs and fields. A lock credential supplied to a read is ignored: it cannot cause stale_lock or lock_expired. The one exception is `task.dependency.list`, which reports each dependency's real status/outcome/archived plus `locked: true` when an active lock row exists, regardless of caller credential or lease expiry. `store.snapshot` and `store.snapshot.restore` keep rejecting active task locks; that guard is about not snapshotting mid-session state, not read exclusion.

## The lock token is the sole write authority

Writes to a locked task require the current owner's credential: fencing generation plus the SHA-256 token hash. Foreign or missing credential → `task_locked`; stale token → `stale_lock`; expired lease → `lock_expired`. Error codes and exit codes are unchanged from the pre-fix contract.

## Deterministic owner identity

Owner IDs are derived as `session-<32 hex>` from a domain-separated digest of the OS user and the canonical project root, computed identically by the CLI and the JSON API. Rationale: the same user working in the same project must be recognized as the holder across surfaces (CLI lock + JSON API write), which random per-process IDs made impossible. The owner ID is not a secret — it appears in lock listings and history — so recognition never replaces the credential; a self-held lock without a credential is still refused, now with a stable `task_locked` message naming `TODOING_LOCK_TOKEN` (CLI) and the top-level `lock_token` field (JSON API). A different client keeps the "Task is locked by another client" message.

## Credential channels and precedence

The `todoing api` stdin transport accepts the credential from the top-level envelope field `lock_token` or the `TODOING_LOCK_TOKEN` environment variable; the explicit envelope field always wins. The embedded UI server (`handle`) uses the no-fallback entry point: a server process environment must never leak the owner credential into requests. `task.lock.acquire`, `task.lock.recover`, `store.init`, and `store.migrate` ignore the environment fallback and keep rejecting only an explicit envelope field. A `lock_token` inside `args` remains rejected by strict arg parsing, but the message now explains that it is a top-level field or the environment variable. No envelope schema change: `lock_token` was already a declared top-level property.

## Config-derived status help

`todoing status --help` rewrites the `NEW_STATUS` help text from `.todoing/config.toml` (enabled IDs in config order) when a SQLite store exists; the hardcoded "todo, in_progress, done, cancelled" remains only as the fallback for legacy projects or unreadable/invalid configs. `add` without `-s` keeps using the first enabled configured status (unchanged since 2.0.2) and is now regression-tested.

## Error-code stability

D3 fixes message routing, not the code taxonomy: an unknown or disabled target stays/becomes `invalid_status` (exit 2) with a message listing the enabled configured IDs and the transitions allowed from the task's current status; a genuine transition violation keeps `invalid_status_transition` (exit 4) and now lists the allowed targets (or `none`). Cancellation still requires a reason.

## No schema or wire changes

request.schema.json and response.schema.json are untouched. The full cycle lock.acquire → task.status.set → task.commit.add → task.status.set → lock.release works through `todoing --json api` alone using the existing envelope.

## Backward compatibility

Previously accepted requests behave identically. Previously refused reads now succeed — a relaxation, not a break. Previously random owner IDs become deterministic; existing lock rows keep their stored IDs, and only new acquisitions use the derived form. Documentation and main specs are synced to the implemented behavior; the change is not archived until review.
