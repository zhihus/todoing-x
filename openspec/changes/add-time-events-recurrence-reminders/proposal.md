# Add scheduling, events, recurrence and reminders

## Why

Todoing currently stores tasks but does not own a schedule or durable reminder lifecycle. The user must maintain a separate reminder file, operating-system timer and transport script. This splits schedule state from task state and makes recurrence, conflict handling, retries and delivery history difficult to inspect consistently.

## What changes

- Extend tasks with planned start, deadline, end, all-day and time-zone semantics.
- Add first-class calendar events, separate from tasks.
- Add bounded recurrence support, stable occurrence identity, exceptions and per-occurrence overrides.
- Present a recurring task as one task/series; maintain independent occurrence instances, statuses and history internally.
- Add multiple alarms, recipient routing data and explicit busy policies.
- Add durable per-recipient reminder delivery, retries, acknowledgement, completion, snooze and skip.
- Add a recovery summary: after downtime, send one separate message per configured recipient summarizing the number of missed reminders and reasons, rather than replaying each stale reminder individually.
- Add agenda, next-alarm, busy and overlap queries for CLI and JSON API v1.
- Add `todoing tick` as the initial scheduler entry point; the operating system invokes it. No daemon is required initially.
- Keep message transport external through a configured command or webhook. Todoing owns scheduling decisions, not Telegram or another messaging provider.
- Preserve existing task records and API v1 compatibility; introduce additive schema migrations and operation schemas.

## Capabilities

- `task-scheduling`: optional temporal attributes and recurring task occurrence lifecycle.
- `calendar-events`: first-class timed and all-day events with participants.
- `recurrence`: supported recurrence grammar, stable occurrence identity, exceptions and bounded expansion.
- `temporal-model`: OS timezone discovery, IANA timezone semantics and regional UTC-offset transitions.
- `alarm-delivery`: alarm configuration, recipient-level delivery, recovery summaries and user actions.
- `schedule-queries`: agenda, busy intervals, overlap detection and conflict reporting.
- `schedule-interface`: CLI and additive JSON API operations and capability discovery.
- `machine-client-access`: complete non-interactive, auditable and idempotent access to task, schedule and delivery operations for agents and other API clients.
- `reminder-import`: safe preview and import of supported legacy reminder formats.

## Product-boundary change

Approved 2026-11-29: Todoing expands from a task-only store into a project-local source of tasks, calendar events and schedules. This supersedes the task-only boundary in `docs/architecture/decisions.md` §1. Each project retains its own database; a shared cross-project calendar is not included.

## Explicit non-goals

- No LLM invocation when reminders become due.
- No built-in Telegram, email, SMS or other messaging transport.
- No mandatory MCP server, mobile application, cloud service or external calendar synchronization.
- No always-running scheduler daemon in the initial delivery.
- No medical advice, dosage logic or dedicated medication application.
- No full RFC 5545 recurrence implementation.
- No central database shared by unrelated projects.
- No agent registry, dispatch, heartbeat, agent-run lifecycle, role/tool orchestration or agent approval workflow. Agents use Todoing as clients through its ordinary CLI/JSON API.

## Accepted decisions

- **Timezone discovery:** detect the user's country/region settings and current timezone from the operating system during project initialization. Use the OS timezone identifier, mapped to an IANA TZID, as the authoritative source for local time rules. Use the IANA timezone database so region-specific rules apply where they differ from country-wide assumptions. Do not hard-code a country or timezone. If the OS settings do not identify a reliable timezone, ask the user instead of guessing.
- **DST:** apply the transition rules of the detected IANA TZID, including regional exceptions. For a nonexistent local wall time, shift forward by the size of the gap; for an ambiguous local wall time, choose the first occurrence. Use the selected IANA TZID's regional TZDB rules.
- **Recurring tasks:** one logical task/series in the user-facing interface, with separate occurrence instances internally. Each occurrence has its own status and history. Completing, skipping or rescheduling one occurrence does not complete or alter other occurrences or the recurrence rule unless the user explicitly edits the series.
- **Conflicts:** allow overlapping schedule items and return a warning with conflict details. Keep conflict detection/reporting separable so the algorithm can be refined later; do not reject creation by default.
- **Recovery after downtime:** do not replay every stale reminder individually. Send one separate recovery summary per recipient, reporting the count of missed reminders and the reason(s) they were missed. Preserve individual missed-delivery records for audit.
- **Idempotency:** use a stable idempotency key for each logical alarm-occurrence-recipient delivery. Retries reuse the same key. The external sink/adapter is responsible for deduplicating repeated requests with that key.

