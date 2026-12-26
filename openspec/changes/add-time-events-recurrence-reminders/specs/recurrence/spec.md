# Recurrence

## Purpose

This capability defines the supported recurring schedule grammar and the stable behavior of generated task and event occurrences.

## ADDED Requirements

### Requirement: Validate a documented recurrence subset

The system MUST support DAILY; WEEKLY with BYDAY; MONTHLY by month-day or ordinal weekday; YEARLY by date; and WEEKDAYS/WEEKEND input aliases. This is a constrained product grammar, not full RFC 5545. WEEKDAYS MUST exclude public holidays according to the configured project country/region holiday calendar. COUNT and UNTIL MUST be mutually exclusive. Unsupported recurrence components MUST be rejected with a stable error; the system MUST NOT claim full RFC 5545 compatibility.

#### Scenario: Apply COUNT inclusively

- **WHEN** a recurrence starts on its DTSTART and specifies COUNT=5
- **THEN** the first occurrence is counted
- **AND** exactly five occurrences are generated in total, including DTSTART

#### Scenario: Apply UNTIL inclusively

- **WHEN** a recurrence specifies an UNTIL date or instant
- **THEN** an occurrence exactly on the UNTIL boundary is included
- **AND** occurrences after that boundary are excluded

#### Scenario: Start on the next matching date

- **WHEN** a user creates a series on Wednesday and explicitly sets its DTSTART to the upcoming Monday
- **THEN** Monday is the first occurrence and is included in COUNT
- **AND** the series creation timestamp on Wednesday is not itself an occurrence
- **AND** DTSTART is never silently shifted when the user explicitly selected it

#### Scenario: Exclude public holidays from weekdays

- **WHEN** a recurring task is configured for WEEKDAYS
- **AND** a date is a public holiday in the configured project country/region
- **THEN** no occurrence is generated for that holiday
- **AND** normal weekday occurrences continue on other non-holiday weekdays

#### Scenario: Expand a weekly rule

- **WHEN** a weekly rule specifies selected weekdays
- **THEN** occurrences are generated on those local weekdays within the requested bounded range

#### Scenario: Ask about a missing monthly date

- **WHEN** a monthly rule selects day 29, 30 or 31 and that date does not exist in a month
- **THEN** the client asks whether the user means the last day of the month
- **AND** if confirmed, persists last-day semantics
- **AND** if declined, skips that month

#### Scenario: Preserve literal day 28

- **WHEN** a monthly rule selects day 28
- **THEN** it always means the 28th day, not the last day of the month

#### Scenario: Reject unsupported rule parts

- **WHEN** a client submits an unsupported recurrence component
- **THEN** the system returns a stable recurrence validation error
- **AND** does not silently ignore the component

### Requirement: Ask the user how long a recurrence should continue

When a user requests a recurring task or event but does not specify its duration, the client MUST ask whether it should continue indefinitely, for a specified number of occurrences, or until a specified date. The client MUST NOT invent a finite end condition.

#### Scenario: Create an indefinite daily recurrence

- **WHEN** the user says a reminder should repeat every day indefinitely
- **THEN** the recurrence rule is stored without COUNT or UNTIL
- **AND** scheduler ticks continue materializing future occurrences in a rolling bounded window
- **AND** the series continues until the user explicitly cancels or edits it

#### Scenario: Ask for an unspecified recurrence duration

- **WHEN** the user requests a recurring reminder but gives no end condition
- **THEN** the client asks whether it is indefinite, limited by an occurrence count, or limited by an end date
- **AND** no recurrence is created until the user's choice is known

### Requirement: Expand all-day recurrence as local calendar dates

All-day recurrence MUST preserve local calendar-date semantics. DTSTART and recurrence IDs MUST be ISO local dates; occurrence end dates MUST be exclusive. Expansion windows MUST be bounded and half-open. All-day recurrence MUST NOT convert dates to UTC-midnight timestamps.

#### Scenario: Expand a multi-day all-day series

- **WHEN** an all-day series starts on 2027-03-27 with a duration of two calendar days
- **THEN** each generated occurrence stores its local start date and exclusive end date
- **AND** the occurrence spanning March 27 and 28 has end_date 2027-03-29
- **AND** no UTC timestamp is used as the occurrence's date identity

#### Scenario: Expand within an exclusive query window

- **WHEN** an all-day series is expanded for [2027-03-27, 2027-03-30)
- **THEN** occurrences on March 27, 28 and 29 may be returned
- **AND** an occurrence beginning on March 30 is not returned

