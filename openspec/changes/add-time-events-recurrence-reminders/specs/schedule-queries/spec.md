# Schedule queries

## Purpose

This capability provides bounded calendar and busy-time queries with explicit, non-blocking conflict reporting.

## ADDED Requirements

### Requirement: Query agenda and upcoming alarms

The system MUST provide bounded agenda and next-alarm queries across scheduled tasks and events, including expanded recurrence occurrences. Results MUST be ordered deterministically and include stable entity and occurrence references.

#### Scenario: Query agenda

- **WHEN** a client requests an agenda for a bounded date/time range
- **THEN** the system returns active events and scheduled tasks in that range
- **AND** includes recurring occurrences and applicable overrides once each

#### Scenario: Query next alarms

- **WHEN** a client requests upcoming alarms
- **THEN** the system returns pending deliveries ordered by scheduled time
- **AND** includes recipient-level delivery status

### Requirement: Query busy intervals and overlaps

The system MUST provide busy and overlap queries over active events and tasks explicitly marked as time-blocking. Intervals MUST use half-open semantics. A deadline without a blocking interval MUST NOT be included. Task time-blocking MUST be opt-in and default to false; active calendar events are always busy. All-day date ranges MUST be converted to instants using the entity timezone and the shared DST resolver. Query windows and intervals MUST be compared as UTC instants. Materialized recurrence occurrences and overrides MUST be included once each; a recurrence master MUST NOT be duplicated alongside its occurrences.

#### Scenario: A scheduled task is not busy unless explicitly marked

- **WHEN** a task has a temporal range and `time_blocking=false` or the flag is omitted
- **THEN** it appears in the agenda
- **AND** it does not appear in busy intervals or overlap results

#### Scenario: A blocking task participates in overlap checks

- **WHEN** a task has a complete temporal range and `time_blocking=true`
- **THEN** its interval is included in busy queries
- **AND** overlapping mutations return it as a conflict without rejecting the mutation

#### Scenario: Convert all-day ranges using the entity timezone

- **WHEN** an all-day event or blocking task spans a DST transition
- **THEN** its half-open local-date range is converted using the timezone's actual transition rules
- **AND** the resulting UTC interval may be 23 or 25 hours per local day

#### Scenario: Adjacent intervals do not overlap

- **WHEN** one interval ends exactly when another begins
- **THEN** the two intervals are not reported as overlapping

#### Scenario: Find overlapping items

- **WHEN** a client queries overlap for a proposed interval
- **THEN** the system returns every conflicting active interval with stable entity and occurrence references

### Requirement: Report scheduling conflicts without rejecting by default

Event and blocking-task create/update operations MUST allow overlapping intervals by default. When an overlap exists, the mutation MUST persist and return a warning containing all detected conflicts. Conflict detection/reporting MUST remain modular so its algorithm can be refined later without changing the domain model.

#### Scenario: Allow and report a conflict

- **WHEN** a caller creates or updates an overlapping interval
- **THEN** the item is persisted
- **AND** the response contains a warning and all detected conflicts

#### Scenario: Refine conflict detection later

- **WHEN** the conflict detection algorithm is improved
- **THEN** the revised algorithm can be introduced without changing task/event identity or recurrence semantics