## Compatibility and safety

- Existing unscheduled tasks remain valid and unchanged.
- API v1 envelope remains numeric `api_version: 1`; new operations are additive.
- SQLite migrations MUST preserve task IDs, versions, history, locks and existing project identity.
- No existing user data may be deleted or silently rewritten.
- Delivery to the external sink is at-least-once. Stable sink-side deduplication provides effectively-once user-visible delivery where supported.
- Project schedule data remains local and private under `.todoing/`; it must never be committed to Git.


## Additional accepted product decisions (2026-11-29)

The following decisions supplement and, where contradictory, supersede the earlier provisional wording in this proposal. The complete numbered register is `docs/architecture/time-events-decisions.md`.

- At initialization, detect OS timezone and country/region settings and map to IANA TZID. If mapping is unreliable, ask rather than guess. A later OS timezone change only raises a warning; the project timezone changes only by explicit user action.
- DST gaps shift local wall time forward by the gap; DST overlaps choose the first occurrence. Apply regional IANA TZDB rules.
- For monthly days 29–31, ask whether a missing date means the month's last day; day 28 always means literal day 28. For annual 29 February, ask what to do in non-leap years; default choice is 28 February, with 1 March and skip also available.
- A recurring series remains one UI item with independent internal occurrences. Series edits follow the defined scope and boundary rules; completed history is immutable. The agent applies a rule only when it determines one unambiguous result. Otherwise it returns `needs_input`, asks the user, and makes no mutation.
- Tasks are not deleted; users and agents archive them instead. Any destructive-looking operation on a task must preserve the record through archive semantics. Restore is available through the archive lifecycle.
- Conflicts are allowed and warned about, not rejected by default.
- Recovery summaries cover missed alarms since the last successful tick; retrying an undelivered summary reuses its stable logical identity.
- Delivery retry policy: transient failures use increasing delays; permanent failures become `failed`; maximum 10 attempts; manual retry is supported. Exact delay schedule and classification remain technical contracts.
- Each created delivery snapshots its recipients; recipient changes affect future deliveries only. Delivery state is per recipient.
- Alarm triggers support absolute time, time before start, and time before end. Rescheduling recalculates pending alarms; cancellation cancels unsent deliveries.
- Busy policy defaults to deliver anyway; skip and defer-until-free are selectable per alarm.
- Import supports `reminders.txt` preview, non-destructive error reporting and duplicate protection. History is retained indefinitely by default; configurable cleanup requires explicit user action.
- External command/webhook execution must avoid shell interpolation, defend against SSRF, enforce time/response limits and keep secrets out of logs.

These decisions do not make Todoing an agent orchestrator. See `docs/architecture/agent-autonomy-gap-analysis.md`.


## 13. Agent operation policy (owner-approved, 2026-11-29)

- Physical deletion of tasks is not an available operation. Use archive; retain identity, history and relationships, and support restore according to the archive lifecycle.
- Agents may execute ordinary task/schedule changes without asking for confirmation when the applicable domain rule determines the result unambiguously and the actor is authorized.
- Recurrence-series changes must follow the approved edit-scope and boundary rules. If the rule set does not uniquely determine the outcome, return structured `needs_input`; do not mutate until the user chooses.
- This is a domain behavior rule, not an agent orchestration or general approval workflow. Authentication, actor trust and permission enforcement remain technical contracts.
