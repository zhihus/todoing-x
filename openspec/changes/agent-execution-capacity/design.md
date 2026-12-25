# Design: trusted request origin and CLI execution capacity

## 1. Verified current implementation

Verified against develop:

- Each project has .todoing/todoing.db and .todoing/config.toml.
- JSON API v1 is invoked as one request per todoing api process. project_id is a store namespace check, not authentication.
- actor_id is caller-supplied audit attribution. ActorContext currently contains only ActorId; it does not authenticate a human or establish an Agent role.
- The CLI and JSON API share Todoing's Rust application, but API request data is deserialized independently of any trusted origin context.
- The embedded todoing ui server binds to 127.0.0.1, receives unauthenticated HTTP requests, and calls api::handle in-process. Loopback binding is not browser authentication.
- UI routes currently perform task listing, creation, reading, metadata updates, status changes, and labels. They do not have a dedicated execution-start operation.
- Task locks are exclusive, lease-based, and fenced. They protect task access; ordinary lock acquisition is not evidence that an agent is executing a task.
- Task status, including in_progress, is workflow metadata. Task administration can occur without a lock when no active lock exists.
- API v1 error codes are enumerated in the response schema. New operations and errors require synchronized updates to the handler, schemas, operation contract, CLI mapping, and tests.

Consequences:

1. Do not infer request origin from actor_id, OS username, process name, environment variables, CLI arguments, or JSON fields.
2. Do not classify the current loopback UI as a trusted human GUI.
3. Do not use status values or generic task locks for capacity accounting.
4. Enforce admission at the shared domain/service boundary, not only in a CLI command.

## 2. Trusted request-origin model

### 2.1 Internal context

Introduce a non-serializable internal request context with these values:

- cli: assigned by Todoing's CLI/API entry point before request data is processed;
- gui: reserved for a future authenticated GUI integration;
- untrusted_local: assigned to the current loopback UI HTTP ingress until browser-session authentication exists.

The context is passed as a typed argument to the API/domain handler. It is not part of the JSON envelope and cannot be changed by request fields. The public raw-request handler must not default to gui.

The todoing api command is an explicit CLI entry point. Its requests are classified as cli, including direct JSON supplied on stdin. This is intentional: all CLI/API execution attempts share the same limit. A caller cannot obtain a GUI exemption by constructing JSON.

The current UI calls the API in-process, but the HTTP request reaching it is not authenticated. The UI adapter must pass untrusted_local, not gui. This does not block current UI task work because task administration does not consume execution capacity. Any future execution operation must reject untrusted_local.

### 2.2 Threat model

The mechanism protects the application policy boundary against accidental or caller-controlled origin spoofing. It does not claim to isolate mutually hostile processes running as the same OS user from one another; such processes generally share filesystem and process privileges.

The capacity limit is not an authorization or hostile-local-user security boundary. Its purpose is to enforce one aggregate execution ceiling across Todoing CLI clients.

No OS username comparison is used to calculate capacity. Running under one or several OS accounts does not change the aggregate store-wide limit.

### 2.3 Authorization is separate

Origin determines which capacity policy applies. Existing authorization and task-lock ownership continue to determine which operations are permitted. Do not add an Agent/human role distinction solely to calculate capacity: every CLI-origin execution is limited identically.

Caller-supplied actor_id remains audit attribution only. It must not be used as an idempotency security principal or as proof of identity.

### 2.4 Future GUI boundary

GUI origin may be assigned only after a separate change introduces an authenticated browser session and server-side session validation. That change must address cross-site request forgery, session lifecycle, and local HTTP callers. A loopback address, browser-supplied headers, or static actor ID is not sufficient.

Until then, the current UI is untrusted_local for execution-capable operations. Its ordinary task administration remains available and unrestricted by execution capacity.

## 3. What constitutes execution

Execution starts only through the new canonical execution-admission operation. It does not start merely because:

- a task is created, read, edited, archived, or restored;
- labels, dependencies, references, reviews, or temporal metadata change;
- task.status.set changes a task to in_progress;
- an ordinary task.lock.acquire succeeds;
- a human uses the GUI to work with multiple tasks.

This explicit boundary prevents task workflow metadata and human task administration from consuming agent execution slots.

## 4. Capacity and admission API

### 4.1 Read-only capacity query

