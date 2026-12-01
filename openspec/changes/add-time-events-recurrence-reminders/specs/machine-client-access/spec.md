# Machine-client access

## Purpose

Define the complete, non-interactive and auditable interface that allows agents and other software clients to use Todoing task, schedule, reminder and delivery capabilities.

## ADDED Requirements

### Requirement: Expose the complete domain through machine interfaces

The JSON API MUST expose every operation required to create, inspect, update and manage tasks, events, recurrence series and occurrences, alarms, recipients, schedule queries and reminder deliveries. The CLI MUST provide equivalent non-interactive commands for supported operations. No essential domain operation may be available only through an interactive UI or manual database access.

#### Scenario: Agent manages a recurring task

- **WHEN** an agent uses documented API operations to create a recurring task, inspect its occurrences, pause the series and resume it
- **THEN** each operation is available without terminal interaction
- **AND** the response contains stable IDs, resulting state and version information

#### Scenario: Agent inspects an exhausted delivery failure

- **WHEN** an authorized agent queries delivery history after all automatic attempts have failed
- **THEN** the API returns the `failed` state, failure reason, attempt history and any configured fallback outcome
- **AND** the agent can use this information to report the problem to the user

#### Scenario: Agent inspects and retries a failed delivery

- **WHEN** an authorized agent queries delivery history and requests retry of an eligible failed delivery
- **THEN** the API returns the delivery state and audit history
- **AND** retry reuses the same logical delivery identity and outbound idempotency key
- **AND** records a new retry attempt without duplicating successful recipient deliveries

### Requirement: Return structured input requirements

Machine interfaces MUST NOT wait for interactive input. If an operation requires a decision that has no approved default, the API MUST return a structured needs_input response containing a stable code, explanation, available options and relevant context. The unresolved mutation MUST NOT be applied.

#### Scenario: Recurrence requires a user decision

- **WHEN** a client configures a monthly recurrence on day 31 and the product rule requires clarification about missing dates
- **THEN** the API returns needs_input with the supported choices
- **AND** does not create or modify the recurrence until a choice is supplied

#### Scenario: Approved default applies

- **WHEN** an operation encounters a case with an explicitly approved default
- **THEN** the operation applies that default without prompting
- **AND** reports the applied behavior in its structured response

### Requirement: Attribute mutations to a trusted actor

Every mutation MUST be associated with a trusted actor identity and client type supplied by the local API execution/authentication boundary, not accepted as an unauthenticated arbitrary claim in the request body. Audit records MUST include actor identity, client type, timestamp, request/correlation ID, operation, target and outcome. Material changes MUST retain a structured before/after diff or equivalent change record.

#### Scenario: Agent changes an event

- **WHEN** an authenticated agent client changes an event
- **THEN** the audit record identifies the actor and client, operation, target, timestamp and request identity
- **AND** records the resulting version and material field changes

### Requirement: Make mutating API calls idempotent

Mutating API operations MUST accept a request idempotency key. Repeating the same operation with the same key and equivalent normalized payload MUST return the original logical result without applying the mutation again. Reusing the key with a different payload MUST return a stable idempotency conflict error. Request idempotency MUST remain distinct from outbound reminder-delivery idempotency.

#### Scenario: Client retries after a timeout

- **WHEN** an agent repeats a mutation because the response timed out, using the same idempotency key and payload
- **THEN** Todoing returns the original logical result
- **AND** does not create a duplicate task, event, alarm or other mutation

#### Scenario: Idempotency key is reused incorrectly

- **WHEN** a client reuses an idempotency key with a different payload
- **THEN** the API returns a stable idempotency conflict error
- **AND** leaves the previously committed operation unchanged

### Requirement: Apply archive semantics and unambiguous domain rules

Task deletion MUST NOT be exposed as a physical-delete operation. Agents MUST use the archive lifecycle; archived tasks retain their identity, history and relationships and can be restored according to the archive contract. For ordinary mutations, an authorized agent MAY proceed without a separate confirmation when the applicable product rule determines exactly one outcome. Recurrence-series edits MUST follow the approved edit scopes and boundary rules. If those rules do not uniquely determine the result, the API MUST return structured `needs_input` and MUST NOT apply any part of the mutation. This requirement defines product behavior; it does not introduce an agent approval workflow.

#### Scenario: Agent archives a task

- **WHEN** an authorized agent requests removal of a task from active work
- **THEN** Todoing archives the task rather than physically deleting it
- **AND** preserves its identity, history and relationships

