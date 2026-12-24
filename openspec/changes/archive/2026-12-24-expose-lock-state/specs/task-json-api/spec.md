# Task JSON API delta

## ADDED Requirements

### Requirement: Report task lock state in task reads

Task objects returned by `task.get` and `task.list` MUST include a `lock` field: `null` when the task has no lock row or the row is released, otherwise an object with `state` (`active` or `expired`), `owner_id`, `is_me`, `expires_at`, and `fencing_generation`. `is_me` is a convenience flag, not an authentication result. The lock token and its hash MUST NOT be exposed, and no other operation's task object gains the field.

#### Scenario: Read an unlocked task

- **WHEN** a client reads a task that was never locked or whose lock row is released through task.get or task.list
- **THEN** the task object reports `lock` as null

#### Scenario: Read a task the local client holds

- **WHEN** a client reads through task.get or task.list a task it has locked itself
- **THEN** `lock` reports `state` `active`, `is_me` true, the owner id, the lease expiry in epoch milliseconds, and the fencing generation
- **AND** neither the lock token nor its hash appears in the response

#### Scenario: Read a task another client holds

- **WHEN** client B reads through task.get or task.list a task client A has locked
- **THEN** the read succeeds and the task is returned unfiltered
- **AND** `lock` reports `state` `active` and `is_me` false with client A's owner id

#### Scenario: Read a task whose lease has lapsed

- **WHEN** a client reads through task.get or task.list a task whose lock row is active but past its expiry
- **THEN** `lock` reports `state` `expired` and the read succeeds

#### Scenario: Other operations keep the plain task shape

- **WHEN** a client creates or updates a task while it is locked
- **THEN** the returned task object does not include a `lock` field