# Require a cancellation reason

## Why

Cancelling a task currently allows an empty or missing reason, so history loses the one piece of context that explains why work was abandoned. Consumers (including external agents) can silently cancel tasks with no justification. Making the reason mandatory, enforced in one place, closes that gap.

## What Changes

- Cancellation becomes reason-mandatory by default: any path that produces a `cancelled` outcome (CLI `cancel`/`status`/`add --status`, JSON API `task.cancel`/`task.status.set`/`task.update`, Kanban UI drag to a cancelled column, legacy Markdown backend) rejects a missing, blank, or over-limit reason.
- New configuration section `[policy]` in `.todoing/config.toml`: `require_cancel_reason` (default `true`) and `max_cancel_reason_len` (default `2000`). Old configs without `[policy]` keep working.
- Rejected attempts are recorded in the operation history with a stable error code `cancel_reason_required`.
- **BREAKING** (major version 2.0.0): cancellation without a reason now fails; `require_cancel_reason = false` restores the old optional-reason behavior.

## Follow-up (2.0.1)

Acceptance review of 2.0.0 produced three follow-up fixes:

- The embedded UI server maps stable API error codes to HTTP statuses (400/404/409, 500 for internal failures) and returns `{"error", "code"}` so client errors are no longer reported as HTTP 500.
- The legacy Markdown backend persists the cancellation reason in the task frontmatter (`cancel_reason`), shown by `todoing see`; the 2.0.0 "gate only, not persisted" limitation is removed.
- Terminal operations (`task.cancel`/`task.complete`) also move the task into the configured status carrying the same outcome when such a status is enabled and reachable through a configured transition; otherwise the workflow status is retained, so cancelled/completed tasks land in the matching Kanban column.

## Capabilities

### New Capabilities

- `kanban-ui`: cancellation reason handling for the embedded Kanban board (drag to a cancelled column requires a reason).

### Modified Capabilities

- `task-cli`: `cancel` and `status ... cancelled` require `--reason`; legacy backend rejects cancellation without a reason.
- `task-json-api`: `task.cancel` requires `reason`; `task.status.set` requires `reason` for cancelled-outcome targets; `task.update` cannot record cancellation.
- `task-identity-lifecycle`: the recorded cancellation reason is no longer optional.
- `task-status-configuration`: new `[policy]` section with `require_cancel_reason` and `max_cancel_reason_len`; entering a cancelled-outcome status requires a reason.

## Impact

- Code: configuration model and validation, task repository (single enforcement point), CLI argument handling, JSON API and UI server payloads, Kanban front-end.
- Data: none retroactive; historical cancelled tasks keep whatever history they already have. Existing configs remain valid.
- Documentation: API operations, architecture contract, decisions, README, product doc, agent skill.