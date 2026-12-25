# Task CLI delta

## MODIFIED Requirements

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

## ADDED Requirements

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
operation history at read time. Plain `todoing see` MUST print the `returns` frontmatter line only
when the count is above zero.

#### Scenario: Read a task that was never returned

- **WHEN** the user runs `see --json` on a task without backward moves
- **THEN** the task object reports `returns` as 0
- **AND** the plain output has no `returns` line

#### Scenario: Read a task after a backward move

- **WHEN** the user moves a task to an earlier board-order status with a reason and then reads it
- **THEN** `see --json` reports `returns` as 1
- **AND** the plain output prints `returns: 1`