#### Scenario: Agent encounters an ambiguous series edit

- **WHEN** an authorized agent edits a recurrence series and existing rules do not uniquely determine how an affected occurrence is treated
- **THEN** Todoing returns `needs_input` with the unresolved choice and relevant context
- **AND** leaves the series and all occurrences unchanged

### Requirement: Enforce project scope and operation permissions

Machine clients MUST be restricted to the active project and the configured permissions of their authenticated actor. Ordinary task or schedule operations MUST NOT expose sink secrets or implicitly authorize external command execution, sink reconfiguration or other privileged settings changes. The actor permission matrix MUST be explicit and testable. Confirmation is not a blanket prerequisite: apply approved domain rules automatically when unambiguous; request user input only when the rules leave a material choice unresolved.

#### Scenario: Agent attempts cross-project access

- **WHEN** a client requests or mutates data outside the active project
- **THEN** Todoing rejects the operation with a stable project-scope error
- **AND** returns or changes no data outside the active project

#### Scenario: Agent attempts a privileged operation

- **WHEN** an actor lacks permission for a privileged configuration or execution operation
- **THEN** Todoing rejects the operation or returns a structured approval-required result according to the configured policy
- **AND** does not perform the privileged action

### Requirement: Discover machine capabilities and schemas

The API MUST expose machine-readable capability discovery covering supported operations, schema versions, limits and relevant feature flags. Every operation MUST have documented request/response schemas and stable error codes, with contract tests.

#### Scenario: Agent discovers available capabilities

- **WHEN** an agent queries API capabilities
- **THEN** the response identifies the supported task, event, recurrence, alarm, recipient, schedule-query and delivery operations
- **AND** reports schema versions and relevant limits

### Requirement: Keep Todoing outside agent orchestration

Todoing MUST NOT register, dispatch, supervise or schedule agent processes as part of this change. Its scheduler MUST process schedule occurrences and reminder deliveries only.

#### Scenario: Tick processes due reminders

- **WHEN** an operator or agent invokes tick
- **THEN** Todoing plans and processes due reminder deliveries
- **AND** does not launch or select an agent


### Requirement: Use the local operating system as the initial trust boundary

The supplied actor_id MUST be treated as attribution, not proof of identity. Access to the project store and Todoing process MUST be restricted by operating-system account permissions; the private store and credentials MUST use owner-only ACL/permissions. The API MUST NOT be exposed as a network service in this change. Ordinary task/schedule operations MUST be separated from privileged sink/security configuration operations. All mutations MUST retain actor, client, request identity and structured change details. Any future credential-based multi-client trust model requires a separate explicit design.

#### Scenario: Reject access from an unauthorized OS account

- **WHEN** a process running under an OS account without access attempts to open the project store
- **THEN** access is denied by the operating-system trust boundary
- **AND** no project data is read or changed


### Requirement: Authenticate local actor context and enforce operation roles

The initial trust boundary MUST be the operating-system identity of the process that launches the local CLI/API. Linux UID or Windows SID MUST be derived by the execution boundary; a request-supplied actor_id MUST be treated only as an audit label and MUST NOT authenticate or authorize. The API MUST remain local/non-networked in this change. Same-OS-user process isolation is explicitly out of scope.

The default for unknown clients/roles MUST be deny. The permission matrix is:
- Reader: read project tasks, events, schedules, history and delivery status.
- Agent: Reader permissions plus task/event/series/alarm CRUD, archive/restore, tick, delivery history and manual retry, within the active project only.
- Operator: Agent permissions plus holiday dataset refresh.
- Owner: all operations, including sink/fallback/secret-reference configuration, executable/host allowlists, role and ACL management.

Ordinary CRUD MUST NOT expose secrets or authorize sink execution/configuration. Secret values MUST never be returned by ordinary API responses.

#### Scenario: Client spoofs actor_id

- **WHEN** a request supplies an actor_id different from the OS process identity
- **THEN** authorization uses the OS-derived identity
- **AND** the supplied value is retained only as untrusted audit metadata or rejected

#### Scenario: Unknown client attempts a mutation

- **WHEN** a client has no configured role
- **THEN** the operation is denied
- **AND** no domain mutation occurs

### Requirement: Protect local project files with owner-only permissions

