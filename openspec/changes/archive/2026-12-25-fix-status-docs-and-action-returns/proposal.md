# Fix status docs gaps and expose returns on action responses

## Why

Three gaps survived the agent-first status contract (archived
`2026-12-25-agent-first-status-contract`):

1. **Stale agent guidance.** `.agents/skills/todoing/SKILL.md` says "Cancellation always requires
   a non-empty `--reason`", but since D3(c) the cancelled-target case is governed by
   `[policy] require_cancel_reason` (default on): with the policy disabled, cancellation passes
   without a reason. `README.md`, `docs/api/v1/operations.md` (`task.create` reason), and
   `docs/integrations/consumer-contract.md` carry the same unconditional wording in places.
   An agent reading the skill asks for a reason it does not need.
2. **Mutation-surviving gaps in the status pipeline.** Two conditions have no direct test:
   `returns_count` counts only strictly backward moves (`to_pos < from_pos`,
   `src/storage/task_repository.rs`), so a move into the *same* status must not increment the
   counter; and synonym resolution skips disabled statuses (`status.enabled &&`,
   `src/config/mod.rs`), so a disabled status declared before an enabled one must never win, and a
   cancelled/completed outcome that exists only in a disabled status must fail with
   `target_status_unavailable`.
3. **`returns` missing from action responses.** `todoing see --json`, API `task.get`/`task.list`,
   and every API action carry `returns` on the task (`task_value` in `src/api.rs`), but the CLI
   handlers for `complete`, `cancel`, `reopen`, and `status` serialize the bare task, so their
   `--json` output lacks the field that `see --json` documents.

## What Changes

- Reword the cancellation-reason guidance in `.agents/skills/todoing/SKILL.md`, `README.md`,
  `docs/api/v1/operations.md`, and `docs/integrations/consumer-contract.md` so the mandatory
  cancelled-outcome case is stated as policy-governed (`require_cancel_reason`, default on),
  consistent with the main specs and `docs/api/v1/operations.md` (`task.status.set`/`task.cancel`).
  Docs that already carry the policy caveat are left untouched.
- Add regression tests (test first) for the two surviving mutations: a same-status move leaves
  `returns` unchanged (`src/storage/status_workflow_tests.rs`); synonym resolution ignores a
  disabled status declared earlier (`src/config/tests.rs`) and a completed outcome available only
  in a disabled status fails `complete` with `target_status_unavailable`
  (`src/storage/status_workflow_tests.rs`).
- CLI `complete`, `cancel`, `reopen`, and `status` with `--json` carry `returns` on the task in
  `data`, matching `see --json`. Additive field; human output unchanged; API and data formats
  unchanged.

## Out of scope

- `edit`/`body`/`append`/`update` JSON shapes (not action commands; same gap could be closed
  later).
- The legacy Markdown backend's unconditional cancellation reason (unchanged by design).
- The `cancel_reason_required` row in the `docs/architecture/implementation-contract.md` error
  table: the legacy backend still emits that code, and the row predates SQLite-mode synonyms.
- Any schema, config, or API change.

## Impact

- Affected spec: `task-cli` (delta: `Report return counts on task reads` extended to the action
  commands' `--json` output). No main spec describes the wrong behavior today; the doc fixes only
  align non-normative documents with the verified contract.
- JSON: additive `returns` on four CLI action responses. Compatibility preserved.
- No migration; no version bump in this change.