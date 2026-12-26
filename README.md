# todoing (Rust)

Rust implementation of [the original Python todoing](https://github.com/bllyanos/todoing), with an explicit migration from Markdown storage to SQLite.

A project without `.todoing/todoing.db` continues to use the legacy Markdown backend. After a successful migration, the SQLite repository becomes authoritative and the human CLI switches to it automatically.

## Install

Requires Rust and Cargo:

```bash
cargo install --git https://github.com/zhihus/todoing-x
```

Verify with `todoing --help` and `todoing version`.

Consumers that pin a version should follow the install, rollback and smoke-check procedure in [the external consumer integration contract](docs/integrations/consumer-contract.md#0-getting-a-verified-build) instead of relying on whatever `todoing` is already on PATH.

## Build

```bash
cargo build --release
cargo test
```

## Version and release provenance

- `todoing --version` prints `todoing <semver> (<short-sha>)`, where the short sha is the Git
  commit captured at build time (`build.rs` runs `git rev-parse --short HEAD`). Builds without
  Git metadata (packaged or source-only) print `todoing <semver>` with no commit part.
- `todoing version` prints exactly the bare semver (for example `2.2.0`) on stdout. This output
  is a stable contract for scripts that compare versions with dotted-numeric parsing; it never
  carries a commit. `todoing version --json` returns the API v1 envelope whose `data` holds both
  `version` and `commit` (`null` when the build commit is unknown).
- Every released version is marked with an annotated Git tag: `v1.1.0`, `v1.2.0`, `v1.3.0`,
  `v2.0.0`-`v2.0.4`, `v2.1.0`, `v2.2.0`. A tag marks the release commit; `v2.2.0` points at the
  commit that also ships this provenance output. To verify a binary, check that the commit
  reported by `todoing --version` is the tagged commit or one of its descendants, for example
  `git merge-base --is-ancestor v2.2.0 <sha>`.

## Initialize a new project

For a new project without legacy task files, initialize the local SQLite store:

```bash
todoing init
todoing init --project-id my-project
todoing init --country-code ES --subdivision-code ES-MD
todoing region set --country-code ES --subdivision-code ES-MD
todoing region status
```

The project ID is generated when omitted. Initialization creates the default `.todoing/config.toml` only when absent, validates and preserves an existing configuration, and refuses to overwrite an existing database. If legacy Markdown task files or `index.json` exist, use the migration workflow instead.

## Migrate an existing project

First validate the source without changing it:

```bash
todoing migrate --project-id my-project --dry-run
```

Then perform the migration:

```bash
todoing migrate --project-id my-project
```

Migration reads Markdown task files directly. It does not rebuild or rewrite `index.json`, and it retains all source Markdown and index files. It preserves task IDs, status/outcome, body, labels, commit references, and creation timestamps. A compatibility `config.toml` is generated only when one does not already exist.

If a custom `config.toml` exists, it is preserved and must define the four legacy statuses with the expected terminal outcome mappings. Invalid data or a configuration conflict aborts before database activation. The migration report records warnings and SHA-256 hashes of source files.

## Task body template

For consistent agent-created tasks, use the [Russian template](docs/task-template.ru.md) or
[English translation](docs/task-template.en.md). The body is Markdown; the template does not
change Todoing's task schema. Creating a task records work but does not authorize execution.

## CLI

Before migration, the existing Markdown commands remain available. After migration, commands operate on SQLite:

```bash
todoing add "Ship the MVP"
todoing add "Write integration tests" -l testing -s in_progress
todoing ls
todoing ls -n 5
todoing ls -s in_progress
todoing ls -l backend
todoing ls -q auth
todoing ls --archived
todoing archive 4
todoing restore 4
todoing see 4
todoing edit 4
todoing status 4 in_progress
todoing label 4 +p0
todoing body 4 "Replace description"
todoing append 4 "Add details"
todoing add "Weekly report" --body-file report.md
todoing body 4 --body-file report.md
cat report.md | todoing append 4 --body-file -
todoing commit 4 HEAD
todoing complete 4
todoing cancel 5 --reason "No longer needed"
todoing reopen 5
todoing depends add 6 4
todoing depends list 6
todoing history 4
todoing version 4
todoing group add --id g-mvp "Ship the MVP" --goal "Core flow works end to end" --done-when "Demo is green"
todoing group ls
todoing group show g-mvp
todoing group member add g-mvp 3 --position 0 --reason "Implements the core flow"
todoing verify
todoing tick
todoing snapshot .todoing/snapshots/manual.db
todoing holidays refresh --year 2027
todoing holidays status
```


Long bodies do not need to travel as command-line strings: `add`, `body`, and `append` accept `--body-file <PATH>`, where `-` reads stdin. The content is read as UTF-8 and used exactly as read, including any trailing newline (the legacy Markdown backend trims surrounding whitespace from bodies when reading them back, as it always has; the SQLite backend stores the content verbatim). A missing file, an unreadable file, or invalid UTF-8 fails with `io_error` (exit 5) and leaves the task unchanged. For `add`, `-b/--body` and `--body-file` are mutually exclusive; for `body` and `append`, exactly one of the positional text or `--body-file` is required. The JSON API is unaffected: it always receives the body as a JSON string.

Statuses are user-configurable in `.todoing/config.toml`; `todoing status --help` derives "New status: ..." from the enabled configured statuses of the current project (the built-in `todo, in_progress, done, cancelled` list remains only as the fallback for legacy projects or unreadable configs). `add` without `-s` uses the first enabled configured status; an unknown or disabled `-s` value is rejected with `invalid_status` (exit 2), and a disallowed transition with `invalid_status_transition` (exit 4); both messages list the configured statuses. A cancellation requires a non-empty `--reason` (or API `reason`) while the policy is enabled — including when `add` targets a cancelled-outcome status directly; the reason is recorded in the task history. The policy lives in the `[policy]` section (`require_cancel_reason = true` by default, `max_cancel_reason_len = 2000`); with `require_cancel_reason = false` the cancellation reason is optional.

Holiday data is downloaded only by the explicit `todoing holidays refresh --year YYYY` command. The implemented holiday commands maintain a local versioned cache; scheduler/runtime operations do not download holiday data and fail closed when required coverage is missing.


Statuses remain `todo`, `in_progress`, `done`, and `cancelled`. Custom status definitions are stored in `.todoing/config.toml`. Holiday data is downloaded only by the explicit `todoing holidays refresh --year YYYY` command. The commands maintain a local versioned cache; scheduler/runtime operations do not download holiday data and fail closed when required coverage is missing.

The scheduler is invoked explicitly with `todoing tick`; the initial design does not require an always-running Todoing daemon. Each tick expands active recurrence series through a rolling 365-day window before alarm planning. A gap above `--recovery-threshold-seconds` (default 600; supported range 1–604800) is treated as downtime and handled through recovery summaries. Delivery is performed by configured command/webhook sinks.

Physical deletion is disabled. The legacy `delete` command remains recognized but always rejects deletion; use `cancel` to record a terminal outcome while retaining task history.

`reindex` is a compatibility no-op that verifies SQLite integrity. `ls --scan` is deprecated in SQLite mode.

## Archive and restore

Archiving is an explicit operation independent of workflow status and completion/cancellation. Archived tasks are hidden from the default list, remain inspectable by ID, and retain their history, versions, dependencies, labels, and Git commit references. They are read-only until restored; no automatic archival or physical deletion is performed.

Use `todoing ls --archived` to inspect the archive, `todoing archive <id>` to archive a task, and `todoing restore <id>` to return it to the active list. Archive and restore respect task-lock ownership; archiving does not release an existing lock.

## Actor identity and locks

Task history and API idempotency use the operating-system principal running the process: effective UID on Unix-like systems and SID on Windows. The identity is namespaced by client type (`cli` or `api`). Caller-supplied actor labels do not select or override this identity. If the OS identity cannot be resolved, the operation fails closed.

Exclusive task locks use leases and fencing generations and gate writes only — reads (including `ls`, `see`, `history`, `version`, and `depends list`) are never blocked or filtered by a lock:

```bash
todoing lock acquire 4
```

The response contains a bearer `lock_token`. Two credential channels are accepted for owner writes: the CLI reads `TODOING_LOCK_TOKEN`; `todoing api` accepts the top-level `lock_token` envelope field or `TODOING_LOCK_TOKEN`, with the envelope field winning (the embedded UI server never reads the environment). Do not pass the token as a command-line argument or commit it to Git. Owner ids are deterministic per OS user, project root, and an optional client session: set `TODOING_SESSION_ID` to give a client its own identity (a different non-empty value yields a different owner id; unset or empty keeps the legacy identity), so two clients on one machine in one repository are distinct lock clients. A lock acquired via the CLI is recognised as self-held by the JSON API and vice versa when both use the same session value. Heartbeat, release, and recovery require the owner ID and fencing generation returned by acquire/recover.

## JSON API

For simple operations — add, ls, see, body, append, status, label, commit, complete, archive, restore, cancel, reopen, depends, history, version, and lock — the plain CLI is the recommended interface; `--json` provides machine-readable output and `--actor` sets the history actor without any envelope construction. Reserve direct `todoing api` use for the operations that have no CLI command (`task.external-ref.*`, `task.review.*`, `task.commit.finalize`, `task.version.approve`, `task.version.compare`) and for orchestrator-managed lock heartbeat, fencing credential, and recovery flows that use the envelope `lock_token` channel (the CLI also exposes `lock acquire/heartbeat/release/recover` for interactive use).

The human CLI accepts `--json` before or after a command. In SQLite mode it returns the versioned API v1 envelope:

```bash
todoing --json ls
todoing see 4 --json
todoing complete 4 --json
```

For direct JSON API v1 access, `todoing api` reads one request from stdin and writes one response to stdout:

```bash
printf '%s\n' '{"api_version":1,"project_id":"my-project","actor_id":"caller-label","operation":"task.list","args":{}}' | todoing api
```

The request and response schemas are in `docs/api/v1/`, and are also embedded in the binary: `todoing api --describe` prints every operation with its required/optional args, error codes, and the response envelope (`--describe --json` prints the structured form). The full operation contract is `docs/api/v1/operations.md`. Mutating API operations require UUIDv4 or UUIDv7 request IDs; read-only operations do not. Successful SQL-backed mutations persist the domain change, operation audit and replayable idempotency response in one SQLite transaction. Snapshot/restore use a durable maintenance journal and staged recovery because filesystem changes cannot participate in a SQLite transaction. Error codes map to stable process exit codes; diagnostics are written to stderr. An unknown operation name is rejected with `invalid_request` and the error lists the known operations.

## External integrations

Todoing is consumer-agnostic. External orchestrators use project-scoped JSON API v1 and own workflow policy, OpenSpec/Git checks, user authentication/authorization, lock-token custody, and backup retention. See [the external consumer integration contract](docs/integrations/consumer-contract.md) for bootstrap, project isolation, locks, status configuration, Git references, and current limitations.

## Snapshots and recovery

`todoing snapshot <path>` uses SQLite's Online Backup API. It refuses to run while any task lock is active, verifies the resulting database, and returns its size and SHA-256 checksum. Existing destinations are not overwritten unless `--overwrite` is supplied. Verify a backup with `todoing snapshot-verify <path>`; restore it with `todoing snapshot-restore <path> --sha256 <digest>`. Restore requires a same-project snapshot with the supported schema version, refuses active task locks, and retains a verified pre-restore safety snapshot. See [Migration and recovery operations](docs/operations/migration-recovery.md) for the operator procedure.

Do not copy the live database file as a substitute for a verified snapshot.

## Git commit references

`todoing commit 4 HEAD` resolves a Git revision to a full commit SHA. Commit references are stored in SQLite and included in task history/version snapshots.

## Legacy hooks

The optional bundled `on-create`, `before-done-git`, and `before-done-openspec` hooks belong to the legacy Markdown workflow. They are not executed by the SQLite backend; project-specific checks should be performed by the orchestrating agent before invoking lifecycle operations. Hook installation never overwrites an existing file.

## Storage

```
.todoing/
  config.toml
  todoing.db
  migration/
    migration-report-*.json
  backups/               # retained safety/maintenance backups
  tasks/                 # retained legacy source after migration
  index.json             # retained legacy source after migration
  hooks/                 # legacy hook launchers
  holidays/              # immutable local holiday datasets and current pointers
```

**Private project data — never commit it.** The entire `.todoing/` directory is local-only and is excluded from Git by Todoing during `init` and `migrate`. It contains the SQLite database, project-specific `config.toml`, legacy task files, migration reports, and snapshots. Do not force-add these files. Keep backups outside the source repository. Todoing refuses initialization or migration if any `.todoing/` path is already tracked.

## Product direction

The target requirements, accepted decisions, preliminary choices, and open architecture questions are documented in:

- [Product definition](PRODUCT.md)
- [Architecture decision register](docs/architecture/decisions.md)

A feature is not considered complete until its corresponding OpenSpec tasks and cross-platform checks are complete.

## Development and publication

Todoing is developed as an independent product. Local development may use multiple branches and local-only supporting files; only reviewed, distilled product changes are published from `main`. See [project boundaries and publication rules](docs/project-boundaries-and-publication.md). Agent entry rules are in [AGENTS.md](AGENTS.md).
