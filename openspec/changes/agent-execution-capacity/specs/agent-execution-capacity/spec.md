# Agent execution capacity and trusted client origin

## Requirement: Trusted client-origin foundation

Todoing MUST define distinct trusted client-origin values for at least CLI and GUI. Client origin MUST be established by a Todoing-controlled trust boundary and MUST NOT be inferred from the operating-system account alone.

Todoing MUST NOT accept request-supplied `actor_id`, `actor_type`, `client_type`, `is_agent`, or equivalent fields as proof of origin or authorization role. Environment variables, command-line arguments, or process names MUST NOT be treated as trusted proof unless the implementation demonstrates that they cannot be forged by the caller within the supported threat model.

Origin determines the capacity policy; authorization role independently determines which operations the caller may perform. CLI-origin task execution is capacity-limited regardless of caller role. Only authenticated human GUI-origin operations receive the future GUI exemption.

#### Scenario: CLI and GUI share an OS account

- **WHEN** Todoing receives requests from CLI and GUI processes running under the same OS account
- **THEN** the architecture provides a trusted way to distinguish their origins
- **AND** does not treat the shared OS account as sufficient proof that they are the same client type

#### Scenario: Caller attempts to spoof origin or role

- **WHEN** a caller supplies request fields claiming GUI origin or human role
- **THEN** Todoing ignores those fields for authorization
- **AND** derives origin and role only from trusted local context

## Requirement: Phase 1 implements trusted CLI; GUI integration is deferred

This change MUST fully implement trusted CLI-origin classification and enforce capacity for every CLI-origin task execution. Authorization roles remain separate and MUST NOT exempt CLI execution from capacity.

This change MUST NOT implement GUI authentication, GUI session issuance, GUI request propagation, or GUI integration with the capacity mechanism.

The architecture MUST reserve a distinct GUI origin so that a later change can integrate the graphical interface without redesigning the client-origin model.

A later GUI change MUST establish trusted GUI origin independently from CLI, including when both run under the same OS account, and MUST ensure that human GUI task work is not subject to Agent capacity limits.

Until GUI integration is implemented, Todoing MUST NOT grant an unrestricted human exemption to an unverifiable caller merely because it claims GUI origin. Unknown/unverifiable callers MUST fail closed for operations capable of starting or mutating Agent work.

#### Scenario: CLI Agent starts work in phase 1

- **WHEN** a trusted CLI Agent attempts to start a task
- **THEN** Todoing applies capacity admission and execution ownership rules

#### Scenario: GUI integration has not yet been delivered

- **WHEN** this change is complete but the later GUI integration has not been implemented
- **THEN** the CLI trust and capacity mechanism is implemented
- **AND** GUI integration is explicitly reported as deferred
- **AND** no claim is made that GUI-origin authentication has been completed

## Requirement: Store-scoped capacity discovery

Todoing MUST expose a generic read-only API operation reporting Agent execution capacity for the store identified by the request's existing project scope. It MUST NOT depend on Manifest-specific identifiers or configuration.

The response MUST report the effective store-wide maximum, current admitted CLI execution count across all agents, remaining capacity, and enough non-secret information about admitted executions for a consumer to explain occupied capacity. It MUST NOT expose lock tokens or secrets.

The operation MUST be informational only and MUST NOT reserve capacity.

#### Scenario: Consumer queries an unused store

- **WHEN** an authorized client requests capacity for a store with no admitted Agent executions
- **THEN** Todoing returns the configured maximum
- **AND** reports zero occupied executions
- **AND** reports all configured slots as available
- **AND** creates no lock or reservation

#### Scenario: Consumer queries a store with active Agent work

- **WHEN** an authorized client requests capacity while Agent task executions are admitted
- **THEN** Todoing reports occupied count and remaining capacity
- **AND** identifies active task executions without exposing credentials

## Requirement: Default and configurable per-store limit

Todoing MUST apply a default maximum of **1** concurrent CLI-origin task execution across all CLI agents using the store when the store has no explicit setting.

A user MUST be able to override the default with a positive integer in that store's configuration. The value is the aggregate store-wide ceiling shared by all agents, not a per-agent quota. Existing configuration files without the setting MUST remain valid and MUST use the default without requiring a rewrite.

