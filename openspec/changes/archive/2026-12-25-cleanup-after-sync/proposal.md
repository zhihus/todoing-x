# Cleanup after the 2026-12-25 sync: archive and delete stale origin branches

Tasks: #28, #29. Opened 2026-12-25.

## Why

After the online `develop` line was integrated into the local line (change
`sync-online-develop`, merged as `89edf2d`), `origin` still carries roughly 80 branches
accumulated during the divergence. They are now noise:

- 46 branches have a final tree byte-identical to the tree of some commit already on the
  integrated line — their content is fully preserved in history;
- ~26 are stale drafts from 2026-11-21/22 (early research and architecture sketches),
  superseded by later versions;
- the rest are stale drafts, spike leftovers, or branches whose work already landed through
  the merge.

Leaving them in place makes `git branch -r`, PR selection, and `gh pr list` unusable for
humans and agents alike, and 14 open PRs point at branches that are about to disappear.

## What Changes

- `.gitignore` ignores local demo screenshots (`/demo-*.png`) so working screenshots never
  pollute `git status` or get committed by accident.
- A new archive branch `archive/stale-branches-2026-12-25` on `origin` preserves every
  deleted branch tip: it is a single commit whose tree is the tree of the integrated line
  head and whose parents are the tips of all deleted branches plus the integrated line head
  itself. Nothing is lost: each deleted tip stays reachable from the archive branch.
- All stale branches are then deleted from `origin` (plain `git push origin --delete`, in
  batches), leaving exactly 12 protected branches plus the archive branch.

## Out of scope

- No force-push, no rebase, no `git reset --hard`, no history rewriting anywhere.
- The following branches are NOT deleted and NOT moved: `main`, `develop`,
  `fix/add-default-status`, `backup/pre-merge-20261225`, `feat/require-cancel-reason`,
  `backup/pre-integration-20261124-185146`, and the six branches with unmerged work:
  `fix/api-idempotency-os-scope`, `wip/os-acl-security-isolated`,
  `spec/agent-execution-capacity`, `docs/task-template`,
  `policy/agent-governance-and-privacy`, `feature/durable-reminder-tick`.
- No local branches are deleted or moved (apart from creating the local
  `archive/stale-branches-2026-12-25`); untracked working files are untouched.
- No behavior change to the Todoing application: this is repository hygiene only, so the
  change carries no spec deltas.