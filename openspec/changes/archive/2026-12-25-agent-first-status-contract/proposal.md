# Agent-first status contract

**Status:** designed, not implemented. The decisions D1–D8 come from the approved human brief and
are not open for re-litigation. This line changes only when implementation actually starts.

## Why

The status model is ambiguous for an agent in five concrete ways today:

1. **Three overlapping write paths.** `todoing status`, `todoing complete`, `todoing cancel`, and
   `todoing reopen` (API `task.status.set`, `task.complete`, `task.cancel`, `task.reopen`) are
   separate repository implementations
   (`src/storage/task_repository.rs:757-1065`) with different gates: `complete`/`cancel` route
   through `set_terminal_outcome`, `reopen` has its own validation, `status` has the transition
   gate. An agent cannot predict which rules a given command applies.
2. **Terminal outcome and status can diverge.** `set_terminal_outcome` keeps the old status when no
   transition-allowed outcome status is reachable
   (`src/storage/task_repository.rs:1121-1136`, pinned by
   `terminal_operation_keeps_status_without_a_matching_outcome_status`,
   `src/storage/status_workflow_tests.rs:229`). The store then holds "outcome set, position stale",
   a state no later operation can explain to an agent.
3. **`[[transitions]]` both restricts movement and blocks loading.** A config whose transitions
   reference unknown or disabled statuses, or repeat a pair, fails `validate()`
   (`src/config/mod.rs:109-135`), so a deprecated-looking key silently makes the whole project
   unusable. Meanwhile the same key is the only thing standing between a task and its next status.
4. **Reason rules are scattered.** Cancellation requires a reason
   (`ensure_cancel_reason`, `src/storage/task_repository.rs:925-946`), backward moves require
   nothing, `reopen` requires nothing and records no reason at all (`details` is `None`). An agent
   that reopens a task loses the audit trail of why.
5. **Failures do not say what to do next.** The CLI failure envelope has an empty `details` object
   and no hint (`src/main.rs:1155-1180`); `cancel_reason_required` tells the agent a reason is
   needed but not which flag, and nothing tells an agent how to fix a config that lacks an
   outcome status.

## What Changes

- **One base operation.** `todoing status <ID> <STATUS_ID> [--reason]` (API `task.status.set`) is
  the only status-write path. `complete`, `cancel`, and `reopen` become documented synonyms that
  resolve to a concrete configured status: `complete` to the first enabled status with outcome
  `completed`, `cancel` to the first enabled status with outcome `cancelled`, `reopen` to the first
  enabled status without an outcome.
- **Free movement.** Any enabled status to any enabled status. `[[transitions]]` stops restricting
  movement and stops being validated; it stays parseable and serialized, documented as deprecated
  and ignored. Board order is the declaration order of `[[statuses]]`.
- **One reason rule.** A non-empty trimmed reason (same length policy as `max_cancel_reason_len`)
  is mandatory for backward moves, for moves that remove or change a terminal outcome (reopen
  always), and for cancelled-outcome targets (the existing `require_cancel_reason` policy governs
  only that case). The emitted code is the new `reason_required` (exit 2); `cancel_reason_required`
  disappears from emitted codes and stays accepted when reading old history rows.
- **Terminal operations always land.** A terminal operation fails with the new
  `target_status_unavailable` (exit 2) instead of keeping a stale status when no enabled status
  carries the needed outcome. "Outcome set, position stale" becomes unreachable through the tool.
- **Full history and a `returns` projection.** Every status change writes history with from-status,
  to-status, reason, actor, timestamp. Task reads (`see` frontmatter, API `task.get`/`task.list`)
  gain `returns`: successful status changes whose target is earlier than the source by current
  board order, derived from history at read time.
- **Discoverability.** `todoing config --json` and `store.info`'s `config` object gain a
  `status_hint` (ordered statuses, resolved synonym targets, one-line `next` guidance); human
  `todoing config` prints the same as plain lines. Every status-pipeline refusal carries a `hint`
  naming the exact next command.
- **Write verification.** After the write, the same transaction re-reads the task and compares
  status/outcome with the intent; a mismatch fails with the new `state_mismatch` (exit 70) and a
  hint to run `todoing verify`.

## Out of scope

- Automatic task<->OpenSpec-change linking by name.
- A "what next" work queue built from groups.
- Deep `verify` enumerating contradictions between rows; `verify` keeps its current checks.
- Any UI/kanban changes beyond the error-code mapping the UI server already performs.
- The legacy Markdown backend's status semantics; only its existing cancellation-reason behavior is
  referenced, unchanged.
- Data or schema migration of any kind.

## Impact

- Version: 2.1.0 -> 2.2.0 (`Cargo.toml`).
- No schema or data migration: existing stores open as-is; already contradictory rows (non-terminal
  status with a terminal outcome) stay readable, and the `returns` projection never fails on them.
- JSON: additive fields only — `status_hint` in `todoing config --json` / `store.info`, `hint` on
  CLI failure envelopes and API error objects, `returns` on task projections, optional `reason` on
  `task.reopen`. One changed error code: `cancel_reason_required` is replaced by `reason_required`
  in every emitted response; three codes are added: `reason_required`, `target_status_unavailable`
  (exit 2), `state_mismatch` (exit 70). `invalid_status_transition` is no longer emitted by the
  status pipeline but stays defined for compatibility.
- Affected specs: deltas to `task-status-configuration`, `task-cli`, `task-json-api`,
  `task-history-versions`.
- Docs that must follow: `todoing status/complete/cancel/reopen --help`,
  `.agents/skills/todoing/SKILL.md`, `docs/api/v1/operations.md`,
  `docs/integrations/consumer-contract.md`, `docs/api/v1/response.schema.json` (error enum plus the
  optional `hint` property).
- Tests that pin old behavior and are rewritten by this change:
  `src/storage/status_workflow_tests.rs:185` and `:229`, `src/config/tests.rs:84,96,106`,
  `tests/cli.rs:748` (`store_info_config_matches_cli_config_json`), and the `cancel_reason_required`
  expectations in `src/api.rs` (~:3955-4050) plus `src/ui_server.rs:418-428`.