On Linux, the private store directory and subdirectories MUST use mode 0700 and database, WAL/SHM, lock, backup, manifest and secret files MUST use 0600 with umask 077. On Windows, DACL MUST grant access only to the current user SID and SYSTEM, without broad Users, Authenticated Users or Everyone grants. The process MUST verify ownership/ACL and reject symlink or reparse-point traversal before opening the store. If required permissions cannot be established or verified, store access MUST fail closed.

#### Scenario: Fail closed when permissions are too broad

- **WHEN** the store directory or a protected file grants access to an unauthorized account
- **THEN** Todoing refuses to open the store
- **AND** reports a safe permission error without exposing protected contents

### Requirement: Make API request retries idempotent

Every mutating API request MUST carry a UUIDv4 or UUIDv7 request_id scoped to project, OS-authenticated actor and operation. Todoing MUST atomically store the key, canonical normalized payload hash and original logical response with the mutation. Same key and same normalized payload MUST replay the original result. Same key with a different payload MUST return `idempotency.key_reused` and MUST NOT mutate. Concurrent same-key requests MUST serialize on a unique constraint. Validation failures before mutation do not reserve the key. Idempotency records MUST NOT expire automatically; if response bodies are explicitly purged, a key+payload-hash tombstone MUST remain. This key is distinct from outbound delivery idempotency.

#### Scenario: Retry a timed-out create request

- **WHEN** an agent retries a create operation with the same request_id and normalized payload
- **THEN** Todoing returns the original created entity and version
- **AND** does not create a duplicate

#### Scenario: Reuse a request_id with a changed payload

- **WHEN** a client submits a different normalized payload with an already used request_id in the same scope
- **THEN** Todoing returns `idempotency.key_reused`
- **AND** preserves the original operation and response

### Requirement: Create audit records atomically

Every mutation MUST write its audit record in the same database transaction as the state change. The record MUST contain OS actor key, client type, request ID, operation, target, timestamp, outcome, entity version and structured before/after diff. Denied privileged operations MUST also be logged without secret values.

#### Scenario: Roll back mutation and audit together

- **WHEN** a mutation fails before its database transaction commits
- **THEN** neither the domain change nor its audit record is committed
- **AND** a committed mutation always has its corresponding audit record

### Requirement: Return a stable machine-readable response and error envelope

Every JSON API v1 response MUST contain api_version, request_id and status. Success returns data; unresolved decisions return needs_input; failures return a stable error object with code, safe message, structured details and retryable flag. The API MUST publish the stable error codes defined in `docs/architecture/time-events-technical-contracts.md`. Responses MUST NOT expose secret values or privileged filesystem paths.

A needs_input response MUST include a stable decision code, explanatory message, relevant context, explicit option IDs/labels and `mutation_applied: false`. The client MUST submit the chosen resolution in a new mutation request with a new request_id. The original mutation MUST NOT be partially applied or implicitly resumed.

Capability discovery MUST report supported operations and schema versions, recurrence grammar/version, project timezone, holiday dataset coverage/version, sink contract version, platform security status and configured limits without exposing secrets.

#### Scenario: Resolve an ambiguous operation

- **WHEN** a client receives needs_input and submits an explicit selected option in a new request
- **THEN** Todoing applies only that resolved operation
- **AND** the original request remains immutable in audit history

#### Scenario: Discover capabilities

- **WHEN** a client requests API capabilities
- **THEN** the response reports supported operations, versions, limits and relevant feature flags
- **AND** omits secret values and privileged configuration details


### Requirement: Enforce complete API v1 request identity and atomic idempotency

Every mutating API v1 operation except the explicit bootstrap exceptions `store.init` and `store.migrate` MUST require a UUIDv4 or UUIDv7 `request_id`. Validate it before reserving an idempotency record. Scope the key by (project_id, OS-authenticated actor identity, operation, request_id). Hash normalized mutation arguments and all mutation-relevant context. The idempotency claim, domain mutation, audit record and cached final response MUST commit in one SQLite transaction. A crash MUST leave either all committed or none committed. Concurrent same-key requests MUST serialize. Same key and payload replays the logical result; same key and different payload returns `idempotency.key_reused` without mutation. Read-only operations MUST NOT reserve mutation keys. Bootstrap exceptions MUST remain documented and tested.

#### Scenario: Mutation omits or malforms request identity
- **WHEN** a mutating operation omits request_id or supplies a value other than UUIDv4/UUIDv7
- **THEN** the API rejects it before writing an idempotency row or domain mutation

