## Accepted decisions

- [x] Detect country/region settings and timezone from the OS at project initialization; map to IANA TZID and use regional TZDB rules. Ask rather than guess if detection is unreliable.
- [x] One recurring task/series in the UI; separate occurrence instances with independent status/history internally.
- [x] Allow overlapping schedule items and return conflict warnings/details by default.
- [x] After downtime, send one separate missed-reminder summary per recipient with count and reasons; retain per-reminder audit records.
- [x] Use a stable idempotency key per alarm-occurrence-recipient delivery; retries reuse it and the sink deduplicates.
- [x] Specify deterministic DST gap/overlap resolver.
- [x] Specify recovery-summary grouping window and retry cap; exact backoff values and error classification remain open.
- [x] Product-boundary expansion approved 2026-11-29: Todoing is a project-local source of tasks, calendar events and schedules.
- [x] Reconcile legacy task-only wording in architecture/Product Definition documents; product approval does not mean implementation has started.

## Test first — contract and domain tests

- [ ] Add OS timezone/country/region discovery and OS-to-IANA mapping tests, including unmappable settings.
- [ ] Add temporal validation and serialization contract tests, including all-day local dates and timezone output.
- [ ] Add regional TZDB transition, DST gap/overlap resolver and timezone database update tests.
- [ ] Add recurrence parser, supported-subset, COUNT/UNTIL, EXDATE, monthly missing-day and override tests.
- [ ] Add recurring task series identity and independent occurrence lifecycle/history tests.
- [ ] Add series-edit versus occurrence-edit behavior tests.
- [ ] Add busy interval half-open, merge and continuous-defer tests.
- [ ] Add allow-and-report conflict tests and verify no default rejection.
- [ ] Add alarm planning, per-recipient partial-success and stable idempotency contract tests.
- [ ] Add recovery-summary count/reason aggregation and duplicate-summary prevention tests.
- [ ] Add concurrent tick, atomic claim, lease expiry and stale-claim fencing tests.
- [ ] Add crash/restart, retry, sink timeout and delivery audit tests.
- [ ] Add migration preservation tests for existing tasks, versions, history, locks and project identity.
- [ ] Add Windows and Linux integration coverage for scheduler/process behavior.

## Machine-client contract and tests

- [ ] Add a dedicated OpenSpec capability for complete agent/API-client access to task, event, recurrence, alarm, recipient, schedule-query and delivery operations.
- [ ] Define JSON schemas and contract tests for every machine operation, including delivery history and manual retry.
- [ ] Define structured needs_input responses for decisions that cannot be safely defaulted; verify unresolved mutations have no side effects.
- [x] Define actor attribution, client/request identity, audit fields and structured before/after change records.
- [ ] Implement and test explicit local OS permission enforcement; actor_id remains untrusted attribution.
- [ ] Define request-level idempotency keys, payload mismatch behavior, retention and replay semantics; distinguish them from outbound delivery keys.
- [ ] Define trusted actor authentication and project-scoped permission matrix; prevent arbitrary command execution and secret disclosure through ordinary API calls.
- [x] Product behavior: tasks are archived, never physically deleted. Series changes follow explicit domain rules; if rules do not determine one unique outcome, return `needs_input` and do not mutate.
- [ ] Verify agents can complete all supported workflows without interactive terminal input.
- [ ] Keep agent registration, dispatch, heartbeat, agent-run lifecycle and orchestration out of scope.

## Implementation — only after decisions and tests are approved

- [ ] Implement additive SQLite migrations and typed task/event recurrence relationships.
- [ ] Implement task temporal fields and recurring task series/occurrences.
- [ ] Implement first-class events and participant/recipient records.
- [ ] Implement OS timezone discovery, OS-to-IANA mapping, timezone conversion, all-day date semantics and recurrence expansion.
- [ ] Implement busy/agenda/overlap queries and allow-and-report conflict reporting.
- [ ] Implement alarms and per-recipient durable delivery records with stable idempotency keys.
- [ ] Implement atomic tick planning, claims, dispatch, recovery-summary aggregation, deduplication and retry.
- [ ] Implement generic command/webhook sink contract and security validation.
- [ ] Implement acknowledgement, completion, snooze and skip actions with immutable audit history.
- [ ] Implement CLI commands and additive JSON API v1 operations/schemas.
- [ ] Implement import of the documented legacy reminder formats with dry-run and non-destructive validation.
- [ ] Update user, API, architecture and migration documentation.

