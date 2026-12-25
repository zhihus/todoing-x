# Tasks: cleanup-after-sync

## 1. Local hygiene (task #28)

- [x] 1.1 `.gitignore` gains a comment and the line `/demo-*.png` next to the existing
      `/.zcode/` entry; committed as `chore(git): ignore local demo screenshots`.
- [x] 1.2 Push `fix/add-default-status` and fast-forward `develop` to the same commit
      (`git branch -f develop fix/add-default-status` only because develop is an ancestor),
      then `git push origin fix/add-default-status develop`.

## 2. Archive and delete stale branches (task #29)

- [ ] 2.1 Build the deletion list (all `refs/heads/*` on `origin` minus the 12 protected
      branches) and create the archive commit `archive/stale-branches-2026-12-25`: tree =
      tree of `origin/fix/add-default-status`, parents = line head + every deleted branch
      tip; push it to `origin`.
- [ ] 2.2 Reachability check: for every deleted branch
      `git merge-base --is-ancestor origin/<b> archive/stale-branches-2026-12-25` must
      succeed; record the count of commits held only by the archive.
- [ ] 2.3 Delete the branches from `origin` with `git push origin --delete` in batches of
      ~20, then `git fetch origin --prune`.
- [ ] 2.4 Reconciliation: `git ls-remote --heads origin` shows exactly the 12 protected
      branches plus `archive/stale-branches-2026-12-25` (13 total); no stale remote-tracking
      refs remain locally; `gh pr list --state open` recorded (PRs 80, 79, 77 stay open).