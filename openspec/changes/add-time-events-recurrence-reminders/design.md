# Design: project-local scheduling and reminder processing

## Domain boundaries

Keep tasks and events as distinct entities. Tasks retain their current lifecycle, versions, history, dependencies and locks. Events represent calendar commitments and have their own cancellation/history semantics. Shared scheduling services operate on typed task/event references; avoid unenforced polymorphic foreign keys.

A deadline does not reserve time. Only an explicitly blocking task interval and active event intervals contribute to busy calculations.

## Temporal model and timezone discovery

- Timed values are instants stored canonically in UTC; each scheduled entity and recurrence series also stores an IANA TZID.
- At project initialization, detect the operating system's country/region settings and configured timezone. Map the OS timezone identifier to an IANA TZID using platform-supported mapping data.
- The detected OS timezone is authoritative for local time. Use the IANA timezone database for actual transition rules, including region-specific exceptions; never derive DST rules from a country label or hard-code a country default.
- If the OS timezone cannot be mapped reliably, request user selection/confirmation. Do not silently guess from IP or machine location.
- Recurrence rules preserve local DTSTART and wall-clock time; expand in local time and resolve each occurrence to UTC.
- All-day values are local calendar dates with an exclusive end date, not UTC-midnight timestamps.
- Existing unscheduled tasks keep null temporal fields.
- DST transition rules come from the selected IANA TZID. For nonexistent local times, shift forward by the DST gap; for ambiguous local times, select the first occurrence. Use the selected IANA TZID's regional rules.

## Recurrence and occurrence identity

Use a constrained, explicitly documented RRULE subset: DAILY, WEEKLY with BYDAY, MONTHLY with BYMONTHDAY, plus WEEKDAYS/WEEKEND input aliases, COUNT or UNTIL, EXDATE and one-occurrence overrides. Reject unsupported parts with stable errors; do not claim full RFC 5545 compatibility.

A recurring task is one logical task/series in the user-facing interface and a set of stable occurrence instances internally. Each occurrence has independent task lifecycle state and history; completing today's occurrence must not complete the series or future occurrences. The series definition owns recurrence configuration. Overrides are keyed by the original recurrence ID and do not change that identity. Editing one occurrence affects only that occurrence; editing the series changes the recurrence definition and applies prospectively according to an explicitly documented edit policy. Snooze creates a one-off delivery and never edits the recurrence rule.

Expansion is bounded by query and planning horizons. Persist alarm-bearing occurrences before they can become due, with uniqueness constraints preventing duplicate materialization.

## Busy intervals and conflicts

Use half-open intervals `[start, end)`. Merge overlapping or touching intervals when calculating a continuous busy window. For `defer_until_free`, defer to the end of the entire merged blocking interval, then re-evaluate on the next tick because new conflicts may have appeared.

Default conflict behavior is allow-and-report: persist the proposed item and return a warning containing all detected conflicts. Do not reject creation by default. Keep detection and reporting modular so the conflict algorithm can be refined without changing the domain model. A future explicit reject mode may be added, but is not the default.

## Reminder processing and recovery

Use a durable SQLite outbox with one delivery record per recipient. Each recipient has independent status, attempts, claim/lease, errors, acknowledgement and completion. A failed recipient must not cause a successful recipient to be resent.

The initial scheduler is `todoing tick --now <RFC3339>`, invoked by an OS timer. Tick must be safe to run concurrently:
1. plan missing occurrences idempotently;
2. evaluate due deliveries and busy policies;
3. atomically claim bounded deliveries with per-delivery claim token/lease and fencing;
4. commit before invoking external processes/network;
5. record sink result only if the claim token is still current;
6. recover expired claims and apply retry policy.

Do not reuse task locks for scheduler or delivery claims. No process/network call may run inside a SQLite write transaction.

After downtime, do not dispatch every stale reminder as an individual message. Group missed reminders into one separate recovery summary per recipient, containing the number of missed reminders and categorized reasons (for example: machine/service unavailable, expired by policy, or suppressed by busy policy). Preserve each original reminder's missed status and reason in the audit log. The summary itself must be durably tracked and idempotent so recovery ticks do not send duplicate summaries.