## Verification

- [ ] Run formatting, linting and full Rust tests.
- [ ] Run relevant integration tests on Windows and Linux.
- [ ] Verify API v1 compatibility with existing contract fixtures.
- [ ] Verify migration from a copy of a real pre-change database; preserve source snapshot.
- [ ] Verify repeated and concurrent `todoing tick` runs do not create duplicate deliveries or recovery summaries.
- [ ] Verify no project schedule data, database, routing key or delivery log is tracked by Git.
- [ ] Archive only after implementation evidence and main-spec synchronization.


## Decisions recorded (2026-11-29)

- [x] Project timezone detection at init; OS timezone changes warn but do not silently change project timezone.
- [x] DST gap shifts by gap; overlap chooses first occurrence; regional IANA TZDB rules.
- [x] Monthly missing day 29–31 prompts for last-day intent; day 28 remains literal; decline means skip that month.
- [x] Annual 29 February prompts; default non-leap behavior is 28 February; alternatives are 1 March or skip.
- [x] One UI series with independent internal occurrences; edit scope is one / this-and-following / whole series; completed history immutable.
- [x] Overlaps allowed with warnings.
- [x] Recovery summary period: last successful tick to current tick; same summary identity on retry.
- [x] Retry: transient errors with increasing delays, permanent errors to failed, maximum 10 attempts, manual retry.
- [x] Recipient snapshot per created delivery; changes apply to future deliveries; per-recipient state.
- [x] Absolute, before-start and before-end triggers; reschedule pending deliveries and cancel unsent on source cancellation.
- [x] Busy default deliver; optional skip/defer.
- [x] reminders.txt preview import, error report, duplicate protection.
- [x] Indefinite history by default; explicit cleanup only.
- [x] External command/webhook security requirements.

## Remaining technical contracts (not product re-approval)

- [x] Define DTSTART, COUNT/UNTIL inclusivity, EXDATE/override precedence and monthly ordinal-weekday grammar.
- [x] Define handling of materialized but incomplete future occurrences after series edits.
- [x] Define WEEKDAYS/WEEKEND behavior and local versioned public-holiday calendar.
- [x] Define retry intervals, transient/permanent classification, dead-letter behavior and manual retry semantics.
- [x] Define partial success and retry identity for recovery summaries across recipients.
- [x] Define sink schema/versioning, executable allowlist, URL allowlist, SSRF defenses and secret injection.
- [ ] Verify exact legacy reminders.txt grammar against the actual source file; deterministic deduplication contract is defined.
- [x] Inspect actual DB migration head (v3) and existing DDL/checksum mechanism.
- [ ] Design additive DDL, indexes, API schemas and error codes for time/event entities; add pre-upgrade backup gate.
- [x] Define Windows/Linux CI acceptance matrix.
- [ ] Add and run migration rollback/recovery and filesystem-permission tests on Windows/Linux.
- [x] Product-boundary change approved 2026-11-29: Todoing is a local source of tasks, calendar events and schedules; it is not an agent orchestrator.

## Agent access boundary

- [x] Agents are clients of Todoing and must be able to use the complete task/schedule/reminder interface through non-interactive CLI/JSON API.
- [x] Todoing does not orchestrate agents; it schedules and dispatches reminders only.

## Machine-client contract and tests

- [ ] Define structured needs_input responses for unresolved user decisions; verify no mutation occurs until input is supplied.
- [ ] Define trusted actor context, client identity, audit fields and structured before/after change records.
- [ ] Define request-level idempotency keys, payload mismatch behavior, retention and replay semantics; distinguish them from outbound delivery keys.
- [x] Define local trust boundary: OS account access, actor_id attribution only, no network API exposure.
- [ ] Implement explicit filesystem ACL/permissions and define whether same-OS-user process isolation is required.
- [ ] Verify agents can complete all supported workflows without interactive terminal input.
- [ ] Add contract tests for delivery history and manual retry.


## Owner-approved agent behavior (2026-11-29)

