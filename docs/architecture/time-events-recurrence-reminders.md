# Architecture: Time, Events, Recurrence and Reminders

**Status:** Product and architecture decisions are approved. Implemented baseline: task/event temporal fields, timezone/DST, recurrence and series editing, agenda/busy queries, local holiday cache, alarm delivery, scheduler/tick, sink adapters and schema migrations. Scheduler ticks now expand active recurrence segments through a rolling one-year window before planning alarm deliveries; missing holiday coverage remains fail-closed. See the OpenSpec task checklist for remaining verification and work.  
**Date:** 2026-11-29  
**Scope:** Extension of Todoing Core (Rust, SQLite, CLI and JSON API).  
**Related documents:** `target-architecture.md`, `implementation-contract.md`, `decisions.md`.  
**Decision rule:** This document proposes a coherent design. It does not silently amend the accepted Core contract or authorize implementation.

## 1. Purpose and product boundary

Todoing becomes the single local source of truth for tasks, scheduled events, recurrence, reminders, delivery state and acknowledgement history. The agent remains a client of Todoing through CLI/JSON; no LLM is invoked when an alarm becomes due.

The delivery transport remains external. Todoing decides **what is due, when, for whom and with what policy**; a configured command or webhook performs delivery. Todoing does not contain Telegram-specific code, cloud dependencies, a mobile client, calendar synchronization or a mandatory MCP layer.

This is a material expansion of the former task-only product boundary. The product owner approved project-local tasks, events and schedules on 2026-11-29; `docs/architecture/decisions.md` §1 records the superseding boundary.

## 2. Core architectural decisions

| Question | Proposed decision | Reason |
|---|---|---|
| Tasks and events: one table or separate? | Separate `tasks` and `events` tables. Shared scheduling behavior lives in application/domain services and shared recurrence/alarm tables. | Tasks and events have different lifecycle and invariants. A meeting is not a task; a task can have a deadline without occupying a time interval. Avoid a sparse `kind` table and nullable polymorphic payload. |
| Task time fields | Add nullable `start_at`, `due_at`, `end_at`, `all_day`, and `timezone_id` to tasks. | `due_at` is a deadline; `start_at/end_at` describe a planned work interval. Completion time remains a separate lifecycle timestamp, not `end_at`. |
| Event model | New `events` entity with required interval semantics, participants and notes. | Events represent commitments/occupancy independently of task completion. |
| Time representation | Persist instants in UTC; persist an IANA TZID on every scheduled task, event, recurrence series and alarm. Recurrence is evaluated in local wall time in that TZID. | UTC alone cannot preserve “09:00 every month” across DST or timezone-rule changes. |
| Default display timezone | Project setting `default_timezone` is detected from the operating system at project initialization and stored as an IANA TZID; callers may explicitly request another valid IANA TZID. A later OS timezone change raises a warning and does not silently change the project timezone. | Stable output for the owner and agent. Do not infer timezone from machine locale. |
| Recurrence | Store a constrained RRULE definition and generate occurrences on demand for bounded query windows. Persist exceptions/overrides and a durable occurrence ledger for alarms. | Avoid unbounded pre-materialization while retaining durable delivery state and stable occurrence identity. |
| Scheduler | First implementation: `todoing tick --now <RFC3339>` invoked by the OS timer. No always-running daemon in the initial release. | Fits the existing synchronous CLI, keeps process supervision outside Todoing and avoids a new service lifecycle. |
| Delivery state | Durable outbox/attempt tables in SQLite. State transitions occur transactionally; external delivery occurs outside the DB transaction. | Survives restart and avoids holding SQLite locks while a sink runs. |
| Delivery guarantee | At-least-once dispatch with a stable idempotency key. Exactly-once delivery cannot be guaranteed across an external side effect and local commit. | Honest failure semantics; sink must deduplicate repeated keys. |
| API | Additive operations to JSON API v1 under `event.*`, `schedule.*`, and `alarm.*`; no new mandatory transport. | Existing v1 envelope remains compatible. New request/response schemas and capability discovery are required. |

## 3. Domain model and semantics

### 3.1 Task scheduling

A task remains a task and keeps its existing ID, status, outcome, versions, history, dependencies, labels and locks.

