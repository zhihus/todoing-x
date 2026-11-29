## Accepted decisions

- [x] Detect country/region settings and timezone from the OS at project initialization; map to IANA TZID and use regional TZDB rules. Ask rather than guess if detection is unreliable.
- [x] One recurring task/series in the UI; separate occurrence instances with independent status/history internally.
- [x] Allow overlapping schedule items and return conflict warnings/details by default.
- [x] After downtime, send one separate missed-reminder summary per recipient with count and reasons; retain per-reminder audit records.
- [x] Use a stable idempotency key per alarm-occurrence-recipient delivery; retries reuse it and the sink deduplicates.
- [ ] Specify deterministic DST gap/overlap resolver.
- [ ] Specify recovery-summary grouping window and retry/retention defaults.
- [ ] Approve expansion of Todoing from task-only storage to project-local tasks and schedule.
- [ ] Reconcile accepted decisions in `docs/architecture/decisions.md` and update Product Definition.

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
