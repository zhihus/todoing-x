# Task CLI delta

## ADDED Requirements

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