Zero, negative, non-integer, and malformed values MUST be rejected. Zero MUST NOT mean unlimited.

#### Scenario: Existing store has no setting

- **WHEN** Todoing loads a valid store configuration without the capacity setting
- **THEN** the effective maximum is 1

#### Scenario: User overrides the default

- **WHEN** a valid positive integer override is configured for a store
- **THEN** capacity discovery and Agent admission use that store's configured value

#### Scenario: Invalid limit is configured

- **WHEN** the configured value is zero, negative, non-integer, or malformed
- **THEN** Todoing rejects the configuration with a stable diagnostic
- **AND** does not silently disable the limit

## Requirement: Human GUI operations are exempt (GUI phase)

When the later GUI integration is implemented, Todoing MUST NOT apply the Agent execution capacity limit to human operations authenticated as originating from the Todoing GUI.

Human GUI operations MUST NOT consume Agent execution slots. This exemption MUST NOT bypass existing exclusive task-lock ownership or read/write isolation.

This requirement is a future integration requirement; this change does not implement or claim GUI integration.

#### Scenario: Human works with multiple tasks through GUI

- **WHEN** a human uses the authenticated Todoing GUI to work with multiple tasks while Agent capacity is occupied or exhausted
- **THEN** Agent capacity does not reject the human's GUI operations
- **AND** those operations consume no Agent execution slots
- **AND** existing task-lock protection remains in force

## Requirement: Trusted CLI Agent identity and role

Todoing MUST distinguish trusted CLI origin from caller authorization role. It MUST establish the Agent role for CLI Agent operations using trusted local context, not arbitrary request fields.

Unknown or unverifiable caller roles MUST fail closed for operations that can start or mutate Agent work. A CLI caller MUST NOT be able to claim GUI origin or human role to evade Agent admission.

#### Scenario: CLI Agent attempts to impersonate GUI

- **WHEN** a CLI Agent supplies request data claiming GUI origin or human role
- **THEN** Todoing uses the trusted CLI Agent context
- **AND** applies Agent capacity and execution-ownership rules

#### Scenario: Untrusted CLI caller attempts Agent mutation

- **WHEN** Todoing cannot establish the trusted role of a CLI caller attempting a task mutation
- **THEN** Todoing rejects the mutation
- **AND** creates no task change or execution reservation

## Requirement: Atomic Agent admission

For every CLI-origin request that starts or resumes task execution, Todoing MUST check capacity and create a durable execution reservation as one atomic operation. A generic task edit lock alone MUST NOT consume execution capacity. If execution also requires exclusive task access, the task lock and execution reservation MUST be coordinated atomically but remain distinct concepts.

The capacity check MUST be serialized against concurrent admission attempts for the same store. No two requests may both consume the final available slot.

A successful capacity query MUST NOT be treated as an admission grant.

#### Scenario: Agent starts within capacity

- **GIVEN** at least one slot is available
- **WHEN** a trusted CLI Agent successfully acquires a task for execution
- **THEN** Todoing atomically acquires the task lock and occupies exactly one Agent execution slot

#### Scenario: Agent starts when capacity is exhausted

- **GIVEN** the store has no available Agent execution slots
- **WHEN** a trusted CLI Agent attempts to acquire another task
- **THEN** Todoing rejects the request with stable error code `capacity_exceeded`
- **AND** returns effective limit, current occupancy, zero available slots, and blocking task identifiers
- **AND** creates no lock or reservation for the requested task
- **AND** clearly states that the task was not started

#### Scenario: Concurrent Agents compete for the last slot

- **GIVEN** exactly one slot remains
- **WHEN** two or more trusted CLI Agent clients concurrently attempt to acquire different tasks
- **THEN** exactly one request succeeds
- **AND** all other requests receive `capacity_exceeded`
- **AND** the store never exceeds its configured limit

## Requirement: No execution-admission bypass

Every CLI/API operation that starts or resumes task execution MUST require a valid execution reservation. No alternate command, direct status transition, or lower-level API may create an executing state without successful admission.

Ordinary task administration (for example, task creation, description edits, labels, dependencies, and references) MUST NOT require or consume an execution reservation unless the operation itself starts/resumes execution. Existing authorization, validation, history, and task-lock rules continue to apply. A status field alone MUST NOT create execution ownership; transitions into an executing state MUST be coupled to successful admission.