#### Scenario: Exclude an all-day occurrence

- **WHEN** an all-day recurrence excludes recurrence ID 2027-01-02
- **THEN** that date is omitted without extending COUNT or changing later recurrence IDs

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

Every occurrence MUST have a stable identity derived from its series and original local recurrence ID. EXDATE MUST suppress an occurrence. A per-occurrence override MUST replace the generated occurrence while preserving its original recurrence ID. If an occurrence has both an EXDATE and an override that moves it, the override MUST take precedence: the occurrence MUST happen once at the overridden date/time, the original date MUST be skipped, and subsequent occurrences MUST follow the unchanged series rule.

#### Scenario: Exclude an occurrence

- **WHEN** a recurrence exception excludes a generated occurrence
- **THEN** the occurrence is omitted from agenda and alarm planning

#### Scenario: Move an occurrence

- **WHEN** an override moves an occurrence to another date or time
- **THEN** the occurrence is returned at the overridden time
- **AND** retains its original recurrence identity
- **AND** subsequent occurrences remain on the original series schedule

#### Scenario: Move an excluded occurrence

- **WHEN** an occurrence is both excluded with EXDATE on its original date and moved with an override
- **THEN** the occurrence happens exactly once at the overridden date/time
- **AND** it does not happen on the original date
- **AND** subsequent occurrences follow the unchanged series schedule

### Requirement: Handle annual leap-day recurrence explicitly

A yearly rule for 29 February MUST ask the user what to do in non-leap years. The available choices MUST be skip, 28 February, and 1 March. The default selected choice MUST be 28 February, while the user is still asked to confirm or change it.

#### Scenario: Configure an annual leap-day rule

- **WHEN** a user creates a yearly recurrence starting on 29 February
- **THEN** the system asks how to handle non-leap years
- **AND** preselects 28 February
- **AND** persists the user's selected policy

### Requirement: Separate single-occurrence overrides from series edits

The system MUST use `recurrence.occurrence.override` as the sole immediate mutation operation for editing one existing occurrence. This operation MUST preserve the original recurrence ID, MUST NOT change the series rule or any other occurrence, and MUST apply the existing lifecycle, date-shape, audit and idempotency rules.

Series-definition changes MUST use `recurrence.series.edit.preview` followed by `recurrence.series.edit.commit`. These operations MUST support only `this_and_following` and `series` scopes; a single-occurrence scope MUST NOT be exposed by this API because it is already handled by the override operation.

#### Scenario: Edit one occurrence without changing the series

- **WHEN** a client invokes `recurrence.occurrence.override` for one mutable occurrence
- **THEN** only that occurrence's effective attributes are changed
- **AND** its original recurrence ID is retained
- **AND** the series definition and all other occurrences remain unchanged
- **AND** the mutation is atomic, idempotent and appended to occurrence history

#### Scenario: Reject override of immutable lifecycle states

- **WHEN** a client attempts to override an occurrence in `completed`, `skipped` or `in_progress` state
- **THEN** the operation is rejected without mutation
- **AND** the occurrence and its history remain unchanged

#### Scenario: Preview a series edit without side effects

- **WHEN** a client requests a preview for `this_and_following` or `series` scope
- **THEN** the preview returns a deterministic preview ID, current-state fingerprint, effective boundary and bounded preserved/new occurrence sets
- **AND** it does not update the series, materialize occurrences or alter alarms/deliveries

#### Scenario: Commit only the exact previewed proposal

- **WHEN** a client commits with the preview ID and the exact canonical inputs returned/used for preview
- **THEN** the system recomputes the preview inside an IMMEDIATE transaction
- **AND** applies only the series-definition change if the fingerprint and affected set still match
- **AND** records the series change in the same transaction's audit

#### Scenario: Reject stale preview

- **WHEN** relevant series, occurrence, override or EXDATE state changes after preview
- **AND** the client submits the old preview
- **THEN** the API returns `recurrence.preview_stale`
- **AND** no series, occurrence, alarm or delivery data is mutated

### Requirement: Apply series edits prospectively

A series edit MUST support changing the selected occurrence and subsequent recurrence candidates, or the whole series. For `this_and_following`, the boundary MUST be the original recurrence ID of the last candidate that remains under the old rule, not an ambiguous timestamp. The new rule's DTSTART MUST be the first valid matching candidate strictly after that boundary in the series timezone. For `series`, the new rule starts from the original DTSTART.

