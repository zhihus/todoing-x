# Task CLI

## Purpose

Describe the user-visible commands and machine-readable output currently provided by the Todoing CLI, including the legacy Markdown backend and the migrated SQLite backend.

## Requirements

### Requirement: Select the project task backend

The CLI MUST use the legacy Markdown backend when the project has no active `.todoing/todoing.db`. After explicit migration activates that database, the CLI MUST use SQLite as the authoritative task store.

#### Scenario: Use an unmigrated project

- **WHEN** a task command is run in a project without `.todoing/todoing.db`
- **THEN** the CLI uses the Markdown task files and JSON index

#### Scenario: Use a migrated project

- **WHEN** a task command is run in a project with an active `.todoing/todoing.db`
- **THEN** the CLI uses SQLite
- **AND** does not treat retained Markdown files or `index.json` as the current task state

### Requirement: Create tasks

The CLI MUST provide an `add` command that creates a task with a title and optional labels, status, and description body.

A title and every supplied label MUST contain a non-whitespace character. In the legacy backend, accepted statuses are `todo`, `in_progress`, `done`, and `cancelled`, case-insensitively, and the default status is `todo`. In the SQLite backend, the initial status MUST be enabled in the project's `.todoing/config.toml`; when `--status` is omitted it defaults to the first enabled status in configuration order. An explicitly supplied status that is missing from or disabled in the configuration MUST be rejected with the stable code `invalid_status`, not `invalid_status_transition`. When the target status maps to the cancelled outcome, `--reason` MUST be supplied under the cancellation policy and the trimmed reason MUST be recorded in the `task.create` history details.

#### Scenario: Create a valid task

- **WHEN** the user creates a task with a valid title and supported optional values
- **THEN** the system assigns a stable identifier and creation timestamp
- **AND** persists the task in the selected backend

#### Scenario: Reject invalid task input

- **WHEN** the title, a supplied label, or the selected status is invalid
- **THEN** the command fails
- **AND** the invalid task is not persisted

#### Scenario: Default to the first enabled status

- **WHEN** the user runs `add` without `--status` in a SQLite project whose first enabled status is not `todo`
- **THEN** the task is created in that first enabled status
- **AND** no status-configuration error is reported

#### Scenario: Reject an unknown or disabled status

- **WHEN** the user supplies `--status` with a status that is missing from or disabled in the configuration
- **THEN** the command fails with exit code 2 and the stable code `invalid_status`
- **AND** no task is created

#### Scenario: Create directly in a cancelled status with a reason

- **WHEN** the user runs `add --status <cancelled-outcome status> --reason "obsolete"`
- **THEN** the task is created with outcome cancelled and the status recorded
- **AND** the trimmed reason appears in the `task.create` history details

#### Scenario: Create directly in a cancelled status without a reason

- **WHEN** the cancellation policy requires a reason and the user omits `--reason`
- **THEN** the command fails with `cancel_reason_required`
- **AND** no task is created

### Requirement: List and filter tasks

The CLI MUST provide an `ls` command that lists tasks in descending task-ID order by default. The `--reverse` option MUST list tasks in ascending task-ID order.

The command MUST support a result limit, status filter, one or more label filters, and a case-insensitive query. Query matching MUST use substring matching for title, body, and labels, and exact matching for status. Multiple label filters MUST use AND semantics.

#### Scenario: Filter by multiple labels

- **WHEN** the user supplies more than one label filter
- **THEN** only tasks containing every requested label are returned
- **AND** label comparison is case-insensitive

#### Scenario: Search task fields

- **WHEN** the user supplies a query
- **THEN** the CLI performs case-insensitive substring matching against title, body, and labels
- **AND** matches status only when the query equals the complete status value

#### Scenario: Limit results

- **WHEN** the user supplies a positive result limit
- **THEN** the sorted and filtered result is truncated to that number of tasks

#### Scenario: Scan legacy task files

- **WHEN** the user runs `todoing ls --scan` before migration
- **THEN** the system rebuilds `.todoing/index.json` from Markdown task files before listing

#### Scenario: Reject scan after migration

