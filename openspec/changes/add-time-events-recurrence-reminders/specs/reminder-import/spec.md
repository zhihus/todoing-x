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


### Requirement: Deduplicate repeated imports

The importer MUST use a stable source record ID when present. Otherwise it MUST derive a deterministic SHA-256 key from normalized record fields and source-file identity. Reimporting an unchanged source record MUST be a no-op. A changed record MUST be imported as a new record and MUST NOT silently overwrite the prior imported record.

### Requirement: Require strict preview before import

The importer MUST accept UTF-8 input and MUST NOT guess missing dates, times or timezones. It MUST preview all accepted records and report each rejected or ambiguous line with its line number and reason. The source file MUST remain unchanged. The exact accepted line grammar remains the existing documented set: DAILY time, WEEKDAYS time, WEEKEND time, MONTHLY day/time, and one-off ISO date/time entries with recipient/chat lists. The grammar MUST be checked against the real legacy file before implementation.


### Requirement: Never infer undocumented legacy syntax

The importer MUST accept only the documented DAILY, WEEKDAYS, WEEKEND, MONTHLY and one-off ISO date/time forms until the actual legacy source file has been inspected. It MUST NOT infer delimiters, quoting, escaping, alternate encodings or recipient syntax from guesswork. Every unrecognized line MUST be reported with line number and reason. Import MUST remain preview-first and non-destructive.

The actual legacy reminders.txt is not present in the repository or available materials. Therefore exact compatibility with the user's historical file is an explicit pre-implementation verification prerequisite, not a completed claim.
