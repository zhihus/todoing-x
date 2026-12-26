# External Consumer Integration Contract

**Scope:** Generic contract for external orchestrators. Todoing stays consumer-agnostic.

## 0. Getting a verified build

Consumers that pin a version must install a build whose behaviour matches this contract. Build from the repository root (`--locked` is not required here):

```bash
cargo build --release
```

Install the binary to `~/.local/bin` (ensure it is on PATH). Keep the previous binary for rollback **before** you overwrite it.

Linux:

```bash
mkdir -p ~/.local/bin
[ -f ~/.local/bin/todoing ] && cp ~/.local/bin/todoing ~/.local/bin/todoing.bak-$(date +%Y%m%d-%H%M%S)
cp target/release/todoing ~/.local/bin/todoing
chmod +x ~/.local/bin/todoing
~/.local/bin/todoing --version
```

Windows (Git Bash):

```bash
mkdir -p ~/.local/bin
[ -f ~/.local/bin/todoing.exe ] && cp ~/.local/bin/todoing.exe ~/.local/bin/todoing.exe.bak-$(date +%Y%m%d-%H%M%S)
cp target/release/todoing.exe ~/.local/bin/todoing.exe
~/.local/bin/todoing.exe --version
```

Rollback: `mv ~/.local/bin/todoing.bak-<timestamp> ~/.local/bin/todoing` on Linux, or the same with `todoing.exe` on Windows.

`todoing --version` must report `todoing 2.2.0`. Anything still reporting `todoing 2.0.2` is the pre-fix build: it refuses read-only operations under a foreign lock, prints the `todo, in_progress, done, cancelled` status help and rejects the mandatory cancellation reason, so do not trust it for lock or status behaviour.

Smoke check against a throwaway store with the four-status configuration:

```bash
tmp=$(mktemp -d) && cd "$tmp"
todoing init --project-id smoke
cat > .todoing/config.toml <<'EOF'
format_version = 1

[[statuses]]
id = "backlog"
label = "Backlog"

[[statuses]]
id = "in_progress"
label = "In Progress"

[[statuses]]
id = "completed"
label = "Completed"
outcome = "completed"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"

[[transitions]]
from = "backlog"
to = "in_progress"

[[transitions]]
from = "in_progress"
to = "completed"

[[transitions]]
from = "backlog"
to = "cancelled"

[[transitions]]
from = "in_progress"
to = "cancelled"
EOF
todoing add "smoke"
todoing status --help | grep "New status"
# expected: New status: backlog, in_progress, completed, cancelled
printf '%s\n' '{"api_version":1,"project_id":"smoke","actor_id":"probe","operation":"task.get","args":{"task_id":1}}' | todoing --json api
# expected: response contains "ok": true — reads are never refused by a foreign lock (section 5)
```

## 1. Responsibility

**Todoing:** per-project SQLite store; configurable statuses/transitions; tasks, dependencies, immutable versions and append-only history; lease/fencing locks; CLI and JSON API v1; generic external refs, append-only Reviews, revision counters, final Git commit marker; verified snapshots; OS-derived local process identity for audit and API idempotency.

**Consumer:** project identity/selection; user authentication and authorization; agent roles, sequencing and model; user approval and completion policy; OpenSpec/Git/review rules; cross-system checks; lock-token custody; backup destination/retention/replication.

Todoing does not authenticate remote callers, enforce application roles, or provide filesystem ACL/permission checks. The OS principal identifies the local CLI/API process; it is not proof of an authenticated end user and must not be treated as a substitute for consumer authorization. Integrations and checks are optional and consumer-configured.

## 2. Project isolation and bootstrap

Each project has its own `.todoing/todoing.db`; no central multi-project store.

- CLI: `todoing init [--project-id ID]`. CLI generates an ID if omitted; orchestrators should supply a stable ID.
- API: `store.init` with `api_version=1`, `project_id`, `actor_id`, `operation`, `args`.
- Every request must use the same project ID; mismatch with DB metadata is rejected. ID is a namespace guard, not authentication.
- Never initialize over legacy Markdown task data; use non-destructive migration.

## 3. JSON API v1
One request per `todoing api` process. Required envelope: `api_version`, `project_id`, `actor_id`, `operation`, `args`; optional: `request_id`, `lock_token`. The `todoing api` stdin transport also accepts the lock credential from the `TODOING_LOCK_TOKEN` environment variable; an explicit envelope `lock_token` wins. The embedded UI server never reads the environment.
One JSON response goes to stdout; diagnostics to stderr. Supplied `request_id` is echoed. Errors have stable codes and non-zero exit codes.
Interface recommendation: for simple operations (add, ls, see, body, append, status, label, commit, complete, archive, restore, cancel, reopen, depends, history, version, lock) the plain CLI is the convenient surface — `--json` returns the same versioned envelope and `--actor` sets attribution. Direct `todoing api` remains the path for the operations that have no CLI command (`task.external-ref.*`, `task.review.*`, `task.commit.finalize`, `task.version.approve`, `task.version.compare`) and for orchestrator-managed lock heartbeat/fencing/recovery via the envelope `lock_token` channel.

`actor_id` is history attribution, not authentication. The consumer owns identity/trust. Normative operations and schemas: `docs/api/v1/` and `../api/v1/operations.md`.
Groups (`group.*` operations and the `todoing group` command tree) bundle tasks under one goal: `task.list` returns `groups` next to `tasks` inside its data object — every group when no filter is applied, including an empty one, and otherwise the groups with at least one member matching the filter. A selected group is never trimmed: its full member list and links are always reported. `todoing ls --json` reports the same groups as a top-level `groups` property beside `data`. The CLI group commands expose the entities directly: `group ls --json` has the group array in `data`, `group show` and mutations have one group object in `data` (`group member add` adds `no_op`), while the API wraps them as `{"groups": [...]}` and `{"group": {...}}`.

