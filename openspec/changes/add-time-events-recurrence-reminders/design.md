# Design: project-local scheduling and reminder processing

## Domain boundaries

Keep tasks and events as distinct entities. Tasks retain their current lifecycle, versions, history, dependencies and locks. Events represent calendar commitments and have their own cancellation/history semantics. Shared scheduling services operate on typed task/event references; avoid unenforced polymorphic foreign keys.

A task deadline does not reserve time. Only an explicitly blocking task interval and active event intervals contribute to busy calculations.

## Temporal model

- Timed values are instants stored canonically in UTC; each scheduled entity and recurrence series also stores an IANA TZID.
- Recurrence rules preserve local DTSTART and wall-clock time; expand in local time and resolve each occurrence to UTC.
- All-day values are local calendar dates with an exclusive end date, not UTC-midnight timestamps.
- Existing unscheduled tasks keep null temporal fields.
- DST behavior must be selected and tested before implementation. The architecture proposal currently suggests shifting nonexistent times forward by the gap and choosing the earlier offset for ambiguous times; these are proposals, not approved defaults.
- Project-local default timezone is configurable; `Europe/Ulyanovsk` is the proposed initial value, not a hard-coded global constant.

## Recurrence and occurrence identity

Use a constrained, explicitly documented RRULE subset: DAILY, WEEKLY with BYDAY, MONTHLY with BYMONTHDAY, plus WEEKDAYS/WEEKEND input aliases, COUNT or UNTIL, EXDATE and one-occurrence overrides. Reject unsupported parts with stable errors; do not claim full RFC 5545 compatibility.

A recurring task is a series plus stable occurrence instances. Each occurrence has independent task lifecycle state and history; completing today's occurrence must not complete the series or future occurrences. The series definition owns recurrence configuration. Overrides are keyed by the original recurrence ID and do not change that identity. Snooze creates a one-off delivery and never edits the recurrence rule.

Expansion is bounded by query and planning horizons. Persist alarm-bearing occurrences before they can become due, with uniqueness constraints preventing duplicate materialization.

## Busy intervals

Use half-open intervals `[start, end)`. Merge overlapping or touching intervals when calculating a continuous busy window. For `defer_until_free`, defer to the end of the entire merged blocking interval, then re-evaluate on the next tick because new conflicts may have appeared.

Conflict handling must be explicit per mutation/request. Proposed modes are allow-and-report and reject; do not silently discard a real-world commitment.

## Reminder processing

Use a durable SQLite outbox with one delivery record per recipient. Each recipient has independent status, attempts, claim/lease, errors, acknowledgement and completion. A failed recipient must not cause a successful recipient to be resent.

The initial scheduler is `todoing tick --now <RFC3339>`, invoked by an OS timer. Tick must be safe to run concurrently:
1. plan missing occurrences idempotently;
2. evaluate due deliveries and busy policies;
3. atomically claim bounded deliveries with per-delivery claim token/lease and fencing;
4. commit before invoking external processes/network;
5. record sink result only if the claim token is still current;
6. recover expired claims and retry according to policy.

Do not reuse task locks for scheduler or delivery claims. No process/network call may run inside a SQLite write transaction.

Delivery is at-least-once. A crash after sink acceptance but before local success commit may cause a retry. The stable idempotency key must identify one occurrence/alarm/recipient delivery; the sink must deduplicate it for effectively-once visible delivery.

Busy policies:
- `deliver_anyway`: dispatch at scheduled time;
- `skip`: record a terminal skip and reason;
- `defer_until_free`: remain pending until the end of the continuous merged busy interval; re-evaluate before dispatch.

Catch-up and retry defaults must be approved rather than inferred from examples.

## External sink boundary

Todoing emits a versioned JSON payload to a configured executable with fixed arguments or an HTTP webhook. Avoid shell-string interpolation; use safe argument passing and bounded timeouts. Validate executable/URL against explicit configuration. Never log secrets or opaque recipient routing keys.

A separate adapter may translate the generic payload to Telegram Bot API. Todoing itself remains transport-agnostic.

## API and storage

Extend JSON API v1 additively. Keep the existing envelope and numeric `api_version: 1`. Add per-operation request/response schemas, capability discovery and stable error codes. New operations cover event/task scheduling, recurrence, alarms, agenda, busy/overlap, tick, acknowledgement, completion, snooze and skip.

Use additive numbered SQLite migrations after inspecting the current migration head. Preserve existing rows and task invariants. All schedule and delivery state remains inside the project-local private `.todoing/` store.

## Test-first and platform coverage

Write automated tests before implementation tasks. Cover temporal validation, DST, recurrence boundaries, occurrence lifecycle, all-day dates, interval merging, concurrent ticks, claim expiry/fencing, per-recipient partial failure, process crash/restart, catch-up, sink timeout, idempotency, migration preservation and Windows/Linux behavior.

## Decision gates

Implementation MUST NOT begin until the product owner approves the product-boundary change and resolves:
1. timezone initialization/default and DST policy;
2. recurring task series/occurrence lifecycle and edit semantics;
3. catch-up/retry defaults and delivery expiry;
4. conflict defaults and exact busy-policy semantics;
5. sink configuration/security and per-recipient idempotency contract.
