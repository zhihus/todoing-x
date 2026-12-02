# todoing (Rust)

Rust implementation of [the original Python todoing](https://github.com/bllyanos/todoing), with an explicit migration from Markdown storage to SQLite.

A project without `.todoing/todoing.db` continues to use the legacy Markdown backend. After a successful migration, the SQLite repository becomes authoritative and the human CLI switches to it automatically.

## Install

Requires Rust and Cargo:

```bash
cargo install --git https://github.com/zhihus/todoing-x
```

Verify with `todoing --help` and `todoing version`.

## Build

```bash
cargo build --release
cargo test
```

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
todoing commit 4 HEAD
todoing complete 4
todoing cancel 5 --reason "No longer needed"
todoing reopen 5
todoing depends add 6 4
todoing depends list 6
todoing history 4
todoing version 4
todoing verify
todoing tick
todoing snapshot .todoing/snapshots/manual.db
todoing holidays refresh --year 2027
todoing holidays status
```

Statuses remain `todo`, `in_progress`, `done`, and `cancelled`. Custom status definitions are stored in `.todoing/config.toml`. Holiday data is downloaded only by the explicit `todoing holidays refresh --year YYYY` command. The commands maintain a local versioned cache; scheduler/runtime operations do not download holiday data and fail closed when required coverage is missing.

The scheduler is invoked explicitly with `todoing tick`; the initial design does not require an always-running Todoing daemon. Each tick expands active recurrence series through a rolling 365-day window before alarm planning. A gap above `--recovery-threshold-seconds` (default 600; supported range 1–604800) is treated as downtime and handled through recovery summaries. Delivery is performed by configured command/webhook sinks.

User-facing acknowledgement, completion, snooze and skip actions for delivered reminders, with immutable action history, are not yet implemented. Do not treat delivery attempt history as a substitute for a user's acknowledgement.

Physical deletion is disabled. The legacy `delete` command remains recognized but always rejects deletion; use `cancel` to record a terminal outcome while retaining task history.

`reindex` is a compatibility no-op that verifies SQLite integrity. `ls --scan` is deprecated in SQLite mode.

## Archive and restore

Archiving is an explicit operation independent of workflow status and completion/cancellation. Archived tasks are hidden from the default list, remain inspectable by ID, and retain their history, versions, dependencies, labels, and Git commit references. They are read-only until restored; no automatic archival or physical deletion is performed.

Use `todoing ls --archived` to inspect the archive, `todoing archive <id>` to archive a task, and `todoing restore <id>` to return it to the active list. Archive and restore respect task-lock ownership; archiving does not release an existing lock.

## Actor identity and locks

Task history and API idempotency use the operating-system principal running the process: effective UID on Unix-like systems and SID on Windows. The identity is namespaced by client type (`cli` or `api`). Caller-supplied actor labels do not select or override this identity. If the OS identity cannot be resolved, the operation fails closed.

Exclusive task locks use leases and fencing generations:

```bash
todoing lock acquire 4
```

The response contains a bearer `lock_token`. Store it in `TODOING_LOCK_TOKEN` for owner operations; do not pass it as a command-line argument or commit it to Git. Heartbeat, release, and recovery require the owner ID and fencing generation returned by acquire/recover.

## JSON API

The human CLI accepts `--json` before or after a command. In SQLite mode it returns the versioned API v1 envelope:

```bash
todoing --json ls
todoing see 4 --json
todoing complete 4 --json
```

For direct JSON API v1 access, `todoing api` reads one request from stdin and writes one response to stdout:

```bash
printf '%s\\n' '{"api_version":1,"project_id":"my-project","actor_id":"caller-label","operation":"task.list","args":{}}' | todoing api
```

The request and response schemas are in `docs/api/v1/`. Mutating API operations require UUIDv4 or UUIDv7 request IDs; read-only operations do not. Successful SQL-backed mutations persist the domain change, operation audit and replayable idempotency response in one SQLite transaction. Snapshot/restore use a durable maintenance journal and staged recovery because filesystem changes cannot participate in a SQLite transaction. Error codes map to stable process exit codes; diagnostics are written to stderr.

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