Delivery to the sink is at-least-once. A crash after sink acceptance but before local success commit may cause a retry. The stable idempotency key identifies one logical alarm + occurrence + recipient delivery; all retries of that delivery reuse the same key. The sink/adapter must deduplicate by this key to prevent duplicate user-visible messages.

Busy policies:
- `deliver_anyway`: dispatch at scheduled time;
- `skip`: record a terminal skip and reason;
- `defer_until_free`: remain pending until the end of the continuous merged busy interval; re-evaluate before dispatch.

Retry/backoff uses 1/5/15/30 minutes, then 1/2/4/8/16 hours; 10 total attempts per cycle including the initial attempt. Network/timeout/HTTP 408/429/5xx are transient; other 4xx and invalid configuration are permanent unless explicitly classified by the adapter. Manual retry starts a new audited cycle while retaining logical delivery identity and outbound idempotency key. Recovery summaries cover the interval from the last successful tick to the current tick; a failed summary retry reuses the same summary identity.

## External sink boundary

Todoing emits a versioned JSON payload to a configured executable with fixed arguments or an HTTP webhook. Avoid shell-string interpolation; use safe argument passing and bounded timeouts. Validate executable/URL against explicit configuration. Never log secrets or opaque recipient routing keys.

The payload includes a stable per-recipient idempotency key. A separate adapter may translate the generic payload to Telegram Bot API and must implement deduplication for that key. Todoing itself remains transport-agnostic.

## Machine clients and agent access

Agents are ordinary Todoing clients, not entities orchestrated by Todoing. Every task, event, recurrence, alarm, recipient, schedule-query and delivery operation required by this change MUST be available through the documented JSON API; equivalent non-interactive CLI commands MUST be provided where applicable. API calls MUST never block waiting for terminal input. When user intent is required (for example, choosing how to resolve a missing monthly date), return a structured needs_input result with a stable code, explanation, options and relevant context, and do not apply the unresolved mutation. Explicitly approved defaults remain applicable.

Every mutation MUST carry a trusted actor context and request/correlation identity into the audit record. The audit MUST identify the actor and client, timestamp, operation, target and outcome; material changes MUST retain a structured before/after diff. Mutating API requests MUST support idempotency keys so retries cannot apply the same effect twice. Reusing a key with a different normalized payload MUST return a stable conflict error. API request idempotency is distinct from outbound delivery idempotency.

Agents MUST be able to inspect delivery status/history and invoke manual retry for eligible failed deliveries. Retry MUST preserve the delivery's logical identity and delivery idempotency key while creating an auditable retry attempt. All operations remain project-scoped and subject to an explicit authorization policy. The local trust boundary, OS-derived actor identity and Reader/Agent/Operator/Owner permission matrix are defined in `docs/architecture/time-events-technical-contracts.md`; unknown roles are denied by default. Same-OS-user process isolation is out of scope. Product confirmation behavior is settled: archive tasks instead of deleting them; apply an authorized operation when domain rules determine one unambiguous outcome; otherwise return `needs_input` and make no mutation.

Todoing does not register, dispatch, schedule or supervise agents. Tick dispatches reminders only. Do not add agent registry, heartbeat, agent sessions, role orchestration, handoff or agent-run lifecycle to this change.

## API and storage

Extend JSON API v1 additively. Keep the existing envelope and numeric `api_version: 1`. Add per-operation request/response schemas, capability discovery and stable error codes. New operations cover event/task scheduling, recurrence, alarms, recipients, agenda, busy/overlap, tick, delivery status/history, acknowledgement, completion, snooze, skip and manual retry. All mutations support request-level idempotency and trusted actor attribution. Machine clients receive structured needs_input responses instead of interactive prompts.

Use additive numbered SQLite migrations after inspecting the current migration head. Preserve existing rows and task invariants. All schedule and delivery state remains inside the project-local private `.todoing/` store.

## Test-first and platform coverage

Write automated tests before implementation tasks. Cover OS timezone discovery and mapping, regional TZDB transitions, DST gaps/overlaps, recurrence boundaries, occurrence lifecycle, all-day dates, interval merging, allow-and-report conflicts, concurrent ticks, claim expiry/fencing, per-recipient partial failure, stable idempotency across retries, recovery-summary aggregation/deduplication, process crash/restart, sink timeout, migration preservation and Windows/Linux behavior.