- [x] No physical task deletion; archive instead, with restore governed by archive lifecycle.
- [x] Agent performs an operation without asking only when the applicable rule and authorization determine one unambiguous outcome.
- [x] Series edits follow the approved scopes and boundary rules. If the result is ambiguous or a required rule is not defined, ask the user through `needs_input`; no partial or speculative mutation is allowed.
- [ ] Architect to specify deterministic series-edit rules and identify every unresolved branch before implementation.


## Architect-resolved technical contracts (2026-11-29)

- [x] Define constrained recurrence grammar and DTSTART/COUNT/UNTIL/EXDATE/override semantics; no full RFC 5545 claim.
- [x] Preserve materialized future occurrences and overrides during series edits; preview exact impact and return needs_input on ambiguity.
- [x] Define local versioned holiday-calendar behavior using Nager.Date Community API v4; verify API/license and target-region coverage before implementation.
- [x] Define retry classification, exact backoff, dead-letter retention and manual retry identity.
- [x] Define per-recipient recovery-summary identity and partial-success behavior.
- [x] Define one-hop fallback activation and loop prevention.
- [x] Define sink v1 contract, executable/webhook allowlists, SSRF protections and secret references.
- [x] Define strict preview-first import and deduplication requirements; exact line grammar awaits comparison with source reminders.txt.
- [x] Define additive transactional migration/API rules and index requirements; actual migration-head audit remains a pre-implementation blocker.
- [x] Define local OS trust boundary, actor attribution, permission separation and audit requirements.
- [x] Define Windows/Linux migration acceptance and snapshot-based recovery.


## Verified source baseline and remaining blockers (2026-11-29)

- [x] Current SQLite schema head confirmed: version 3, migrations 0001–0003, SHA-256 checksums verified on open.
- [x] Current CI matrix confirmed: Ubuntu + Windows; fmt, clippy, tests, build and binary smoke test.
- [ ] Implement a verified pre-upgrade snapshot/backup gate before adding schema v4; current open() auto-migrates without a backup.
- [ ] Add migration failure/restart/checksum-mismatch/data-preservation tests and explicit Windows/Linux file-permission tests.
- [ ] Inspect the actual legacy reminders.txt supplied by the owner; it is not present in the accessible repository/library.
- [ ] Verify Nager.Date coverage for the configured target countries/regions before implementation.


## Owner-authorized architecture closure (2026-11-29)

Владелец прямо разрешил архитектору самостоятельно закрыть оставшиеся технические вопросы и синхронизировать OpenSpec. Подробные решения: `docs/architecture/time-events-technical-contracts.md`.

- [x] Formal recurrence grammar; DTSTART/COUNT/UNTIL/EXDATE/override; DST and ordinal weekdays.
- [x] Series-edit boundary, materialized occurrence preservation, preview and needs_input behavior.
- [x] Local versioned Public-holiday dataset, explicit refresh, no network in tick, fail-closed on missing coverage.
- [x] Retry: 10 attempts per cycle including initial; fixed backoff; permanent/transient classification; manual retry starts a new audited cycle while preserving logical delivery/key.
- [x] Recovery window `(last_successful_tick_at, current_tick_at]`; atomic watermark; deterministic per-recipient summary identity and partial-success isolation.
- [x] One-hop fallback and no fallback recursion.
- [x] Exact todoing.sink.v1 request/response, payload limits, executable and webhook security.
- [x] SQLite pre-upgrade online snapshot gate, verification, fsync/atomic rename, explicit restore; additive schema/index constraints.
- [x] Linux 0700/0600 and Windows current-user+SYSTEM DACL; fail closed; same-OS-user process isolation explicitly out of scope.
- [x] OS-derived actor identity, role/permission matrix, audit transaction contract.
- [x] API request idempotency scope, normalized payload hashing, conflict behavior and durable tombstones; distinct from delivery keys.
- [x] Strict import/deduplication contract. Exact legacy grammar remains unverified because the source file is unavailable.
- [ ] Obtain actual reminders.txt and verify its grammar before implementation.
- [ ] Verify configured project holiday coverage (country/region/year) before enabling WEEKDAYS.
- [ ] Implement and run backup/restore, ACL, migration, API and full platform tests; run OpenSpec validation and CI.

- [x] Define common API v1 response envelope, needs_input resolution flow, stable error codes and capability discovery.
