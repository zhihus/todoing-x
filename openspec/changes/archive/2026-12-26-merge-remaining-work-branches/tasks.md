# Tasks: merge remaining work branches

Todoing group: g-sync-followup. Related tasks: #30, #32, #33, #35.

## 1. Stage 1 — light branches

- [x] 1.1 Merge `origin/policy/agent-governance-and-privacy` (merge commit; expect no conflicts).
- [x] 1.2 Merge `origin/docs/task-template`; combine README/SKILL.md text if needed; check
      template mentions match the current CLI description.
- [x] 1.3 Merge `origin/spec/agent-execution-capacity`; add the "Status: parked (2026-12-25)"
      paragraph to its proposal in a separate commit; run `openspec validate`.
- [x] 1.4 Extend `archive/stale-branches-2026-12-25` (commit-tree over archive tip +
      `d2c0c7e` + `5cb1ca1`, line tree), fast-forward the branch, push it.
- [x] 1.5 Verify reachability of both tips from the extended archive, then delete remote
      `feature/durable-reminder-tick` and `wip/os-acl-security-isolated`.
- [x] 1.6 `cargo build`, `cargo test --test cli`; push `fix/add-default-status`, `develop`,
      archive branch; record results in the tracker tasks.

## 2. Stage 2 — api idempotency OS scope

- [x] 2.1 Merge `origin/fix/api-idempotency-os-scope` into the line (merge `b4058a6`,
      reconciliation `74c4d4a`, completion `da36012`): schema 19, 71 operations equal across
      `API_OPERATIONS`, `request.schema.json` and `OPERATION_DOCS`, full `cargo test` green.
- [x] 2.2 Re-verify #33 (protect-private-project-data) after the os-scope merge: the branch's
      three open items (cross-platform test run, CI verification, untracked-data check) are all
      marked complete with evidence in `archive/2026-12-24-protect-private-project-data`;
      nothing open is missing from the archive.