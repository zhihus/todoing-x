# Agent execution capacity

## Requirements

### Requirement: Store-scoped capacity discovery

Todoing MUST expose a generic read-only API operation that reports agent execution capacity for the store identified by the request's existing project scope. The operation MUST NOT depend on Manifest-specific identifiers or configuration.

The response MUST report the effective maximum, current admitted agent execution count, remaining capacity, and enough information about admitted executions for a consumer to explain occupied capacity. It MUST NOT expose lock tokens or secret values.

The operation MUST be informational only and MUST NOT reserve capacity.

#### Scenario: Consumer queries an unused store

- **WHEN** an authorized client requests capacity for a store with no admitted agent executions
- **THEN** Todoing returns the configured maximum
- **AND** reports zero occupied executions
- **AND** reports all configured slots as available
- **AND** creates no lock or reservation

#### Scenario: Consumer queries a store with active agent work

- **WHEN** an authorized client requests capacity while agent task executions are admitted
- **THEN** Todoing reports the occupied count and remaining capacity
- **AND** identifies the active task executions without exposing credentials

### Requirement: Default and configurable per-store limit

Todoing MUST apply a default maximum of **1** concurrent agent task execution when the store has no explicit setting.

A user MUST be able to override the default with a positive integer in the store's configuration. Existing configuration files without the setting MUST remain valid and MUST use the default without requiring a rewrite.

Zero, negative, non-integer, and malformed values MUST be rejected. Zero MUST NOT mean unlimited.

#### Scenario: Existing store has no setting

- **WHEN** Todoing loads a valid store configuration that does not contain the agent capacity setting
- **THEN** the effective maximum is 1

#### Scenario: User overrides the default

- **WHEN** a valid positive integer override is configured for a store
- **THEN** capacity discovery and agent admission use that store's configured value

#### Scenario: Invalid limit is configured

- **WHEN** the configured value is zero, negative, non-integer, or malformed
- **THEN** Todoing rejects the configuration with a stable diagnostic
- **AND** does not silently disable the limit

### Requirement: Human operations are exempt

Todoing MUST NOT apply the agent execution capacity limit to a human using Todoing's user interface.

Human operations MUST NOT consume agent execution slots. This exemption MUST NOT bypass existing exclusive task-lock ownership or read/write isolation.

#### Scenario: Human works with multiple tasks

- **WHEN** a human uses Todoing to work with multiple tasks while agent capacity is occupied or exhausted
- **THEN** the agent capacity limit does not reject the human's operations
- **AND** no agent execution slots are consumed by those human operations
- **AND** existing task-lock protection remains in force

### Requirement: Trusted agent identity

Todoing MUST distinguish Agent callers from human callers using trusted identity and client-role information established at the local CLI/API boundary.

Todoing MUST NOT trust a caller-supplied request field such as `actor_id`, `actor_type`, or `client_type` as proof that the caller is or is not an agent. The existing `actor_id` remains audit attribution only.

Unknown or unverifiable caller roles MUST fail closed for operations that can start or mutate agent work.

#### Scenario: Agent cannot impersonate a human

- **WHEN** a caller supplies a request field claiming to be a human but the trusted local execution context identifies it as an Agent
- **THEN** Todoing applies the agent capacity and execution-ownership rules

#### Scenario: Untrusted caller attempts agent mutation

- **WHEN** Todoing cannot establish the trusted role of a caller attempting a task mutation
- **THEN** Todoing rejects the mutation
- **AND** creates no task change or execution reservation

### Requirement: Atomic agent admission

For an authenticated Agent caller, Todoing MUST check capacity and acquire the task's exclusive execution lock/reservation as one atomic operation.

The capacity check MUST be serialized against concurrent admission attempts for the same store. No two requests may both consume the final available slot.

A successful capacity query MUST NOT be treated as an admission grant.

#### Scenario: Agent starts within capacity

- **GIVEN** at least one slot is available
- **WHEN** an Agent successfully acquires a task for execution
- **THEN** Todoing atomically acquires the task lock and occupies exactly one agent execution slot