All already materialized occurrences MUST remain pinned at their current dates and attributes, including materialized occurrences after a `this_and_following` boundary. Completed, skipped and in-progress occurrence state/history MUST remain immutable. No physical occurrence deletion or implicit occurrence remapping is allowed. The new rule generates only not-yet-materialized recurrence identities within the bounded evaluation window. If identity mapping, collision handling or full bounded evaluation is ambiguous, return structured `needs_input` with `mutation_applied: false`.

#### Scenario: Edit the whole series

- **WHEN** a user previews and commits a whole-series edit
- **THEN** the new rule is used for not-yet-materialized occurrences from the original DTSTART
- **AND** every already materialized occurrence, override, EXDATE and planned delivery remains unchanged
- **AND** completed occurrence history remains unchanged

#### Scenario: Change a series from a selected recurrence boundary

- **WHEN** a weekly task is scheduled on Mondays and the user selects the original Monday recurrence ID for December 14 as the last unchanged occurrence
- **THEN** all original recurrence identities through December 14 remain unchanged
- **AND** the new rule begins with the first valid matching candidate strictly after December 14
- **AND** already materialized occurrences after December 14 remain pinned on their existing dates
- **AND** the preview identifies pinned occurrences and newly generated candidates before commit

#### Scenario: Preserve materialized occurrences after a series edit

- **WHEN** a weekly task has materialized pending occurrences on December 7, 14 and 21, and the user changes its rule from Monday to Wednesday
- **THEN** the pending occurrences on December 7, 14 and 21 remain scheduled on those Mondays
- **AND** subsequent not-yet-materialized occurrences are generated on Wednesdays after the preserved materialized horizon
- **AND** no duplicate occurrence identity is created

#### Scenario: Preserve planned deliveries

- **WHEN** a materialized occurrence has one or more planned deliveries before a series edit
- **THEN** the edit leaves those delivery rows, recipient snapshots, scheduled times and idempotency keys unchanged
- **AND** the edit does not reschedule or cancel those deliveries

### Requirement: Expand recurrence in bounded windows

The system MUST expand recurrence only for explicit bounded query/planning windows. Alarm-bearing occurrences MUST be durably materialized before becoming due, and unique constraints MUST prevent duplicate materialization across repeated or concurrent runs.

#### Scenario: Repeat an expansion request

- **WHEN** the same series and time window are expanded more than once
- **THEN** each logical occurrence is returned once
- **AND** no duplicate occurrence or alarm delivery record is created


### Requirement: Keep skipped and missed occurrences independent

Skipping or missing one occurrence MUST NOT change the recurrence rule, shift later occurrences, or implicitly complete another occurrence. A skipped occurrence MUST remain represented in occurrence history.

#### Scenario: Skip one occurrence

- **WHEN** a user skips one occurrence of a recurring task
- **THEN** only that occurrence is marked skipped
- **AND** the skipped outcome is retained in history
- **AND** all other occurrences and the recurrence rule remain unchanged

#### Scenario: Automatically mark a missed occurrence as skipped

- **WHEN** an occurrence's scheduled deadline passes without completion
- **THEN** the occurrence is automatically marked skipped
- **AND** the skipped outcome is retained in occurrence history
- **AND** the next occurrence remains on its originally scheduled date
- **AND** no automatic rescheduling or backfill occurs

#### Scenario: Complete an occurrence early

- **WHEN** a user completes an occurrence before its scheduled date
- **THEN** only that occurrence is completed
- **AND** the next occurrence remains independently scheduled and active


### Requirement: Allow correcting a skipped occurrence outcome

A skipped occurrence MUST first be explicitly reopened to `in_progress` before it can be completed. Reopening means that the user is resuming work. A direct transition from skipped to completed MUST NOT be allowed. The system MUST preserve the original skip event and the reopening event in append-only history, then record completion as a subsequent event; it MUST update the occurrence's current outcome to completed without changing other occurrences or the recurrence rule.

#### Scenario: Complete a previously skipped occurrence

- **WHEN** a user wants to complete a previously skipped occurrence
- **THEN** the user must first explicitly reopen it to `in_progress`
- **AND** a direct transition from skipped to completed is rejected
- **WHEN** the reopened occurrence is later marked completed
- **THEN** its current outcome becomes completed
- **AND** its earlier skipped event and reopening event remain in history
- **AND** a completion event is appended to history
- **AND** other occurrences and the recurrence rule remain unchanged


### Requirement: Use local versioned holiday calendars

