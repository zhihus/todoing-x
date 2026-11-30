# Design: trusted client origin and agent execution capacity

## 1. Verified current implementation facts

Verified against the `develop` branch when this change was prepared:

- Each project has its own `.todoing/todoing.db` and `.todoing/config.toml`.
- JSON API v1 identifies the current store through required `project_id`; this is a namespace guard, not authentication.
- Request `actor_id` is audit attribution only.
- API v1 exposes `store.info` and task lock acquire/heartbeat/release/recover; no capacity query or capacity reservation operation exists.
- Task locks are exclusive, lease-based, and fenced. Acquisition uses a short SQLite EXCLUSIVE transaction. An expired lock remains blocking until explicit recovery after the configured grace period.
- Current task operations require a lock token only when a task is already locked. An Agent can currently mutate an unlocked task without acquiring a lock.
- The existing security design specifies OS-derived actor identity and client role at the CLI/API launcher boundary, with unknown roles denied by default. Implementation and security verification are incomplete.
- OS-derived identity alone cannot distinguish GUI and CLI processes running under the same OS account.
- API v1 error codes are a fixed list; adding `capacity_exceeded` requires updating the envelope schema, operation contract, CLI mapping, and tests.

These facts mean that neither a read-only capacity query nor a caller-supplied `client_type` field is sufficient. The trusted origin must be established outside untrusted request data, at a boundary Todoing controls.

## 2. Client-origin and identity model

### 2.1 Required conceptual distinction

Todoing must represent at least these client origins:

- `cli`: request entered through the Todoing command-line client/process boundary.
- `gui`: request entered through the Todoing graphical application boundary.

Origin answers **which Todoing client surface initiated the request**. It is not, by itself, the human/agent authorization role. Todoing must separately establish whether a CLI caller is a human administrative/operator action or an Agent execution action, using trusted context. Do not equate every CLI invocation with an Agent unless repository behavior and product decisions establish that contract.

The following are not acceptable proof of origin or role:
- request fields such as `actor_id`, `actor_type`, `client_type`, or `is_agent`;
- an environment variable or command-line argument that the caller can freely set;
- the OS username alone;
- a process name or executable name without a verified trust boundary.

The trusted origin/role context must be created or validated by Todoing-controlled code at the local launcher/API boundary and propagated internally to operation handlers. Unknown or unverifiable context must fail closed for operations that can start or mutate Agent work.

### 2.2 Phase 1: CLI implementation

This change implements the CLI side fully:

1. Establish a trusted `cli` origin for requests entering through the supported Todoing CLI/API launcher path.
2. Apply capacity admission to every CLI-origin task execution, without inferring whether a human or agent initiated the CLI command.
3. Keep authorization role (operation permissions) separate from client origin (capacity policy).
4. Treat direct JSON API requests without trusted GUI context as restricted; they cannot self-assert GUI origin.
5. Enforce the policy at the shared service/domain layer so every CLI/API route uses the same admission check.

The precise trusted-origin mechanism is not selected until the actual CLI/API launch architecture and platform security facilities are inspected. The design must state its threat model and prove how GUI is distinguished from CLI under the same OS account. A caller-controlled field, environment variable, command-line argument, process name, or token readable by every process under that account is not sufficient against a malicious same-user process. If current architecture cannot provide that guarantee, specify a trusted broker/IPC or OS-isolation boundary; do not claim secure distinction without it.

### 2.3 GUI is explicitly deferred

This change does **not** implement GUI authentication, GUI session issuance, GUI request propagation, or GUI integration with the capacity API.

The architecture must reserve a distinct `gui` origin and avoid designing the CLI contract in a way that makes future GUI identification impossible. However:
- no GUI token/session mechanism is to be invented or implemented in this phase;
- no GUI integration is claimed complete;
- the later GUI change must establish a trusted GUI origin distinct from CLI even when both run under the same OS account;
- human GUI task work must remain unrestricted by the Agent capacity limit;
- GUI operations must still obey ordinary task-lock ownership and data-integrity rules.

Until that later integration exists, this phase must not classify arbitrary untrusted requests as GUI merely to exempt them from capacity checks. Unverifiable requests that could perform Agent work are rejected.

## 3. Capacity behavior

### 3.1 Store-scoped capacity query

