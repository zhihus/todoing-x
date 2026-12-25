## Implementation tasks

SQLite schema v4–v16, task temporal/calendar event API, IANA timezone initialization and DST resolution are implemented. The current migration head is `SCHEMA_VERSION = 16`; v12 adds fenced scheduler/delivery claims and a durable watermark, v13 adds immutable per-delivery recipient snapshots, v14 adds recovery audit and per-recipient summary outbox/attempt tables, v15 adds one-hop fallback delivery records, and v16 adds the durable API request-idempotency ledger. Alarm configuration CRUD, idempotent per-recipient delivery planning, atomic claims/fencing, attempt history, retry/backoff, recovery-window classification, atomic missed-delivery/summary/watermark persistence, recovery-summary dispatch/retry, and the one-shot tick lifecycle are implemented. JSON API v1 now exposes capability discovery, durable idempotency for mutating operations, delivery attempt history and manual retry; request/response envelope schemas and operation-dispatch contract tests passed full Linux/Windows CI Run #1520. `todoing tick` uses `--recovery-threshold-seconds` (default 600; range 1–604800): ordinary delays remain eligible for normal delivery, while larger gaps enter recovery. Recovery summaries use durable per-recipient leases, fencing, stable idempotency keys and bounded retry; the full per-delivery audit remains in SQLite. Pre-upgrade SQLite Online Backup is implemented, including the v15→v16 gate. Recurrence parsing, timed/all-day expansion, single-occurrence override, both series-edit scopes, segment lineage/activation, EXDATE/status, durable occurrences and agenda/busy integration are implemented. CI Run #1467 passed the earlier baseline; v16/API changes were validated on Linux and Windows by CI Run #1521 (`2f0f277`). Architecture and product decisions are closed; single-occurrence override and series preview/commit responsibilities remain separate. The remaining work is in reminders/delivery, scheduler, security and other unchecked tasks; no further product approval is required for decisions already recorded.

### 1. Tests first

