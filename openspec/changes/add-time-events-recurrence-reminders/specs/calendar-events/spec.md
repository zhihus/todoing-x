# Calendar events

## Purpose

This capability provides calendar commitments as first-class records, separate from tasks, for agenda and busy-time calculations.

## ADDED Requirements

### Requirement: Manage first-class calendar events

The system MUST provide event records distinct from tasks. An event MUST have a stable identifier, title, start, end, timezone and lifecycle state. Events MUST NOT be represented as tasks with special statuses.

#### Scenario: Create a timed event

- **WHEN** a client creates an event with a valid start and end
- **THEN** the system persists a distinct event record
- **AND** the event contributes to busy intervals while active

#### Scenario: Reject an invalid event interval

- **WHEN** an event end is not later than its start
- **THEN** the system rejects the mutation
- **AND** does not create an event

#### Scenario: Cancel an event

- **WHEN** a user cancels an event
- **THEN** the event remains stored with a cancelled state and audit history
- **AND** it no longer contributes to busy intervals

### Requirement: Support all-day events

All-day events MUST use local calendar dates in the event timezone and an exclusive end date. They MUST NOT be stored as arbitrary UTC-midnight timestamps.

#### Scenario: Query an all-day event

- **WHEN** an all-day event spans one or more local dates
- **THEN** agenda output returns its local start date and exclusive end date
- **AND** busy calculations use the corresponding timezone-derived interval

### Requirement: Manage event participants

An event MAY contain participants with stable local IDs, display labels and optional opaque routing keys. Participant data MUST NOT be interpreted as authenticated user identity or used to contact a transport directly.

#### Scenario: Store participants

- **WHEN** a client creates or updates an event with participants
- **THEN** the system preserves participant order and routing data
- **AND** does not send messages to participants


### Requirement: Preserve event schedule and delivery lifecycle on edits

Moving an event MUST recalculate its pending alarm deliveries. Cancelling an event MUST cancel unsent deliveries while preserving delivered messages and audit history. Recipient changes MUST affect only future deliveries; existing delivery records retain their recipient snapshot.

#### Scenario: Cancel an event with pending alarms

- **WHEN** an event is cancelled before its alarms are delivered
- **THEN** pending unsent deliveries are marked cancelled
- **AND** delivered records and event history remain unchanged
