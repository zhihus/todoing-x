## Implementation tasks

Schema v4 implementation and verification are complete; Windows/Linux CI Run #752 passed. Schema v5 adds event participants and immutable event history. Task temporal and calendar event API implementation added; CI verification pending for the task temporal and calendar API operations; latest implementation commit is `2c365a0`. Architecture and product decisions are closed in `docs/architecture/time-events-decisions.md` and `docs/architecture/time-events-technical-contracts.md`. The delta specs define the approved behavior. The remaining work is implementation and verification; no further product approval is required for the decisions already recorded.

### 1. Tests first

- [ ] Add OS timezone/country/region discovery and OS-to-IANA mapping tests, including unreliable or unmappable settings.
- [ ] Add temporal validation and serialization tests, including all-day local dates and timezone output.
- [ ] Add regional TZDB transition, DST gap/overlap resolver and timezone database update tests.
- [ ] Add recurrence parser and expansion tests for the supported grammar, DTSTART, COUNT/UNTIL, EXDATE, overrides, ordinal weekdays and missing calendar dates.
- [ ] Add recurring task series identity, independent occurrence lifecycle/history, and one/this-and-following/whole-series edit tests.
- [ ] Add tests proving completed history and materialized future occurrences/overrides are preserved during series edits; ambiguous edits return `needs_input` without mutation.
- [ ] Add busy interval, agenda, overlap-warning and continuous-defer tests.
- [ ] Add alarm planning, recipient snapshots, per-recipient partial-success and stable delivery-idempotency tests.
- [ ] Add recovery-window, summary aggregation, atomic watermark and duplicate-summary prevention tests.
- [ ] Add concurrent tick, atomic claim, lease expiry and stale-claim fencing tests.
- [ ] Add crash/restart, retry schedule/classification, sink timeout, fallback and delivery-audit tests.
- [x] Add pre-upgrade SQLite backup-gate tests for schema transitions v1→v2 and v2→v3, including backup manifests and integrity metadata. Verified in CI on Windows and Linux.
- [x] Add SQLite v3-to-v4 migration test with backup-gate and existing-data preservation. Windows/Linux CI Run #752 passed.
- [ ] Add migration failure/restart and checksum-mismatch recovery tests.
- [ ] Add JSON API v1 schema/contract tests for every machine operation, `needs_input`, request idempotency, delivery history and manual retry.
- [ ] Add authorization, OS actor identity, ACL and secret-redaction tests.
- [ ] Add Windows and Linux integration tests for filesystem permissions, process locking and scheduler behavior.

### 2. Implementation

- [x] Implement the pre-upgrade SQLite Online Backup gate for existing schema transitions v1→v2 and v2→v3. Verified in CI on Windows and Linux.
- [x] Implement additive SQLite schema v4 migration and required indexes.
- [x] Implement task temporal fields API and first-class calendar event create/read/update/list/cancel operations, including ordered participants and append-only event audit records.
- [x] Add schema v5 storage for ordered event participants and immutable event audit history; migration uses the mandatory v4→v5 backup gate.
- [ ] Implement OS timezone/country/region discovery, OS-to-IANA mapping, timezone conversion and all-day date semantics.
- [ ] Implement recurrence parsing/expansion, stable occurrence identity, exceptions, overrides and series-edit preview/behavior.
- [ ] Implement agenda, busy-interval and overlap queries; allow overlaps and report conflicts.
- [ ] Implement holiday dataset download, local versioning and explicit refresh. During implementation, verify Nager.Date coverage for each configured project country/region and supported year. Enable holiday-based WEEKDAYS only where coverage is confirmed; otherwise fail closed with `holiday.coverage_missing`.
- [ ] Implement alarms, recipient snapshots and durable per-recipient delivery records.
- [ ] Implement `todoing tick`: atomic planning/claims, dispatch, recovery summaries, deduplication and retry.
- [ ] Implement the `todoing.sink.v1` command/webhook adapters and their execution, network and secret-handling protections.
- [ ] Implement acknowledgement, completion, snooze and skip actions with immutable audit history.
- [ ] Implement trusted local actor context, role permissions, OS ACL enforcement and mutation audit.
- [ ] Implement request-level idempotency and the complete non-interactive CLI/JSON API v1, including capability discovery and structured `needs_input`.
- [ ] Update user, API, architecture and migration documentation.

### 3. Verification and completion

- [ ] Run OpenSpec validation after specification changes.
- [ ] Run formatting, linting and the full Rust test suite.
- [ ] Run relevant integration tests on Windows and Linux.
- [ ] Verify API v1 compatibility with existing contract fixtures.
- [ ] Verify migration using a copy of a representative pre-change v3 database; preserve the source snapshot.
- [ ] Verify repeated and concurrent `todoing tick` runs do not create duplicate deliveries or recovery summaries.
- [ ] Verify project schedule data, databases, routing keys and delivery logs are never tracked by Git.
- [ ] Archive the change only after implementation evidence exists and completed delta requirements are synchronized into main specs.