- **WHEN** the user runs `todoing ls --scan` after SQLite migration
- **THEN** the command rejects the deprecated option
- **AND** does not read retained Markdown files as current task data

### Requirement: Inspect and edit task content

The CLI MUST provide `see`, `edit`, `body`, `append`, `status`, and `label` commands for existing tasks. Task commands MUST accept a numeric task identifier, optionally prefixed with `#`.

In the legacy backend, `see` displays the Markdown task and `edit` opens its Markdown file in the configured editor. In SQLite mode, `see` renders a Markdown representation and `edit` edits a temporary Markdown representation; validated changes are persisted through the SQLite repository.

#### Scenario: Show a task

- **WHEN** the user runs `todoing see` with an existing task ID
- **THEN** the task is displayed in the supported Markdown representation

#### Scenario: Edit a task

- **WHEN** the user runs `todoing edit` with an existing task ID
- **THEN** the task is opened in the configured editor
- **AND** accepted changes are validated and persisted through the selected backend

#### Scenario: Replace or append task body

- **WHEN** the user runs `todoing body` or `todoing append`
- **THEN** the task body is replaced or appended respectively
- **AND** the updated task is persisted

### Requirement: Manage task lifecycle

The CLI MUST provide `status <ID> <STATUS_ID> [--reason]` as the single base status operation;
`complete`, `cancel`, and `reopen` are synonyms resolving to the first enabled status
with outcome `completed`, `cancelled`, or none. Movement between enabled statuses is free. Reasons
are mandatory for backward moves, outcome-changing moves, and cancelled targets per policy;
refusals use `reason_required` (exit 2) with a hint naming `--reason`. Cancellation needs no
dedicated workflow status.

#### Scenario: Complete a task

- **WHEN** the user completes an active task
- **THEN** the task lands in the first enabled completed-outcome status
- **AND** its outcome becomes `completed`
- **AND** when no enabled status carries that outcome the command fails with
  `target_status_unavailable` and a hint naming the `[[statuses]]` entry to add

#### Scenario: Cancel a task

- **WHEN** the user cancels an active task with a non-empty `--reason`
- **THEN** the task lands in the first enabled cancelled-outcome status
- **AND** its outcome becomes `cancelled`
- **AND** the reason is recorded in the operation history

#### Scenario: Cancel through the legacy backend

- **WHEN** the user cancels a legacy Markdown task with `--reason`
- **THEN** the reason is persisted in the task frontmatter as `cancel_reason`
- **AND** `see <id>` prints `cancel_reason: <reason>`
- **AND** tasks written before the field existed load unchanged

#### Scenario: Cancel without a reason

- **WHEN** the user cancels a task, moves it backward, or reopens a terminal task without `--reason`
  where the reason is mandatory
- **THEN** the operation fails with `reason_required` and a non-zero exit code
- **AND** stderr prints a `Hint:` line naming `--reason`
- **AND** the task outcome is unchanged
- **AND** the rejected attempt is recorded in the operation history

#### Scenario: Reopen a terminal task

- **WHEN** the user reopens a completed or cancelled task with a non-empty `--reason`
- **THEN** its terminal outcome is cleared
- **AND** the task lands in the first enabled status without an outcome, or in the `--status` target
  when one is given and carries no outcome
- **AND** the reason is recorded in the operation history

### Requirement: Prohibit physical task deletion

The supported CLI MUST NOT physically delete task records. The legacy `delete` command remains recognized for compatibility but MUST reject deletion in both backends. Users MUST use cancellation when they need to record that a task is no longer active.

#### Scenario: Request physical deletion

- **WHEN** the user runs `todoing delete`, with or without `--force`
- **THEN** the command fails with a machine-readable error when JSON output is requested
- **AND** the task and its related records remain intact

### Requirement: Archive and restore tasks

The SQLite CLI MUST provide explicit `archive <task-id>` and `restore <task-id>` commands. `ls --archived` MUST list archived tasks; the default list MUST exclude them. Archive state MUST remain independent of workflow status and terminal outcome. Archived tasks MUST remain readable but MUST reject ordinary mutations and new lock acquisition until restored.

