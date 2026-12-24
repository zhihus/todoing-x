# Task CLI delta

## MODIFIED Requirements

### Requirement: Manage task locks

The SQLite CLI MUST provide lock acquisition, heartbeat, release, and recovery commands. Raw lock tokens MUST NOT be accepted as command-line arguments; owner operations obtain the token from `TODOING_LOCK_TOKEN`. Locks gate writes only: CLI reads MUST NOT be blocked or filtered by any active lock. Owner IDs MUST be deterministic per OS user and project root across the CLI and the JSON API.

#### Scenario: Acquire a task lock

- **WHEN** the user acquires a task lock
- **THEN** the response provides the owner ID, bearer token, and fencing generation

#### Scenario: Perform an owner operation

- **WHEN** the user performs heartbeat or release with the matching owner ID, fencing generation, and token environment variable
- **THEN** the lock service validates the current lease and ownership before applying the operation

#### Scenario: Write to a self-held lock without the credential

- **WHEN** the user changes a task locked by this same CLI session without `TODOING_LOCK_TOKEN` set
- **THEN** the command fails with `task_locked` and a message stating that this client holds the lock and the credential is missing

## ADDED Requirements

### Requirement: Derive status help from the project configuration

When a SQLite store exists, `todoing status --help` MUST derive the `NEW_STATUS` help text ("New status: ...") from the enabled status IDs of `.todoing/config.toml` in configuration order. The hardcoded "todo, in_progress, done, cancelled" list MUST remain only as the fallback for legacy projects without a SQLite store or with an unreadable/invalid configuration.

#### Scenario: Help reflects a custom configuration

- **WHEN** the user runs `todoing status --help` in a SQLite project whose configuration declares different enabled status IDs
- **THEN** the help lists those IDs in configuration order
- **AND** the built-in list is not shown

#### Scenario: Help falls back for a legacy project

- **WHEN** the user runs `todoing status --help` without a SQLite store or with an unreadable configuration
- **THEN** the help shows the built-in fallback list
