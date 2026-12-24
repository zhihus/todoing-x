# Task JSON API delta

## ADDED Requirements

### Requirement: Accept lock credentials from the envelope or the environment

The `todoing api` stdin transport MUST accept the lock credential from the top-level envelope field `lock_token` or from the `TODOING_LOCK_TOKEN` environment variable; an explicit envelope field MUST win. The embedded UI server MUST NOT read the environment. `task.lock.acquire`, `task.lock.recover`, `store.init`, and `store.migrate` MUST ignore the environment fallback and MUST reject only an explicit envelope `lock_token`.

#### Scenario: Drive a locked write through the stdin transport

- **WHEN** a client sends `task.status.set` for a task it holds through `todoing --json api` with the credential in the top-level `lock_token` field, or with `TODOING_LOCK_TOKEN` set and no envelope field
- **THEN** the write succeeds
- **AND** when both are present, the envelope value is used

#### Scenario: Complete a lock cycle through the API alone

- **WHEN** a client runs lock.acquire → task.status.set → task.commit.add → task.status.set → lock.release entirely through `todoing --json api`
- **THEN** every operation succeeds using the envelope field or the environment credential

#### Scenario: Reject a token inside args

- **WHEN** a client places `lock_token` inside `args`
- **THEN** the request is rejected with `invalid_request` and a message naming the top-level field and the TODOING_LOCK_TOKEN environment variable

#### Scenario: The UI server ignores the environment

- **WHEN** `TODOING_LOCK_TOKEN` is set in the environment of a process serving the embedded UI
- **THEN** requests handled by the UI server receive no credential from the environment
