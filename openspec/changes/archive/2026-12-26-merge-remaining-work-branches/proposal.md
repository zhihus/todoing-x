# Proposal: merge remaining work branches

## Why

After the `cleanup-after-sync` pass six work branches remained on `origin` that were not yet
integrated into the local line. The line must carry all unfinished work so that no branch is
lost, so that PRs reflect real integration state, and so that branch deletion is safe.

## What changes

Two stages:

- Stage 1 (this change, tasks 1.x): light, non-conflicting branches merged into the line as
  merge commits:
  - `origin/policy/agent-governance-and-privacy` — one commit adding `AGENTS.md`
    (audited for personal data: clean).
  - `origin/docs/task-template` — task body templates (`docs/task-template.{ru,en}.md`) plus
    README and `.agents/skills/todoing/SKILL.md` edits (PR 80).
  - `origin/spec/agent-execution-capacity` — docs-only OpenSpec change (43 commits). Brought
    into the line as a parked record, not scheduled for implementation.
- Stage 2 (separate follow-up, not implemented here): `origin/fix/api-idempotency-os-scope`
  is merged by the next stage; `origin/wip/os-acl-security-isolated` is its ancestor and is
  archived/deleted instead of merged.

Closed without merging:

- `origin/feature/durable-reminder-tick` — its content is already superseded by the line
  (migrations 0012/0013 and `src/storage/delivery_claim.rs` are more mature). Archived and
  deleted; PR 77 closes.
- `origin/wip/os-acl-security-isolated` — ancestor of `origin/fix/api-idempotency-os-scope`;
  merging it separately would duplicate Stage 2. Archived and deleted.

## Impact

Docs-only for Stage 1 merges plus the archive extension; no code behavior changes.