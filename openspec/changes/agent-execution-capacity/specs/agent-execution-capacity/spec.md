# Spec Delta

## Purpose

Define store-wide admission and lifecycle rules for concurrent Todoing CLI task execution, without limiting ordinary GUI task administration.

## ADDED Requirements


### Requirement: Trusted request origin
Todoing MUST assign request origin through a non-serializable internal context before handling the request. CLI/API ingress is cli; the current unauthenticated UI ingress is untrusted_local. Only a future authenticated GUI integration may assign gui. Caller data MUST NOT determine origin.
#### Scenario: CLI request attempts to claim GUI origin

- **WHEN** a CLI request supplies a field claiming GUI origin
- **THEN** Todoing ignores the field
- **AND** retains the internally assigned CLI origin

#### Scenario: Current UI submits task administration

- **WHEN** the current loopback UI submits an ordinary task read or mutation
- **THEN** Todoing treats the ingress as untrusted for execution purposes
- **AND** allows the operation under existing task authorization and lock rules
- **AND** does not consume execution capacity

#### Scenario: Untrusted local caller attempts execution

- **WHEN** a request reaches Todoing through an unauthenticated local interface and attempts execution admission
- **THEN** Todoing rejects it
- **AND** creates no lock or execution reservation

### Requirement: Store-wide CLI capacity
Todoing MUST enforce one aggregate execution limit per project-local store for every CLI-origin execution. The effective default is 1; a store may override it with a positive integer. Capacity MUST NOT be partitioned by actor, agent, or OS account.
#### Scenario: Multiple CLI agents share one store

- **GIVEN** multiple CLI agents use the same Todoing store
- **WHEN** they request execution admission
- **THEN** they share one aggregate capacity ceiling
- **AND** separate actor IDs or OS accounts do not create separate quotas

#### Scenario: Existing store omits the setting

- **WHEN** a valid store has no execution.max_concurrent setting
- **THEN** its effective maximum is 1
- **AND** the existing config remains valid without being rewritten

#### Scenario: Store configures a higher limit

- **WHEN** a store configures a positive integer greater than 1
- **THEN** all CLI clients share that configured aggregate limit

#### Scenario: Invalid capacity setting

- **WHEN** the setting is zero, negative, non-integer, overflowing, or malformed
- **THEN** Todoing rejects the configuration with a stable diagnostic
- **AND** does not interpret the value as unlimited

### Requirement: Execution has an explicit admission boundary

Execution MUST start only after the canonical agent.execution.acquire operation succeeds.

Task status MUST NOT be treated as execution ownership. In particular, changing a task to in_progress MUST NOT acquire or consume a slot.

An ordinary task.lock.acquire MUST remain an edit lock and MUST NOT consume execution capacity. Task locks MUST carry an explicit purpose (edit or execution); legacy locks migrate as edit.

#### Scenario: Task status changes to in progress

- **WHEN** a CLI or GUI user changes a task status to in_progress
- **THEN** the status change follows ordinary task workflow rules
- **AND** no execution slot is consumed

#### Scenario: Ordinary task lock is acquired

- **WHEN** a CLI or GUI user acquires an ordinary task edit lock
- **THEN** the lock follows existing lease and fencing rules
- **AND** no execution slot is consumed

#### Scenario: Task is edited while capacity is full

- **GIVEN** all execution slots are occupied
- **WHEN** an authorized client creates, reads, edits, labels, links, or updates metadata on an otherwise unlocked task
- **THEN** the operation follows ordinary task authorization and lock rules
- **AND** is not rejected because execution capacity is full

### Requirement: Read-only capacity discovery
agent.capacity.get MUST return the effective maximum, occupied count, remaining count, and minimal active execution details from one consistent snapshot. It MUST NOT mutate reservations or expose credentials. A config fingerprint mismatch MUST return config_invalid.
#### Scenario: Empty store capacity query

- **WHEN** a client queries a store with no active execution reservations
- **THEN** Todoing returns the configured maximum
- **AND** reports zero occupied executions and all slots available
- **AND** creates no reservation

#### Scenario: Occupied store capacity query

- **WHEN** a client queries a store with active reservations
- **THEN** Todoing returns the occupied and remaining counts
- **AND** identifies active execution IDs and task IDs without exposing secrets

#### Scenario: Capacity query sees inconsistent configuration

- **WHEN** the current config fingerprint differs from the committed fingerprint
- **THEN** Todoing returns config_invalid
- **AND** does not guess which capacity value is authoritative