## Remaining implementation contract

Before implementation, implement and verify the normative technical contracts in `docs/architecture/time-events-technical-contracts.md`, including backup/restore, ACL, API schemas, recurrence, delivery and migration tests. Do not reopen accepted product decisions without an explicit product-owner decision.


## Owner-approved behavioral decisions (2026-11-29)

These decisions override any conflicting provisional examples above:

- Project timezone is detected from OS timezone and country/region at init, mapped to IANA TZID. Later OS timezone changes only produce a warning; project timezone is changed only by explicit user action.
- DST gap: shift forward by the gap. DST overlap: choose the first occurrence. Use regional TZDB rules.
- Monthly recurrence on day 28 means literal day 28. For day 29/30/31 when absent, ask whether to interpret as last day; if declined, skip the missing month. Annual 29 February asks the user; default in non-leap years is 28 February, with 1 March and skip as alternatives.
- One series is shown in UI; internal occurrences have independent lifecycle/history. Editing options are one occurrence, this and subsequent occurrences, or whole series. Series changes affect future occurrences; completed history is immutable. Already materialized occurrences, including incomplete future occurrences, are preserved at their existing dates and attributes; see the normative series-edit contract.
- Overlaps are allowed and returned as warnings; do not reject by default.
- Recovery batch is bounded by the last successful tick and current tick. It yields one summary per recipient; an unsuccessful summary retry reuses the same summary identity. Individual missed records and reasons remain auditable.
- Per-recipient delivery; recipient snapshots are immutable for an already-created delivery. Changed recipient lists affect only future deliveries.
- Trigger types: absolute, relative to start, relative to end. Reschedule pending deliveries; cancel unsent deliveries when the source is cancelled.
- Busy policy defaults to deliver anyway; skip and defer-until-free are per-alarm alternatives.
- Retry: maximum 10 attempts per cycle with the defined backoff and transient/permanent classification; manual retry starts a new audited cycle while preserving logical delivery identity. History is indefinite by default; explicit cleanup only.
- Legacy reminder-file import is not part of this new functionality; no historical source file exists or is required.
- Command/webhook safety: no shell interpolation, URL/SSRF validation, execution/response bounds and secret redaction.

## Agent autonomy boundary

Agents are ordinary clients of Todoing and must be able to use the complete task, event, schedule, recurrence, reminder and delivery interface through non-interactive CLI/JSON API. Todoing does not register, dispatch or supervise agents; tick dispatches reminders only. Client authentication, trusted actor attribution, permission rules and confirmation policy are specified as machine-client contracts, not as an agent orchestration subsystem.


## Owner-approved operation behavior (2026-11-29)

- Task records are not physically deleted. Agents use archive and restore operations.
- An authorized agent proceeds without a separate confirmation when the applicable domain rule determines one unambiguous result.
- A recurrence-series edit follows its selected scope and boundary rules. If the treatment of any affected occurrence is not uniquely determined, return structured `needs_input`; do not partially update the rule or occurrences.
- This is not an agent approval workflow. Todoing remains a client-facing domain service, not an agent orchestrator.


## Resolved technical contracts

The normative decisions T1–T11 are in docs/architecture/time-events-decisions.md.