- `start_at`: optional planned start instant.
- `due_at`: optional deadline instant; it does not reserve calendar time.
- `end_at`: optional planned end of a time block. It is not the actual completion timestamp.
- `all_day`: indicates a date-based schedule. All-day task dates are interpreted in `timezone_id`; they are not represented as an arbitrary UTC midnight.
- `timezone_id`: valid IANA TZID used to interpret and display the task's temporal values.

Actual completion should be recorded as `completed_at` (or an equivalent immutable history timestamp), not inferred from `end_at`.

Validation:
- If both `start_at` and `end_at` are set, `end_at > start_at`.
- `due_at` is independent of `end_at`; a task can be due before or after a planned work block.
- A task with only `due_at` does not occupy time and does not create a busy interval.
- A task with `start_at/end_at` may participate in busy/overlap queries only when explicitly marked as calendar-blocking. Proposed default: scheduled task blocks time when both values are present; this must be configurable per task or query if product review requires it.
- Existing tasks remain unscheduled with null temporal fields.

### 3.2 Events

An event is a first-class entity, not a task status.

Required:
- `event_id`, title, `start_at`, `end_at`, `timezone_id`, `all_day`, created/updated timestamps.

Optional:
- notes;
- participants (display name and optional contact/routing key);
- location text;
- recurrence-series reference.

Event invariants:
- Timed events require `end_at > start_at`.
- All-day events use local calendar dates and an exclusive end date; their UTC interval is derived using the event TZID.
- Events are not completed/cancelled through task outcomes. Event cancellation is a distinct event state and is retained in history.
- Participants are descriptive/routing data, not authenticated Todoing users.
- Events and scheduled tasks both contribute to busy intervals according to their respective flags/status.

### 3.3 Timezone rules

Store instants as UTC RFC 3339 / integer epoch representation consistently (implementation should select one canonical SQLite encoding; integer milliseconds is recommended). Store the IANA TZID separately on each temporal entity.

For recurrence:
1. Preserve the intended local wall-clock time and TZID in the recurrence definition.
2. Expand the recurrence in local calendar time.
3. Resolve each local occurrence to a UTC instant using the timezone database.
4. Persist the resolved UTC occurrence in the occurrence ledger when it enters the scheduling horizon.

DST policy must be explicit:
- Nonexistent local time during a spring-forward gap: shift forward by the gap to the first valid instant, unless a later product decision chooses “skip”.
- Ambiguous local time during a fall-back overlap: choose the earlier offset by default.
- Record the resolution policy/version in tests and document it in API behavior.

A timezone database update may change future UTC instants while preserving the local wall-clock rule. Already dispatched occurrences are immutable; pending, undispatched future occurrences may be recalculated under a controlled refresh operation.

All API responses containing local presentation values must include the UTC instant and TZID/local representation. The default CLI/agent rendering uses the stored project `default_timezone`. The project timezone changes only through an explicit user action.

## 4. Recurrence

### 4.1 Supported subset

Implement and validate only:
- `FREQ=DAILY`
- `FREQ=WEEKLY;BYDAY=...`
- `FREQ=MONTHLY;BYMONTHDAY=...`
- named aliases `WEEKDAYS` and `WEEKEND` as convenience inputs, normalized to the supported weekly form;
- `COUNT` or `UNTIL` (mutually exclusive);
- `EXDATE`;
- one-occurrence overrides.

Do not claim full RFC 5545 compatibility. Reject unsupported RRULE parts with a stable error code. Store a canonical normalized rule and the original local DTSTART/TZID.

For day 28, preserve the literal day-of-month meaning. For selected days 29, 30 or 31 when the date is absent in a month, ask whether the user intended the last day of the month. If confirmed, use a dedicated last-day rule; if declined, skip that month. For annual 29 February, ask what to do in non-leap years; default selection is 28 February, with 1 March and skip also available.

### 4.2 Occurrence identity and overrides

Each series has a stable `series_id`. Each generated occurrence is identified by:
- `series_id`;
- `recurrence_id`: original local DTSTART value for that occurrence, including TZID semantics.

An override is keyed by (`series_id`, `recurrence_id`) and may change start/end, title/notes, recipients or alarm configuration for that occurrence. The original recurrence ID never changes when the occurrence is moved. EXDATE suppresses an occurrence; an override replaces it. Conflicting EXDATE and override for the same recurrence ID is rejected.

Snooze is **not** a recurrence override. It creates a one-off alarm delivery schedule linked to the source occurrence and leaves the recurrence rule untouched.

