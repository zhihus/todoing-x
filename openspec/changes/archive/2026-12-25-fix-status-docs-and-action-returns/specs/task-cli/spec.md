# Task CLI delta

## MODIFIED Requirements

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