Add agent.capacity.get, scoped to the current store selected by the existing project_id. It accepts no second store selector and contains no Manifest-specific fields.

Return:

- max_concurrent: effective configured maximum;
- occupied: number of durable active execution reservations;
- available: max(0, max_concurrent - occupied);
- executions: minimal active reservation details: execution ID, task ID, state, start time, and lease expiry.

Do not return actor IDs, lock tokens, reservation secrets, credentials, task descriptions, or unrelated task data. All values must come from one consistent SQLite read snapshot. The query never reserves a slot.

### 4.2 Canonical atomic admission

Add agent.execution.acquire. It is accepted only with trusted cli origin.

The request includes a client-generated unique execution_id and high-entropy execution_secret. The client generates and retains both before sending the request. The execution_secret is also the bearer credential for the associated execution-purpose task lock; the client already knows it before admission, so a lost response cannot strand the lock credential. Todoing stores only its cryptographic hash in both the reservation and lock records. Repeating the same request after a lost response returns the existing admission; reusing the execution ID with a different task or secret is rejected. The secret is never logged or returned.

Within one SQLite write transaction, admission must:

1. verify trusted cli origin;
2. validate the task and execution ID;
3. verify that the task is not archived and has no conflicting active lock/reservation;
4. read the effective capacity setting and current reservation count;
5. reject with capacity_exceeded if the limit is reached;
6. create the task execution lock and a separate durable execution reservation;
7. append the corresponding audit/history event;
8. commit before the caller starts external work.

The lock and reservation are distinct records with a one-to-one relationship for an admitted execution. They are created atomically. No external process is started by Todoing before commit.

Admission must be serialized per store before occupancy is read. Two clients competing for the final slot cannot both succeed.

### 4.3 Lifecycle operations

Add explicit execution lifecycle operations:

- agent.execution.heartbeat: renews the same reservation and associated lock lease;
- agent.execution.release: releases the execution lock and reservation atomically;
- agent.execution.recover: after the existing recovery grace period, transfers the same occupied reservation to a new owner and increments the fencing generation;
- agent.execution.abort: marks an abandoned execution as aborted and releases its reservation and execution lock atomically. Todoing does not own or supervise arbitrary external worker processes and cannot guarantee process termination. Before confirming abort, the operator must stop or verify that the worker has stopped. The dedicated CLI command must explain this and obtain interactive confirmation. Confirmation is carried in internal request context and cannot be asserted in JSON.

Generic task.lock.acquire remains an edit lock and never reserves capacity. Add an explicit lock purpose (edit or execution): existing rows migrate as edit; ordinary lock operations may manage only edit locks. agent.execution.acquire creates an execution-purpose task lock and a separate reservation in the same transaction. Generic task.lock.heartbeat, release, and recover must reject execution-purpose locks; execution lifecycle operations alone may manage them. Generic task.lock.recover must not silently take over an execution reservation.

Heartbeat, release, and owner-initiated recovery must validate execution identity, secret hash, lease state, and fencing generation. Operator takeover recovery without the previous secret and abort require an interactive confirmation performed by a dedicated CLI command. The operator must confirm that the previous external worker has stopped; Todoing cannot kill or supervise an arbitrary worker. An API request field or actor_id cannot provide this confirmation. This is an explicit local operator action, not a new general-purpose role system. Stale owners cannot heartbeat, mutate Todoing task state, release the new owner's reservation, or reuse its slot. Fencing does not prevent stale workers from causing external side effects outside Todoing.

An execution reservation remains counted after lease expiry until successful explicit recovery or abort. This preserves the existing lock recovery grace and avoids silently freeing capacity while a task may still be executing. Lease expiry alone never proves that the external worker has stopped.

## 5. Capacity configuration

The setting belongs to the project-local .todoing/config.toml:

    [execution]
    max_concurrent = 1

Rules:

- absent setting means effective value 1;
- override must be a positive integer;
- zero, negative, non-integer, overflow, and malformed values are rejected;
- old configuration files remain valid and are not rewritten just to materialize the default;
- the value is aggregate across all CLI executions in the store.

A lower limit never cancels admitted work. Existing reservations remain active; new admissions are refused until occupancy is below the new limit.