### 4.3 Expansion strategy

Do not materialize an infinite series. Expand only bounded windows for:
- agenda/busy/overlap queries;
- alarm planning for a configurable look-ahead horizon;
- delivery catch-up after downtime.

Persist each alarm-bearing occurrence before it can become due. A unique constraint on series/recurrence/alarm identity prevents duplicate occurrence creation. Queries outside supported expansion limits return a clear range/limit error rather than silently truncating.

## 5. Alarms and recipients

An alarm belongs to a task, event or recurrence series and has:
- stable `alarm_id`;
- trigger: relative to occurrence start/end (ISO-8601 duration, e.g. `-PT30M`) or absolute instant;
- recipient list;
- busy policy: `skip`, `defer_until_free`, or `deliver_anyway`;
- enabled flag and optional message template/text.

Recipients are records with a stable local ID, display label and opaque routing key. Todoing stores the routing key but does not interpret it as a Telegram chat ID or contact a messaging service. A sink receives the recipients unchanged.

Multiple alarms per entity and multiple recipients per alarm are supported. Each alarm's recipient set and busy policy are independent.

For recurring entities, alarms are defined at series level and may be overridden for a single occurrence. An absolute alarm is valid only for a one-off entity/occurrence; reject ambiguous absolute alarms attached to an unbounded recurrence series.

## 6. Busy intervals and overlap

Busy queries return the union of:
- active events;
- scheduled tasks explicitly marked as blocking time;
- expanded recurring occurrences;
- one-occurrence overrides.

Use half-open intervals `[start, end)`: an item ending at 10:00 does not overlap an item starting at 10:00.

An overlap exists when `A.start < B.end AND B.start < A.end`. A deadline alone is not a busy interval.

Creation/update of an event or blocking task performs conflict detection in the same SQLite write transaction as the mutation. Support two modes:
- `allow`: save and return conflict details;
- `reject`: fail with `schedule_conflict`.

Proposed default is `allow` with explicit conflict reporting; a strict reject mode is available to callers. This avoids silently making it impossible to record a real-world commitment that already conflicts with another one. The caller must choose the policy explicitly for automated scheduling.

## 7. Durable reminder processing

### 7.1 State model

Use a transactional outbox with durable per-occurrence delivery records. Proposed states:

`planned → pending → dispatching → delivered`

Terminal/alternate states:
- `skipped` — suppressed by busy policy or user action;
- `cancelled` — source occurrence/alarm was cancelled before delivery;
- `failed` — retry policy exhausted; may be manually retried;
- `acknowledged` — user/recipient confirmed receipt;
- `completed` — user marked the underlying action done.

A delivery record includes `scheduled_at`, `next_attempt_at`, `attempt_count`, last error, delivery timestamps, recipient snapshot, policy decision and source occurrence identity.

### 7.2 Tick algorithm

`todoing tick --now <RFC3339>` runs one bounded cycle:

1. Acquire the scheduler lock using the existing database locking discipline (a dedicated singleton scheduler lease with fencing generation; do not reuse a task lock).
2. In a short write transaction, expand recurrence through the configured horizon and insert missing occurrence/alarm rows using unique idempotency keys.
3. Select due deliveries, evaluate busy policy, and atomically mark each as `pending`, `skipped`, or ready for dispatch. If policy is defer, set `next_attempt_at` to the end of the blocking interval and retain `pending`.
4. Claim a bounded batch by setting `dispatching`, incrementing attempt number and recording a claim token/lease. Commit.
5. Invoke the configured sink outside the transaction with the stable idempotency key.
6. In a new transaction, record success or failure, sink result and next retry time. A stale claim cannot overwrite a newer claim; fencing/claim token must match.
7. Release scheduler lease.

No network/process call is made while a SQLite write transaction is open.

### 7.3 Downtime and catch-up

On restart, tick discovers all due occurrences since the last durable planning watermark, not merely those inside a short polling window. Apply a configurable catch-up policy:
- deliver once if within `catch_up_window`;
- mark as skipped/expired if older than the window;
- include `late=true` and original `scheduled_at` in the sink payload.

For the supplied scenario, a 40-minute outage is within the default proposed 180-minute catch-up window: dispatch once with `late=true`. The unique occurrence/alarm key prevents duplicate row creation.

### 7.4 Busy policy

