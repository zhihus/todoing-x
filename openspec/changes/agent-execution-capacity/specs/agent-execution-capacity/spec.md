# Spec Delta

## Purpose

Define store-wide admission and lifecycle rules for concurrent Todoing CLI task execution, without limiting ordinary GUI task administration.

## ADDED Requirements


### Requirement: Trusted request origin

Todoing MUST establish request origin in internal application context before processing request data. The context MUST be non-serializable and MUST NOT be populated from request fields.

The supported internal values are cli, gui, and untrusted_local. The CLI/API entry point MUST assign cli. The current unauthenticated loopback UI ingress MUST assign untrusted_local. The gui value is reserved until a separate authenticated GUI integration is delivered.

Todoing MUST NOT infer origin from OS username, actor ID, environment variables, CLI arguments, process name, HTTP headers, or caller-supplied JSON fields.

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

Todoing MUST enforce one aggregate concurrent execution limit per project-local store. The limit MUST apply to every CLI-origin execution regardless of actor ID, agent identity, or operating-system account.

The default maximum MUST be 1. A store may override it with a positive integer in .todoing/config.toml at [execution].max_concurrent. The supported store.execution-config.set operation MUST serialize updates with admission. External edits MUST NOT be silently adopted.

The capacity limit MUST NOT apply to ordinary task administration, reading, metadata changes, status changes, or generic task edit locks.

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

Todoing MUST expose the generic API operation agent.capacity.get, scoped to the current store selected by project_id.

The response MUST include effective maximum, occupied count, remaining capacity, and minimal active execution details. Remaining capacity MUST be derived as max(0, max_concurrent - occupied).

The response MUST NOT expose execution secrets, lock tokens, secret hashes, actor IDs, credentials, task descriptions, or unrelated task data.

The operation MUST NOT create, renew, or release a reservation. All returned fields MUST describe one consistent SQLite read snapshot. If the canonical config fingerprint does not match the committed effective setting, the operation MUST return config_invalid rather than report potentially misleading capacity.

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

Todoing MUST expose agent.execution.acquire as the only operation that starts a CLI execution.

The operation MUST require trusted CLI origin, a valid task ID, a client-generated execution ID, and a high-entropy execution secret. The client-generated secret MUST also serve as the bearer credential for the associated execution-purpose task lock. Todoing MUST store only cryptographic hashes of the secret in the reservation and lock records.

Within one SQLite write transaction, Todoing MUST validate the request, serialize against other admissions, check capacity, acquire an execution-purpose task lock, create one durable execution reservation, and append the admission history event.

A successful admission MUST be committed before the caller starts external work. A capacity query MUST NOT be treated as a start grant.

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

The client MUST generate and retain the execution ID and secret before sending the admission request. The secret is also the execution lock credential, so a lost response does not strand a server-generated token. Todoing MUST scope the idempotency record to the store and execution ID.

A retry with the same execution ID, secret, task, and operation MUST return the existing reservation without creating another lock or consuming another slot. Reuse of the execution ID with a different task or secret MUST be rejected.

Secrets MUST be stored only as cryptographic hashes and MUST NOT appear in logs, history, capacity responses, or error details.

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

Every admitted execution MUST remain counted until explicit release or abort. Heartbeat MUST renew the same execution reservation and associated lock lease. Expired reservations MUST continue to occupy capacity until explicit recovery or abort.

Recovery MUST transfer the existing reservation, not create a second one, and MUST increment the fencing generation. Operator takeover without the previous secret MUST require explicit confirmation that the former worker has stopped. A stale owner MUST NOT mutate Todoing state after recovery. Fencing does not stop arbitrary external side effects.

Generic task-lock heartbeat, release, and recovery MUST NOT manage an execution-purpose lock. The caller must use agent.execution.recover to continue execution or the explicit operator-initiated agent.execution.abort operation to terminate it and free capacity.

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

Todoing MUST expose store.execution-config.set as the supported way to change the effective capacity setting. The operation MUST validate a positive integer and acquire the same SQLite write boundary as execution admission. It MUST publish the setting to .todoing/config.toml and update the committed SQLite fingerprint/value while holding that boundary. Because the filesystem and SQLite cannot share one atomic transaction, any crash-created mismatch MUST fail closed as config_invalid. Admission and capacity discovery MUST verify the fingerprint. External edits MUST NOT be silently adopted; the supported setter MUST reconcile the file and database.

Lowering the limit MUST NOT terminate or revoke existing executions. New admissions MUST be refused until occupancy is below the new limit.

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

Every admitted reservation MUST begin in the active state and consume one slot. Only released and aborted are terminal states and neither consumes capacity. Lease expiry MUST NOT make a reservation terminal or free its slot. Recovery MUST keep the reservation active and transfer ownership without increasing occupancy. A terminal reservation MUST NOT be reactivated; a new execution requires a new execution ID and admission.

Todoing grants admission but does not launch, supervise, or terminate arbitrary external worker processes. Operator takeover without the previous secret and operator abort MUST require interactive confirmation that the former worker has stopped. Todoing MUST NOT claim that it killed the worker. Fencing protects Todoing state only and does not guarantee prevention of external side effects.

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

The new operations MUST be added compatibly to API v1 with these contracts: agent.capacity.get accepts no arguments; store.execution-config.set accepts a positive integer max_concurrent; agent.execution.acquire accepts task_id, execution_id, and execution_secret; heartbeat and release accept execution_id, execution_secret, and fencing_generation; recover accepts execution_id, previous_secret (unless operator-confirmed), new_secret, and fencing_generation; abort accepts execution_id and requires internal operator-confirmation context. Request and response envelopes MUST remain unchanged. Operation lists, JSON schemas, error enums, CLI output, and API documentation MUST be updated together.

The SQLite migration MUST be additive and preserve existing tasks, versions, history, locks, fencing generations, and project identity. Existing generic locks MUST NOT be reclassified as execution reservations.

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