Configuration changes must have a defined serialization point with admission. Add store.execution-config.set as the supported update operation. It acquires the same SQLite write boundary as admission, validates the positive integer, writes and fsyncs a temporary TOML file, atomically renames it over .todoing/config.toml, updates the effective value and canonical config fingerprint in SQLite, and commits. Admission reads the effective value from SQLite only after acquiring that same write boundary. External edits to this setting are not silently adopted: a fingerprint mismatch is reported as config_invalid until reconciled through the supported update operation. If the process crashes between file replacement and SQLite commit, the mismatch fails closed and can be reconciled by rerunning the setter.

## 6. Persistence and migration

Add a dedicated execution-reservation table and a small execution-config table containing the effective maximum and canonical config fingerprint. Do not infer reservations from task status or count generic task locks. The execution secret hash is shared by the reservation and its execution-purpose task-lock record; the raw secret is never persisted.

The reservation must include at least:

- execution ID (unique within the store);
- task ID (at most one active execution per task);
- secret hash;
- lifecycle state;
- created/admitted/heartbeat/lease-expiry timestamps;
- fencing generation;
- the associated task-lock identity.

Add a lock-purpose discriminator to task_locks (edit or execution). Existing rows migrate as edit. Enforce that an active execution-purpose lock has exactly one active reservation, and that an active reservation references exactly one execution-purpose lock. Enforce uniqueness and referential integrity in SQLite. The execution-config row is a consistency mirror for the canonical TOML setting, not a second independently editable source of truth. Capacity occupancy is derived from reservation state, not a separately maintained counter.

Migration is additive and non-destructive. Preserve tasks, versions, history, existing locks, fencing generations, and project identity. Existing generic locks must not be reclassified as executions. Old stores without a capacity setting use default 1. Use the repository's existing backup, migration, and rollback conventions.

## 7. Error and compatibility contract

Extend API v1 additively:

| Operation | Required arguments | Contract |
|---|---|---|
| agent.capacity.get | none | Read-only store capacity snapshot. |
| store.execution-config.set | max_concurrent: positive integer | Serialized update of the store-wide execution maximum. |
| agent.execution.acquire | task_id, execution_id, execution_secret | Canonical atomic admission and lock/reservation creation. |
| agent.execution.heartbeat | execution_id, execution_secret, fencing_generation | Renew the existing execution lease. |
| agent.execution.release | execution_id, execution_secret, fencing_generation | Release lock and reservation. |
| agent.execution.recover | execution_id, previous_secret (unless operator-confirmed), new_secret, fencing_generation | Transfer an expired execution without consuming a second slot; rotate the bearer secret and fence the former owner. |
| agent.execution.abort | execution_id | Explicitly terminate an abandoned execution and free its slot; requires internal CLI operator-confirmation context, never a JSON field. |

Stable errors:

| Error | Contract |
|---|---|
| capacity_exceeded | Stable refusal; requested execution was not started. |
| execution_conflict | Execution ID, task, lock, or lifecycle conflict. |
| execution_secret_invalid | Secret proof does not match the reservation. |

Capacity refusal includes effective maximum, occupied count, zero available capacity, and blocking task IDs. It explicitly states that no execution lock or reservation was created for the rejected request. Never expose secret hashes or tokens.

SQLite busy/timeout is a separate retryable store-busy error, not capacity_exceeded. API v1 schemas, operation docs, CLI output, and tests must be updated together. Existing request/response envelopes remain unchanged.

## 8. Transaction, reliability, and audit rules

- Capacity check, execution-purpose lock creation, reservation creation, and admission history are one transaction.
- The client-generated execution secret is the bearer credential for both the reservation and its associated task lock, so retry after a lost response does not require Todoing to recover or re-disclose a server-generated token. Recovery rotates this credential: the caller supplies the previous secret (or obtains operator confirmation through the dedicated CLI command) and a new client-generated secret. The recovery request ID and new-secret hash are persisted so a retry after a lost response returns the same fencing generation and does not transfer the reservation twice.
- Configuration updates and admissions acquire the same SQLite write boundary. The config file is atomically replaced while that boundary is held; admission reads the setting only after acquiring it.
- Serialize writers before reading occupancy. Confirm the configured SQLite transaction mode and busy timeout in tests.
- A lost response retry with the same execution ID and secret returns the existing reservation; it never creates another slot.
- Capacity query fields and execution details come from one read snapshot.
- Remaining capacity is derived; do not persist a separate free-slot counter.
- Busy retries are bounded. Never queue or wait indefinitely.
- Record admission grant/denial, heartbeat, release, recovery, abort, origin rejection, and config changes without secrets.
- Audit data must distinguish a rejected capacity attempt from a transient database-busy failure.
- If the history/audit write fails, the transaction must not leave an unaudited reservation committed.