- `deliver_anyway`: dispatch at scheduled time even during a busy interval.
- `skip`: mark skipped and record the conflicting interval/reason.
- `defer_until_free`: persist as pending and set next attempt to the end of the blocking interval. Re-evaluate if another interval now blocks that time.

A pending delivery survives process restart. If the event is extended, cancelled or another conflict is introduced before dispatch, the policy is re-evaluated at the next tick.

### 7.5 Delivery guarantee and sink contract

The sink receives a payload equivalent to:

```json
{
  "idempotency_key": "occurrence-id:alarm-id:recipient-set-hash",
  "alarm_id": "alarm_...",
  "entity": {"kind": "event", "id": "evt_..."},
  "occurrence_id": "occ_...",
  "text": "Reminder text",
  "recipients": [{"id": "owner", "label": "Owner", "routing_key": "opaque"}],
  "attempt": 2,
  "scheduled_at": "2026-11-29T14:30:00Z",
  "late": true
}
```

The exact payload schema is versioned. Sink execution is configured as an executable plus fixed arguments or an HTTP webhook. Avoid shell-string interpolation; pass arguments and JSON via safe process APIs. Configure timeout, retry schedule, maximum attempts and allowed executable/URL. Do not expose secrets in logs or operation history.

A crash after the sink accepts a message but before Todoing commits `delivered` can cause another attempt. The sink MUST deduplicate `idempotency_key` to achieve effectively-once user-visible delivery. Without sink deduplication, semantics are at-least-once.

## 8. Acknowledgement, completion and snooze

Expose explicit operations:
- `alarm.acknowledge`: user/recipient accepted the reminder;
- `alarm.complete`: underlying action was performed;
- `alarm.snooze`: create a one-off delivery at now + duration;
- `alarm.skip`: suppress the selected delivery/occurrence with reason.

These are distinct facts. “Accepted” is not “done”. A medication reminder can therefore record scheduled, delivered, acknowledged, snoozed, skipped and completed states without a separate medical application. Todoing remains a general-purpose task/schedule system and does not model medical advice or dosage logic.

Snooze creates a new child delivery with a unique idempotency key, source occurrence reference, requested delay and actor. Repeated snooze is recorded as a new action; it does not rewrite the recurrence rule or original alarm time.

All acknowledgement/completion/snooze/skip actions append immutable audit history in the same transaction as their state changes.

## 9. Proposed SQLite schema additions

The following is a logical migration sketch, not final production DDL. Exact names/types/indexes/check constraints must be resolved in the migration design.

### 9.1 Existing `tasks` extension

Add nullable:
- `start_at_utc`;
- `due_at_utc`;
- `end_at_utc`;
- `all_day` (default false);
- `timezone_id` (nullable only for legacy unscheduled rows; required when any temporal field is set);
- `blocks_time` (default false).

Task versions must include these fields in canonical snapshots. Mutations, version snapshots and operation history remain atomic.

### 9.2 New tables

| Table | Purpose / key fields |
|---|---|
| `events` | `event_id`, title, notes, start/end UTC, all_day, timezone_id, status, location, created/updated. |
| `event_participants` | event_id, participant_id, display label, routing key; ordered membership. |
| `recurrence_rules` | rule_id, entity_kind, entity_id, canonical_rrule, local_dtstart, timezone_id, count/until, enabled. |
| `recurrence_exdates` | rule_id, recurrence_id; unique per occurrence. |
| `recurrence_overrides` | rule_id, recurrence_id, override payload, cancelled flag; unique per occurrence. |
| `alarms` | alarm_id, entity_kind/entity_id or rule_id, trigger_kind, relative_to, offset/datetime, busy_policy, enabled, message. |
| `alarm_recipients` | alarm_id, recipient_id, display label, opaque routing key, position. |
| `schedule_occurrences` | occurrence_id, rule_id, recurrence_id, resolved start/end UTC, timezone_id, source snapshot, unique(rule_id, recurrence_id). One-off entities also receive stable occurrence identity when alarms are attached. |
| `alarm_deliveries` | delivery_id, occurrence_id, alarm_id, status, scheduled_at, next_attempt_at, attempt_count, claim token/lease, recipient snapshot, idempotency key, late flag, delivered/acknowledged/completed timestamps, last error. |
| `alarm_delivery_attempts` | append-only attempt number, started/finished timestamps, sink result, error, idempotency key. |
| `schedule_history` | append-only event/alarm/occurrence actions, actor, timestamp, action, reason, before/after details. Alternatively extend `operation_history` with typed subject references after deciding whether its existing task_id FK can be generalized safely. |
| `scheduler_state` | singleton lease owner, fencing generation, lease timestamps, planning watermark and last successful tick. |

