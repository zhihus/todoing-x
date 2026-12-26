---
name: todoing
description: Use the Todoing CLI for local project-scoped task management. Todoing stores task state, history, versions, dependencies, and locks in a SQLite database; use its CLI or JSON API rather than editing store files directly.
---

# todoing

Todoing is a local-first Rust task manager. Each project has its own SQLite store under .todoing/todoing.db. The CLI is the primary human/agent interface; JSON API v1 is the stable machine interface.

## Initialize or migrate a project

For a new project with no legacy task data:

```bash
todoing init
todoing init --project-id my-project
```

The project ID is generated when omitted. When called by Manifest, use the stable project ID supplied by Manifest.

For a project that already has legacy Markdown tasks, validate and migrate them instead of initializing an empty store:

```bash
todoing migrate --project-id my-project --dry-run
todoing migrate --project-id my-project
```

Migration preserves legacy source files and imports task IDs, content, statuses/outcomes, labels, commit references, and creation timestamps. Do not run init when .todoing/tasks/*.md or .todoing/index.json contains legacy task data; init deliberately refuses this case.

## Store and configuration

- .todoing/todoing.db is the source of truth for task state, versions, history, dependencies, and locks.
- .todoing/config.toml contains user-controlled status definitions, transitions, and lock settings.
- Existing config.toml is validated and preserved by init; it is not silently replaced.
- Status IDs and transitions are project-configurable. Inspect the project configuration rather than assuming a fixed workflow.
- Physical task deletion is not supported. Use cancel for a terminal outcome or archive to hide a task from the active list. Archive and completion are separate concepts. Cancellation requires a non-empty `--reason` while `[policy] require_cancel_reason` in `.todoing/config.toml` is enabled (the default); with the policy disabled, cancellation succeeds without a reason.
- `todoing config --json` carries `status_hint` in `data`: the declared statuses in board order (id, label, outcome, enabled — disabled included), the synonym resolutions (`complete`, `cancel`, `reopen` each mapped to a status id or `null`), and a `next` line naming the exact commands that close, cancel, and return a task. Plain `todoing config` prints the same information as lines after the TOML. `store.info` reports the identical `status_hint` in its config.
- Every task object in `todoing see --json` (and API `task.get`/`task.list`) carries `returns`: how many times the task moved backward, 0 included. Plain `todoing see` prints a `returns: N` line only when N is positive.
- The text `todoing see` card also carries `group: <id>` and a `depends:` list of task ids, each printed only when the task has a group or dependencies. `todoing ls` appends a `[group:<id>]` marker to the line of every grouped task; ungrouped tasks print as before.
- Archived tasks retain history and relationships and can be restored.

## Common commands

### Create and inspect

When creating a task, use the five-section body template in
`docs/task-template.ru.md` (authoritative Russian edition) or its English translation.
The task title must describe one outcome. Creating a task is not approval to execute it:
keep it in the project's configured intake state and follow the project's approval policy.

```bash
todoing add "Set up CI pipeline"
todoing add "Fix API bug" -s in_progress -l bug -b "Reproduce the failure."
todoing ls
todoing ls -n 10
todoing ls -s in_progress
todoing ls -l backend
todoing ls -q "connection timeout"
todoing see 3
```

### Update task content and metadata

```bash
todoing body 3 "Replace the description."
todoing append 3 "Record the next progress update."
todoing status 3 in_progress
todoing label 3 +bug
todoing commit 3 HEAD
```

Commit references are resolved to full Git commit SHAs and stored as traceability metadata. A commit link is not proof that a task is complete.

### Completion, cancellation, and archive

```bash
todoing complete 3
todoing cancel 4 --reason "No longer needed"
todoing reopen 4 --reason "Needed again"
todoing archive 5
todoing ls --archived
todoing restore 5
```

Completion/cancellation outcomes are distinct from workflow status. `todoing complete`, `todoing cancel`, and `todoing reopen` are synonyms of `todoing status <ID> <STATUS_ID> [--reason]` — the single base operation `task.status.set` — and their history is recorded under that base name. Movement between enabled statuses is free; the `[[transitions]]` config is deprecated and gates nothing. One reason rule: a backward move and a move that clears or changes a terminal outcome always require a non-empty `--reason`; a cancelled-outcome target requires it while `[policy] require_cancel_reason` is enabled (the default). A missing mandatory reason is rejected with `reason_required` (exit 2). A synonym whose target status does not exist among the enabled statuses is rejected with `target_status_unavailable` (exit 2); the message and hint name the `[[statuses]]` entry to add. The cancel policy is configurable in `.todoing/config.toml` under `[policy]`. `add` without `-s` uses the first enabled configured status; `add -s <cancelled status>` requires `--reason` under the same policy and records it in history. Archiving does not change status or outcome. Physical deletion is rejected.

### Dependencies, history, and versions

```bash
todoing depends add 6 4
todoing depends list 6
todoing history 3
todoing version 3
```

Dependencies are project-local. Todoing rejects self-dependencies and dependency cycles. `todoing depends list <ID>` prints one line per dependency — status icon, `(#id)`, status, and outcome (e.g. `✓ (#2) status:done outcome:completed`). `depends list --json` keeps `data` as the array of task ids and adds a `details` array in the envelope beside `data` — one object per dependency, in the order of `data`: `task_id`, `status_id`, `outcome`, `satisfied` (true only when the outcome is `completed`; a cancelled dependency is terminal but never satisfied), plus the repository's `archived` and `locked`. A task without dependencies prints the bare `Task #<id> dependencies:` line as before and reports `data: []`, `details: []`. `todoing history <ID>` in text form lists the recorded events — one line per event with time, actor, operation, the `✓`/`×` outcome mark, and the reason when the event carries one — followed by the `Task #<id>: N history events` summary; `--json` keeps returning the event list unchanged. Successful task saves create immutable versions and append-only operation history.

### Exclusive locks

```bash
todoing lock acquire 3
```

The result includes an owner ID, secret lock token, and fencing generation. Keep the token secret and set TODOING_LOCK_TOKEN for owner operations; never put it in command-line arguments, task content, or Git. Heartbeat, release, and recovery require the owner ID and fencing generation. Locks gate writes only: writes to a locked task require the current owner's credential, while reads are never refused or filtered and list/search returns locked tasks with their fields.

### Groups

```bash
todoing group add --id g-mvp "Ship the MVP" --goal "Core flow works end to end" --done-when "Demo is green"
todoing group ls
todoing group show g-mvp
todoing group set g-mvp --goal "Core flow works end to end" --reason "Narrowed the scope"
todoing group member add g-mvp 3 --position 0 --reason "Implements the core flow"
todoing group member mv g-mvp 3 --position 1 --reason "Runs after task 2"
todoing group member mv g-mvp 3 --to-group g-next --reason "Next goal needs it"
todoing group member rm g-mvp 3 --reason "Moved to its own group"
todoing group link add g-mvp --kind specification --path docs/core-flow.md --answers "What counts as the core flow" --open-when "Design changes" --reason "Reference spec"
todoing group link ls g-mvp
todoing group link rm g-mvp l-0a1b2c3d4e5f6071 --reason "Superseded"
```

A group bundles tasks under one goal with ordering, links, and a derived state. `group update` and `group member move` are aliases of `group set` and `group member mv` — the long names match the API operations `group.update` and `group.member.move`. Membership and link changes always require a non-empty reason; `group.create` does not. None of them is gated by a task lock: reordering, membership, and link changes succeed while a member task is locked. Every group refusal prints a `Hint:` line (and `error.hint` in `--json` / the JSON API) that can be run as printed: it repeats the failed command with `--reason`, names the move/remove pair when a task already belongs to another group, or points at `todoing group ls` / `group show` / `group link ls`. A task belongs to at most one group; `member mv <group> <task> --to-group <other> --reason "..."` moves it to another group in one command (the target follows the `member add` rules, and naming the current group is an ordinary position move), and at most two links per group may be `--required`; promote an existing link with `--link-id <id> --required` rather than adding a second card. `todoing ls --json` reports a top-level `groups` array beside `data` — every group when no filter is applied (an empty goal must stay visible), otherwise only groups with at least one matching member; a selected group always carries its full member list. Group state words describe membership, not success: `empty`, `pending`, `in_progress`, `partial` means closed with a cancelled member, `stalled` means all remaining work is archived, and `done` means every member is completed.

CLI `--json` shapes differ by surface: `todoing group ls --json` puts the group array in `data`; `group add`, `group show`, `group set`, `member mv`, `member rm`, `link add`, and `link rm` put one group object in `data` — except `member mv --to-group <other>`, which puts the target group object in `data` plus a `source_group` object; `group member add` puts `{"group": ..., "no_op": bool}`; `group link ls` puts the link array in `data`. The JSON API wraps instead: `group.list` returns `{"groups": [...]}`, `group.get` and group mutations return `{"group": {...}}` (a `group.member.move` transfer adds `source_group` beside it), `task.list` returns `{"tasks": [...], "groups": [...]}`, and `todoing ls --json` keeps `data` as the task array with `groups` in the envelope; `todoing depends list --json` keeps `data` as the dependency id array with `details` in the envelope.

## JSON interface

For simple operations the plain CLI is the recommended surface — `todoing --json` (or `--json` after the command) gives machine-readable output and `--actor` sets the history actor. Use `todoing api` only for the operations that have no CLI command (`task.external-ref.*`, `task.review.*`, `task.commit.finalize`, `task.version.approve`, `task.version.compare`) and for programmatic lock heartbeat/fencing/recovery flows that use the envelope `lock_token` channel (the CLI's `lock acquire/heartbeat/release/recover` cover interactive use, with the token via TODOING_LOCK_TOKEN).

Use --json for machine-readable CLI output. API v1 processes one JSON request per invocation:

```bash
todoing --json ls
printf '%s\n' '{"api_version":1,"project_id":"my-project","actor_id":"agent","operation":"task.list","args":{}}' | todoing api
```

Every API request includes api_version, project_id, actor_id, operation, and args. request_id is optional and echoed unchanged. The supplied project_id must match the store metadata. A request that says `method` instead of `operation` is rejected with a hint naming `operation`.

Manifest initializes a project store with the stable ID it owns:

```json
{"api_version":1,"project_id":"my-project","actor_id":"manifest","operation":"store.init","args":{}}
```

Todoing validates and preserves project configuration, creates the store without overwriting an existing database, and returns the initialized project ID and schema version. A repeated initialization returns store_already_initialized.

## Completion policy and hooks

Todoing core does not enforce Manifest or OpenSpec workflow policy. The SQLite backend does not execute the legacy Markdown completion hooks. Manifest is responsible for orchestration, OpenSpec checks, Git policy, user approval, and cross-component consistency.

The bundled hooks commands and scripts belong to the legacy Markdown workflow. Do not rely on them as SQLite task-completion gates.

## Agent operating rules

- Run commands from the project root so Todoing resolves the correct project-local store.
- Use the CLI or JSON API; do not edit SQLite files directly.
- Prefer the plain CLI (with `--json`/`--actor`) for simple operations; reach for `todoing api` only for the operations without a CLI command and for orchestrator-managed lock heartbeat/fencing/recovery.
- Inspect the configured statuses before changing task status; `todoing config` (or `status_hint` in `todoing config --json`) says which command closes, cancels, and reopens a task in this project.
- On any status-pipeline failure, follow the hint: the CLI prints `Hint: ...` on stderr after `Error: ...`, and the JSON error carries the same text in `error.hint`. It names the exact next command or field — run it instead of guessing.
- Use a lock for the full duration of an agent work session when exclusive ownership is required.
- Record meaningful progress in the task body using append.
- Do not mark a task complete until the work and the consuming workflow's checks are complete.
- Use verify to check store integrity and snapshot to create a verified SQLite backup.
- Use todoing migrate for legacy Markdown projects; do not use init to replace existing task data.
- Never read a group's `partial` or `stalled` state as success: only `done` (every member completed) means the group finished; pass a non-empty reason on every group mutation.
- Read a group's link cards (`todoing group link ls <id>`) before opening their targets: `answers` and `open-when` say what the document covers and when it matters, so load the whole file only when the card says it is needed.

## Self-dogfooding

When working in the todoing-x repository, inspect the project's tasks with todoing ls before starting work.