#### Scenario: Archive and restore a task

- **WHEN** the user archives a task
- **THEN** it is omitted from the default list and remains visible through `ls --archived`
- **AND** restore returns it to the active list without changing status or outcome

### Requirement: Manage dependencies, history, and versions

The SQLite CLI MUST provide commands to add, remove, and list task dependencies; inspect operation history; and inspect task versions.

#### Scenario: Manage dependencies

- **WHEN** the user invokes `todoing depends add|remove|list`
- **THEN** the requested dependency operation is applied or its current relationships are returned

#### Scenario: Inspect history and versions

- **WHEN** the user invokes `todoing history` or `todoing version <task-id>`
- **THEN** the CLI returns the task's recorded operation history or immutable versions

### Requirement: Manage task locks

The SQLite CLI MUST provide lock acquisition, heartbeat, release, and recovery commands. Raw lock tokens MUST NOT be accepted as command-line arguments; owner operations obtain the token from `TODOING_LOCK_TOKEN`. Locks gate writes only: CLI reads MUST NOT be blocked or filtered by any active lock. Owner IDs MUST be deterministic per OS user and project root across the CLI and the JSON API.

#### Scenario: Acquire a task lock

- **WHEN** the user acquires a task lock
- **THEN** the response provides the owner ID, bearer token, and fencing generation

#### Scenario: Perform an owner operation

- **WHEN** the user performs heartbeat or release with the matching owner ID, fencing generation, and token environment variable
- **THEN** the lock service validates the current lease and ownership before applying the operation

#### Scenario: Write to a self-held lock without the credential

- **WHEN** the user changes a task locked by this same CLI session without `TODOING_LOCK_TOKEN` set
- **THEN** the command fails with `task_locked` and a message stating that this client holds the lock and the credential is missing

### Requirement: Derive status help from the project configuration

When a SQLite store exists, `todoing status --help` MUST derive the `NEW_STATUS` help text from the
enabled status IDs of `.todoing/config.toml` in configuration order. The `complete`, `cancel`, and
`reopen` help texts MUST call each command a synonym of `todoing status` and name its concrete
resolution. The hardcoded built-in list remains only as the fallback for legacy projects without a
SQLite store or with an unreadable configuration.

#### Scenario: Help reflects a custom configuration

- **WHEN** the user runs `todoing status --help` in a SQLite project whose configuration declares
  different enabled status IDs
- **THEN** the help lists those IDs in configuration order
- **AND** the built-in list is not shown

#### Scenario: Synonym help names the resolution

- **WHEN** the user runs `todoing complete --help`, `todoing cancel --help`, or `todoing reopen
  --help`
- **THEN** the help calls the command a synonym of `todoing status`
- **AND** it names the status the synonym resolves to

#### Scenario: Help falls back for a legacy project

- **WHEN** the user runs `todoing status --help` without a SQLite store or with an unreadable
  configuration
- **THEN** the help shows the built-in fallback list

### Requirement: Migrate, verify, and snapshot the store

The CLI MUST provide explicit `migrate`, `verify`, and `snapshot` commands in addition to `config` inspection.

#### Scenario: Preview or perform migration

- **WHEN** the user invokes `todoing migrate --project-id` with or without `--dry-run`
- **THEN** the command returns a migration report
- **AND** a dry run does not activate a database or modify legacy task sources

#### Scenario: Verify the SQLite store

- **WHEN** the user runs `todoing verify`
- **THEN** the store's integrity and foreign-key constraints are checked

#### Scenario: Create a verified snapshot

- **WHEN** the user runs `todoing snapshot` with an output path
- **THEN** a verified SQLite Online Backup snapshot is created
- **AND** its path, size, and SHA-256 checksum are returned

### Requirement: Rebuild or verify the task index

Before migration, `reindex` MUST rebuild the JSON index from Markdown task files. In SQLite mode, `reindex` MUST NOT rewrite legacy files and instead performs an integrity-verification compatibility action.

#### Scenario: Reindex the legacy backend

- **WHEN** the user runs `todoing reindex` before migration
- **THEN** the JSON index is rebuilt from valid Markdown task files