Do not use a generic `entity_kind/entity_id` reference without referential-integrity enforcement. The migration must either use separate typed link tables (`task_recurrence`, `event_recurrence`, `task_alarms`, `event_alarms`) or a shared schedule supertype with subtype FKs. Preferred initial implementation: typed link tables, because SQLite foreign keys can enforce them directly. The table list above is logical; final DDL should normalize the links accordingly.

### 9.3 Versioning and migrations

- Keep API envelope `api_version: 1` (numeric); additions are backward-compatible.
- Add per-operation schemas for every new operation and contract tests.
- Add a capability/version operation so agents can discover scheduling support instead of guessing from binary version.
- Increment SQLite schema version through the next unused numbered migration after inspecting the actual migration head; never edit an already released migration.
- Back up and verify the database before migration. Existing task IDs, versions, history and locks must remain valid.
- Existing rows receive null temporal fields and remain valid unscheduled tasks.
- Add migration rollback/recovery tests on Windows and Linux.

## 10. Proposed CLI and JSON API

The existing JSON envelope and one-request-per-process behavior remain unchanged. Operations below are namespaced additions; all responses are JSON and use stable error codes.

### Events

- `event.create`
- `event.get`
- `event.update`
- `event.cancel`
- `event.list`

Example:

```json
{
  "api_version": "1",
  "project_id": "project-id",
  "actor_id": "agent",
  "operation": "event.create",
  "args": {
    "title": "Приём",
    "start_at": "2026-11-29T18:15:00+04:00",
    "end_at": "2026-11-29T21:00:00+04:00",
    "timezone_id": "<project_iana_tzid>",
    "participants": [{"id": "owner", "label": "Владелец"}],
    "notes": ""
  }
}
```

### Scheduling and queries

- `agenda` — required `from`, `to`; optional `timezone_id`, `include_tasks`, `include_events`.
- `busy` — interval query returning merged busy intervals and source references.
- `overlap` — candidate interval/entity plus conflict policy.
- `schedule.recurrence.set`, `schedule.recurrence.get`, `schedule.recurrence.remove`.
- `schedule.occurrence.override`, `schedule.occurrence.exclude`.
- `schedule.next-alarms` — next due/pending alarms with local and UTC times.

Example agenda response data:

```json
{
  "api_version": "1",
  "ok": true,
  "data": {
    "timezone_id": "<project_iana_tzid>",
    "items": [{
      "kind": "event",
      "id": "evt_123",
      "title": "Приём",
      "start_at": "2026-11-29T14:15:00Z",
      "end_at": "2026-11-29T17:00:00Z",
      "local_start": "2026-11-29T18:15:00+04:00",
      "local_end": "2026-11-29T21:00:00+04:00",
      "timezone_id": "<project_iana_tzid>"
    }]
  }
}
```

### Alarms and scheduler

- `alarm.create`, `alarm.update`, `alarm.list`, `alarm.delete`.
- `alarm.acknowledge`, `alarm.complete`, `alarm.snooze`, `alarm.skip`.
- `alarm.delivery.list`, `alarm.delivery.retry`.
- `tick` / CLI `todoing tick --now RFC3339`.
- `scheduler.status`.

Every create operation accepts optional `idempotency_key`; when supplied, persist a unique key and return the original result for an identical retry. Reuse with a different canonical payload returns `idempotency_key_conflict`.

Proposed stable errors include:
`invalid_timezone`, `invalid_temporal_range`, `unsupported_recurrence_rule`, `recurrence_conflict`, `schedule_conflict`, `occurrence_not_found`, `alarm_not_found`, `delivery_not_due`, `delivery_claim_lost`, `sink_unavailable`, `sink_timeout`, `idempotency_key_conflict`, `scheduler_locked`, `range_too_large`.

## 11. Acceptance scenarios

The architecture must support these end-to-end tests without LLM execution:

1. **Weekday medicine reminders:** a local recurring rule produces the three expected daily reminders at 08:50, 13:30 and 18:30 in `<project_iana_tzid>`; no LLM is invoked.
2. **Busy interval:** event 18:15–21:00 conflicts with an 18:30 alarm; `skip`, `defer_until_free` and `deliver_anyway` produce their documented states.
3. **Monthly task:** “Показания счётчиков” recurs on day 24 at 09:00 and routes to two recipients.
4. **Downtime:** after a 40-minute outage, due alarms are delivered once with `late=true`; no duplicate delivery row is created.
5. **Single-occurrence move:** moving one recurring occurrence to 13:00 leaves the series rule unchanged.
6. **Timezone:** all agent-facing local values default to `<project_iana_tzid>`, while UTC instants remain present for unambiguous interchange.
7. **Restart:** pending delivery and retry state survive process termination and database reopen.
8. **Concurrent ticks:** two tick processes cannot dispatch the same delivery concurrently; stale claims cannot overwrite newer claims.
9. **Sink crash window:** repeated sink calls carry the same idempotency key.
10. **DST:** nonexistent and ambiguous local recurrence times follow the documented deterministic policy.

## 12. Delivery stages

Estimates are rough engineering ranges for one experienced Rust developer; they exclude product review, release waiting time and unknowns found during implementation.

| Stage | Scope | Estimate |
|---|---|---:|
| 0. Contract decisions | Confirm domain semantics, timezone/DST policy, task blocking, API naming, sink trust boundary. | 2–3 days |
| 1. Temporal foundation | Time types, IANA timezone support, task fields, event CRUD, migrations, versions/history, API schemas. | 4–7 days |
| 2. Recurrence | RRULE subset, expansion engine, EXDATE, overrides, occurrence identity and tests. | 5–8 days |
| 3. Agenda and conflicts | Agenda, busy, overlap, transactional conflict policy, CLI/JSON. | 3–5 days |
| 4. Alarm model | Alarms, recipients, delivery ledger, acknowledgement, completion, snooze, audit. | 4–6 days |
| 5. Scheduler and sink | Tick, scheduler lease, outbox claims, external command/webhook, retry/catch-up, idempotency. | 5–8 days |
| 6. Migration and hardening | reminders.txt importer, restart/concurrency/failure tests, Windows/Linux CI, docs and release. | 4–7 days |

**Total indicative estimate: 27–44 developer-days.** Recurrence and delivery correctness are the highest-risk areas; do not compress their test stages.

## 13. Risks and explicit trade-offs

1. **At-least-once vs exactly-once:** external side effects cannot be atomically committed with SQLite. Require sink idempotency; otherwise duplicates remain possible in the crash window.
2. **Timezone database changes:** future occurrences may shift in UTC after tzdata updates. Preserve local recurrence intent and record expansion provenance.
3. **RRULE subset:** partial RFC 5545 support can surprise users. Publish supported grammar and reject everything else.
4. **Polymorphic references:** generic `entity_kind/entity_id` pairs weaken foreign keys. Use typed link tables or a true shared supertype.
5. **Recurring conflict checks:** conflict detection can become expensive for large ranges. Bound query windows and index resolved occurrences.
6. **Task vs event semantics:** treating every deadline as busy creates false conflicts. Only intervals explicitly marked as blocking participate in busy queries.
7. **Recipient privacy:** routing keys may be sensitive. Restrict file permissions, redact logs, and avoid returning secrets in list operations.
8. **External command safety:** arbitrary shell strings are dangerous. Use explicit executable/argument configuration, controlled environment, timeouts and allowlists.
9. **Single-user assumption:** recipients are not Todoing accounts. No authentication or multi-user authorization is implied.
10. **Scope expansion:** this is a substantial new product capability, not a small task-field addition. Keep the delivery stages independently releasable.

## 14. Unresolved technical contracts before implementation

The product-boundary approval and behavioral decisions are complete. The following items are engineering contracts, not questions to reopen with the product owner unless technical analysis finds a genuine product ambiguity:

