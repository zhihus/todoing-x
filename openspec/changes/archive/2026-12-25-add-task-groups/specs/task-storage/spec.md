# Task storage delta

## ADDED Requirements

### Requirement: Add the group schema as checksummed migration 4

The store MUST apply `migrations/0004_task_groups.sql` as schema version 4, and MUST record its
SHA-256 checksum in `schema_migrations`. The migration MUST create the `task_groups`,
`task_group_members`, and `task_group_links` tables and their indexes. All new objects MUST be
listed in the required schema objects checked on every open.

#### Scenario: Initialize a new store at version 4

- **WHEN** a project store is created by this version
- **THEN** `store_metadata.schema_version` is `4`
- **AND** four migration checksum rows exist
- **AND** the group tables and indexes exist, with no group triggers

#### Scenario: Open a version 3 store

- **WHEN** a version 3 store is opened by this version
- **THEN** migration 4 is applied in an exclusive transaction
- **AND** existing tasks, versions, history, locks, dependencies, archive metadata, external
  references, and reviews are unchanged

#### Scenario: Reject a store with a missing group object

- **WHEN** a version 4 store lacks the `task_group_members` table or one of the group indexes
- **THEN** opening the store fails with a schema validation error

#### Scenario: Reject a store from a newer schema

- **WHEN** a store reports a schema version greater than 4
- **THEN** opening the store fails with `unsupported_schema_version`

#### Scenario: Roll back a failed group migration

- **WHEN** migration 4 fails part-way through
- **THEN** every group table, index, metadata value, and checksum row is rolled back
- **AND** the store remains at version 3 and stays readable by a 2.0.4 binary

#### Scenario: Reject migration checksum drift

- **WHEN** the stored checksum for migration 4 differs from the checksum of the embedded file
- **THEN** opening the store fails with a migration checksum mismatch error

### Requirement: Record the unenforced required-link limit as a known limitation

The change MUST record that the two-required-links rule is enforced only by the repository and not
by a database constraint, so a direct SQL write can violate it.

#### Scenario: Insert a third required link directly

- **WHEN** a statement outside Todoing inserts a third row with `required = 1` for one group
- **THEN** the database accepts the row
- **AND** the storage documentation states this limitation explicitly

#### Scenario: Reject a third required link through the repository

- **WHEN** a client adds or promotes a third required link through the CLI or API
- **THEN** the repository rejects the change with `group_required_link_limit`
- **AND** the existing links are unchanged

### Requirement: Keep group persistence documented as a schema limitation

The change MUST record that no pre-migration backup file is written for schema upgrades and that
the only rollback point is the explicit `todoing snapshot` command.

#### Scenario: Read the documented upgrade path

- **WHEN** an operator reads the group storage documentation
- **THEN** the documentation states that upgrading to schema version 4 is irreversible for older
  binaries
- **AND** states that a rollback point requires an explicit snapshot before the first run
