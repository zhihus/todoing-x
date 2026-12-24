# Task locking delta

## MODIFIED Requirements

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

## REMOVED Requirements

### Requirement: Hide locked tasks and protect related data

**Reason**: Locks protect writes only; read exclusion and list filtering contradict the implemented behavior (commit d953779).
**Migration**: Clients that relied on omission now receive locked tasks in list/search results and in task-specific reads; `task.dependency.list` additionally reports `locked: true` per dependency.

## ADDED Requirements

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

The lock owner ID MUST be deterministic per OS user and canonical project root (format `session-<32 hex>`) and MUST be identical in the CLI and the JSON API, so a lock acquired on one surface is recognised as self-held on the other. The owner ID is not a secret and never substitutes for the lock credential.

#### Scenario: Recognise a lock across surfaces

- **WHEN** the CLI acquires a task lock and the same OS user in the same project root submits a write through the JSON API
- **THEN** the system recognises the writer as the lock holder, not as another client

### Requirement: Name the missing credential for a self-held lock

When the current lock holder submits a write without a credential, the system MUST refuse it with the stable code `task_locked` and a message naming `TODOING_LOCK_TOKEN` (CLI) and the top-level `lock_token` request field (JSON API). A different client without a valid credential MUST keep the message "Task is locked by another client".

#### Scenario: Self-held lock without a credential

- **WHEN** the client that holds the active lock performs a write without supplying the credential
- **THEN** the write is refused with `task_locked` and a message naming TODOING_LOCK_TOKEN and the top-level lock_token field

#### Scenario: Foreign client without a credential

- **WHEN** a client that does not hold the active lock performs a write without a valid credential
- **THEN** the write is refused with `task_locked` and the message "Task is locked by another client"
