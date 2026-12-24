## Implementation

- [x] Add `[policy]` section (`require_cancel_reason` default true, `max_cancel_reason_len` default 2000) to the project configuration with validation; keep old configs loadable.
- [x] Enforce the policy at the single repository entry point for every cancelled-outcome path (create, update, status change, cancel); record rejected attempts with error code `cancel_reason_required`.
- [x] Record the accepted reason in operation-history details for cancel and status change.
- [x] CLI: `--reason` for `cancel`, `status`, and `add`; legacy Markdown backend rejects cancellation without a reason.
- [x] JSON API and UI server: pass `reason` through to `task.status.set`; map the store error to `cancel_reason_required`.
- [x] Kanban UI: prompt for a reason before dragging into a cancelled column; abort locally when empty.
- [x] Update documentation (API operations, architecture contract, decisions, target architecture, README, PRODUCT, agent skill).

## Verification

- [x] Unit tests: reject missing/blank/overlong reason, accept with reason, reason in history, policy-off restores old behavior.
- [x] API inline tests: `task.cancel` and `task.status.set` against a config without `[policy]`.
- [x] CLI tests: SQLite mode and legacy mode negative/positive flows.
- [x] `cargo fmt`, `cargo clippy`, and the full `cargo test` suite pass.
- [x] Release build, installed binary reports 2.0.0, and a manual smoke run confirms reject-then-accept with history entries.
- [ ] Confirm consumer projects (Manifest) tolerate the new error code and mandatory reason.

## Follow-up (2.0.1)

- [x] UI server: map API error codes to HTTP statuses (400/404/409/500) and return `{"error", "code"}`; test that cancelling without a reason yields HTTP 400 with `cancel_reason_required`.
- [x] Legacy backend: persist `cancel_reason` in task frontmatter for `status <id> cancelled --reason` and `add --status cancelled --reason`; `see` prints it; old files without the field load unchanged; test covers file, `see`, and re-read.
- [x] Terminal operations move the task into the configured outcome status when enabled and reachable (same transaction); status retained otherwise; tests for both cases.
- [x] `cargo fmt`, `cargo clippy`, and the full `cargo test` suite pass on 2.0.1.
- [ ] Confirm consumer projects tolerate terminal operations changing `status_id`.