- Recurrence remains a constrained subset, not full RFC 5545. DTSTART is included when matching and counts as occurrence one. COUNT and UNTIL are inclusive and mutually exclusive. EXDATE suppresses an occurrence unless a specific override exists; override wins and preserves the original recurrence ID.
- Materialized future occurrences, overrides and planned deliveries remain unchanged after series edits. The new rule applies only beyond the preserved materialized horizon and selected boundary. The client previews the affected set. Ambiguity returns needs_input with no mutation.
- Holiday data is local and versioned by country/region/year. During implementation, verify Nager.Date coverage for each configured project country/region and supported year. Enable holiday-based WEEKDAYS only where coverage is confirmed; otherwise fail closed with holiday.coverage_missing.
- Retry uses the agreed sequence 1/5/15/30 minutes, then 1/2/4/8/16 hours; 10 total attempts. Network, timeout, HTTP 408/429/5xx are transient; other 4xx and invalid configuration are permanent unless the adapter explicitly classifies otherwise. Exhausted records remain in dead-letter history. Manual retry is auditable and retains logical delivery identity/key.
- Recovery summaries are per recipient with deterministic identity. Partial success never resends to successful recipients. Fallback occurs only after terminal failure, on an explicitly configured channel, with one hop and no recursion.
- Sink contract is todoing.sink.v1. Executables require absolute allowlisted paths and argument arrays; no shell. Webhooks require HTTPS and explicit host allowlisting; private/reserved destinations are blocked after DNS resolution and on every request. Secrets are referenced, not logged or persisted in plaintext.
- SQLite changes are additive and transactional. The actual migration head must be inspected in source; sqlite-schema-v1.sql is only the v1 baseline.
- Local OS permissions are the initial trust boundary; actor_id is attribution, not authentication. No network API exposure is introduced.
- Windows and Linux are mandatory targets; migration recovery uses a verified snapshot, not assumed reverse SQL.


### Holiday data provider
Use Nager.Date Community API v4 as the initial source for downloadable public-holiday data. Todoing stores the downloaded country/year and first-level subdivision data locally with source/version metadata. Tick never calls the provider. Only Public holidays affect WEEKDAYS. Missing coverage returns needs_input. The provider documents country and ISO 3166-2 first-level subdivision coverage and an MIT-licensed repository; city/district-specific calendars are not supported. Reassess provider API and license before implementation.


## Normative technical contract (owner-authorized, 2026-11-29)

The detailed normative decisions are maintained in `docs/architecture/time-events-technical-contracts.md`. This section supersedes provisional statements above that say exact retry intervals, recurrence boundaries, holiday provider behavior, local authentication/permissions, sink schema or migration backup behavior remain open.

- Recurrence grammar, DTSTART/COUNT/UNTIL/EXDATE/override semantics, ordinal weekdays and materialized-occurrence preservation are defined in the technical-contracts document and recurrence spec.
- Retry is 10 attempts per cycle including the initial attempt; manual retry starts a new audited cycle but retains the logical delivery ID and outbound idempotency key.
- Recovery batches use `(last_successful_tick_at, current_tick_at]`, atomically persist missed records/watermark, and isolate summary delivery per recipient.
- Holiday data is a locally versioned Nager.Date Community API v4 dataset; only Public holidays are excluded, tick is offline, and missing coverage returns needs_input.
- Sink contract is todoing.sink.v1 with explicit JSON request/response, bounded execution, executable/host allowlists and SSRF controls.
- SQLite schema upgrades require a verified SQLite Online Backup snapshot before any migration; failure of the gate prevents migration.
- Local trust uses OS-derived UID/SID, owner-only permissions and explicit Reader/Agent/Operator/Owner roles. actor_id is attribution only; same-OS-user process isolation is not provided.
- Mutating API requests use durable request_id idempotency, separate from outbound delivery idempotency.
- Legacy reminder-file import is explicitly out of scope. Todoing creates its calendar, schedules and reminders as new project-local data; there is no historical reminders.txt source to inspect or migrate.

Architecture decisions are closed; implementation and verification tasks remain. Do not mark runtime features complete based only on these documents.

## Occurrence override and series-edit contracts

Single-occurrence editing and recurrence-series editing are separate mechanisms with no overlapping write path.

### Single occurrence: immediate override

- `recurrence.occurrence.override` remains the sole operation for changing one existing occurrence. It is an immediate, atomic mutation; it does not change the series rule and does not require series-edit preview/commit.
- The operation uses the original `recurrence_id` as stable identity. The override replaces the occurrence's effective attributes while retaining that identity; EXDATE plus override still produces exactly one moved occurrence.
- It MUST use the existing override validation, lifecycle restrictions, date/timestamp shape validation, append-only occurrence history and request idempotency. Completed, skipped and in-progress occurrences are immutable. A cancelled occurrence may be restored only through the existing explicit override behavior when its recurrence ID is excluded.
- This direct operation is not an alternate way to change a series. It MUST reject series-rule fields and MUST NOT create, delete or move any other occurrence.

