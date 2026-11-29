# Recurrence

## Purpose

This capability defines the supported recurring schedule grammar and the stable behavior of generated task and event occurrences.

## ADDED Requirements

### Requirement: Validate a documented recurrence subset

The system MUST support DAILY, WEEKLY with BYDAY, and MONTHLY with BYMONTHDAY rules, plus WEEKDAYS and WEEKEND input aliases. COUNT and UNTIL MUST be mutually exclusive. Unsupported recurrence components MUST be rejected with a stable error; the system MUST NOT claim full RFC 5545 compatibility.

#### Scenario: Expand a weekly rule

- **WHEN** a weekly rule specifies selected weekdays
- **THEN** occurrences are generated on those local weekdays within the requested bounded range

#### Scenario: Skip an invalid monthly day

- **WHEN** a monthly rule specifies a day that does not exist in a month
- **THEN** that month's occurrence is skipped
- **AND** the day is not clamped to the month's final day

#### Scenario: Reject unsupported rule parts

- **WHEN** a client submits an unsupported recurrence component
- **THEN** the system returns a stable recurrence validation error
- **AND** does not silently ignore the component

### Requirement: Present one recurring task with independent occurrences

A recurring task MUST be represented as one logical series in the user-facing interface. The system MUST maintain separate occurrence instances internally, each with its own status and history. Completing, skipping, cancelling or rescheduling one occurrence MUST NOT complete or mutate other occurrences or the recurrence rule unless the series itself is explicitly edited.

#### Scenario: Complete one occurrence

- **WHEN** a user completes today's occurrence of a recurring task
- **THEN** only today's occurrence is completed
- **AND** the recurring task remains active
- **AND** future occurrences remain scheduled

#### Scenario: Inspect occurrence history

- **WHEN** a user opens a recurring task's history
- **THEN** the system can show the status and history of each occurrence independently

#### Scenario: Edit one occurrence

- **WHEN** a user changes the time or attributes of one occurrence
- **THEN** the change is stored as an occurrence override
- **AND** other occurrences and the series rule remain unchanged

### Requirement: Preserve recurrence identity and exceptions

Every occurrence MUST have a stable identity derived from its series and original local recurrence ID. EXDATE MUST suppress an occurrence. A per-occurrence override MUST replace the generated occurrence while preserving its original recurrence ID. An occurrence MUST NOT simultaneously have an EXDATE and an override.

#### Scenario: Exclude an occurrence

- **WHEN** a recurrence exception excludes a generated occurrence
- **THEN** the occurrence is omitted from agenda and alarm planning

#### Scenario: Move an occurrence

- **WHEN** an override moves an occurrence to another date or time
- **THEN** the occurrence is returned at the overridden time
- **AND** retains its original recurrence identity

### Requirement: Expand recurrence in bounded windows

The system MUST expand recurrence only for explicit bounded query/planning windows. Alarm-bearing occurrences MUST be durably materialized before becoming due, and unique constraints MUST prevent duplicate materialization across repeated or concurrent runs.

#### Scenario: Repeat an expansion request

- **WHEN** the same series and time window are expanded more than once
- **THEN** each logical occurrence is returned once
- **AND** no duplicate occurrence or alarm delivery record is created