- `actor_id` remains a required compatibility field in the v1 envelope, but it does not select the audit/idempotency principal.
- CLI history and API audit/idempotency use the OS principal (effective UID on Unix-like systems; SID on Windows), namespaced by client type (`cli` or `api`).
- Caller-supplied actor labels cannot change this identity scope. Failure to resolve the OS principal fails closed.
- The OS principal is local process attribution, not remote-user authentication or application authorization.


## 4. Statuses and outcomes

Definitions/transitions live in `.todoing/config.toml` (TOML v1). The project controls IDs, labels, order, enabled state and transitions; Todoing imposes no consumer-specific status set or automatic sync.

Disabled statuses remain in history but cannot be newly selected. Outcome (`completed|cancelled`) is distinct from status. Consumer owns status mapping; Todoing must not infer it from names/labels.

Since 2.2.0 the status pipeline is agent-first. `task.status.set` is the single base operation; `task.complete`, `task.cancel` and `task.reopen` are synonyms that resolve to configured statuses and record history under the base name. Movement between enabled statuses is free; `[[transitions]]` is deprecated and no longer gates anything. One reason rule: backward moves and moves that clear or change a terminal outcome always require a non-empty reason; cancelled-outcome targets require it while `[policy] require_cancel_reason` is enabled (the default). A missing mandatory reason is rejected with `reason_required` (exit 2). The old code `cancel_reason_required` is never emitted again. A synonym whose target status is missing fails with `target_status_unavailable` (exit 2); stored-state conflicts return `state_mismatch` (exit 70).

Additive fields for consumers: `todoing config --json` and `store.info` carry `status_hint` (declared statuses with id/label/outcome/enabled, synonym resolutions `complete`/`cancel`/`reopen`, and a `next` line naming the exact commands); every task object in `task.get`/`task.list` (and `todoing see --json`) carries `returns`, an integer count of backward moves (0 included); status-pipeline failures carry an optional `error.hint` string naming the exact next command or field — the CLI also prints it as `Hint: ...` on stderr. Treat all three as optional to read; they never change existing fields.

## 5. Exclusive locks
For an exclusive agent session: acquire → retain owner ID/token/fencing generation → pass the credential (top-level `lock_token` envelope field or `TODOING_LOCK_TOKEN` for `todoing api`) → heartbeat → release.
- Token is returned once; only its SHA-256 is stored. Keep it secret; never put it in task content, logs, CLI args or Git. Owner ids are deterministic per OS user and project root and identical across the CLI and JSON API, so a lock acquired on one surface is recognised as self-held on the other; a self-held lock without its credential is refused with `task_locked` and a message naming `TODOING_LOCK_TOKEN` (CLI) and the top-level `lock_token` field (JSON API).
- Locks gate writes only. While locked, task mutations require the owner credential; foreign/no credential → `task_locked`, stale token → `stale_lock`, expired lease → `lock_expired`. Reads are never refused or filtered by a lock: `task.get`, list/search (locked tasks are returned with their fields and ID), history, versions, dependencies, refs and Reviews stay readable; `task.dependency.list` reports each dependency's real status plus `locked: true`. A credential supplied to a read is ignored.
- Expiry does not transfer ownership automatically. Recovery is explicit; fencing blocks former owners.
- Actor identity is process attribution only. Consumer protects credentials and controls which process may act as owner.

## 6. References, Reviews, Git and snapshots

- **External refs:** `task.external-ref.add/list/remove`; typed namespace/value/relation with task or project scope. Active uniqueness applies within scope. Removal deactivates but preserves history; identical retries are no-ops.
- **Reviews:** `task.review.add/list`; append-only, linked to immutable task versions. Review ID is unique per task; identical retry is a no-op, conflicting payload rejected. Each accepted `changes_requested` increments `revision_count` once; `approved` does not. Consumer defines approval policy.
- **Git:** `task.commit.add` stores traceability refs. `task.commit.finalize` resolves a revision to full SHA and records one final marker. Same SHA retry is a no-op; replacement requires reopening the task. A commit is not proof of completion; branch/review/merge policy belongs to consumer.
- **Snapshots:** `store.snapshot` creates a consistent SQLite backup. `store.snapshot.verify` checks project identity, supported schema, SQLite/FK integrity, size and SHA-256; mismatch returns `snapshot_checksum_mismatch`. `store.snapshot.restore` restores a verified same-project snapshot via SQLite Online Backup API; digest mismatch fails before mutation. Create/restore are rejected while any task lock is active. Restore takes an exclusive DB lock, retains a verified pre-restore backup in `.todoing/backups/`, and rolls back from it if verification fails. Restore affects Todoing SQLite only, not Git/OpenSpec/consumer artifacts. Consumer owns destination and retention. Never copy the live DB as a substitute.

## 7. Hooks and cross-system checks

SQLite does not run legacy Markdown completion hooks. No generic lifecycle event delivery, ordering, retry or failure guarantees exist. Consumers must not rely on Todoing hooks; their own configured checks and consistency across Todoing, OpenSpec, Git and other systems remain consumer-owned.

## 8. Consumer decisions

Where relevant, each consumer must define: status mapping; remote actor authentication/trust; secure lock-token custody; task-ID/external-ID relationship; any future event requirements; backup destination/retention/replication. Do not add consumer-specific policy to Todoing core.

## Private data

The entire `.todoing/` directory is private local data and must never be committed or synchronized: DB, config, legacy tasks, migration reports and snapshots. Todoing adds `/.todoing/` to Git ignore and rejects `init/migrate` if any path below it is tracked. Never force-add it; keep backups outside Git repositories.
