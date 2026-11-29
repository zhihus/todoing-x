# Task scheduling

## Purpose

This capability adds optional scheduling to tasks while preserving the existing task lifecycle, versioning and history contracts.

## ADDED Requirements

### Requirement: Store temporal task attributes

The system MUST support optional planned start, due deadline, planned end, all-day flag, timezone identifier and time-blocking flag on a task. A deadline alone MUST NOT reserve calendar time. Existing tasks without temporal attributes MUST remain valid and retain their existing identifiers, versions and history.

#### Scenario: Create an unscheduled task

- **WHEN** a client creates a task without temporal attributes
- **THEN** the task is stored as an ordinary task
- **AND** it does not contribute to busy intervals

#### Scenario: Store a planned task interval

- **WHEN** a client supplies valid start and end values
- **THEN** the task stores the interval and its IANA timezone
- **AND** contributes to busy queries only when configured to block time

#### Scenario: Reject an invalid interval

- **WHEN** both start and end are supplied and end is not later than start
- **THEN** the mutation is rejected with a stable validation error
- **AND** no task version or history mutation is committed

### Requirement: Model recurring tasks as series and occurrences

The system MUST represent a recurring task as a series definition with stable occurrence identities and independently persisted occurrence lifecycle state. Completing, cancelling, reopening or editing one occurrence MUST NOT silently change other occurrences or the recurrence rule.

#### Scenario: Complete one occurrence

- **WHEN** a user completes the occurrence for the current date
- **THEN** only that occurrence receives the completed outcome and history entry
- **AND** future occurrences remain independently active

#### Scenario: Skip a cancelled occurrence

- **WHEN** a user cancels one occurrence
- **THEN** that occurrence is marked cancelled
- **AND** the series rule and other occurrences remain unchanged

#### Scenario: Edit one occurrence

- **WHEN** a user edits one generated occurrence
- **THEN** the system stores an override keyed by its original recurrence identity
- **AND** moving the occurrence does not change that identity

### Requirement: Preserve task history and version semantics

Temporal task mutations MUST participate in the existing atomic task mutation, version and append-only history contract. Each persisted occurrence MUST expose its series identity and occurrence identity.

#### Scenario: Update temporal attributes

- **WHEN** a task owner changes its schedule
- **THEN** the new task version includes the temporal attributes
- **AND** the operation history records the change atomically
