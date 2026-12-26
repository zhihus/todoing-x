## Implementation

- [x] CLI `add`: `--status` becomes optional; SQLite path defaults to the first enabled configured status; legacy path keeps `todo`.
- [x] New stable error code `invalid_status` (domain, store error, CLI exit 2, API/HTTP 400) for missing or disabled target statuses; `invalid_status_transition` unchanged for real transition violations.
- [x] `NewTask.cancel_reason` threaded from CLI `--reason` and API `reason` into the single `ensure_cancel_reason` gate in `create`; trimmed reason recorded in `task.create` history details for cancelled outcomes.
- [x] API `CreateArgs.reason` optional; UI server forwards the body unchanged; error mappings updated.
- [x] Help texts: `--status` default statement; `--reason` unchanged.
- [x] Documentation: API operations, response schema, architecture contract, README, PRODUCT, agent skill, decisions, target architecture.

## Verification

- [x] Repository tests: invalid_status for missing/disabled statuses; cancelled creation rejected without/blank/over-limit reason (no row), accepted with reason (history details).
- [x] API inline tests: default status, `invalid_status`, cancelled creation with/without reason incl. history; UI route HTTP 400 mapping.
- [x] CLI integration tests: custom backlog config end to end; default config yields `todo`.
- [x] `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, and the full `cargo test` suite pass.
- [x] Version bumped to 2.0.2 in Cargo.toml/Cargo.lock and ui package files.