#### Scenario: Agent starts when capacity is exhausted

- **GIVEN** the store has no available agent execution slots
- **WHEN** an Agent attempts to acquire another task for execution
- **THEN** Todoing rejects the request with the stable error code `capacity_exceeded`
- **AND** returns the effective limit, current occupancy, zero available slots, and blocking task identifiers
- **AND** creates no lock or reservation for the requested task
- **AND** makes clear that the task was not started

#### Scenario: Concurrent agents compete for the last slot

- **GIVEN** exactly one slot remains
- **WHEN** two or more Agent clients concurrently attempt to acquire different tasks
- **THEN** exactly one request succeeds
- **AND** all other requests receive `capacity_exceeded`
- **AND** the store never exceeds its configured limit

### Requirement: No agent mutation bypass

An Agent MUST NOT mutate an existing task unless it owns a valid, unexpired execution lock/reservation for that task. Creating a task record is not itself execution and does not consume capacity; an Agent MUST acquire an execution lock before doing work on the created task. A workflow status label alone MUST NOT be treated as an execution reservation.

This requirement MUST apply to every task mutation path exposed through the JSON API and CLI, including status changes, completion, cancellation, labels, dependencies, references, reviews, commits, archive, and restore where applicable.

Read-only operations MUST NOT consume capacity, subject to existing task-lock read exclusion.

#### Scenario: Agent creates a task record without starting execution

- **WHEN** an Agent creates a task record without acquiring an execution lock
- **THEN** the task is created according to normal task-creation rules
- **AND** no agent execution slot is consumed
- **AND** the Agent cannot perform subsequent task-scoped work mutations until it acquires an execution lock

#### Scenario: Agent tries to mutate an unlocked task

- **WHEN** an Agent attempts a task mutation without first acquiring the task's execution lock/reservation
- **THEN** Todoing rejects the operation
- **AND** leaves task state unchanged

#### Scenario: Agent mutates a task it owns

- **GIVEN** an Agent owns a valid execution lock/reservation for the task
- **WHEN** it performs an allowed task mutation with the matching lock token and fencing generation
- **THEN** Todoing applies the mutation under existing lock and history/version atomicity rules

#### Scenario: Agent attempts to use another owner's task

- **WHEN** an Agent attempts a protected task operation using another owner's token or stale fencing generation
- **THEN** Todoing rejects the operation without exposing protected task data or changing task state

### Requirement: Capacity lifecycle and recovery

An admitted agent execution MUST occupy capacity until its execution lock/reservation is released or recovered according to the existing lease and fencing contract.

Heartbeat MUST renew the existing execution lease without consuming another slot. Release MUST free the slot. Expired locks MUST remain blocking until explicit recovery, consistent with the existing lock contract. Recovery MUST fence the former owner.

#### Scenario: Agent releases execution

- **GIVEN** an Agent owns an admitted execution lock/reservation
- **WHEN** it successfully releases the lock
- **THEN** the execution no longer consumes agent capacity

#### Scenario: Agent process terminates abnormally

- **GIVEN** an admitted execution lease expires
- **WHEN** the lease has expired but the configured recovery grace has not elapsed or recovery has not completed
- **THEN** the execution remains blocking for capacity
- **AND** a new Agent cannot take the slot through an ordinary acquire

#### Scenario: Stale owner attempts to continue

- **GIVEN** an expired execution has been recovered and its fencing generation incremented
- **WHEN** the former owner attempts a heartbeat or task mutation
- **THEN** Todoing rejects the stale operation

### Requirement: Explicit capacity refusal

When an Agent admission is rejected because the limit is exhausted, Todoing MUST return a structured, stable error response.

The error MUST state that the task was not started and MUST include the configured limit, occupied count, available count, and blocking task identifiers. It MUST NOT expose tokens or secrets.

Todoing MUST NOT silently wait, queue, or retry the request.

#### Scenario: Capacity exhausted response

- **WHEN** an Agent attempts to start work at the configured limit
- **THEN** the API returns `capacity_exceeded`
- **AND** the response explains that the task was not started
- **AND** the response includes structured capacity details