#### Scenario: Same UUID is used for different operations
- **WHEN** the same project and OS actor use one UUID for two different mutations
- **THEN** the operations have independent idempotency scopes

#### Scenario: Process crashes during a mutation
- **WHEN** the process terminates before the transaction commits
- **THEN** no domain mutation, audit record or idempotency completion is visible
- **AND** retrying the same request can safely execute once

### Requirement: Publish operation-specific API contracts and explicit clarification responses

Request and response JSON Schemas MUST define each registered operation's exact arguments, required fields, types, bounds and response data shape; unknown fields MUST be rejected. Capability discovery MUST publish API and response schema versions, operation registry, per-operation limits, recurrence grammar version, project timezone, holiday coverage/version, sink contract version and platform security status, without secrets or privileged filesystem paths.

A clarification response MUST use top-level `status: "needs_input"` and include `api_version`, `request_id`, stable `code`, safe `message`, relevant `context`, explicit `options` (stable IDs and labels), and `mutation_applied: false`. It MUST NOT be nested as a successful domain result under `data`. The chosen resolution MUST be submitted as a new mutation with a new UUID request_id.

#### Scenario: Validate an operation-specific request
- **WHEN** a client supplies missing, mistyped, out-of-range or unknown operation arguments
- **THEN** validation rejects the request before mutation

#### Scenario: Receive a clarification response
- **WHEN** a mutation requires a user decision
- **THEN** the response uses the top-level needs_input contract with explicit options and context
- **AND** no mutation or idempotency completion is committed

#### Scenario: Discover complete capabilities
- **WHEN** a client invokes api.capabilities
- **THEN** the response includes required schema, security, version and limit metadata without secrets or privileged paths


### Requirement: Authenticate local actors from the operating system

The API request's `actor_id` field MUST remain accepted for v1 wire compatibility but MUST be treated as an untrusted client label. It MUST NOT authenticate an actor, determine authorization, or scope mutation idempotency. The local execution boundary MUST derive the principal from the current OS UID (Unix) or SID (Windows), and distinguish the local client type (CLI/API). Operation history and API idempotency records MUST use this derived principal. Replaying a request with the same project, client type, OS principal and request ID but a different caller-supplied actor label MUST replay the same result and MUST NOT apply a second mutation.

#### Scenario: Caller attempts to spoof actor identity

- **WHEN** two requests use the same request ID and payload but different caller-supplied actor_id labels under the same local OS principal
- **THEN** the second request replays the original response
- **AND** the operation history and idempotency ledger retain the OS-derived principal

### Requirement: Enforce local project roles and fail closed

The local project policy MUST assign Reader, Agent, Operator or Owner to an OS principal. Reader is read-only. Agent can perform ordinary task, calendar, recurrence and reminder operations. Operator additionally manages confirmed project region and holiday datasets. Owner manages store bootstrap/migration/snapshots and privileged sink/security/ACL policy. Unknown or unregistered operations MUST be denied; there MUST NOT be a default role grant for an unknown operation. Authorization denials MUST be appended to the private security audit with OS principal, client type, operation and timestamp.

#### Scenario: Deny an unregistered operation

- **WHEN** an authenticated OS principal invokes an operation absent from the explicit permission matrix
- **THEN** Todoing denies the operation
- **AND** appends the denial to the private security audit with principal, client type, operation and timestamp


### Requirement: Protect local project storage with OS permissions

The `.todoing` directory and all descendants MUST be protected from other local OS principals. Unix directories MUST use owner-only mode 0700 and regular files owner-only mode 0600 (owner-only executable hooks may use 0700). On Windows, the private-store root MUST have a protected DACL granting Full Control only to the current OS SID and SYSTEM. A descendant MUST either have its own protected DACL with only those explicit ACEs, or have an auto-inherited DACL whose complete ACE set grants Full Control only to the same current-user SID and SYSTEM. An unprotected descendant may contain explicit ACEs only for those same two principals; it MUST NOT add any additional principal, permission, deny ACE or object-specific ACE. Broad principals and additional ACEs MUST be rejected. Symlinks and Windows reparse points MUST be rejected. Failure to establish or verify the security boundary MUST fail closed before opening the database or processing an API/CLI request.

#### Scenario: Reject access by another OS principal

- **WHEN** a process running as a different OS principal attempts to access the private project store
- **THEN** the operating-system ACL denies access
- **AND** Todoing fails closed before reading the database or processing the request

