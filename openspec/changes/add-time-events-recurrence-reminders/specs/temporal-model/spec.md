# Temporal model

## Purpose

This capability defines unambiguous date/time representation, project timezone initialization and regional timezone transition behavior.

## ADDED Requirements

### Requirement: Discover timezone from operating system settings

At project initialization, the system MUST detect the operating system's configured timezone independently of country/region detection. It MUST map the configured timezone to a valid IANA TZID and use that TZID as the authoritative basis for local time and regional transition rules. It MUST use IANA TZDB rather than country-level assumptions or hard-coded DST rules. If the OS timezone cannot be mapped reliably, initialization MUST request an explicit IANA TZID; it MUST NOT infer timezone from country, IP address or geolocation. CLI initialization accepts `--timezone-id`; JSON API `store.init` accepts `args.timezone_id`.

#### Scenario: Initialize from OS timezone

- **WHEN** a project is initialized on a machine with a supported OS timezone setting
- **THEN** the project stores the corresponding IANA TZID as its timezone context
- **AND** future local-time calculations use the TZDB rules for that region

#### Scenario: OS timezone cannot be mapped

- **WHEN** the OS timezone setting is missing, invalid or ambiguous
- **THEN** initialization requests an explicit IANA TZID
- **AND** the user can retry with `--timezone-id` or `args.timezone_id`
- **AND** the system does not infer it from country, IP address or geolocation

### Requirement: Discover country and subdivision independently from timezone

The system MUST expose one cross-platform regional-detection contract backed by platform-specific OS adapters. Regional detection MUST be independent of timezone detection and MUST preserve source provenance and confidence/status. The result MUST support an ISO 3166-1 alpha-2 country code and an optional ISO 3166-2 first-level subdivision code.

The adapter MUST prefer an explicit OS regional/country setting. A BCP 47 locale region subtag MAY be returned only as an unconfirmed candidate; it MUST NOT be silently treated as an authoritative OS country setting. The implementation MUST NOT infer country from locale language, timezone, IP address or geolocation, and MUST NOT inject a default locale such as `en-US` when no locale is configured. If no unambiguous explicit OS country setting is available, the system MUST return `unknown` or a candidate and request user confirmation before saving the project country. Subdivision MUST be detected or supplied separately; it MUST NOT be inferred from country or timezone.

The system MUST distinguish the detected system region, the user-confirmed project region and the region used for holiday lookup. Changes to OS regional settings MUST NOT silently overwrite the project region. Platforms lacking an API for a particular setting MUST report that capability as unsupported rather than fabricate a value. The confirmed project country and optional subdivision MUST be persisted separately from the system detection baseline. CLI initialization MUST accept `--country-code` and optional `--subdivision-code`; JSON API `store.init` MUST accept `country_code` and `subdivision_code`. The `store.info` response MUST expose the project region, current system detection and whether the system baseline changed.

#### Scenario: Detect an explicit OS region

- **WHEN** the OS exposes an unambiguous valid country setting
- **THEN** the adapter returns the ISO country code with source and detected status
- **AND** initialization may use it as the initial project country
- **AND** timezone detection remains an independent operation

#### Scenario: Locale provides only a regional candidate

- **WHEN** no explicit OS country setting is available but the configured BCP 47 locale contains a region subtag
- **THEN** the adapter returns that value as a candidate with locale provenance
- **AND** initialization requests user confirmation before persisting it as the project country

#### Scenario: Region cannot be determined reliably

- **WHEN** the OS exposes no explicit country setting and no usable locale region candidate
- **THEN** regional detection returns `unknown` or `unsupported`
- **AND** initialization requests an explicit ISO 3166-1 alpha-2 country code when a regional calendar is required
- **AND** it does not guess from timezone, language, IP address or geolocation

#### Scenario: OS region changes after initialization

- **WHEN** the current OS country/region differs from the system region recorded at initialization
- **THEN** the client reports the change as a warning
- **AND** the confirmed project region and holiday dataset selection remain unchanged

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

