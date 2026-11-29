# Add scheduling, events, recurrence and reminders

## Why

Todoing currently stores tasks but does not own a schedule or durable reminder lifecycle. The user must maintain a separate reminder file, operating-system timer and transport script. This splits schedule state from task state and makes recurrence, conflict handling, retries and delivery history difficult to inspect consistently.

## What changes

- Extend tasks with planned start, deadline, end, all-day and time-zone semantics.
- Add first-class calendar events, separate from tasks.
- Add bounded recurrence support, stable occurrence identity, exceptions and per-occurrence overrides.
- Add multiple alarms, recipient routing data and explicit busy policies.
- Add durable per-recipient reminder delivery, retries, acknowledgement, completion, snooze and skip.
- Add agenda, next-alarm, busy and overlap queries for CLI and JSON API v1.
- Add `todoing tick` as the initial scheduler entry point; the operating system invokes it. No daemon is required initially.
- Keep message transport external through a configured command or webhook. Todoing owns scheduling decisions, not Telegram or another messaging provider.
- Preserve existing task records and API v1 compatibility; introduce additive schema migrations and operation schemas.

## Product-boundary change

This proposal expands Todoing from a task-only store into a project-local task and schedule source of truth. It supersedes the task-only boundary in `docs/architecture/decisions.md` §1 only after explicit approval. Each project retains its own database; a shared cross-project calendar is not included.

## Explicit non-goals

- No LLM invocation when reminders become due.
- No built-in Telegram, email, SMS or other messaging transport.
- No mandatory MCP server, mobile application, cloud service or external calendar synchronization.
- No always-running scheduler daemon in the initial delivery.
- No medical advice, dosage logic or dedicated medication application.
- No full RFC 5545 recurrence implementation.
- No central database shared by unrelated projects.

## Decisions and open questions

The proposed architecture is in `docs/architecture/time-events-recurrence-reminders.md`. Before implementation approval, explicitly settle:
- whether the default timezone remains `Europe/Ulyanovsk` or is configurable per project and how it is initialized;
- DST gap/overlap resolution policy;
- recurrence-series behavior when a recurring task occurrence is completed, cancelled, reopened or edited;
- whether conflict detection defaults to allow-and-report or reject;
- catch-up window and retry/backoff defaults;
- exact sink configuration and security allow-list;
- whether one recipient delivery is the unit of idempotency (proposed) and how sink deduplication is documented.

Preliminary values in the architecture document are not accepted defaults until these gates are resolved.

## Compatibility and safety

- Existing unscheduled tasks remain valid and unchanged.
- API v1 envelope remains numeric `api_version: 1`; new operations are additive.
- SQLite migrations MUST preserve task IDs, versions, history, locks and existing project identity.
- No existing user data may be deleted or silently rewritten.
- Delivery is at-least-once. A sink must deduplicate the stable idempotency key to provide effectively-once user-visible delivery.
- Project schedule data remains local and private under `.todoing/`; it must never be committed to Git.