1. Final recurrence grammar: DTSTART semantics, COUNT/UNTIL inclusivity, EXDATE/override precedence and ordinal-weekday syntax.
2. Series edits: treatment of already materialized but incomplete future occurrences when the rule or boundary changes.
3. Holiday calendar: source, regional coverage, update policy and behavior when data is unavailable or incomplete.
4. Delivery retries: exact delay schedule, transient/permanent error classification, dead-letter behavior and manual retry semantics.
5. Recovery summaries: aggregation and retry identity when delivery succeeds for only some recipients.
6. Sink contract: payload schema/versioning, executable and URL allowlists, SSRF defenses and secret injection.
7. Legacy import: exact `reminders.txt` grammar and deterministic deduplication key.
8. Storage/API: inspect actual migration head; finalize DDL, indexes, schemas and stable error codes.
9. Machine identity: OS-derived local actor identity for audit and request idempotency.
10. Platform acceptance: Windows/Linux matrix and migration rollback/recovery behavior.

The product decisions are closed. Implementation is partial: recurrence, calendar and query capabilities are implemented; alarm/delivery/tick and sink integration tests remain open. Application-managed actor authorization and filesystem ACL checks are out of scope. The authoritative implementation checklist is `openspec/changes/add-time-events-recurrence-reminders/tasks.md`.


## 12. Уточнения, согласованные владельцем продукта (2026-11-29)

Ниже приведены обязательные уточнения к предложениям выше. При противоречии этот раздел и `docs/architecture/time-events-decisions.md` имеют приоритет над более ранними формулировками документа.

- **Часовой пояс проекта:** при инициализации определить системный часовой пояс и страну/регион по настройкам ОС, сопоставить TZ с IANA. При ненадёжном сопоставлении спросить пользователя. Смена часового пояса ПК после инициализации вызывает предупреждение, но не меняет часовой пояс проекта и уже запланированные значения. Изменение TZ проекта — только явно пользователем.
- **DST:** при несуществующем локальном времени сдвигать его на величину разрыва (02:30 → 03:30 при часовом разрыве); при неоднозначном времени выбирать первое вхождение. Использовать региональные правила IANA TZDB.
- **Ежемесячное повторение:** 28-е — конкретное число. Для 29/30/31, когда выбранной даты нет в месяце, спросить, имелся ли в виду последний день месяца. Подтверждение сохраняет специальную семантику «последний день»; отказ означает пропуск отсутствующей даты.
- **Ежегодное 29 февраля:** при настройке спрашивать поведение в невисокосные годы; варианты — пропустить, 28 февраля (вариант по умолчанию), 1 марта.
- **Повторяющиеся серии:** одна серия в UI, отдельные экземпляры внутри. Изменение серии пересчитывает будущие экземпляры; завершённая история неизменна. Поддержать действия «только это выполнение», «это и последующие», «вся серия».
- **Конфликты:** пересечения разрешены; по умолчанию сохранять запись и возвращать предупреждение с конфликтами. Не блокировать изменение.
- **Восстановление:** после простоя формировать одну сводку на получателя за интервал от последнего успешного tick до текущего запуска; сводка содержит число пропусков и причины. Неотправленная сводка повторяется с тем же логическим ID. Индивидуальные записи сохраняются.
- **Повторные доставки:** временные ошибки повторять с возрастающими интервалами; постоянные переводить в failed; максимум 10 попыток; ручной повтор разрешён. Точные интервалы и классификация ошибок — открытый технический контракт.
- **Получатели:** отдельная доставка и статус на каждого получателя; при создании доставки фиксировать snapshot адресатов. Изменение списка адресатов действует только на будущие доставки.
- **Триггеры:** конкретное время, относительное время до начала и до окончания. Перенос пересчитывает будущие срабатывания; отмена источника отменяет ещё не отправленные доставки.
- **Занятость:** режимы deliver/skip/defer; deliver — значение по умолчанию. defer переносит до конца непрерывного объединённого интервала занятости.
- **Импорт и история:** импорт reminders.txt с dry-run, отчётом об ошибках и защитой от повторного импорта; история бессрочна по умолчанию, срок настраивается, удаление только явно.
- **Безопасность sink:** без shell-интерполяции; проверка URL и запрет локальных/служебных адресов; тайм-ауты и лимиты ответа; секреты не логировать.

### 12.1. Агентная автономность — отдельная граница

Текущий change делает Todoing системой задач/расписания, доступной агентам через CLI/JSON. Он **не** добавляет регистрацию и диспетчеризацию агентов, выбор исполнителя, agent heartbeat, управление разрешениями, approvals, независимый review, handoff или запуск агента по расписанию. `tick` отправляет уведомления и не запускает агента. Полный аудит находится в `docs/architecture/agent-autonomy-gap-analysis.md`.

