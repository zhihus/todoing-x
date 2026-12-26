# Design: merge remaining work branches

## Merge order

1. `origin/policy/agent-governance-and-privacy` (single commit, adds `AGENTS.md`).
2. `origin/docs/task-template` (docs; README and SKILL.md may need combined text).
3. `origin/spec/agent-execution-capacity` (docs-only OpenSpec delta; lands parked).

Each merge is a separate merge commit with the local line as first parent, message
`merge: integrate <branch> into the local line`.

## Conflict resolution rules

- Expected: no conflicts. If one appears, keep both sides' content (union where the text is
  additive; for README/SKILL.md combine the two sides' wording and check it against the
  current CLI description — the CLI is the recommended path for simple operations).
- Never drop a side silently; describe any resolution in the task log.

## Parked spec

`agent-execution-capacity` predates the ACL model in `src/security.rs` and is not scheduled.
After merging, add a "Status: parked" paragraph to its `proposal.md` in a separate commit so
the parked state is visible to anyone reading the change.

## Archive extension and deletion

Before deleting `feature/durable-reminder-tick` (tip `d2c0c7e`) and
`wip/os-acl-security-isolated` (tip `5cb1ca1`), both tips must be reachable from
`archive/stale-branches-2026-12-25`. They are not, so the archive is extended first:

```
git commit-tree <line tree> -p origin/archive/stale-branches-2026-12-25 \
  -p d2c0c7e -p 5cb1ca1
```

then `archive/stale-branches-2026-12-25` is fast-forwarded to that commit and pushed (no
force). Reachability is re-verified with `git merge-base --is-ancestor` for both deleted tips
and for the three merged branch tips (they become ancestors of the line). Only then are the
two remote branches deleted.

## Verification

`cargo build` and `cargo test --test cli` after the merges (docs-only; build is a guard).
Push: `fix/add-default-status`, `develop` (fast-forward from the same commit), archive branch.