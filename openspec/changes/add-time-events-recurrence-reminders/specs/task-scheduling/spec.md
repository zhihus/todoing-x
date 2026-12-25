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

#### Scenario: Skip one occurrence

- **WHEN** a user skips one occurrence
- **THEN** only that occurrence is marked skipped and retained in history
- **AND** the series rule and other occurrences remain unchanged

#### Scenario: Complete an occurrence early

- **WHEN** a user completes an occurrence before its scheduled date
- **THEN** only that occurrence is completed
- **AND** the next occurrence remains independently scheduled

#### Scenario: Automatically mark a missed occurrence as skipped

- **WHEN** an occurrence's scheduled deadline passes without completion
- **THEN** the occurrence is automatically marked skipped
- **AND** the skipped outcome is retained in occurrence history
- **AND** the next occurrence remains on its original scheduled date
- **AND** the series is not shifted or backfilled

#### Scenario: Expire a date-only occurrence

- **WHEN** an occurrence has a due date but no due time
- **AND** the end of that local date passes in the project timezone without completion
- **THEN** the occurrence is automatically marked skipped
- **AND** the skipped outcome is retained in occurrence history
- **AND** the next occurrence remains on its original scheduled date

#### Scenario: Edit one occurrence

- **WHEN** a user edits one generated occurrence
- **THEN** the system stores an override keyed by its original recurrence identity
- **AND** moving the occurrence does not change that identity

### Requirement: Support recurring series edit scopes and pause lifecycle

The system MUST let a client edit one occurrence, the selected occurrence and all subsequent occurrences, or the whole series. Editing the series MUST update future occurrences while preserving completed occurrence history and all already materialized future occurrences, overrides and planned deliveries. A series MUST support pause, resume and finish actions. While paused, no new occurrences or alarms are generated. Resume MUST continue from the original calendar rule without backfilling missed occurrences. Finishing a series MUST stop future generation and retain all already materialized occurrences, overrides, deliveries and history. Physical deletion is not an available operation; finishing MUST NOT delete stored records.

#### Scenario: Pause and resume a series

- **WHEN** a client pauses a recurring task series
- **THEN** no new occurrences or alarms are generated while paused
- **AND** when resumed, recurrence continues from the original calendar rule without creating past missed occurrences

#### Scenario: Finish a series

- **WHEN** a user chooses to finish a recurring series
- **THEN** the series is marked finished
- **AND** no new occurrences or alarms are generated
- **AND** all already materialized occurrences, overrides, planned deliveries and completed/skipped history are retained

#### Scenario: Edit the whole series

- **WHEN** a client edits the whole series
- **THEN** the recurrence rule and future occurrences are recalculated
- **AND** completed occurrence history remains unchanged

### Requirement: Preserve task history and version semantics

Temporal task mutations MUST participate in the existing atomic task mutation, version and append-only history contract. Each persisted occurrence MUST expose its series identity and occurrence identity.

#### Scenario: Update temporal attributes

- **WHEN** a task owner changes its schedule
- **THEN** the new task version includes the temporal attributes
- **AND** the operation history records the change atomically


### Requirement: Correct a skipped occurrence

The system MUST allow a skipped occurrence to be reopened only to the `in_progress` status before it can be completed. Reopening means that the user is resuming work. A direct transition from skipped to completed MUST NOT be allowed. The original skip and subsequent reopening and completion MUST remain separately recorded in append-only history.

#### Scenario: Complete a previously skipped occurrence

- **WHEN** a user wants to complete a previously skipped occurrence
- **THEN** the user must first explicitly reopen it to `in_progress`
- **AND** the occurrence cannot transition directly from skipped to completed
- **WHEN** the reopened occurrence is later marked completed
- **THEN** its current status becomes completed
- **AND** the original skip record and reopening event remain in history
- **AND** a completion record is appended
- **AND** no other occurrence or the recurrence rule is changed


### Requirement: Resolve series changes deterministically or request user input

A series edit MUST be applied according to its selected scope and the approved boundary rule. Completed history MUST remain unchanged. The system MUST NOT invent a default for a case not covered by the rules. If the treatment of an affected occurrence cannot be derived uniquely, the machine interface MUST return `needs_input` with the relevant occurrence(s), scope, boundary and available choices; the edit MUST have no side effects until the user responds.

#### Scenario: Series edit has a defined result

- **WHEN** a client edits a series and the selected scope and boundary rules uniquely determine the affected future occurrences
- **THEN** Todoing applies the edit to exactly those occurrences
- **AND** preserves completed history and unaffected occurrences

#### Scenario: Series edit has no defined result

- **WHEN** an edit affects materialized or incomplete occurrences whose treatment is not uniquely specified
- **THEN** Todoing returns `needs_input`
- **AND** makes no changes to the recurrence rule or occurrence records