- [ ] Add API contract tests for required UUIDv4/UUIDv7 mutation request IDs, malformed UUID rejection before reservation, and read-only requests without request IDs.
- [x] Add tests for system IANA timezone detection, project timezone persistence/explicit override, and timezone-change warning without automatic project-timezone mutation.
- [x] Add OS country/region discovery tests and explicit handling for unreliable or unmappable system settings. Locale candidates remain unconfirmed; unmappable values produce `unknown`, and persisted detection baselines are validated.
- [x] Add temporal validation and serialization tests, including all-day local dates and timezone output. Covered timed RFC3339 values, local-date round trips, exclusive end dates, invalid dates and all-day duration rejection.
- [x] Add DST gap/overlap resolver tests, including Europe/Berlin transitions and the non-hour Australia/Lord_Howe transition.
- [x] Add regional TZDB transition tests for Africa/Casablanca and Pacific/Auckland; all-day tests cover inclusive start/exclusive end, shifted query windows, EXDATE, multi-day duration and leap-day fallback. CI Run #1407 passed on Linux and Windows.
- [x] Add unit tests for date-native all-day recurrence expansion: exclusive query end, exclusive occurrence end, duration, COUNT and EXDATE.
- [x] Add API/storage tests for durable all-day occurrence creation, bounded materialization, local-date identity, repeated-expansion idempotency, date overrides, exclusion, status transitions, agenda and busy intervals. Busy fixture explicitly enables `time_blocking`; task default remains false.
- [x] Add focused tests proving single-occurrence override and series-edit preview/commit are separate paths: override changes exactly one occurrence; preview is read-only; commit accepts only the exact non-stale proposal; stale/ambiguous previews cause no mutation.
- [x] Add schema v10 linked recurrence-segment metadata and root-only task/event uniqueness; schema v11 adds segment activation; existing occurrences remain attached to their original segment.
- [x] Implement read-only `recurrence.series.edit.preview` for `this_and_following` and `series` scopes with deterministic fingerprint and pinned/new occurrence preview; single-occurrence edits remain on the existing override API.
- [x] Implement transactional `recurrence.series.edit.commit` with stale-preview recheck, exact-request idempotency, append-only audit, and no physical deletion.
- [x] Keep one-occurrence edits on the existing `recurrence.occurrence.override` operation; series preview/commit does not expose a duplicate occurrence scope.
- [x] Implement this-and-following edits using the selected last-unchanged original recurrence ID; pin all already materialized occurrences, including those after the boundary. Repeated splits are restricted to the latest active segment.
- [x] Implement whole-series edits while pinning every already-materialized occurrence, override, EXDATE, planned delivery, and lifecycle history. Prior child segments are deactivated, not deleted.
- [x] Add focused unit tests for the pure recurrence parser/date-only expansion core: constrained grammar, COUNT/UNTIL, EXDATE, weekdays holiday coverage, ordinal weekdays, monthly missing-day and leap-day policies. Windows/Linux CI passed.
- [x] Add recurring task series identity, independent occurrence lifecycle/history, EXDATE/override behavior and idempotent bounded timed-expansion tests.
- [x] Add preview/commit tests for both series scopes (`this_and_following`, `series`), including all-day dates, DST gap resolution, bounded expansion, invalid boundary and stale-preview rejection.
- [x] Add tests proving completed/in-progress history and materialized future occurrences/overrides are preserved during series edits; ambiguous edits return `needs_input` without mutation.
- [x] Add focused agenda, busy interval, half-open overlap and non-blocking mutation-warning API tests. Continuous-defer behavior remains pending.
- [x] Add alarm planning, recipient snapshots, per-recipient partial-success and stable delivery-idempotency tests. Verified by `multi_recipient_planning_is_idempotent_and_partial_success_is_isolated`; CI Run #1412 passed on Linux and Windows.
- [x] Add recovery-window, summary aggregation, atomic watermark and duplicate-summary prevention tests. Covers half-open bounds, ordinary tick delay vs downtime threshold, one summary per recipient despite snapshot changes, latest snapshot selection, atomic rollback on audit failure, and stale-window duplicate prevention. CI Run #1427 passed OpenSpec validation, formatting, Clippy, full Rust tests, SQLite locking, Linux/Windows release packaging and smoke tests.
- [x] Add concurrent tick, atomic claim, lease expiry and stale-claim fencing tests. Concurrent watermark commits have a single CAS winner; simultaneous claimers receive distinct rows; injected failure rolls back the entire claim transaction; natural lease expiry records an abandoned attempt, applies backoff, and fences stale complete/fail calls after reclaim. CI Run #1431 passed Linux and Windows.
- [x] Add crash/restart, retry schedule/classification, sink timeout and delivery-audit tests. Reopening the store preserves the sending lease, delivery identity and attempt history; expired work is retried with the same idempotency key. Existing tests cover exact backoff, permanent/transient classification, append-only attempts and no implicit fallback for an unknown sink. Executable timeout is classified transient on Linux and Windows. CI Run #1435 passed.
- [ ] Add configured fallback delivery tests: terminal-only enqueue, independent delivery/idempotency/attempt history, no fallback without explicit configuration, and no recursion. Depends on the fallback outbox implementation below.
- [x] Add pre-upgrade SQLite backup-gate tests for schema transitions v1→v2 and v2→v3, including backup manifests and integrity metadata. Verified in CI on Windows and Linux.
- [x] Add SQLite v3-to-v4 migration test with backup-gate and existing-data preservation. Windows/Linux CI Run #752 passed.
- [ ] Add migration failure/restart and checksum-mismatch recovery tests.
- [x] Add a representative schema-v3 database migration test with tasks, labels, commit refs, versions, external references, reviews and operation history; verify v3→v4→v5→v6→v7 backups and an unchanged independent source copy.
- [x] Add JSON API v1 schema/contract tests for every machine operation, `needs_input`, request idempotency, delivery history and manual retry. Request/response schemas, 62-operation registry/dispatch contract, capability discovery, write-idempotency ledger, delivery history and manual retry passed full Linux/Windows CI Run #1520 (`4b8f301`).
- [x] Add a legacy API v1 compatibility fixture covering the pre-existing store/task request envelope and response fields; the repository had no prior API contract fixture (the only existing fixture was unrelated Python index data).
- [ ] Add authorization, OS actor identity, ACL and secret-redaction tests.
- [ ] Add Windows and Linux integration tests for filesystem permissions, process locking and scheduler behavior.

### 2. Implementation

