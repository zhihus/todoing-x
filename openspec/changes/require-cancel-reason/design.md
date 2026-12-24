# Design: mandatory cancellation reason

## Single enforcement point

All cancellation checks live in the task repository layer, not in CLI, API, or UI code. One helper answers: "given a target outcome and an optional reason, is this allowed under the current policy?" Every operation that can produce a `cancelled` outcome routes through it:

- `create` with a cancelled-outcome status: always rejected under policy (no reason input exists at creation).
- `update` that would move a task into a cancelled-outcome status: always rejected under policy (guidance points to the cancel operation).
- `set_status` to a cancelled-outcome status: reason required and recorded in history details.
- `cancel`: reason required and recorded in history details.

Rejected attempts write a rejected history entry with error code `cancel_reason_required` and a single message shape; per-entry guidance text differs only in the "how to pass a reason" hint.

## Policy configuration

`[policy]` in `ProjectConfig` with `deny_unknown_fields`:

- `require_cancel_reason: bool`, default `true`. Major-version default change.
- `max_cancel_reason_len: usize`, default `2000`; validation rejects `0`.

The section is optional (`#[serde(default)]`), so configs written before 2.0.0 load unchanged; no migration. The config content hash changes when a user adds `[policy]`, which is already tolerated by history recording.

`require_cancel_reason = false` restores the pre-2.0.0 behavior exactly: reason optional, no length limit, blank-but-present reason still rejected by the pre-existing `cancel` check.

## Fate of each path

- CLI `cancel`/`status`: pass `--reason` through. Since 2.0.1 the legacy Markdown backend persists the reason in the task frontmatter (`cancel_reason`, optional for old files) and `todoing see` prints it; the SQLite backend keeps recording it in history details.
- JSON API: `task.status.set` gains an optional `reason` argument; `task.update` cannot change status at all, so cancellation via update was never possible and stays impossible.
- UI server: forwards the body's `reason` to the same API operation; the repository enforces the policy.
- Kanban UI: before dragging into a cancelled column, prompts for a reason; empty or cancelled prompt aborts client-side with an error, no request sent.
- Migration imports legacy tasks through the legacy-import path, not task creation, so the policy never blocks `migrate`.

## 2.0.1 follow-up decisions

- HTTP mapping lives in `api::handle` (the single in-process entry point reused by the UI server): client errors map to 400/404/409 by stable code, everything else stays 500. `project_id_mismatch` and `config_invalid` are 400 (client supplied the wrong project or the config is malformed), lock conflicts (`task_locked`, `lock_expired`, `stale_lock`) are 409. The error body keeps the `error` message string (the Kanban front-end reads it) and adds `code`.
- Terminal outcome also moves the card: `set_terminal_outcome` picks the first enabled status whose outcome matches, with a configured transition from the current status; if none matches, `status_id` is kept and the operation still succeeds. The move happens in the same transaction as the outcome change.

## Tests

Unit tests cover each repository entry point (reject without/blank/overlong reason, success with reason, reason in history, policy off). API inline tests cover `task.cancel` and `task.status.set` against a config without `[policy]`. CLI tests cover SQLite mode and legacy mode end to end. Policy-off tests pin the old behavior.