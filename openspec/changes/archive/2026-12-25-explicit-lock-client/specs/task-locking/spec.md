# Task locking delta

## MODIFIED Requirements

### Requirement: Deterministic lock owner identity

The lock owner ID MUST be deterministic per OS user, canonical project root,
and optional client session (format `session-<32 hex>`), identical in the CLI
and the JSON API. `TODOING_SESSION_ID` selects the session: unset, empty, or
whitespace-only MUST keep the legacy no-session identity (no migration); a
trimmed non-empty value MUST change the owner ID, making different sessions
distinct lock clients. The owner ID is not a secret and never substitutes for
the lock credential.

#### Scenario: Recognise a lock across surfaces

- **WHEN** the CLI acquires a task lock and the same OS user in the same project root submits a write through the JSON API under the same `TODOING_SESSION_ID` value
- **THEN** the system recognises the writer as the lock holder, not as another client

#### Scenario: Unset or empty session keeps the legacy identity

- **WHEN** `TODOING_SESSION_ID` is unset, empty, or whitespace-only
- **THEN** the derived owner ID equals the deterministic value derived from the OS user and the canonical project root alone
- **AND** locks behave exactly as before the variable existed

#### Scenario: Different sessions are different clients

- **WHEN** two clients on the same machine in the same repository set different non-empty `TODOING_SESSION_ID` values and each acquires a lock
- **THEN** the two locks report different owner IDs without any manual database edit

### Requirement: Refusal of a live-lock acquisition names the recovery path

A refusal of acquisition against a live lock MUST name the only way out and the
wait window in seconds: `lock recover` / `task.lock.recover` becomes possible
only once the lease plus the recovery grace elapse. The refusal MUST carry it
as the optional hint on both surfaces (`error.hint` in JSON, `Hint:` on CLI
stderr) and MUST name `TODOING_SESSION_ID` as the client identity variable;
codes, exit codes, and retryable flags stay unchanged.

#### Scenario: Acquire against a live lock

- **WHEN** a client acquires a lock for a task whose lock is still within its lease
- **THEN** the acquisition fails with `task_locked` and `retryable: true`
- **AND** the error carries a hint naming the recovery operation for that surface
- **AND** the hint states the wait window in seconds (lease plus recovery grace)
- **AND** the hint names `TODOING_SESSION_ID` as the client identity variable

#### Scenario: A custom locking configuration changes the stated window

- **WHEN** the project configuration declares locking values other than the defaults
- **THEN** the hint states the window computed from those configured values

## ADDED Requirements

### Requirement: Session identity never weakens lock ownership or recovery

A client whose selected identity differs from the stored lock owner MUST NOT
acquire, heartbeat, release, or write under that client's live lock. A
credential-free write by such a client MUST be refused with `task_locked` and
the message "Task is locked by another client", and `is_me` MUST reflect the
selected identity. The recovery window MUST NOT depend on the selected
identity.

#### Scenario: Another session writes without a credential

- **WHEN** client A holds an active lock and client B, running with a different `TODOING_SESSION_ID` on the same machine and repository, writes the task without a credential
- **THEN** the write is refused with `task_locked` and the message "Task is locked by another client"
- **AND** the refusal does not claim the lock is held by the writing client

#### Scenario: Ownership flag follows the selected identity

- **WHEN** a task is locked by session A and a client reads it under session B and under session A
- **THEN** the lock object reports `is_me: false` for session B and `is_me: true` for session A

#### Scenario: Recovery window is identity-independent

- **WHEN** client B with a different `TODOING_SESSION_ID` attempts `lock recover` while A's lock is still within its lease
- **THEN** the recovery is refused with `task_locked`
- **AND** recovery becomes possible only after the lease plus the recovery grace elapses, exactly as without session identities