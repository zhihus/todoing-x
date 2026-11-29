## Decisions

- [ ] Approve expansion of Todoing from task-only storage to project-local tasks and schedule.
- [ ] Decide project default timezone and initialization behavior.
- [ ] Decide DST gap and overlap resolution.
- [ ] Approve recurring task series/occurrence lifecycle, including complete, cancel, reopen and edit behavior.
- [ ] Decide conflict default and catch-up/retry/expiry defaults.
- [ ] Approve external sink configuration, security boundary and per-recipient idempotency contract.
- [ ] Reconcile accepted decisions in `docs/architecture/decisions.md` and update Product Definition.

## Test first — contract and domain tests

- [ ] Add temporal validation and serialization contract tests, including all-day local dates and timezone output.
- [ ] Add DST gap/overlap and timezone database update tests.
- [ ] Add recurrence parser, supported-subset, COUNT/UNTIL, EXDATE, monthly missing-day and override tests.
- [ ] Add recurring task occurrence identity and independent lifecycle/history tests.
- [ ] Add busy interval half-open, merge and continuous-defer tests.
- [ ] Add alarm planning, per-recipient partial-success and idempotency contract tests.
- [ ] Add concurrent tick, atomic claim, lease expiry and stale-claim fencing tests.
- [ ] Add crash/restart, catch-up, retry, sink timeout and delivery audit tests.
- [ ] Add migration preservation tests for existing tasks, versions, history, locks and project identity.
- [ ] Add Windows and Linux integration coverage for scheduler/process behavior.

## Implementation — only after decisions and tests are approved

- [ ] Implement additive SQLite migrations and typed task/event recurrence relationships.
- [ ] Implement task temporal fields and recurring task series/occurrences.
- [ ] Implement first-class events and participant/recipient records.
- [ ] Implement timezone conversion, all-day date semantics and recurrence expansion.
- [ ] Implement busy/agenda/overlap queries and conflict reporting.
- [ ] Implement alarms and per-recipient durable delivery records.
- [ ] Implement atomic tick planning, claims, dispatch, recovery and retry.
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
- [ ] Verify repeated and concurrent `todoing tick` runs do not create duplicate deliveries.
- [ ] Verify no project schedule data, database, routing key or delivery log is tracked by Git.
- [ ] Archive only after implementation evidence and main-spec synchronization.