#### Scenario: Reindex the SQLite backend

- **WHEN** the user runs `todoing reindex` after migration
- **THEN** SQLite integrity is verified
- **AND** retained Markdown and index files remain unchanged

### Requirement: Link Git commits

The CLI MUST provide a `commit` command to link a Git revision to a task. The revision MUST be resolved to a full commit SHA before storage.

#### Scenario: Link a revision

- **WHEN** the user supplies a valid Git revision for an existing task
- **THEN** the resolved full SHA is stored with the task

### Requirement: Record actor attribution

SQLite task operations MUST record an actor identity. The CLI MUST accept `--actor` or `TODOING_ACTOR_ID`; when neither is supplied, it uses the documented `cli-user` fallback.

#### Scenario: Attribute a CLI operation

- **WHEN** the user performs a task operation in SQLite mode
- **THEN** the operation history records the resolved actor identity

### Requirement: JSON output and JSON API v1

The CLI MUST support a global `--json` option. Legacy mode retains its legacy JSON representation. SQLite mode MUST return the versioned API v1 success or error envelope. JSON responses MUST be written to stdout and diagnostics to stderr.

The `api` command MUST read one JSON request from stdin and write exactly one JSON response to stdout per process. Requests MUST identify API version, project, actor, operation, and arguments. Unsupported versions and invalid requests MUST return stable error codes and documented process exit codes.

#### Scenario: Request task data as JSON

- **WHEN** the user invokes a supported command with `--json`
- **THEN** the command emits its documented machine-readable representation on stdout

#### Scenario: Process one JSON API request

- **WHEN** a client submits one valid API v1 request to `todoing api`
- **THEN** the process emits exactly one versioned JSON response
- **AND** echoes `request_id` when supplied
- **AND** keeps diagnostics on stderr

### Requirement: Keep legacy hooks scoped to the legacy backend

The optional `on-create` and completion hooks MUST remain available for the legacy Markdown workflow. SQLite mode MUST NOT execute these legacy hooks.

#### Scenario: Run a legacy hook

- **WHEN** a legacy task operation reaches an installed hook
- **THEN** the hook receives the task JSON on stdin and its exit status controls acceptance

#### Scenario: Do not run a legacy hook in SQLite mode

- **WHEN** a task operation is performed after migration
- **THEN** the legacy hook launchers are not invoked automatically

### Requirement: Provide a group command tree

The SQLite CLI MUST provide a two-level `group` command tree with subcommands `add`, `ls`, `show`,
`set`, `member add`, `member mv`, `member rm`, `link add`, `link ls`, and `link rm`. Every
subcommand MUST honour the global `--json` option. Each subcommand MUST describe itself in one
short sentence in `todoing --help` and `todoing group --help`.

#### Scenario: Discover groups from help

- **WHEN** a user or agent runs `todoing --help`
- **THEN** the output lists a `group` command with a one-sentence description
- **AND** `todoing group --help` lists every group subcommand

#### Scenario: Create a group from the CLI

- **WHEN** the user runs `todoing group add --id g-migrations "Title" --goal "..." --done-when "..."
  --json`
- **THEN** the command emits the versioned success envelope with the created group
- **AND** the exit code is zero

#### Scenario: Refuse a duplicate group id

- **WHEN** the user runs `todoing group add --id` with an id that already exists
- **THEN** the command fails with `group_already_exists`
- **AND** the message tells the user to run `todoing group ls` first
- **AND** no group is created

#### Scenario: Reject group commands in the legacy backend

- **WHEN** a project has no SQLite store and the user runs a `group` subcommand
- **THEN** the command fails with a clear message that groups require the SQLite backend
- **AND** no files are created

#### Scenario: Preserve the existing command surface

- **WHEN** the help output is inspected after this change
- **THEN** every command that existed before is still present
- **AND** the global `--json` and `--actor` options are unchanged

### Requirement: Report groups in SQLite JSON output

`todoing ls --json` in SQLite mode MUST report groups alongside tasks. When the store contains at
least one group, the response MUST carry `groups` as a top-level envelope property next to `data`.
When the store contains no groups, the response MUST NOT carry a `groups` property. `data` MUST
remain the task array, and the element shape of that array MUST NOT change apart from the additive
`group_id` field.

