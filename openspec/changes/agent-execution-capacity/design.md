# Design: agent execution capacity

## 1. Current implementation facts

Verified against the `develop` branch at specification preparation:

- Each project has its own `.todoing/todoing.db` and `.todoing/config.toml`.
- JSON API v1 identifies the current store through the required `project_id`; the project ID is a namespace guard, not an authentication credential.
- The request's `actor_id` is explicitly documented as attribution only.
- API v1 currently exposes `store.info` and task lock acquire/heartbeat/release/recover operations, but no capacity query or capacity reservation operation.
- Task locks are exclusive, lease-based, and fenced. Acquisition uses a short SQLite EXCLUSIVE transaction. An expired lock remains blocking until explicit recovery after the configured grace period.
- Current task operations require a lock token only when a task is already locked. Therefore an Agent can currently mutate an unlocked task without acquiring a lock.
- The existing security design specifies OS-derived actor identity and client role at the CLI/API launcher boundary, with unknown roles denied by default. The implementation and security verification are still incomplete. That same security design explicitly does not isolate two processes running as the same OS user; if the Todoing UI and agents share one OS account, the current trust boundary may not distinguish them strongly enough to enforce the human exemption.
- API v1 response errors use a fixed list of codes; adding a capacity error requires updating the envelope schema, operation contract, and contract tests.

These facts mean that adding only a read-only capacity query would not enforce a limit. Enforcement must be part of the task-start/lock-acquisition path and must cover all agent mutation paths.

## 2. Required behavior

### 2.1 Store-scoped capacity query

Add one generic, read-only API operation (proposed name: `agent.capacity.get`). It operates on the store selected by the normal API envelope's `project_id`; it does not accept a Manifest project identifier or a second store selector.

The response must include:
- configured maximum concurrent agent executions;
- current number of admitted agent executions;
- remaining capacity (never negative);
- a list of currently admitted task executions sufficient for a consumer to explain why capacity is occupied.

The response must not expose lock tokens, secret values, or other credentials. Exact owner/client metadata and the minimum task-list fields remain an open question.

The query is informational only. It does not reserve a slot and cannot guarantee that a subsequent start will succeed.

### 2.2 Atomic admission

Use the existing agent task-lock acquisition as the admission boundary unless implementation inspection proves that lock ownership cannot safely represent one active task execution.

For an authenticated Agent caller, `task.lock.acquire` must perform all of the following within one SQLite transaction:
1. establish that the caller has the trusted Agent role;
2. validate that the target task can be worked on under existing task/lock rules;
3. count current agent execution reservations for this store;
4. reject with `capacity_exceeded` if the configured limit is already reached;
5. acquire the task lock and create/retain the execution reservation.

The capacity check and lock/reservation write must be atomic with respect to every other agent admission attempt. Two concurrent requests for the last slot must not both succeed. An Agent recovery of an already-counted expired execution must transfer that existing reservation rather than consume a second slot; Operator/Owner recovery semantics remain open.

A successful `agent.capacity.get` call is not a token and is not an admission grant. The only grant is a successful atomic start/lock-acquisition response.

### 2.3 No alternate agent mutation path

After trusted actor identity is available, task-scoped mutations issued by an Agent against an existing task must require a valid lock token for that task, even when no lock row currently exists. The token must identify the active admitted execution and match its owner and fencing generation. Creating a task record is not itself execution and does not consume a slot; an Agent must acquire an execution lock before doing work on that task. A status label alone never constitutes an execution reservation.

This closes the current gap where an Agent can call `task.update`, `task.status.set`, `task.complete`, or another mutation against an unlocked task without passing admission.

Read-only operations may remain available without consuming a slot, subject to existing task-lock read exclusion. A task locked by another owner remains protected.

Human operations are exempt from the agent capacity count and must not be forced to reserve an agent slot. Existing exclusive lock ownership and read/write isolation still apply; the exemption does not authorize a human to bypass another owner's active task lock.

Every CLI and JSON API path that can start or mutate agent work must enforce the same rule. A client-supplied `actor_type=agent` or similar field is not an acceptable trust source.

### 2.4 Capacity accounting and recovery

Capacity must be derived from durable execution reservations associated with active agent task locks, not from task status names. Statuses are user-configurable and cannot safely define whether an agent is executing.

Preserve the current lease/fencing semantics:
- a successful agent admission occupies one slot;
- heartbeat renews the existing lease and does not consume another slot;
- release frees the slot;
- an expired lock remains blocking until explicit recovery, matching the existing lock contract;
- recovery increments the fencing generation and prevents the former owner from acting;
- stale owners cannot mutate tasks or free/reuse a slot.

The precise behavior when a human Operator/Owner recovers an expired agent lock is unresolved and must be decided before implementation. An Agent recovering an expired agent lock transfers the existing occupied slot; it must not increase occupancy.

