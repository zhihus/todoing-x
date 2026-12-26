# Fix add default status and cancelled-outcome creation

## Why

On a SQLite store whose status configuration does not contain `todo` (for example a project defined only `backlog` and `cancelled`), `todoing add` without `-s` in 2.0.1 rejected the call instead of using the first enabled configured status. Verbatim output:

```text
Error: Invalid status transition: Status 'todo' is missing or disabled
```

The JSON error code was the misleading `invalid_status_transition`; `todoing ls` afterwards printed `No tasks.` — no task was created and the rejection was recorded in history under the wrong code. The documented contract (first enabled status as default) was never implemented in the CLI path.

Separately, `add -s <cancelled-outcome status>` always failed with `cancel_reason_required` even when `--reason` was supplied: the create path did not forward the reason to the cancellation gate, so tasks could not be created directly in a cancelled state.

## What Changes

- `todoing add` without `-s` resolves the initial status to the first enabled status in `.todoing/config.toml` (default configuration: `todo`). The legacy Markdown backend keeps `todo` as its default.
- An explicit `--status` (or API `status_id`) that is missing from or disabled in the configuration is rejected with a new stable code `invalid_status` (exit 2, HTTP 400) instead of `invalid_status_transition`. Real transition violations keep `invalid_status_transition`.
- `add --status <cancelled-outcome> --reason "..."` succeeds: the reason is threaded through the single `ensure_cancel_reason` gate and recorded in the `task.create` operation-history details as `{"reason": "<trimmed>"}`. Missing, blank, or over-limit reasons still fail with `cancel_reason_required`; `[policy] require_cancel_reason = false` restores optional reasons.
- The embedded UI server forwards the create body unchanged; its error mapping gains `invalid_status` in the 400 group.

## Capabilities

### Modified Capabilities

- `task-cli`: `add` default status resolution, `invalid_status` for unknown/disabled `--status`, `add` in a cancelled-outcome status requires and records `--reason`.
- `task-json-api`: `task.create` defaults to the first enabled status, accepts optional `reason` for cancelled-outcome targets, rejects unknown/disabled `status_id` with `invalid_status`; the UI server maps `invalid_status` to HTTP 400.
- `task-status-configuration`: creation targets a configured status; unknown or disabled statuses are rejected as `invalid_status`, and cancelled-outcome creation obeys the cancellation policy at the same single gate.
- `task-identity-lifecycle`: a task created directly in a cancelled-outcome status records its reason in history.

## Impact

- Code: CLI argument handling and SQLite default resolution, `NewTask` gains `cancel_reason`, repository create gate and history details, error codes (`invalid_status`) in domain/store/CLI/API mappings, API `CreateArgs.reason`.
- Data: none retroactive; existing stores and configs are unaffected.
- Documentation: API operations, response schema, architecture contract, README, PRODUCT, agent skill, decisions, target architecture.