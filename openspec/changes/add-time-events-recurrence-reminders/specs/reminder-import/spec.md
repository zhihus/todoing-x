# Legacy reminder import

## Purpose

This capability imports supported legacy reminder definitions into Todoing without modifying or discarding the original source data.

## ADDED Requirements

### Requirement: Preview and import supported legacy reminder formats

The system MUST provide a non-destructive import path for the documented legacy reminder file formats: DAILY time, WEEKDAYS time, WEEKEND time, MONTHLY day and time, and one-off ISO date/time entries with recipient/chat lists. Import MUST preserve source files unchanged and report every accepted, rejected and ambiguous line.

#### Scenario: Preview a legacy reminder file

- **WHEN** a user runs import in dry-run mode
- **THEN** the system parses each supported line and reports the proposed entity, recurrence, alarm and recipients
- **AND** does not create schedule records or modify the source file

#### Scenario: Import valid recurring reminders

- **WHEN** a user imports valid DAILY, WEEKDAYS, WEEKEND or MONTHLY entries
- **THEN** the system creates recurrence definitions and alarms using the selected project timezone
- **AND** preserves recipient routing values as opaque data

#### Scenario: Import one-off reminders

- **WHEN** a user imports a valid ISO date/time reminder with recipients
- **THEN** the system creates a one-off scheduled item and alarm
- **AND** reports the created stable identifiers

#### Scenario: Reject malformed input without data loss

- **WHEN** a line is malformed or ambiguous
- **THEN** the importer reports the line number and reason
- **AND** does not silently discard the line or alter the source file