WEEKDAYS recurrence MUST exclude public holidays using a versioned local calendar selected by project country and region. Runtime expansion MUST NOT depend on a live external holiday service. The calendar version used for an expansion MUST be traceable. If the required region/year is unavailable, the machine API MUST return needs_input and MUST NOT silently treat the date as an ordinary workday.

#### Scenario: Holiday data is unavailable

- **WHEN** WEEKDAYS expansion requires a country/region/year not covered by the installed calendar data
- **THEN** the operation returns needs_input with the missing coverage details
- **AND** does not create occurrences using an assumed non-holiday calendar

### Requirement: Support annual recurrence by date

The system MUST support yearly recurrence by calendar date. A 29 February rule MUST ask how to behave in non-leap years, preselect 28 February, and offer 1 March or skip as alternatives.

#### Scenario: Generate a non-leap-year occurrence

- **WHEN** a yearly 29 February series reaches a non-leap year
- **THEN** the persisted user-selected policy determines whether the occurrence is on 28 February, 1 March or skipped


The initial holiday-data source is Nager.Date Community API v4, downloaded into a local versioned cache. Only Public holidays are excluded. Data is scoped to country and first-level ISO 3166-2 subdivisions. Tick never makes a network request. Missing coverage returns needs_input.


### Requirement: Apply exact recurrence boundary semantics

The recurrence parser MUST accept only the documented constrained grammar: DAILY; WEEKLY with a list of weekdays; MONTHLY by month day or one ordinal weekday; YEARLY by month/day; and WEEKDAYS/WEEKEND aliases. Ordinal weekdays MUST accept only 1st through 5th or -1 (last) for one weekday. Unsupported fields, intervals, combinations and values MUST be rejected, never ignored.

DTSTART MUST be the explicitly selected first local recurrence date/time and MUST be included only when it matches the rule. COUNT and UNTIL MUST be mutually exclusive. COUNT MUST count matching rule candidates including DTSTART before EXDATE filtering; EXDATE MUST NOT cause a replacement occurrence. UNTIL MUST be inclusive, compared by local date for date-only rules and by resolved instant for date-time rules. Overrides MUST retain the original recurrence ID and MUST NOT change COUNT. When EXDATE and override target the same recurrence ID, override MUST win and produce exactly one moved occurrence.

#### Scenario: Exclude an occurrence without extending COUNT

- **WHEN** a COUNT-limited series has an EXDATE for one matching candidate
- **THEN** the excluded candidate still consumes one COUNT position
- **AND** no additional occurrence is generated to replace it

#### Scenario: Reject unsupported recurrence syntax

- **WHEN** a client supplies an interval, unsupported BY-part, ordinal zero, or ambiguous ordinal combination
- **THEN** the API returns a stable recurrence validation error
- **AND** no series or occurrence is mutated

### Requirement: Preserve all materialized occurrences when editing a series

A series edit MUST preserve all already materialized occurrences, including future incomplete occurrences, at their existing dates and attributes unless the user explicitly edits those occurrences separately. For a boundary edit, all occurrences through the selected boundary remain unchanged; the new rule applies only to not-yet-materialized recurrence IDs after that boundary. Existing materialized occurrences after the boundary remain pinned and MUST NOT be silently deleted or moved. The expansion engine MUST skip recurrence IDs already represented by preserved occurrences. The client MUST preview preserved and newly generated occurrences before commit. If a unique mapping or safe result cannot be determined, it MUST return needs_input without mutation.

#### Scenario: Preserve materialized occurrences after the selected boundary

- **WHEN** a series has materialized future occurrences both before and after the chosen edit boundary
- **THEN** all materialized occurrences remain at their existing dates
- **AND** the new rule generates only not-yet-materialized recurrence IDs after the boundary
- **AND** no duplicate occurrence is created

### Requirement: Pin holiday data to a local dataset version

Each holiday-aware expansion MUST use a locally installed, versioned dataset and record its dataset version. Only Public holidays from the configured country and supported first-level region are excluded by WEEKDAYS. Tick MUST NOT call an external service. Dataset refresh MUST be an explicit operation and MUST NOT retroactively alter already materialized occurrences. Missing country/region/year coverage MUST return needs_input rather than assuming a working day.

#### Scenario: Refresh holiday data without rewriting history

- **WHEN** an operator installs a newer holiday dataset version
- **THEN** future expansions use the new version
- **AND** already materialized occurrences and their recorded dataset version remain unchanged
