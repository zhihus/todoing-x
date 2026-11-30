# Agent execution capacity

## Why

Todoing already provides project-local task locks with leases and fencing, but it does not define a store-wide limit for concurrent agent work. The current API also permits task mutations on unlocked tasks, so an agent can interact with additional tasks without acquiring a lock. A client-side capacity check alone would be racy and bypassable.

The product needs a generic, store-scoped capacity contract: any authorized consumer can inspect the agent execution capacity of the current Todoing store, while Todoing itself enforces the limit atomically whenever an agent starts work.

## What changes

- Add a configurable maximum number of concurrent agent task executions per Todoing store.
- The default maximum is **1** when the setting is absent. A user may override it with a positive integer.
- Add a generic read-only JSON API operation that reports the configured limit, current agent executions, and remaining capacity for the store identified by the request's existing `project_id`.
- Enforce admission inside Todoing, not in Manifest or another consumer. An agent cannot start work by bypassing the admission check through another API operation or CLI path.
- Reuse the existing task-lock lifecycle where possible. Agent admission and exclusive task-lock acquisition must be one atomic operation; a successful capacity query is informational and does not reserve a slot.
- Return a stable, structured `capacity_exceeded` error when no slot is available.
- Do not apply the agent capacity limit to user operations through Todoing's human interface.
- Preserve lease expiry, explicit recovery, fencing, task history, and existing store isolation.

## Accepted product decisions

- Todoing owns both the capacity setting and enforcement.
- The limit is scoped to the specific project-local Todoing store. The API request already identifies that store through `project_id`; consumers do not pass a Manifest-specific project setting.
- The default limit is 1 concurrent agent task. The user may override it.
- The limit applies to agent work only. A human using Todoing may work with any number of tasks; human operations do not consume agent capacity.
- Manifest is one consumer of the generic capacity-query API. The API must not be Manifest-specific.
- Todoing returns an explicit refusal when capacity is exhausted. It does not silently wait or imply that a task has started.
- Todoing is not an agent orchestrator: consumers query capacity and make their own planning/dispatch decisions, while Todoing remains the final enforcement point.

## Explicit non-goals

- Agent registration, dispatch, scheduling, supervision, model/role selection, or agent-run orchestration.
- Manifest-specific API operations or workflow policy.
- Limiting human task operations.
- A queue or automatic wait/retry mechanism when capacity is exhausted.
- Replacing the existing task-lock lease/fencing protocol.
- Limiting task counts by workflow status alone; execution ownership must be represented by an enforceable reservation/lock, not inferred from a configurable status label.

## Existing contracts and dependencies

- JSON API v1 is one request per `todoing api` process and is project-scoped.
- `actor_id` is currently audit attribution, not authentication.
- Existing lock operations are `task.lock.acquire`, `task.lock.heartbeat`, `task.lock.release`, and `task.lock.recover`.
- Existing lock acquisition uses a SQLite EXCLUSIVE transaction; expired locks remain blocking until explicit recovery, and fencing generations prevent stale owners from acting.
- The repository's security contract already defines an OS-derived trusted actor context and client type/role boundary, but its implementation and ACL tests remain incomplete. This change depends on that trust boundary: the caller's Agent vs human role must never be accepted from an arbitrary request field. The same contract does not isolate processes running as the same OS user; if the UI and agents share an OS account, an additional trusted process/client boundary is required.
- Existing task operations currently allow mutations without a lock when no active lock exists. This behavior must be tightened for authenticated Agent callers, otherwise capacity enforcement can be bypassed.

## Open questions — do not silently assume

1. Is the configured limit aggregate across all agents using one store, or independently applied per authenticated agent?
2. Which exact trusted role represents a human using the Todoing UI, and how is the UI process authenticated under the existing OS trust model?
3. Should an Operator/Owner recovering an expired agent lock take over the task as a human operation (freeing agent capacity), or preserve the agent execution reservation?
4. If the limit is lowered below the number of already admitted agent executions, should existing executions continue while new admissions are refused? The safe provisional behavior is to leave existing work untouched and block new admissions.
5. What exact TOML key should hold the setting? The setting belongs to the existing per-store `.todoing/config.toml`; its key name must be agreed before implementation.
6. Should the API capacity response include task IDs only, or also non-secret owner/client metadata? Never expose lock tokens or secrets.
7. The existing API v1 response schema has a fixed error-code enum. Confirm that additive API v1 error/operation expansion is acceptable, or decide whether a new API version is required.

These questions are intentionally left open in the design. They do not change the accepted default of 1, store scope, human exemption, or mandatory Todoing-side enforcement.
