# Tasks: sync the local line with develop

Todoing task: #27. Stop criterion for the whole change: local and `origin` agree on
`fix/add-default-status`, `develop` and `main`, and `cargo test` is green on the merge commit.

## 1. Before any change

- [x] 1.1 Trial merge with `git merge-tree`: count and classify the conflicts (13 content
      conflicts, base `2bcee91`).
- [x] 1.2 Reserve the local state: branch and tag `backup/pre-merge-20261225`.
- [x] 1.3 Audit the unpublished commits for personal data and secrets; record the verdict in
      task #27. Stop criterion: no finding that requires a history rewrite, or the rewrite is done
      and re-audited.

## 2. Merge

- [x] 2.1 Start `integrate/online-develop` at `fix/add-default-status`, merge `origin/develop`,
      resolve the 13 conflicts by the table in `design.md`.
- [x] 2.2 Move the group migration to `0017_task_groups.sql`, `SCHEMA_VERSION = 17`, registry and
      verification updated.
- [x] 2.3 Reconcile stores created by the local line at version 4 (`design.md`, "Stores created by
      the local line"); tests for a version 4 group store, a version 16 store and a checksum
      mismatch.
- [x] 2.4 Unify the schema version in tests of both lines; regenerate `Cargo.lock`; `cargo fmt`,
      `cargo clippy`, `cargo test` green.
- [x] 2.5 Add `.zcode/` to `.gitignore`.

## 3. Publish

- [x] 3.1 Push the three backup branches.
- [x] 3.2 Fast-forward and push `fix/add-default-status` and `develop`.
- [x] 3.3 Fast-forward local `main` to `origin/main`; delete nothing on `origin`.
- [x] 3.4 Verify: `git ls-remote` equals the local refs for every pushed branch.

## Verification record (2026-12-25)

- `cargo test` on the merge commit: 419 + 17 + 91 passed, 0 failed.
- `git ls-remote` equals the local refs for `fix/add-default-status`, `develop`, `main` and the
  three backup branches.
- `git rev-list --count` between `fix/add-default-status` and `origin/develop` is 0 in both
  directions.
- Not verified: CI on the remote. The standing push ban was lifted by the project owner for this
  change only.