Read-only operations MUST NOT consume capacity, subject to existing task-lock read exclusion. A task locked by another owner remains protected.

#### Scenario: Agent creates a task record without starting execution

- **WHEN** a CLI-origin client creates a task record without starting execution
- **THEN** the task is created according to normal task-creation rules
- **AND** no execution slot is consumed

#### Scenario: CLI starts execution through an alternate path

- **WHEN** a CLI-origin client attempts to start/resume execution through any API or CLI route other than the canonical admission operation
- **THEN** Todoing rejects the operation
- **AND** leaves task execution state unchanged

#### Scenario: CLI performs ordinary task administration

- **WHEN** an authorized CLI-origin client edits task metadata without starting/resuming execution
- **THEN** ordinary authorization and task-lock rules apply
- **AND** no execution slot is consumed

## Requirement: Capacity lifecycle and recovery

An admitted CLI-origin execution MUST occupy capacity until its dedicated execution reservation is released or recovered according to the lease and fencing contract.

Heartbeat MUST renew the existing lease without consuming another slot. Release MUST free the slot. Expired locks MUST remain blocking until explicit recovery, consistent with the existing lock contract. Recovery MUST fence the former owner.

#### Scenario: Agent releases execution

- **GIVEN** a CLI Agent owns an admitted execution lock/reservation
- **WHEN** it successfully releases the lock
- **THEN** the execution no longer consumes Agent capacity

#### Scenario: Agent process terminates abnormally

- **GIVEN** an admitted execution lease expires
- **WHEN** lease expiry has occurred but recovery grace has not elapsed or recovery has not completed
- **THEN** the execution remains blocking for capacity
- **AND** another Agent cannot take the slot through ordinary acquire

#### Scenario: Stale owner attempts to continue

- **GIVEN** an expired execution has been recovered and its fencing generation incremented
- **WHEN** the former owner attempts heartbeat or task mutation
- **THEN** Todoing rejects the stale operation

## Requirement: Idempotent admission retry

Admission MUST be safe when a client loses the response after Todoing commits the lock/reservation and retries the same logical request. Todoing MUST provide an idempotent retry contract so the same logical admission cannot create another execution or consume another slot. The idempotency identity MUST be scoped to authenticated caller, store, and target task; replay behavior and retention MUST be documented.

#### Scenario: Admission response is lost

- **GIVEN** Todoing committed an admission but the client did not receive the response
- **WHEN** the client retries the same logical request with the same idempotency identity
- **THEN** Todoing returns the original admission outcome
- **AND** does not create another lock or consume another slot

## Requirement: Consistent capacity snapshots and transient contention

The capacity query MUST return maximum, occupancy, remaining capacity, and active execution details from one consistent store snapshot. Remaining capacity MUST be derived as `max(0, limit - occupied)`.

Concurrent admission MUST serialize before occupancy is read and before the decision is made. SQLite busy/timeout conditions MUST return a distinct transient error and MUST NOT be reported as `capacity_exceeded`. Retries MUST be bounded; Todoing MUST NOT wait indefinitely or silently queue.

#### Scenario: Store writer contention

- **WHEN** admission cannot acquire the store write transaction within the bounded wait
- **THEN** Todoing returns a transient store-busy error
- **AND** creates no lock or reservation
- **AND** does not report capacity exhaustion

#### Scenario: Capacity response is consistent

- **WHEN** a consumer queries capacity while executions change
- **THEN** all capacity fields and active execution details describe one consistent database snapshot

## Requirement: Explicit capacity refusal

When a CLI Agent admission is rejected because capacity is exhausted, Todoing MUST return a structured, stable error response.

The error MUST state that the task was not started and MUST include configured limit, occupied count, available count, and blocking task identifiers. It MUST NOT expose tokens or secrets.

Todoing MUST NOT silently wait, queue, or retry the request.

#### Scenario: Capacity exhausted response

- **WHEN** a CLI Agent attempts to start work at the configured limit
- **THEN** the API returns `capacity_exceeded`
- **AND** the response explains that the task was not started
- **AND** the response includes structured capacity details
