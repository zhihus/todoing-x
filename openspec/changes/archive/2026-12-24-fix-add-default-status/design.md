# Design: add default status and cancelled-outcome creation

## Decision 1: default status resolution

`AddArgs.status` loses its clap `default_value = "todo"` and becomes `Option<String>`. In the SQLite path, `None` resolves via `ProjectConfig::first_enabled_status()`; a store with no enabled status fails with `config_invalid` (configuration error, not a status error). An explicit value that is missing from or disabled in the configuration is rejected in `TaskRepository::create` with the new `invalid_status` code (the repository check stays as defense in depth for API callers). The legacy Markdown backend has no status configuration, so `None` keeps mapping to `TaskStatus::Todo`; `add -s blocked` there still fails with the legacy `Invalid status` message.

`invalid_status` is a new stable code distinct from `invalid_status_transition`: the target status does not exist or is switched off, which is not a transition-violation. Exit code 2, HTTP 400, recorded in the rejection history entry under the correct code. Real transition violations keep `invalid_status_transition` (409).

## Decision 2: reason threading for create

`NewTask` gains `cancel_reason: Option<String>`. `create` passes it to the same `ensure_cancel_reason` gate used by update/status/cancel, with guidance mentioning `--reason` (CLI) / `reason` (API). This keeps one enforcement point: policy on means missing, blank, or over-limit reasons fail with `cancel_reason_required` and no task is created; policy off means the reason is optional. When the creation outcome is cancelled and a reason is present, the trimmed reason is recorded in the `task.create` history details as `{"reason": "..."}`; other outcomes store no details.

## Fate of each entry point

- CLI `add`: passes `args.reason` into `NewTask`; default status resolved as above; help text for `--status` states the default, `--reason` help stays "required when --status cancels the task".
- JSON API `task.create`: `CreateArgs` gains optional `reason`; `status_id: None` already resolved to the first enabled status; errors mapped (`invalid_status` in the 400 group, exit-2 group for the CLI).
- UI server: forwards the create body JSON unchanged to `task.create`; only the HTTP error mapping list changes.
- Legacy backend: unchanged except the `Option<String>` status field with `Todo` as the default.

## Tests

Repository tests: missing/disabled status rejected with `invalid_status` and no row; cancelled creation without/blank/over-limit reason rejected with no row; with reason succeeds (outcome cancelled, status cancelled, trimmed reason in history details); policy-off accepted. API inline tests: default first enabled status; unknown/disabled `status_id` -> `invalid_status`; cancelled create without/with reason incl. history; UI route maps `invalid_status` to HTTP 400. CLI integration tests: custom backlog config (default add -> backlog, `-s nope` -> `invalid_status`, `-s cancelled` -> `cancel_reason_required`, with `--reason` -> success + history reason); default config still yields `todo`.