All-day task and event values MUST be represented as local calendar dates with an exclusive end date, not as UTC midnight instants. The interval MUST be half-open `[start_date, end_date)`. The timezone identifier provides the calendar context for calculations but MUST NOT convert the stored dates to UTC or replace them with instants. All-day values MUST NOT carry `duration_seconds`.

#### Scenario: Preserve an all-day date interval

- **WHEN** a client stores an all-day task or event from `2026-12-24` through exclusive end date `2026-12-26`
- **THEN** the API stores and returns those exact local dates and the timezone context
- **AND** it does not convert the dates to UTC instants
- **AND** it rejects `duration_seconds` for the all-day value

#### Scenario: Convert all-day interval for busy calculations

- **WHEN** an all-day item is included in a busy query
- **THEN** the system derives its UTC interval from its local dates and timezone
- **AND** preserves the original local dates in API output

### Requirement: Allow explicit project-region updates

The user MUST be able to set or change the project country and optional first-level subdivision after initialization through an explicit command. This operation MUST validate ISO code structure, preserve the original system-region detection baseline, and MUST NOT change the project timezone. Changing the project region MUST NOT relabel or delete existing holiday datasets; the new region has no holiday coverage until its own dataset is explicitly refreshed.

#### Scenario: Set subdivision after initialization

- **WHEN** the user runs `todoing region set --country-code ES --subdivision-code ES-MD`
- **THEN** Todoing atomically updates the project region
- **AND** preserves the original system-region baseline and project timezone
- **AND** does not reuse a holiday dataset belonging to a different region

### Requirement: Maintain versioned local public-holiday datasets

The system MUST retrieve public-holiday data only through an explicit refresh operation. It MUST use the Nager.Date Community API v4, validate the response country, year, dates and applicability, and retain only the Public holiday type. National holidays apply to every project subdivision; regional holidays apply only when their ISO 3166-2 code matches the configured project subdivision. If the source contains regional Public holidays and the project subdivision is unset, refresh MUST return `holiday.region_required` rather than silently treating those dates as working days. A country-only dataset is valid only when the source has no regional Public holidays (an empty Public-holiday set is valid when the source confirms full-year coverage).

The system MUST store each dataset as an immutable version identified by the SHA-256 of the source payload, with fetch time and full-year coverage metadata. Updating the current version pointer MUST be atomic and MUST NOT delete previous versions. Failed or invalid refreshes MUST leave the previous current version unchanged. The local cache MUST retain the source payload so its version can be verified.

Runtime recurrence expansion and `tick` MUST use the local cache only and MUST NOT access the network. Missing or insufficient country/subdivision/year coverage MUST return `holiday.coverage_missing`; the system MUST NOT assume an uncovered date is a working day. A recurrence window spanning multiple years MUST load and combine one verified local dataset for every covered year; its combined dataset version MUST identify all component versions. `store.info` MUST expose installed dataset coverage and version metadata.

#### Scenario: Explicitly refresh a public-holiday dataset

- **WHEN** the user runs `todoing holidays refresh --year 2027` for a configured project region
- **THEN** Todoing fetches the fixed Nager.Date v4 country/year endpoint
- **AND** validates and stores the source payload and normalized Public holidays as a new immutable version
- **AND** atomically updates the current version pointer while retaining older versions

#### Scenario: Do not access the network during runtime expansion

- **WHEN** a recurrence or `tick` needs holiday data for a project year
- **THEN** Todoing reads only a locally installed dataset
- **AND** missing or incomplete coverage returns `holiday.coverage_missing`
- **AND** no network request is attempted

#### Scenario: Keep the previous dataset after a failed refresh

- **WHEN** the holiday source is unavailable or returns invalid data
- **THEN** the refresh fails with a stable holiday error
- **AND** the current dataset pointer and all previously installed versions remain unchanged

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
