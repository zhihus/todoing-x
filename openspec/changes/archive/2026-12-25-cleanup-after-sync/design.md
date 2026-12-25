# Design: the archive branch

## Goal

Delete ~70 stale branches from `origin` without losing a single commit that is not
reachable from the protected lines, and without rewriting any history (no force-push, no
rebase, no reset).

## Shape of `archive/stale-branches-2026-12-25`

One synthetic commit created with `git commit-tree`:

- **tree**: the tree of `origin/fix/add-default-status` (the integrated line head) — the
  archive branch itself always shows the current product state;
- **parents**: the integrated line head `origin/fix/add-default-status` first, then the tip
  sha of every branch scheduled for deletion (one `-p` each). The parent count therefore
  equals the number of deleted branches + 1.

Because every deleted tip is a direct parent, reachability is trivial to prove after the
fact: `git merge-base --is-ancestor origin/<b> archive/stale-branches-2026-12-25` succeeds
for each deleted branch `<b>`. The archive branch is a pure retention device — nobody
merges from it, and the tree it presents duplicates the line head.

## Procedure

1. Enumerate candidates: `git ls-remote --heads origin` minus the 12 protected branches.
2. Record each candidate tip sha (`git rev-parse origin/<b>`) before anything else.
3. `git commit-tree` with the tree above and all parents in one command (the parent list is
   passed via an argument array to stay within command-length limits); create the local
   branch at the resulting sha and push it to `origin`.
4. Verify: the per-branch `--is-ancestor` check above must pass for every deleted branch.
   Any failure ⇒ do not delete that branch and report it.
5. Delete in batches of ~20 via `git push origin --delete <b1> <b2> ...` (plain delete, no
   `--force`), then `git fetch origin --prune`.
6. Reconcile: `git ls-remote --heads origin` must list exactly 13 refs (12 protected +
   archive); record how many commits the archive alone holds
   (`git rev-list --count <archive> --not origin/develop origin/main origin/archive/...`);
   record the open PRs (`gh pr list --state open`).

## Alternatives considered

- **Deleting without an archive** — rejected: tips of branches whose work never reached the
  line would become unreachable and eventually garbage-collected; the whole point is
  "nothing is lost".
- **Merging the stale branches into a retention branch** — rejected: would create merge
  commits and real history churn for branches whose content is already represented; a
  multi-parent synthetic commit achieves retention with zero impact on the line.
- **Keeping the branches but renaming them under `archive/*`** — rejected: the same noise
  would remain in `git branch -r` and PR listings, which is what this change removes.