#### Scenario: List tasks with groups present

- **WHEN** the store contains at least one group and the user runs `todoing ls --json`
- **THEN** `data` is the task array with the unchanged element shape
- **AND** the envelope carries a top-level `groups` array with each group's goal, completion
  criterion, ordered members with reasons, and link cards

#### Scenario: Report a group before its first member joins

- **WHEN** the store contains an empty group and the user runs `todoing ls --json` without filters
- **THEN** the `groups` block contains that group
- **AND** its state is `empty` and its member list is empty

#### Scenario: Keep the envelope valid for strict consumers

- **WHEN** a consumer validates the response against `docs/api/v1/response.schema.json`
- **THEN** the schema accepts the top-level `groups` property
- **AND** the task array in `data` needs no consumer change

#### Scenario: List tasks with no groups

- **WHEN** the store contains no groups and the user runs `todoing ls --json`
- **THEN** the response contains no `groups` block
- **AND** the task array is reported exactly as before this change

#### Scenario: Filter selects groups without trimming them

- **WHEN** the user runs `todoing ls --json` with a status, label, query, or archive filter
- **THEN** the `groups` block contains only the groups with at least one member matching the filter
- **AND** every reported group carries its complete member list with positions, reasons, and links
- **AND** a group with no matching member is omitted from the response
- **AND** `--limit` and `--reverse` shape `data` only and still report every group without filters

#### Scenario: Keep human ls output unchanged

- **WHEN** the user runs `todoing ls` without `--json`
- **THEN** the output contains only the task list, exactly as before this change
- **AND** groups are visible through `todoing group ls`

#### Scenario: Keep the legacy array response

- **WHEN** a project uses the legacy Markdown backend and the user runs `todoing ls --json`
- **THEN** the response remains the legacy task array
- **AND** no group data is reported

### Requirement: Require a reason flag on membership and link commands

Membership and link commands MUST require `--reason` with a non-empty value. A missing or blank
reason MUST fail before any state change, with the stable code `group_reason_required`.

#### Scenario: Run a membership command without a reason

- **WHEN** the user runs `todoing group member add`, `member mv`, `member rm`, `link add`, or
  `link rm` without `--reason`
- **THEN** the command fails with `group_reason_required`
- **AND** the group is unchanged

#### Scenario: Run a link command with a blank reason

- **WHEN** the user supplies `--reason ""`
- **THEN** the command fails with `group_reason_required`
- **AND** the failure is reported in JSON when `--json` is set

### Requirement: Expose status hints in config output

`todoing config --json` MUST carry `status_hint` in `data`: ordered statuses as
`[{id, label, outcome, enabled}]`, resolved synonym targets (`complete`, `cancel`, `reopen`, each an
id or `null`), and a one-line `next`. Plain `todoing config` prints the same as plain lines after
the TOML. Every status-pipeline failure MUST carry a `hint` in the failure envelope naming the exact
next command, and stderr MUST print `Hint: ...` after `Error: ...`.

#### Scenario: JSON config exposes the status hint

- **WHEN** the user runs `todoing config --json`
- **THEN** `data.status_hint` lists the statuses in declaration order with id, label, outcome, and
  enabled flag
- **AND** `synonyms.complete`, `synonyms.cancel`, and `synonyms.reopen` report the resolved status
  ids or `null`
- **AND** `next` is a one-line guidance for closing, cancelling, and returning a task

#### Scenario: Human config prints the hint lines

- **WHEN** the user runs plain `todoing config`
- **THEN** the TOML is printed followed by the same status-hint information as plain lines

#### Scenario: A refused status move names the next command

- **WHEN** a status command fails with `reason_required`, `target_status_unavailable`,
  `task_terminal`, `task_archived`, or `invalid_status`
- **THEN** the JSON failure envelope's `error` carries a `hint` with the exact next command
- **AND** stderr prints `Hint: ...`

### Requirement: Report return counts on task reads

