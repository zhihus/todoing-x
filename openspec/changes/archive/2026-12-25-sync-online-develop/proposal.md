# Sync the local line with the online develop line

Task: #27. Opened 2026-12-25.

## Why

Two lines of Todoing diverged at `2bcee91` (2026-11-29):

- the local line `fix/add-default-status` (73 commits): the 2.0–2.2 CLI/JSON API contract,
  lock identity, task groups, spec sync for 18 capabilities;
- the online line `develop` (531 commits): scheduling, recurrence, alarms and delivery
  (`add-time-events-recurrence-reminders`, 54/69 tasks), private-data ACL, request idempotency,
  schema migrations 0004–0016.

The local line is primary, is not published, and none of its commits exists in `develop` in any
form. Both repositories must end synchronized without losing a commit from either line.

## What changes

- Merge `origin/develop` into the local line in an integration branch; the local line stays the
  first parent. Every commit of both lines stays reachable.
- Resolve 13 content conflicts: the CLI and JSON API contract follows the local line; scheduling,
  recurrence, alarm, ACL and idempotency behaviour from `develop` is kept whole.
- Schema: `develop` owns migrations 0004–0016. The local group migration moves from
  `0004_task_groups.sql` to `0017_task_groups.sql`; schema version becomes 17.
- Existing stores created by the local line at version 4 are reconciled in place (see `design.md`).
- Publish the pre-merge state, the two other local-only branches, the merged local branch and
  `develop` to `origin`; nothing is force-pushed.

## Explicit non-goals

- `main` is not advanced: `develop` deliberately keeps unfinished scheduler work out of `main`.
- `feature/recurrence-series-edit` (53 commits beyond `develop`) is not merged here.
- Stale branches on `origin` are not deleted.
- No history rewrite, unless the personal-data audit of the unpublished commits requires it.

## Plan

1. Audit the unpublished commits for personal data and secrets; nothing is pushed before it passes.
2. Merge and resolve in `integrate/online-develop`; tests green.
3. Publish backup branches, then the merged branch and `develop`.
4. Fast-forward local `develop` and `main` to their online counterparts.