Оркестрация остаётся внешней ответственностью Manifest. Не добавлять фиктивные требования полного управления агентами в текущий change.


## 12. Owner-approved decisions and agent boundary

The product decisions recorded in `docs/architecture/time-events-decisions.md` supersede conflicting provisional text in earlier sections of this document. In particular, they define project timezone stability, DST gap/overlap resolution, monthly missing-date prompts, annual leap-day handling, series edit scopes, pause/resume/finish, allow-and-warn conflicts, recovery-summary boundaries, recipient snapshots, retry limits, alarm triggers, busy defaults, import, history retention and sink security.

The current change does not implement full agent orchestration. It provides task/schedule data and machine operations to agent clients. Agent registration, dispatch, selection, permission enforcement, approvals, independent review, handoff and agent-run scheduling remain outside Todoing. Tasks are archived rather than physically deleted. Agents apply a domain rule without confirmation only when it determines one unambiguous result; otherwise they return `needs_input` and make no mutation. OS-derived local actor identity remains the audit/idempotency contract; application-managed authorization is out of scope. See `docs/architecture/agent-autonomy-gap-analysis.md`.


## Final technical contracts (2026-11-29)

Normative technical choices T1–T11 are recorded in `docs/architecture/time-events-decisions.md`. The legacy `reminders.txt` import is explicitly out of scope. The pre-upgrade SQLite backup gate and schema/API work through recurrence series editing are implemented. Holiday subdivision registry membership/coverage verification, delivery/tick, and explicit OS file-permission enforcement remain open.

Key invariants: no full RFC 5545 compatibility; materialized future occurrences and overrides are preserved; ambiguous series edits return needs_input without mutation; holiday data is local/versioned; retry is 10 attempts with the agreed backoff; recovery and fallback are per-recipient and idempotent; fallback is one hop; sink execution is allowlisted and shell-free; actor_id is attribution rather than authentication; Windows/Linux are mandatory targets.


Holiday data source: use Nager.Date Community API v4 as an explicit data-update source, not a runtime dependency. Download and persist country/year and ISO 3166-2 subdivision data locally; use only Public holiday type. Runtime tick reads the local versioned cache. Missing region/year coverage returns needs_input. Coverage is limited to country and first-level subdivisions; city/district calendars are out of scope. The upstream project states MIT licensing and documents its country/subdivision coverage: https://github.com/nager/Nager.Date.


## Source audit (2026-11-29)

Current SQLite schema head is version 11 (migrations 0001–0011). Numbered upgrades are checksum-verified and protected by a verified SQLite Online Backup gate. The project includes timezone, region, calendar, recurrence, occurrence, holiday-cache and series-segment storage. The alarm/delivery/recovery/scheduler schema and runtime are not implemented. Migration crash/restart and checksum-mismatch recovery tests remain open. The JSON API accepts caller-supplied `actor_id` as audit attribution, not authentication. It is a local CLI/stdin interface, not a network service; application-managed filesystem permission checks and role authorization are explicitly out of scope.


## Implementation status reconciliation — 2026-11-30

The calendar/time/repetition baseline, holiday cache and one-shot delivery tick are present. The following cross-cutting corrections are now part of the implementation baseline:

- Public-holiday-aware `WEEKDAYS` is connected to recurrence create, expand and series-edit preview. Local cache coverage is mandatory and fail-closed; refresh is explicit and offline during expansion.
- Alarm busy policies are evaluated during planning: skip is persisted; defer moves to the end of the continuously merged busy interval and is re-evaluated by later ticks.
- Command and webhook adapters share strict `todoing.sink.v1` response validation. HTTP 2xx/empty stdout is not an implicit success.
- API/CLI audit identity comes from the current OS UID/SID, not the caller-supplied API `actor_id`. No application-managed roles or private-store ACL checks are performed; host OS and execution environment manage access.

These corrections do **not** close the remaining product work: automatic recurrence materialization in tick, explicit fallback outbox completion, recipient acknowledgement/completion/snooze/skip actions, migration recovery guidance, and official subdivision/holiday coverage verification. API idempotency rollback behavior is verified on Linux and Windows by CI Run #1792. See [time-events-technical-contracts.md](time-events-technical-contracts.md) and the OpenSpec checklist for the authoritative boundary.