### Requirement: Atomic execution admission
agent.execution.acquire MUST be the only admission grant for CLI execution. It MUST atomically check capacity, acquire the execution-purpose task lock, create one durable reservation, and record history. The caller may start external work only after successful commit.
#### Scenario: Admission within capacity

- **GIVEN** at least one slot is available and the task can be locked
- **WHEN** a trusted CLI client successfully calls agent.execution.acquire
- **THEN** Todoing creates exactly one execution reservation
- **AND** creates the associated task execution lock in the same transaction
- **AND** returns success only after commit

#### Scenario: Capacity is exhausted

- **GIVEN** occupied execution count equals the effective maximum
- **WHEN** a trusted CLI client requests another execution
- **THEN** Todoing returns capacity_exceeded
- **AND** creates no lock or reservation for the requested task
- **AND** states that execution was not started

#### Scenario: Two clients compete for the final slot

- **GIVEN** exactly one slot remains
- **WHEN** two or more CLI processes concurrently request admission
- **THEN** exactly one request succeeds
- **AND** all other requests are refused
- **AND** occupancy never exceeds the configured maximum

#### Scenario: Non-CLI origin requests admission

- **WHEN** a request with untrusted_local origin attempts admission
- **THEN** Todoing rejects it before creating any reservation or lock

### Requirement: Idempotent admission
The client MUST generate and retain the execution ID and high-entropy secret before admission. Retrying the same ID, secret, and task MUST return the existing reservation; inconsistent reuse MUST fail without changing it. Raw secrets MUST never be persisted or disclosed.
#### Scenario: Admission response is lost

- **GIVEN** Todoing committed an admission but the client did not receive the response
- **WHEN** the client retries with the same execution ID, secret, and task
- **THEN** Todoing returns the existing admission
- **AND** does not create another reservation or consume another slot

#### Scenario: Execution ID is reused inconsistently

- **WHEN** a client reuses an execution ID with a different task or secret
- **THEN** Todoing returns execution_conflict
- **AND** leaves the existing reservation unchanged

### Requirement: Execution lifecycle and recovery
Heartbeat, release, and recovery MUST operate on the reservation and its execution lock as one lifecycle. Recovery transfers the same occupied reservation and fences the former owner. Expired reservations remain counted until explicit recovery or operator-confirmed abort.
#### Scenario: Heartbeat renews execution

- **WHEN** the current execution owner sends a valid heartbeat
- **THEN** the existing reservation and associated lock lease are renewed
- **AND** occupied capacity does not increase

#### Scenario: Execution is released

- **WHEN** the current owner successfully calls agent.execution.release
- **THEN** the associated lock and reservation are released atomically
- **AND** one capacity slot becomes available

#### Scenario: Execution lease expires

- **WHEN** an execution lease expires
- **THEN** its reservation continues to count against capacity
- **AND** ordinary admission cannot reuse the slot before explicit recovery or abort

#### Scenario: Execution is recovered

- **WHEN** the current owner proves possession of the execution secret after the recovery grace period, or an Operator confirms through the dedicated CLI command that the former worker has stopped
- **THEN** the same reservation is transferred
- **AND** its fencing generation is incremented
- **AND** occupied capacity does not increase

#### Scenario: Operator aborts abandoned execution

- **WHEN** an Operator explicitly confirms abort through the dedicated CLI command
- **THEN** Todoing records the execution as aborted and releases the reservation and associated lock atomically
- **AND** the slot becomes available
- **AND** the operator's confirmation that the external worker has stopped is recorded in history
- **AND** Todoing does not claim that it killed the external process

#### Scenario: Stale owner attempts to act

- **WHEN** a former owner attempts heartbeat, mutation, release, or reuse after recovery
- **THEN** Todoing rejects the stale operation

### Requirement: Configuration changes are serialized with admission
store.execution-config.set MUST validate a positive integer and serialize with admission using the same SQLite write boundary. File/database mismatch MUST fail closed as config_invalid. External edits MUST NOT be silently adopted; the setter is the repair path.
#### Scenario: Capacity is lowered below occupancy

- **GIVEN** current occupancy is greater than the newly configured maximum
- **WHEN** the new setting takes effect
- **THEN** existing executions continue
- **AND** new admissions are refused until occupancy falls below the new maximum

#### Scenario: Configuration update races with admission

