# Agent execution capacity and trusted client origin

## Why

Todoing needs a store-scoped limit for concurrent agent task execution. A consumer-side capacity query is useful for planning but cannot enforce the limit: admission must be atomic and enforced by Todoing on every agent execution path.

Todoing must also distinguish requests originating from its command-line interface (CLI) from requests originating from its graphical user interface (GUI). This distinction must be trustworthy and must not depend on the operating-system account: GUI and CLI may run under the same OS account. The first implementation phase fully enables the identity boundary and capacity enforcement for CLI. GUI integration is explicitly deferred to a later change; GUI human work remains unrestricted and must not accidentally be classified as CLI agent work.

## What changes

- Establish a trusted client-origin model that distinguishes at least `cli` and `gui` at the Todoing process/API boundary. A caller-supplied request field is not proof of origin.
- Enforce capacity for every CLI-origin task execution in this change. Authorization roles are separate from client origin and do not exempt CLI execution.
- Define the GUI origin as a reserved, separately identifiable client type, but do not implement GUI authentication/session integration or GUI capacity integration in this change. A later change must connect the GUI and verify that human GUI operations remain unrestricted.
- Add a configurable maximum number of concurrent agent task executions per Todoing store. The default is **1** when the setting is absent; a user may override it with a positive integer.
- Add a generic read-only API operation that reports the capacity of the current Todoing store, identified by the existing `project_id`. It is not Manifest-specific.
- Enforce admission atomically inside Todoing whenever a trusted CLI Agent starts work. The capacity query is informational and does not reserve a slot.
- Return a stable structured `capacity_exceeded` refusal when no slot is available.
- Prevent a CLI Agent from bypassing admission through alternate JSON API or CLI task-mutation operations.
- Preserve existing task-lock lease, recovery, fencing, history, and store isolation behavior.

## Accepted product decisions

- Todoing owns the capacity setting, trusted client-origin classification, and enforcement.
- Capacity is scoped to the specific project-local Todoing store.
- Default capacity is 1 concurrent agent task; a user may override it with a positive integer.
- In phase 1, CLI-origin task execution is capacity-limited. In the later GUI phase, authenticated human GUI work is exempt.
- The generic capacity-query API may be used by Manifest and any other consumer; it contains no Manifest-specific policy.
- Consumers may query capacity for planning, but only a successful atomic admission grants permission to start.
- Todoing explicitly refuses admission when capacity is exhausted; it does not silently wait, queue, or retry.
- Phase 1 fully implements CLI identity and enforcement. GUI identity/integration is a later phase and is not part of this change.

## Explicit non-goals

- Implementing or connecting the Todoing GUI to the new trusted-client identity model in this phase.
- Applying the agent capacity limit to human GUI operations.
- Agent registration, dispatch, scheduling, supervision, model/role selection, or orchestration.
- Manifest-specific API operations or workflow policy.
- A queue or automatic wait/retry mechanism.
- Replacing the existing task-lock lease/fencing protocol.

## Existing contracts and dependencies

- JSON API v1 is one request per `todoing api` process and is project-scoped.
- `actor_id` is audit attribution, not authentication.
- Existing lock operations are `task.lock.acquire`, `task.lock.heartbeat`, `task.lock.release`, and `task.lock.recover`.
- Existing lock acquisition uses a SQLite EXCLUSIVE transaction; expired locks remain blocking until explicit recovery, and fencing generations prevent stale owners from acting.
- The existing security contract describes OS-derived actor identity and client role at the CLI/API launcher boundary, but implementation and ACL tests are incomplete. OS account identity alone cannot distinguish GUI and CLI when both run under the same account.
- This change must establish a trusted CLI origin/role context without trusting request-supplied fields. The concrete mechanism must be selected from verified repository capabilities; do not assume that a CLI process name, environment variable, or caller-provided token is trustworthy without proving its integrity.
- Existing task operations currently allow mutations without a lock when no active lock exists. This behavior must be tightened for trusted CLI Agent callers.

## Open questions — resolve before implementation

1. Is the configured limit aggregate across all agents in one store, or independently applied per authenticated agent?
2. Which existing trusted local boundary can distinguish CLI from GUI when both run under the same OS account? If none exists, what minimal trusted launcher/session mechanism is required?
3. Which CLI operations are human administrative operations versus agent execution operations, and how are those roles established without a spoofable request field?
4. Should an Operator/Owner recovering an expired agent lock take over the task as a human operation or preserve the agent reservation?
5. If the limit is lowered below current occupancy, should existing executions continue while new admissions are refused? Safe provisional behavior: leave existing work untouched and block new admissions.
6. What exact TOML key should hold the setting?
7. Which non-secret task/owner metadata should the capacity response expose?
8. Is additive API v1 operation/error expansion acceptable, given the fixed current error-code schema?
9. What exact trusted GUI integration contract will be used in the later GUI phase? This is intentionally not implemented or finalized here.

Do not silently invent answers to these questions. The GUI phase must be documented as deferred, not treated as completed by the CLI foundation.
