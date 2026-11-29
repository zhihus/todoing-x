# Temporal model

## Purpose

This capability defines unambiguous date/time representation, project timezone initialization and regional timezone transition behavior.

## ADDED Requirements

### Requirement: Discover timezone from operating system settings

At project initialization, the system MUST detect the operating system's configured timezone and country/region settings. It MUST map the configured timezone to an IANA TZID and use that TZID as the authoritative basis for local time and regional transition rules. It MUST use the IANA timezone database rather than country-level assumptions or hard-coded DST rules. If the OS timezone cannot be mapped reliably, initialization MUST return an actionable request for an explicit IANA TZID; it MUST NOT guess from IP address or country alone. CLI initialization accepts `--timezone-id`; JSON API `store.init` accepts `args.timezone_id`.

#### Scenario: Initialize from OS timezone

- **WHEN** a project is initialized on a machine with a supported OS timezone setting
- **THEN** the project stores the corresponding IANA TZID as its timezone context
- **AND** future local-time calculations use the TZDB rules for that region

#### Scenario: OS timezone cannot be mapped

- **WHEN** the OS timezone setting is missing, invalid or ambiguous
- **THEN** initialization returns an actionable error requiring an explicit IANA TZID
- **AND** the user can retry with `--timezone-id` or `args.timezone_id`
- **AND** does not silently infer it from IP address or country alone

### Requirement: Persist the project timezone and detect system timezone changes

The system MUST persist the project IANA TZID and the system IANA TZID observed at initialization. A user MAY explicitly select a different project TZID. On subsequent CLI and API operations, the system MUST compare the current OS TZID with the initialization baseline and warn when it changes. It MUST NOT change the project TZID automatically. Existing project timezone metadata MUST NOT be overwritten by repeated initialization.

#### Scenario: Initialize with an explicit project timezone

- **WHEN** a user initializes a project and supplies a valid `--timezone-id`
- **THEN** the project persists that IANA TZID
- **AND** also persists the detected OS timezone when available

#### Scenario: Warn after system timezone changes

- **WHEN** the current OS timezone differs from the OS timezone recorded at initialization
- **THEN** CLI operations emit a warning and API project information reports the change
- **AND** the stored project timezone remains unchanged

#### Scenario: System timezone detection is unavailable

- **WHEN** the OS timezone cannot be mapped reliably and no explicit project timezone is supplied
- **THEN** initialization fails with an actionable request to provide an IANA TZID
- **AND** the system does not guess from IP address or country alone

- **WHEN** the OS timezone cannot be mapped reliably but the user supplies a valid IANA TZID
- **THEN** initialization stores the explicit project timezone without inventing an OS baseline
### Requirement: Preserve instants and timezone context

Timed schedule values MUST preserve the UTC instant and the IANA timezone used for local interpretation. Recurrence MUST preserve local wall-clock time and timezone. User-facing CLI/API output MUST include enough information to interpret the instant in the applicable timezone.

#### Scenario: Display a scheduled item

- **WHEN** a client requests a scheduled item
- **THEN** the response includes its UTC instant and timezone identifier
- **AND** local display values use the requested timezone or configured project default

#### Scenario: Reject an unknown timezone

- **WHEN** a client supplies an unknown or invalid IANA timezone identifier
- **THEN** the system rejects the value with a stable validation error

### Requirement: Represent all-day values as local dates

All-day task and event values MUST be represented as local calendar dates with an exclusive end date, not as UTC midnight instants.

#### Scenario: Convert all-day interval for busy calculations

- **WHEN** an all-day item is included in a busy query
- **THEN** the system derives its UTC interval from its local dates and timezone
- **AND** preserves the original local dates in API output

### Requirement: Apply regional daylight-saving rules deterministically

The system MUST use the selected IANA TZID's database rules for daylight-saving and other regional UTC-offset transitions, including rules that differ between regions of one country. For a nonexistent local wall time in a forward transition, the system MUST shift the requested wall time forward by the size of the gap (for example, 02:30 becomes 03:30 for a one-hour gap). For an ambiguous local wall time in a backward transition, the system MUST select the first occurrence. These rules MUST be applied using the selected IANA TZID and covered by tests.

#### Scenario: Expand through a regional transition

- **WHEN** a recurrence crosses a timezone transition defined by the selected TZID
- **THEN** the system applies the TZDB transition for that region
- **AND** does not substitute a country-wide or hard-coded rule

#### Scenario: Expand through a DST gap or overlap

- **WHEN** a recurrence falls on a nonexistent or ambiguous local wall-clock time
- **THEN** the system applies the documented deterministic resolver
- **AND** records the resolved instant and policy outcome