- **WHEN** store.execution-config.set and an admission occur concurrently
- **THEN** both operations are serialized by the same store write boundary
- **AND** the admission uses the effective setting at its serialization point

#### Scenario: Capacity setting is edited outside Todoing

- **WHEN** the configured value differs from the last Todoing-managed value
- **THEN** Todoing does not silently use the external edit
- **AND** returns config_invalid until the value is reconciled through store.execution-config.set

### Requirement: Reservation state and external worker safety
Reservations MUST use active, released, or aborted states; only active consumes capacity. Lease expiry does not free capacity. Todoing grants admission but does not supervise or terminate external workers; operator takeover/abort requires confirmation that the old worker has stopped.
#### Scenario: Lease expires

- **WHEN** an active reservation passes its lease expiry
- **THEN** it remains active and consumes one slot
- **AND** the slot is not reused until successful recovery or abort

#### Scenario: Reservation is released or aborted

- **WHEN** an owner releases an execution or an operator confirms abort after stopping the worker
- **THEN** the reservation enters a terminal state
- **AND** its slot becomes available
- **AND** the reservation cannot be reactivated

#### Scenario: Operator abort cannot kill a worker

- **WHEN** an operator invokes abort
- **THEN** the CLI requires confirmation that the external worker has stopped
- **AND** Todoing records the operator's confirmation
- **AND** Todoing does not claim to terminate the process

### Requirement: No alternate execution path bypasses admission

No CLI command, API operation, direct status transition, or lower-level service path may start or resume an execution without a valid execution reservation.

All execution-start paths MUST call the same admission service. Ordinary task administration and generic task locks MUST remain independent.

#### Scenario: Alternate path attempts to start execution

- **WHEN** a CLI/API path attempts to start or resume execution without a valid reservation
- **THEN** Todoing rejects the operation
- **AND** leaves task and execution state unchanged

#### Scenario: Ordinary administration at full capacity

- **GIVEN** execution capacity is exhausted
- **WHEN** a client performs ordinary task administration
- **THEN** the operation remains governed by existing authorization and lock rules
- **AND** consumes no execution capacity

### Requirement: Explicit refusal and transient contention

Capacity exhaustion MUST return the stable error capacity_exceeded, including effective maximum, occupied count, zero available slots, and blocking task IDs. The response MUST state that the requested execution was not started and MUST NOT expose secrets.

SQLite busy/timeout MUST return a distinct retryable store-busy error. Retries MUST be bounded. Todoing MUST NOT silently queue or wait indefinitely.

#### Scenario: Capacity exhausted response

- **WHEN** a CLI client requests admission at the configured maximum
- **THEN** Todoing returns capacity_exceeded
- **AND** includes structured non-secret capacity details
- **AND** creates no reservation

#### Scenario: SQLite writer contention

- **WHEN** admission cannot acquire the write transaction within the bounded timeout
- **THEN** Todoing returns a retryable store-busy error
- **AND** does not report capacity exhaustion
- **AND** creates no reservation

### Requirement: Additive API and migration compatibility
New API v1 operations and errors MUST be additive; existing envelopes and operations remain compatible. Schemas, operation registry, documentation, and CLI mapping MUST agree. Migration MUST preserve all existing data and lock generations; legacy locks remain edit locks.
#### Scenario: Existing client uses an unchanged API operation

- **WHEN** an existing client sends a previously supported API v1 request
- **THEN** it retains its existing request and response contract

#### Scenario: Existing store is migrated

- **WHEN** an existing store is migrated to the new schema
- **THEN** all existing data and lock state are preserved
- **AND** its effective execution maximum is 1 unless configured otherwise

### Requirement: GUI execution integration is deferred

This change MUST NOT implement GUI authentication, browser-session issuance, or GUI execution admission.

The current UI MUST remain able to perform ordinary task administration without consuming CLI execution capacity. The future GUI change MUST establish authenticated GUI origin independently of CLI, even when both use the same OS account, before introducing any GUI execution exemption.

#### Scenario: Human works with multiple GUI tasks

- **WHEN** a human uses the current GUI to create, inspect, and edit multiple tasks
- **THEN** those operations are not subject to the CLI execution capacity limit
- **AND** existing task-lock and data-integrity rules remain in force

#### Scenario: Future GUI attempts execution before authentication exists

- **WHEN** an unauthenticated GUI/local request attempts an execution operation
- **THEN** Todoing rejects it
- **AND** does not grant a human exemption based on loopback access or caller claims
