# Tasks: merge remaining work branches

Todoing group: g-sync-followup. Related tasks: #30, #32, #33, #35.

## 1. Stage 1 — light branches

- [ ] 1.1 Merge `origin/policy/agent-governance-and-privacy` (merge commit; expect no conflicts).
- [ ] 1.2 Merge `origin/docs/task-template`; combine README/SKILL.md text if needed; check
      template mentions match the current CLI description.
- [ ] 1.3 Merge `origin/spec/agent-execution-capacity`; add the "Status: parked (2026-12-25)"
      paragraph to its proposal in a separate commit; run `openspec validate`.
- [ ] 1.4 Extend `archive/stale-branches-2026-12-25` (commit-tree over archive tip +
      `d2c0c7e` + `5cb1ca1`, line tree), fast-forward the branch, push it.
- [ ] 1.5 Verify reachability of both tips from the extended archive, then delete remote
      `feature/durable-reminder-tick` and `wip/os-acl-security-isolated`.
- [ ] 1.6 `cargo build`, `cargo test --test cli`; push `fix/add-default-status`, `develop`,
      archive branch; record results in the tracker tasks.

## 2. Stage 2 — api idempotency OS scope (next stage, not done here)

- [ ] 2.1 Merge `origin/fix/api-idempotency-os-scope` into the line.
- [ ] 2.2 Re-verify #33 (protect-private-project-data) after the os-scope merge.