## 9. Required verification

TEST FIRST:

- trusted CLI origin is assigned internally and cannot be overridden by request fields;
- current UI ingress is classified as untrusted for execution, while ordinary UI task administration still works;
- no OS-account, process-name, environment-variable, or caller-field inference is used;
- every CLI execution admission is limited by the same store-wide capacity, independent of actor ID or OS account;
- status changes, ordinary locks, task administration, and read operations do not consume capacity;
- default 1, positive override, and invalid config values;
- config updates serialize correctly with concurrent admissions;
- capacity query is accurate, snapshot-consistent, read-only, and redacts secrets;
- final-slot multi-process race has exactly one winner;
- repeated acquire after lost response is idempotent;
- conflicting execution IDs/secrets are rejected;
- heartbeat, release, expiry, recovery, abort, fencing, stale-owner rejection, and crash/restart behavior;
- generic lock recovery cannot silently take over an execution;
- all alternate execution-start paths are impossible without admission;
- SQLite busy/timeout is distinct from capacity exhaustion and retries are bounded;
- additive API v1 schemas and backward compatibility;
- migration/rollback preserves all existing records and lock generations;
- Linux and Windows multi-process integration tests;
- GUI authentication and GUI execution exemption remain explicitly deferred.


## 10. Reservation state machine and worker boundary

The reservation lifecycle is deliberately small and must be implemented consistently:

- `active`: created by a successful admission; consumes one slot. Heartbeats and recoveries keep it active.
- `released`: normal owner release; terminal and does not consume capacity.
- `aborted`: operator-confirmed abandonment after the external worker has been stopped; terminal and does not consume capacity.

Lease expiry is a timestamp condition, not a terminal state. An expired `active` reservation continues to consume capacity. Recovery changes its owner/secret/fencing generation but does not change its state or occupancy. A reservation must never transition from a terminal state back to active; a new run requires a new execution ID and admission.

The acquire operation grants permission to the caller to begin external work only after the admission transaction commits. Todoing does not itself launch or supervise that work. The CLI client is responsible for not starting work before successful admission and for releasing the reservation after completion.

Todoing can fence stale requests to its own APIs. It cannot guarantee that a stale external worker has stopped, undo external side effects, or prevent that worker from calling unrelated systems. Therefore operator takeover without the previous secret and operator abort MUST require explicit confirmation that the former worker is stopped. CLI wording and audit history must not claim that Todoing killed a process.

## 11. Configuration crash-reconciliation protocol

SQLite and the TOML file cannot participate in one atomic cross-resource transaction. The implementation must not describe their update as globally atomic. It provides serialized publication plus fail-closed reconciliation:

1. Acquire the SQLite write transaction used by admission.
2. Parse and validate the requested positive integer.
3. Write the complete new TOML content to a temporary file in the same directory; flush file contents and sync the file.
4. Atomically rename the temporary file over `.todoing/config.toml`; sync the containing directory where the platform supports it.
5. Update the SQLite effective value and fingerprint to match the published canonical setting.
6. Commit the SQLite transaction.

Before serving an admission or capacity query, compare the current canonical setting fingerprint with the committed SQLite fingerprint. A mismatch means configuration is inconsistent: reject admission with `config_invalid`, do not guess which value wins, and do not silently import an external edit.

Rerunning `store.execution-config.set` with the intended value is the supported repair path. It must rewrite/publish the complete canonical file and reconcile the SQLite value/fingerprint under the same write boundary. A leftover temporary file is never authoritative and may be safely removed after validating that it is not the active config file.

If the process crashes before rename, the old config remains authoritative and the uncommitted database transaction rolls back. If it crashes after rename but before database commit, the fingerprint mismatch causes fail-closed behavior until the setter repairs the pair. If it crashes after commit, both committed representations agree. Tests must inject failures at each boundary on Windows and Linux.

The implementation must use the repository's existing TOML serialization and atomic-file replacement utilities where available. Do not invent a second config parser or silently discard unrelated configuration keys.