Add one generic read-only API operation, proposed name `agent.capacity.get`. It operates on the store selected by the normal API envelope's `project_id`; it does not accept a Manifest project identifier or a second store selector.

Response requirements:
- configured effective maximum;
- current admitted Agent execution count;
- remaining capacity (never negative);
- active task executions sufficient for a consumer to explain occupied capacity;
- no lock tokens, secrets, or credentials.

The query is informational only. It does not reserve a slot and is not a start grant.

### 3.2 Atomic CLI Agent admission

Introduce an explicit execution-admission operation/API as the capacity boundary. Do not equate an ordinary task edit lock with an execution reservation: GUI users and CLI operators may lock/edit tasks without starting Agent execution, and such locks must not consume Agent capacity.

For a trusted CLI-origin execution request, the execution-admission operation must perform all of the following within one SQLite transaction. If exclusive task access is also required, acquire/validate the existing task lock in that same transaction, but keep the execution reservation as a distinct durable concept:
1. establish trusted CLI origin and Agent role from the internal trusted context;
2. validate target task and existing lock rules;
3. count current admitted Agent executions for this store;
4. reject with `capacity_exceeded` if the effective limit is reached;
5. acquire the task lock and establish/retain exactly one execution reservation.

The capacity check and reservation/lock write must be serialized against every other admission attempt. Two concurrent requests for the last slot must not both succeed.

A successful `agent.capacity.get` call is not a token or admission grant. Only successful atomic admission permits execution.

An Agent recovery of an already-counted expired execution must transfer the existing reservation rather than consume another slot. Human/operator recovery semantics remain unresolved.

### 3.3 No alternate CLI Agent mutation path

Every operation that starts or resumes task execution through CLI/API must pass through the same execution-admission operation. No alternate command, direct status transition, or lower-level API may create an executing state without a valid execution reservation.

Do not require an execution reservation for unrelated task administration (for example, creating a task, editing its description, labels, dependencies, or references) unless that operation itself starts/resumes execution. Existing authorization, validation, history, and task-lock rules continue to govern those operations. A status field alone must never create execution ownership; transitions into an executing state must be coupled to successful admission.

Read-only operations do not consume capacity, subject to existing lock read-exclusion rules. A task locked by another owner remains protected.

All CLI-origin task execution is capacity-limited, regardless of whether a human or agent initiated the CLI command. Authorization roles independently determine permitted operations but do not create a capacity exemption. Only authenticated human GUI-origin operations receive the future GUI exemption.

## 4. Capacity accounting and lifecycle

Capacity is derived only from durable execution reservations created by successful execution admission, not from task status names or generic task edit locks. The configured maximum is aggregate across all agents using the same store, not a separate allowance per agent. A task lock by itself does not consume execution capacity. The reservation may reference the task lock, but its lifecycle and accounting must be explicit and unambiguous.

Preserve existing lease/fencing semantics:
- successful Agent admission occupies one slot;
- heartbeat renews the same lease and does not consume another slot;
- release frees the slot;
- expired lock remains blocking until explicit recovery, consistent with current lock contract;
- recovery increments fencing generation and prevents former owner from acting;
- stale owners cannot mutate tasks or free/reuse slots.

An Agent recovering its own expired execution transfers the existing occupied slot. Human Operator/Owner recovery semantics must be decided before implementation.

## 5. Configuration

The maximum belongs to the current store's `.todoing/config.toml`.

- Missing setting means effective default **1**.
- Explicit override is a positive integer.
- Zero, negative, non-integer, and malformed values are rejected; zero does not mean unlimited.
- Existing stores without the key remain valid and are not rewritten solely to insert the default.
- Exact key name remains open.
- Lowering the limit must not silently terminate or revoke admitted work. Safe provisional behavior: existing executions continue; new admissions are refused until occupancy falls below the new limit. Confirm before implementation.
- Configuration reads and admission must have a consistency rule so concurrent CLI/API processes cannot make admission decisions from incompatible snapshots during a config update. Select the implementation only after inspecting current config reload and SQLite transaction boundaries.

## 6. API contract changes

Proposed additive API changes, subject to compatibility decision:

| Operation / contract | Purpose |
|---|---|
| `agent.capacity.get` | Read current store's effective limit, occupancy, free capacity, and active Agent executions. |
| Execution-admission operation (public name TBD) | Atomically checks store capacity and creates one durable execution reservation for a CLI-origin execution. It may coordinate a task lock if required, but a generic task lock is not itself a reservation. |
| Execution-start/resume paths | Require a valid execution reservation across every CLI/API route; ordinary task administration remains governed by existing authorization and task-lock rules. |
| `capacity_exceeded` | Stable structured refusal; explicitly states requested task was not started. |
| Trusted client context | Internally distinguishes CLI origin and caller role; GUI origin is reserved for later integration. |

The operation name is proposed, not an accepted public API name. Error response must include effective limit, current occupancy, zero available capacity, and blocking task IDs, without tokens/secrets. It must make clear that no lock/reservation was created for the rejected task.

Consumers such as Manifest may query capacity to plan dispatch, but must handle an admission refusal because capacity can change between query and start.

## 7. Storage and migration

Inspect the current SQLite schema and migration head before selecting a migration.

Durably distinguish execution reservations from ordinary task locks. Prefer a dedicated reservation record/state with a clear relationship to the task lock; do not count generic locks as executions. Reuse existing lock data only if it can unambiguously represent both independent concepts without making GUI/CLI editing locks consume capacity.

Migration must be additive/non-destructive and preserve tasks, versions, history, locks, fencing generations, and project identity. Existing locks must not be reclassified as Agent executions without reliable trusted-actor evidence. Old stores without a capacity setting use effective default 1. Backup/rollback follows the repository's existing SQLite migration contract.

Whether the existing lock row alone can represent the reservation is an implementation question.

## 8. Required verification

TEST FIRST:
- trusted CLI origin cannot be forged by request fields, environment variables, or CLI arguments;
- Capacity policy follows trusted CLI/GUI origin; authorization roles are independently enforced;
- unknown/unverifiable callers fail closed for Agent-capable mutations;
- same-OS-account GUI/CLI distinction is not falsely claimed as implemented; GUI integration remains deferred;
- default 1, positive override, and invalid configuration values;
- generic store-scoped capacity query, accurate occupancy/free slots, no reservation side effect, and secret redaction;
- human GUI exemption is documented as a future integration requirement, not a phase-1 passing implementation claim;
- atomic admission and concurrent multi-process final-slot race (exactly one success);
- every CLI/API execution-start path requires a valid execution reservation, while ordinary task administration does not consume capacity;
- lease expiry, recovery grace, fencing, stale-owner rejection, release, heartbeat, and crash/restart accounting;
- API schemas, stable errors, CLI output, backward compatibility, SQLite migration/rollback;
- Linux and Windows multi-process/security integration tests.

## 9. Reliability and operational requirements

- Admission is one durable transaction covering the capacity decision and execution-lock/reservation creation. No dispatch or external side effect occurs before commit.
- Serialize admissions per store before reading occupancy. Verify SQLite transaction mode and busy handling; a busy/timeout result is distinct from capacity exhaustion.
- A lost response followed by a retry must not create a second execution. Define an idempotency key scoped to authenticated caller, store, and task, and return the original result for a replay within the documented retention period.
- Capacity query fields (limit, occupancy, free count, active executions) come from one consistent database snapshot. Derive free capacity as `max(0, limit - occupied)`; do not store it separately.
- Query authorization is enforced server-side and returned task metadata is minimized. Never expose lock tokens, fencing secrets, credentials, or unrelated task content.
- Config changes and admission must have a defined consistency boundary. Lowering the limit below current occupancy does not revoke existing work; it blocks new admissions until occupancy is below the new limit.
- Define bounded busy timeout/retry behavior and a distinct transient store-busy error. Never queue or wait indefinitely.
- Audit admission granted/denied, release, recovery, origin-classification failure, and config changes without logging secrets.

## 10. Decisions still required

Do not implement assumptions for:
2. concrete trusted CLI/GUI origin mechanism and same-OS-account threat model, based on repository security implementation;
3. exact set of operations that start/resume execution versus ordinary task administration;
4. exact config key;
5. Operator/Owner recovery semantics;
6. behavior when lowering limit below current occupancy (safe proposal above);
7. exact non-secret fields in capacity response;
8. whether additive operation/error remain in API v1;
9. exact GUI trusted-origin/session contract for the later GUI phase.

GUI integration is a separately deferred phase and must be explicitly tracked as future work.
