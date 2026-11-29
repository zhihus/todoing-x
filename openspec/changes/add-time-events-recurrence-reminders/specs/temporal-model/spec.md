# Temporal model

## ADDED Requirements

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

All-day task and event values MUST be represented as local calendar dates with explicit timezone context, not as UTC midnight instants.

#### Scenario: Convert all-day interval for busy calculations

- **WHEN** an all-day item is included in a busy query
- **THEN** the system derives its UTC interval from its local dates and timezone
- **AND** preserves the original local dates in API output

### Requirement: Resolve daylight-saving transitions deterministically

The system MUST apply one documented deterministic policy for nonexistent and ambiguous local times during recurrence expansion. The policy MUST be covered by tests and exposed consistently by CLI and API.

#### Scenario: Expand through a DST gap

- **WHEN** a recurrence falls on a nonexistent local wall-clock time
- **THEN** the system applies the approved gap policy and records the resolved instant

#### Scenario: Expand through a DST overlap

- **WHEN** a recurrence falls on an ambiguous local wall-clock time
- **THEN** the system applies the approved overlap policy and records the resolved instant