- [x] Implement the pre-upgrade SQLite Online Backup gate for existing schema transitions v1→v2 and v2→v3. Verified in CI on Windows and Linux.
- [x] Implement additive SQLite schema v4 migration and required indexes.
- [x] Implement task temporal fields API and first-class calendar event create/read/update/list/cancel operations, including ordered participants and append-only event audit records.
- [x] Add schema v5 storage for ordered event participants and immutable event audit history; migration uses the mandatory v4→v5 backup gate.
- [x] Implement system IANA timezone detection and project timezone persistence at init (.todoing/timezone.toml), including --timezone-id override and warnings when the system timezone changes; never change the project timezone automatically.
- [x] Implement IANA TZDB local-time resolution: DST gaps shift by the gap size and overlaps choose the first occurrence.
- [ ] Implement OS country/region discovery and remaining all-day date semantics.
- [x] Implement constrained recurrence parsing, timed expansion, stable occurrence identity, EXDATE/override operations, occurrence lifecycle/history and idempotent bounded timed-series expansion.
- [x] Implement all-day recurrence API creation, bounded expansion/materialization, local-date override, exclusion and status operations using start_date/end_date (not UTC timestamps). Schema v9 enforces strict date-only override shape.
- [x] Integrate materialized all-day occurrences into agenda and busy interval queries; local dates resolve through the series IANA timezone and DST resolver.
- [x] Implement `recurrence.series.edit.preview/commit` for `this_and_following` and `series` scopes only; single-occurrence edits remain exclusively on `recurrence.occurrence.override`.
- [x] Implement agenda, busy-interval and overlap queries; allow overlaps and report conflicts. Recurrence query integration includes materialized timed and all-day occurrences; bounded series expansion is an explicit operation, not yet scheduler-driven.
- [x] Implement holiday dataset download, local versioning and explicit refresh. Nager.Date coverage for each configured project country/region and supported year remains a separate verification task; enable holiday-based WEEKDAYS only where coverage is confirmed, otherwise fail closed with `holiday.coverage_missing`.
- [x] Add Nager.Date v4 payload validation and tests for Public-only filtering, national/subdivision applicability and year/country mismatch rejection.
- [x] Add immutable SHA-256 source-payload versions, atomic current pointer, cache integrity checks and failed-refresh preservation tests.
- [x] Add explicit `holidays refresh/status` CLI, local-only calendar loading and `store.info` coverage/version metadata.
- [x] Add explicit post-init `region set/status` commands so users can confirm/change subdivision without altering timezone or system-detection baseline.
- [ ] Validate configured subdivision codes against the official ISO 3166-2 registry and verify Nager.Date regional coverage before marking a region/year dataset complete.
- [x] Implement multi-year local holiday calendar range loading with a combined version and fail-closed coverage; verify that a missing year rejects the whole range.
- [ ] Wire the verified multi-year local calendar loader into the eventual scheduler/tick execution path; missing any year must remain fail-closed.
- [x] Implement alarms, recipient snapshots and durable per-recipient delivery records.
- [x] Implement `todoing tick`: atomic planning/claims, dispatch, recovery summaries, deduplication and retry. Recovery summary claims and attempts are durable; dispatch is outside transactions; retries preserve batch identity and idempotency key.
- [ ] Implement explicit one-hop fallback outbox: store fallback route in the immutable recipient snapshot, enqueue atomically with terminal primary failure, use a separate delivery identity/idempotency key and attempt history, and prohibit fallback recursion.
- [ ] Implement the `todoing.sink.v1` command/webhook adapters and their execution, network and secret-handling protections.
- [ ] Implement acknowledgement, completion, snooze and skip actions with immutable audit history.
- [ ] Implement trusted local actor context, role permissions, OS ACL enforcement and mutation audit.
- [ ] Implement request-level idempotency and the complete non-interactive CLI/JSON API v1, including capability discovery and structured `needs_input`. Partial: a durable idempotency ledger, capability discovery and delivery history/retry exist, but this is not yet contract-complete. Current gaps: UUIDv4/v7 validation and required mutation request IDs are implemented but await CI; ledger scope still omits operation and OS-authenticated actor identity; the processing claim, mutation and response persistence are separate transactions; per-operation request/response schemas are absent; `needs_input` omits required options/context and uses a nested success payload; capability discovery omits required limits and security/schema metadata. The normative requirements are expanded in `specs/machine-client-access/spec.md`. `store.init` and `store.migrate` remain documented bootstrap exceptions. CI Run #1521 passes the current tests but does not close these specification gaps.
- [ ] Finish user-facing documentation and migration/recovery guidance. API and architecture documentation now cover series preview/commit, schema v10/v11 segment behavior and the `time_blocking` prerequisite.

### 3. Verification and completion

- [x] Re-run `openspec validate --all` and JSON API schema validation after the current specification corrections; GitHub Actions CI Run #46292720863 passed on the updated `develop` HEAD (`eb86595`).
- [x] Run formatting, Clippy and the full Rust test suite on Windows and Linux (CI Run #46268532559).
- [x] Run relevant Windows and Linux CI integration, release-build, install and smoke-test jobs (CI Run #46268532559).
- [x] Verify API v1 compatibility with a checked-in legacy request/response contract fixture (added because no API fixture existed previously).
- [x] Verify migration using a copy of a representative pre-change v3 database; preserve and hash-check the source snapshot.
- [x] Verify repeated and concurrent `todoing tick` runs do not create duplicate deliveries or recovery summaries. Concurrent-run test confirms one missed-delivery audit and one recipient summary; repeated tick creates neither again.
- [x] Verify project schedule data, databases, routing keys and delivery logs are never tracked by Git. All project runtime state is stored under `.todoing/`; the root ignore rule excludes it, and init/migrate fail closed if `.todoing/` is tracked or not ignored. `src/git_safety.rs` tests cover ignore creation, tracked-data rejection and non-Git directories; the shared Windows/Linux CI runs these tests.
- [ ] Archive the change only after implementation evidence exists and completed delta requirements are synchronized into main specs.