`todoing see --json` MUST carry `returns` as an integer on the task: the number of successful status
changes whose target is earlier than the source by the current board order, derived from the
operation history at read time. The `--json` success responses of `complete`, `cancel`, `reopen`,
and `status` MUST carry the same `returns` integer on the task in `data`. Plain `todoing see` MUST
print the `returns` frontmatter line only when the count is above zero.

#### Scenario: Read a task that was never returned

- **WHEN** the user runs `see --json` on a task without backward moves
- **THEN** the task object reports `returns` as 0
- **AND** the plain output has no `returns` line

#### Scenario: Read a task after a backward move

- **WHEN** the user moves a task to an earlier board-order status with a reason and then reads it
- **THEN** `see --json` reports `returns` as 1
- **AND** the plain output prints `returns: 1`

#### Scenario: Action commands report the same count

- **WHEN** the user runs `complete`, `cancel`, `reopen`, or `status` with `--json`
- **THEN** the success envelope's task in `data` carries `returns` as an integer
- **AND** the value equals what `see --json` reports for the same task

### Requirement: Report the build commit in version output

The CLI MUST report the Git commit captured at build time as provenance for the running binary.
When the commit is unknown (for example, a packaged build without Git metadata), the CLI MUST
still run and MUST omit the commit rather than fail. The `todoing version` subcommand stdout MUST
remain the bare semver so dotted-numeric consumer parsing keeps working.

#### Scenario: Version flag with a known build commit

- **WHEN** the user runs `todoing --version` on a binary built from a Git checkout
- **THEN** the output starts with `todoing <semver> (` and contains the short build sha
- **AND** the output ends with `)`

#### Scenario: Version flag without Git metadata

- **WHEN** the user runs `todoing --version` on a binary whose build captured no commit
- **THEN** the output is exactly `todoing <semver>` with no parentheses

#### Scenario: Subcommand output stays bare semver

- **WHEN** the user runs `todoing version`
- **THEN** stdout is exactly the bare semver followed by one newline
- **AND** the output contains no commit sha or parentheses

#### Scenario: JSON version reports the commit

- **WHEN** the user runs `todoing version --json`
- **THEN** the success envelope's `data` contains `version` and `commit`
- **AND** `commit` equals the short build sha when known and is null otherwise

### Requirement: Read task bodies from a file or stdin

The `add`, `body`, and `append` commands MUST accept `--body-file <PATH>`, where `-`
reads stdin; the content is read as UTF-8 and used exactly as read, including any
trailing newline. For `add`, `-b/--body` and `--body-file` MUST be mutually exclusive,
and for `body`/`append` exactly one of the positional text or `--body-file` MUST be
supplied. The on-disk format and the JSON API MUST NOT change.

#### Scenario: Store a long body from a file

- **WHEN** the user runs `add`, `body`, or `append` with `--body-file` pointing at a
  multi-line file containing quotes
- **THEN** the task body equals the file content exactly, without truncation or
  normalization

#### Scenario: Read the body from stdin

- **WHEN** the user pipes content into `add`, `body`, or `append` with `--body-file -`
- **THEN** the piped content is used as the body exactly as read

#### Scenario: Reject conflicting or missing body sources

- **WHEN** the user supplies both a positional text and `--body-file`, both `-b/--body`
  and `--body-file`, or neither for `body`/`append`
- **THEN** the command fails with exit code 2 and the stable code `invalid_request`
- **AND** no task is created or modified

#### Scenario: Reject an unreadable or invalid body file

- **WHEN** the `--body-file` path does not exist, cannot be read, or is not valid UTF-8
- **THEN** the command fails with exit code 5 and the stable code `io_error`
- **AND** the task is unchanged

#### Scenario: Keep positional body text working

- **WHEN** the user runs `body <ID> <TEXT>` or `append <ID> <TEXT>` as before
- **THEN** the body is replaced or appended exactly as it was before this requirement

### Requirement: Point the api help at API discovery

The `todoing api` help MUST mention the `--describe` option and MUST point at
`docs/api/v1/operations.md` as the operation contract.

#### Scenario: Discover the interface from help

- **WHEN** the user runs `todoing api --help`
- **THEN** the output mentions `--describe`
- **AND** the output references `docs/api/v1/operations.md`