### Series: preview then commit

Series-level edits use a two-step operation. Preview is read-only; commit is the only operation allowed to change the series definition.

- `recurrence.series.edit.preview` accepts `series_id`, `scope` (`this_and_following` or `series`), proposed rule/temporal definition, explicit half-open evaluation window and `max_results`. For `this_and_following`, `boundary_recurrence_id` is required and identifies the last original recurrence candidate that remains under the old rule. There is no `occurrence` scope: that is handled only by `recurrence.occurrence.override`.
- Preview returns a deterministic `preview_id`, a fingerprint of the current series and relevant recurrence state, the canonical proposal, effective DTSTART/boundary, and bounded lists of pinned occurrences and newly generated candidates. It performs no writes, including no materialization.
- `this_and_following` changes the recurrence definition prospectively after the selected boundary. The new rule's DTSTART is the first valid matching candidate after that boundary, resolved in the series timezone. The old recurrence identity through the boundary remains unchanged.
- `series` replaces the recurrence definition prospectively from the original DTSTART. It does not rewrite, delete or move any already materialized occurrence, override, EXDATE, planned delivery or lifecycle history.
- For both scopes, every already materialized occurrence remains pinned at its current dates and attributes, including occurrences after the selected boundary. New expansion skips recurrence identities already represented by preserved occurrences. It MUST NOT infer identity solely from matching timestamps.
- Preview MUST detect duplicate/colliding candidates, ambiguous mapping between old and new recurrence identities, invalid date policies and any result that cannot preserve identity safely. It returns structured `needs_input` with `mutation_applied: false`; it MUST NOT guess or partially change data.
- Commit receives `preview_id` and the complete canonical preview input unchanged: `series_id`, `scope`, boundary identifier when applicable, proposed definition, half-open evaluation window and `max_results`. In one IMMEDIATE SQLite transaction it reloads the series and relevant occurrences/overrides/EXDATE state, recomputes the preview and compares the deterministic fingerprint and affected-set assumptions before changing the series definition. If relevant state changed, return `recurrence.preview_stale` with no mutation; the client must preview again.
- The fingerprint covers the series definition and all materialized occurrence identities, dates, statuses and override/EXDATE state relevant to the bounded edit. Planned deliveries are never rewritten by this operation; deliveries already linked to pinned occurrences remain intact. A newly materialized occurrence or changed recurrence state that affects the evaluated set makes the preview stale.
- Preview records are ephemeral and need not be persisted. The deterministic `preview_id` binds series identity, current fingerprint and canonical proposal. Commit rejects a mismatched ID or proposal before mutation. Request idempotency protects repeated commit requests. No preview token may authorize another series or proposal.
- Commit updates only the series definition and its updated timestamp; it does not update occurrence rows, overrides, EXDATE rows, alarms, deliveries or history rows. The series-definition change itself is recorded in the operation audit in the same transaction.
- All-day series use local ISO dates and exclusive end dates. Timed series use the original IANA timezone and local wall-clock DTSTART; DST resolution remains the existing gap-forward/first-overlap policy.
- Every preview and commit is bounded by an explicit half-open date/time window and maximum occurrence count. Commit MUST fail closed if the complete affected set cannot be evaluated within those bounds.


## Scheduler recovery policy

`todoing tick` is a one-shot command and does not assume a resident scheduler process. The recovery threshold is explicit and configurable through `--recovery-threshold-seconds`; the default is 600 seconds and accepted values are 1–604800 seconds. A gap at or below the threshold is routine scheduling delay: overdue deliveries remain pending and are eligible for ordinary per-delivery dispatch. A gap strictly greater than the threshold is treated as scheduler downtime: pending deliveries scheduled in the half-open recovery window `(last_successful_tick_at, current_tick_at]` are audited and summarized per recipient instead of being sent individually. The threshold must be adjusted to the deployment's actual tick cadence; the default is a conservative starting policy, not an inferred schedule. One batch is created per recipient key and window. If that recipient's immutable routing snapshot changed during the window, the snapshot attached to the latest scheduled missed delivery is used for the summary; this keeps the summary identity independent of routing changes.
