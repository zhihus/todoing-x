# Task CLI delta

## ADDED Requirements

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