### Requirement: Document lock recovery in the lock help

`todoing lock --help` MUST state that acquisition never takes over a live lock and MUST name
`lock recover` as the command that takes the lock over once its lease plus the recovery grace
period has elapsed.

#### Scenario: Lock help documents the recovery path

- **WHEN** the user runs `todoing lock --help`
- **THEN** the help states that acquisition never takes over a live lock
- **AND** the help names `lock recover` as the takeover command after the lease plus the
  recovery grace period has elapsed

### Requirement: Show group and dependencies in text output

The text card of `todoing see` MUST show the task's group id and its dependencies when they exist.
`todoing ls` MUST show the group id of every grouped task. The `--json` forms MUST keep their keys.

#### Scenario: Inspect a grouped task with dependencies

- **WHEN** the user runs `todoing see <id>` for a task in a group with one dependency
- **THEN** the card shows a line with the group id and a line listing the dependency

#### Scenario: Inspect an ungrouped task

- **WHEN** the user runs `todoing see <id>` for a task without a group and without dependencies
- **THEN** the card shows neither line

#### Scenario: List tasks of a group

- **WHEN** the user runs `todoing ls` in a store where some tasks belong to a group
- **THEN** every grouped task shows its group id
- **AND** ungrouped tasks are listed as before

### Requirement: Report dependency state in depends list

`todoing depends list <id>` MUST report, for each dependency, its task id, status, outcome, and
whether it is satisfied. `--json` MUST keep `data` as the array of dependency task ids and MUST add
the detailed objects under a new envelope key.

#### Scenario: List dependencies as JSON

- **WHEN** the user runs `todoing depends list <id> --json`
- **THEN** `data` is the unchanged array of task ids
- **AND** a new envelope key holds one object per dependency with `task_id`, `status_id`, `outcome`,
  and `satisfied`

#### Scenario: List dependencies as text

- **WHEN** the user runs `todoing depends list <id>`
- **THEN** each line shows the dependency task id, its status, its outcome, and a done mark when the
  dependency is satisfied

### Requirement: Provide group command aliases matching API names

The CLI MUST accept `todoing group member move` as an alias of `todoing group member mv` and
`todoing group update` as an alias of `todoing group set`. The existing names MUST keep working.

#### Scenario: Use the long alias

- **WHEN** the user runs `todoing group member move` or `todoing group update`
- **THEN** the command behaves exactly as `member mv` or `set`

#### Scenario: Use the short name

- **WHEN** the user runs `todoing group member mv` or `todoing group set`
- **THEN** the command behaves as before

### Requirement: Mark the group reason flag as required and give an example

The help of `group member add`, `member mv`, `member rm`, `link add`, `link rm`, and `group set`
MUST mark `--reason` as required and MUST show one example that includes `--reason`.

#### Scenario: Read the help of a reason-taking command

- **WHEN** the user runs `todoing group member mv --help`
- **THEN** `--reason` is marked required
- **AND** an example line contains `--reason`

### Requirement: State in the group help that no lock is needed

`todoing group --help` MUST state that changing the order and membership of a group does not require
a task lock.

#### Scenario: Read the group help

- **WHEN** the user runs `todoing group --help`
- **THEN** the output says that reordering a group needs no lock

### Requirement: Document lock release and the acquire argument

`todoing lock release --help` MUST show an example that sets `TODOING_LOCK_TOKEN`; `todoing lock
acquire --help` MUST describe the `<ID>` argument.

#### Scenario: Read the lock help

- **WHEN** the user runs `todoing lock release --help`
- **THEN** an example contains `TODOING_LOCK_TOKEN`

#### Scenario: Read the acquire argument

- **WHEN** the user runs `todoing lock acquire --help`
- **THEN** the `<ID>` argument has a non-empty description

### Requirement: Print history events as text

`todoing history <id>` without `--json` MUST print the recorded events, not only their count.

#### Scenario: Read history as text

- **WHEN** the user runs `todoing history <id>` for a task with two events
- **THEN** two event lines are printed, each with its operation, actor, and time