### 2.5 Configuration

The maximum belongs to the current store's `.todoing/config.toml`.

- If the setting is absent, the effective default is **1**.
- An explicit override is a positive integer.
- Zero, negative values, non-integers, and malformed values must be rejected during configuration validation; zero is not defined as unlimited.
- Existing configuration files without the new key remain valid and are not rewritten merely to insert the default.
- The exact key name and behavior when the configured limit is lowered below current occupancy remain open decisions.
- Configuration changes must not silently terminate or revoke already admitted work.

A consistency mechanism is required so concurrent CLI/API processes cannot make admission decisions using incompatible configuration snapshots during a configuration update. Its exact implementation is not selected here.

## 3. API contract changes

Proposed additive API v1 changes, subject to confirmation of API compatibility:

| Operation / contract | Purpose |
|---|---|
| `agent.capacity.get` | Read current configured limit, occupancy, free capacity, and active agent task executions for the current store. |
| `task.lock.acquire` | For trusted Agent callers, become the atomic admission + exclusive task-lock operation. Human callers remain outside the capacity limit. |
| Existing task mutation operations | For trusted Agent callers, require the valid execution lock token even if the task was previously unlocked. |
| Error `capacity_exceeded` | Explicit, stable admission refusal with structured details. |

The capacity error should include the configured limit, current occupancy, zero available slots, and the blocking task identifiers. It must not include tokens or secrets. The response schema, error-code list, operation table, CLI mapping, and tests must be updated together.

The operation name `agent.capacity.get` is a proposal, not an already accepted public name.

## 4. Error and client behavior

When capacity is exhausted, Todoing returns a normal structured API error:
- stable code: `capacity_exceeded`;
- `retryable: true` only if the caller may retry after capacity changes (the exact retryability convention must match the existing API error contract);
- details: configured limit, current occupancy, available capacity, and blocking task IDs.

The response must make clear that the requested task was **not started** and no lock/reservation was created.

No silent wait, implicit queue, automatic dispatch, or implicit retry is introduced. Consumers such as Manifest may use the capacity query for planning, but must still handle `capacity_exceeded` because capacity can change between query and admission.

## 5. Storage and migration implications

Implementation must inspect the current SQLite schema and migration head before selecting a migration.

The implementation must durably distinguish agent execution reservations from human task locks. It may extend the existing lock representation if it can do so without ambiguity; otherwise it must add a narrowly scoped reservation representation. Do not duplicate lock ownership state without a clear invariant.

Migration requirements:
- additive and non-destructive;
- preserve all existing tasks, versions, history, locks, fencing generations, and project identity;
- existing locks must not be silently reclassified as agent executions without reliable trusted-actor evidence;
- old stores without a capacity setting use the effective default of 1;
- backup/rollback behavior must follow the repository's existing SQLite migration contract.

Whether the reservation can be represented solely by the existing lock row is an implementation question to resolve from the actual schema and lock service.

## 6. Required verification

TEST FIRST. Tests must precede implementation tasks.

- Default limit is 1 when the key is absent; explicit positive override is honored.
- Invalid values fail configuration validation.
- Human UI/API operations are not counted and are not blocked by agent capacity.
- Agent identity cannot be asserted or changed through untrusted request fields.
- Capacity query reports accurate store-local limit, occupancy, free slots, and active executions.
- Querying capacity does not reserve a slot.
- One agent admission succeeds at limit 1; the next receives `capacity_exceeded` with no lock or task mutation.
- Concurrent multi-process attempts for the final slot yield exactly one success.
- Agent task mutations without a valid admitted lock are rejected, including when the task is otherwise unlocked.
- A valid owner can heartbeat/release; release frees capacity.
- Lease expiry, recovery grace, recovery, fencing, stale-owner rejection, and crash/restart preserve capacity accounting.
- Human task operations remain exempt while existing lock ownership rules remain intact.
- Lowering the configured limit does not terminate existing work; new admissions obey the new limit (provisional safe behavior, pending confirmation).
- API schemas, stable errors, stdout/stderr separation, CLI behavior, and backward compatibility are covered.
- SQLite migration and rollback preserve existing data.
- Linux and Windows multi-process integration tests pass.

## 7. Decisions still required

Do not implement assumptions for the following without user approval:

1. Aggregate store-wide limit vs per-agent limit.
2. Whether the Todoing UI and agent processes run under the same OS account. If they do, the existing OS-derived identity boundary does not by itself distinguish them; a stronger trusted launcher/client boundary is required.
3. Exact config key name.
4. Human UI's trusted role/process identity under the existing OS trust model.
5. Operator/Owner recovery semantics for an expired agent execution.
6. Whether lowering the limit below current occupancy simply blocks new admissions (recommended safe behavior) or has another policy.
7. Exact fields returned for each active execution in the capacity response.
8. Whether the additive operation/error can remain in API v1.
