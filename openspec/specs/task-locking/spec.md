# Task locking

## Purpose

Describe exclusive task work sessions, leases, write exclusion, and abandoned-lock recovery in the SQLite backend.

## Requirements

### Requirement: Exclusive task work lock

The system MUST support an exclusive lock for a task for the duration of a client's work session. While the lock is active, clients other than the owner MUST NOT mutate the locked task. Reads MUST NOT be gated by a lock, and a lock credential supplied to a read MUST be ignored.

#### Scenario: Exclude another client

- **WHEN** client A holds an active lock and client B attempts to mutate the task
- **THEN** client B's write is rejected with the machine-identifiable code `task_locked`
- **AND** client A retains write access while its lock remains valid

#### Scenario: Read a task locked by another client

- **WHEN** client B reads the task, its versions, history, dependencies, external references, or Review records while client A holds an active lock
- **THEN** the read succeeds with the task's real data
- **AND** no lock error is returned even if client B supplies a stale or expired credential

### Requirement: Serve task reads regardless of locks

List/search operations MUST return locked tasks with their IDs and fields in every archive view. Task-specific reads (get, versions, history, dependencies, external refs, reviews, operation history) MUST NOT be refused or filtered by any active lock.

#### Scenario: List while a task is locked

- **WHEN** client A holds an active lock and client B lists or searches tasks
- **THEN** the locked task is returned with its fields and ID like any other task

#### Scenario: Inspect a locked dependency

- **WHEN** client B lists the dependencies of a task one of which is locked by client A
- **THEN** the response reports the dependency's real status, outcome, and archive state
- **AND** marks it `locked: true` regardless of client B's credential or lease state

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

### Requirement: Name the missing credential for a self-held lock

When the current lock holder submits a write without a credential, the system MUST refuse it with the stable code `task_locked` and a message naming `TODOING_LOCK_TOKEN` (CLI) and the top-level `lock_token` request field (JSON API). A different client without a valid credential MUST keep the message "Task is locked by another client".

#### Scenario: Self-held lock without a credential

- **WHEN** the client that holds the active lock performs a write without supplying the credential
- **THEN** the write is refused with `task_locked` and a message naming TODOING_LOCK_TOKEN and the top-level lock_token field

#### Scenario: Foreign client without a credential

- **WHEN** a client that does not hold the active lock performs a write without a valid credential
- **THEN** the write is refused with `task_locked` and the message "Task is locked by another client"

### Requirement: Maintain and release a task lock

The lock protocol MUST support acquisition, owner identity, lease expiry, heartbeat renewal, explicit release, and a fencing generation. The bearer token MUST be generated securely; only its SHA-256 hash is persisted.

#### Scenario: Acquire a task lock

- **WHEN** a client acquires an unlocked task
- **THEN** the system returns an owner ID, one-time bearer token, fencing generation, and lease timestamps
- **AND** stores only the token hash

#### Scenario: Renew an active lock

- **WHEN** the owner renews a valid lock with matching token and fencing generation
- **THEN** the lease is extended

#### Scenario: Release an active lock

- **WHEN** the owner explicitly releases its current lock
- **THEN** the lock becomes available for a subsequent acquisition
- **AND** its fencing generation is retained

### Requirement: Enforce archive restrictions on locks

A client MUST NOT acquire a new lock for an archived task. Archive and restore MUST obey existing lock ownership: another client's active lock blocks both operations, while the current owner may archive the task under its own valid grant. Archiving MUST NOT silently release that lock.

#### Scenario: Reject acquisition for an archived task

- **WHEN** a client attempts to acquire a lock for an archived task
- **THEN** acquisition is rejected with `task_archived`

#### Scenario: Archive under the current owner's lock

- **WHEN** the current lock owner archives its task using its valid grant
- **THEN** archive succeeds
- **AND** the lock remains active until explicitly released or recovered

### Requirement: Recover abandoned task locks

The system MUST provide explicit recovery only after the lease expires and the configured recovery grace period elapses. Recovery MUST NOT silently transfer ownership while the original lease is valid. A successful recovery MUST increment the fencing generation.

#### Scenario: Recover an expired lock

- **WHEN** a client recovers a lock after expiry plus recovery grace
- **THEN** a new owner and token are issued
- **AND** the fencing generation increases

#### Scenario: Reject a stale owner

- **WHEN** the previous owner uses an old token or fencing generation after recovery
- **THEN** its subsequent mutations are rejected

### Requirement: Preserve lock operation history

Acquisition, heartbeat, release, recovery, and rejected lock operations MUST append history events without creating a task version unless task state also changes.

#### Scenario: Record a lock lifecycle event

- **WHEN** a lock lifecycle operation is accepted or rejected
- **THEN** the event is appended to operation history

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

### Requirement: Describe the lock release command in help

The help of `lock release` MUST show an example that provides the token through
`TODOING_LOCK_TOKEN`, and the help of `lock acquire` MUST describe its `<ID>` argument.

#### Scenario: Read the release help

- **WHEN** a user runs `todoing lock release --help`
- **THEN** an example sets `TODOING_LOCK_TOKEN` and names the three positional arguments
