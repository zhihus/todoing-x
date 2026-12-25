# Store-scoped CLI execution capacity

Status: parked (2026-12-25) — brought into the line for visibility, not scheduled; conflicts with nothing but predates the ACL model in src/security.rs.

## Why

Todoing needs a hard limit on concurrent task execution through its CLI. A capacity query alone cannot enforce this because concurrent clients can observe the same free slot. Admission must be atomic and enforced by Todoing.

The limit belongs to a Todoing store, not to an OS account, individual agent, or Manifest. The default is one concurrent execution; the store owner may raise it.

The GUI must remain usable for ordinary human task work, including work with multiple tasks. Task administration is not execution and must not consume execution capacity.

## Capabilities

### New Capabilities

- agent-execution-capacity: store-wide atomic admission and lifecycle management for concurrent CLI task execution.

## What changes

- Add a store-wide maximum concurrent CLI execution setting, defaulting to 1.
- Add a generic capacity query for the current Todoing store.
- Add one canonical atomic execution-admission operation. It reserves capacity and obtains the task execution lock before the CLI client may start external work.
- Keep execution reservations distinct from ordinary task edit locks.
- Make all execution lifecycle paths preserve reservation, lease, and fencing invariants. Operator abort releases capacity only after the operator confirms that the external worker has stopped; Todoing does not claim to terminate arbitrary processes.
- Establish request origin internally at Todoing entry points. Never trust caller-supplied origin or role fields.
- Treat the current unauthenticated loopback UI as untrusted for execution admission until a later GUI-authentication change. Ordinary GUI task administration remains unrestricted because it does not consume capacity.
- Return a stable capacity_exceeded error without silently queuing or waiting.

## Accepted decisions

- Todoing owns configuration, capacity accounting, admission, and enforcement.
- Capacity is aggregated across every CLI execution using the same project-local store, regardless of agent identity or OS account.
- Missing configuration means a maximum of 1. The override is a positive integer in .todoing/config.toml at [execution].max_concurrent.
- Capacity applies to explicit task execution admission, not task status changes, task creation, editing, reading, metadata, or ordinary task locks.
- task.status.set (including a transition to in_progress) is workflow metadata, not proof that execution has started.
- task.lock.acquire remains an ordinary edit lock and does not consume capacity. Execution admission is a separate operation that atomically acquires the required task lock and a durable execution reservation.
- todoing api is a CLI entry point and receives trusted cli origin internally. Direct JSON requests cannot claim GUI origin.
- The current todoing ui server is loopback-only but has no browser-session authentication; its requests are untrusted_local, not trusted human GUI requests. Current UI operations are ordinary task administration and remain unrestricted.
- A future GUI integration must authenticate its browser session and establish GUI origin internally before any GUI execution capability is introduced. It must not rely on OS username, request headers, process names, or caller-supplied fields.
- Authorization remains separate. No new Agent/human role system is required for capacity: every CLI-origin execution is subject to the same store-wide limit.
- Lowering the configured limit does not terminate admitted executions; it blocks new admissions until occupancy falls below the new limit.
- Capacity query is informational. Only successful atomic admission grants permission to start.
- API v1 is extended additively with new operations and stable error codes; existing operations and response envelopes remain compatible.

## Explicit non-goals

- GUI authentication/session implementation or GUI execution admission.
- Limiting ordinary human GUI task administration.
- Per-agent quotas, OS-account quotas, scheduling, dispatch, or automatic queuing.
- Treating task status or generic task locks as execution evidence.
- Replacing the existing task-lock lease/fencing protocol.
- Manifest-specific API behavior.

## Verified implementation constraints

- Each project has its own .todoing/todoing.db and .todoing/config.toml.
- JSON API v1 is one request per todoing api process; project_id scopes the store but is not authentication.
- actor_id is audit attribution only. ActorContext currently contains only ActorId; it does not establish a trusted role.
- The embedded UI calls the API handler in-process from an unauthenticated loopback HTTP server. Loopback binding alone does not authenticate a human browser.
- Existing task locks are lease-based and fenced. They protect exclusive task access and must not be counted as execution reservations.
- Existing status transitions and ordinary task mutations are not execution admission.

## Scope boundary

Phase 1 implements trusted CLI-origin admission and the full capacity lifecycle. The existing UI remains usable for ordinary task work, but cannot obtain an execution exemption or start execution. Trusted GUI-origin authentication and GUI execution integration are a separate future change.
