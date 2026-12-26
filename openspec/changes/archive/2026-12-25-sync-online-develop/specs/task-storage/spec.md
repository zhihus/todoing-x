# Task storage delta

## REMOVED Requirements

### Requirement: Add the group schema as checksummed migration 4

**Reason**: the group migration moves after the scheduling and recurrence migrations.
**Migration**: stores created at version 4 by the local line are reconciled on open.

## ADDED Requirements

### Requirement: Add the group schema as checksummed migration 17

The store MUST apply `migrations/0017_task_groups.sql` as schema version 17, after the scheduling
and recurrence migrations 0004–0016, and MUST record its SHA-256 checksum in `schema_migrations`.
The migration MUST create the `task_groups`, `task_group_members`, and `task_group_links` tables
and their indexes when they are absent, and MUST be a no-op over existing group tables that
already match the required objects. All new objects MUST be listed in the required schema objects
checked on every open.

#### Scenario: Initialize a new store at version 17

- **WHEN** a project store is created by this version
- **THEN** `store_metadata.schema_version` is `17`
- **AND** seventeen migration checksum rows exist
- **AND** the group tables and indexes exist, with no group triggers

#### Scenario: Open a version 16 store

- **WHEN** a version 16 store is opened by this version
- **THEN** migration 17 is applied in an exclusive transaction
- **AND** existing tasks, versions, history, locks, dependencies, archive metadata, external
  references, reviews, and schedule data are unchanged

#### Scenario: Open a store created with the group migration as version 4

- **WHEN** a store at schema version 4 is opened whose migration row 4 carries the group migration
  checksum and which has no calendar tables
- **THEN** migration row 4 is replaced by the calendar migration checksum and migrations
  0005–0016 are applied in order with their checksum rows
- **AND** migration 17 is recorded for the existing group tables
- **AND** `store_metadata.schema_version` is `17`
- **AND** tasks, versions, history, locks, and groups are unchanged

#### Scenario: Reject a store with a missing group object

- **WHEN** a version 17 store lacks the `task_group_members` table or one of the group indexes
- **THEN** opening the store fails with a schema validation error
