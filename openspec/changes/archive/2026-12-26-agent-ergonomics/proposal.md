# Agent ergonomics: groups, dependencies, hints, and command names

## Why

A black-box test of the 2.2.0 binary run by the project owner showed that an agent without access to
the source cannot see or do several things the text output of the CLI hides:

1. A task's group and its dependencies are absent from the text card of `todoing see` and the group
   is absent from `todoing ls`; only `--json` carries them (`group_id`, `dependencies`).
2. `state.next_task_id` of `group show --json` is the first open member by position, regardless of
   status (`src/storage/group_repository.rs`), so it proposes a backlog task while a member is
   `in_progress`.
3. `todoing depends list <id> --json` returns bare task numbers: no status, no outcome, no
   done-ness.
4. `group member add|mv` without `--reason` fail with `group_reason_required` and no `Hint:` line;
   `--reason` looks optional in help.
5. The CLI has `group member mv` and `group set` while the API names the operations
   `group.member.move` and `group.update`. A request with a `method` field is rejected as
   `unknown field 'method', expected ... 'operation'` with no usable hint.
6. `lock release` help has no example, and the `lock acquire <ID>` argument has an empty
   description.
7. A task cannot be moved from one group to another in one command: only remove and add.
8. "Task already in another group" exits with code 4 while input errors exit with 2.
9. `todoing history` without `--json` prints only the number of events.

## What Changes

- A. The text card of `see` shows the task's group and dependencies; `ls` shows the group of each
  grouped task.
- B. `next_task_id` prefers the first open member in `in_progress`; without one it is the first open
  member by position.
- C. `depends list --json` reports `task_id`, `status_id`, `outcome`, and `satisfied` for each
  dependency; the text output carries the same information and a done mark.
- D. Every group error carries a `Hint:` line with a ready-to-run command; group help marks
  `--reason` as required and shows an example.
- E. CLI aliases `group member move` (= `mv`) and `group update` (= `set`); the `method` field error
  says to use `operation`.
- F. `lock release` help shows an example with `TODOING_LOCK_TOKEN`; the `lock acquire <ID>`
  argument is described.
- G. `group member mv` with an explicit target group moves a task from one group to another
  atomically.
- H. Group help states that reordering a group does not require a task lock.
- Incidental: `group_member_conflict` exits with code 2; `history` without `--json` prints the events.

## Out of scope

- An `ls --group` filter (covered by `group show`).
- A `priority` field.
- Accepting `method` as a synonym of `operation`.
- Requiring a task lock for membership changes: the current behaviour (membership changes succeed
  while the task is locked) is a verified requirement of `task-groups`; this change only documents
  it (H).
- Any rename or removal of existing JSON keys, CLI names, error codes, or HTTP statuses.
- Syncing delta requirements into the main specs (happens at archive).

## Decisions

- Accepted by the owner: items A–H and the two incidental fixes; the out-of-scope list.
- Preliminary: `depends list --json` keeps `data` as the array of task numbers and adds the detailed
  objects under a new envelope key, so consumers reading `data` keep working.
- Preliminary: `satisfied` is true only for outcome `completed`; a cancelled dependency is terminal
  but not satisfied.
- Preliminary: `group member mv <GROUP_ID> <TASK_ID> --to-group <ID>` is the transfer form; without
  `--to-group` (or with the current group id) the command is the existing position move. The API
  takes an optional `target_group_id` argument on `group.member.move`.
