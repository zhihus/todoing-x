# Task locking delta

## ADDED Requirements

### Requirement: Refusal of a live-lock acquisition names the recovery path

A refusal of acquisition against a live lock MUST name the only way out and the wait window:
explicit recovery (`lock recover` / `task.lock.recover`) becomes possible once the lease plus
the recovery grace elapses, stated in seconds from the effective configuration. The refusal
MUST carry it as the optional hint on both surfaces (`error.hint` in JSON, `Hint:` on CLI
stderr); codes, exit codes, and retryable flags stay unchanged.

#### Scenario: Acquire against a live lock

- **WHEN** a client acquires a lock for a task whose lock is still within its lease
- **THEN** the acquisition fails with `task_locked` and `retryable: true`
- **AND** the error carries a hint naming the recovery operation for that surface
- **AND** the hint states the wait window in seconds (lease plus recovery grace)

#### Scenario: A custom locking configuration changes the stated window

- **WHEN** the project configuration declares locking values other than the defaults
- **THEN** the hint states the window computed from those configured values