# Task history and versions delta

## MODIFIED Requirements

### Requirement: Append-only operation history

The system MUST maintain append-only operation history for task operations. Each event MUST identify
actor, timestamp, operation, outcome, and details. Every successful status change MUST record the
from-status, to-status, reason when given, actor, and timestamp; the `complete`, `cancel`, and
`reopen` synonyms MUST write the event as `task.status.set`. Existing events MUST NOT be edited or
deleted; corrections MUST be later events.

#### Scenario: Record a successful task operation

- **WHEN** a task operation is successfully committed
- **THEN** history contains an event describing the actor, timestamp, operation, and successful
  outcome

#### Scenario: Record a status change

- **WHEN** a task's status changes successfully through any entry point
- **THEN** the event records the from-status, the to-status, the reason when given, the actor, and
  the timestamp
- **AND** a synonym entry point records the event under `task.status.set`

#### Scenario: Record a rejected task operation

- **WHEN** a task operation reaches the operation layer and is rejected by a business or concurrency
  rule
- **THEN** history records the attempted operation and rejection outcome
- **AND** no successful task version is created
- **AND** committed task state remains unchanged

#### Scenario: Record an accepted no-op

- **WHEN** a valid task operation is accepted but does not change task state
- **THEN** history records a successful no-op event
- **AND** no new task version is created

## ADDED Requirements

### Requirement: Derive return counts from operation history

Task reads MUST derive `returns` — the number of successful status changes whose target status is
earlier than the source status by the current board order — from the append-only history at read
time. The derivation MUST NOT introduce a stored column and MUST NOT backfill old rows. History
events that do not carry recoverable from- and to-statuses, including rows written by legacy
operation names, MUST be skipped without error.

#### Scenario: Count a backward move

- **WHEN** a task is moved to an earlier board-order status with a reason and then read
- **THEN** the derived `returns` counts that change

#### Scenario: Skip legacy events

- **WHEN** a task's history contains events without from/to statuses or written under legacy
  operation names
- **THEN** the derivation skips them without failing
- **AND** the remaining interpretable events are counted

#### Scenario: Tolerate contradictory rows

- **WHEN** a store contains a task whose status is non-terminal while its outcome is terminal
- **THEN** the task opens, lists, and reads without failing
- **AND** `returns` derivation completes normally