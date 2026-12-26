# Task storage delta

## ADDED Requirements

### Requirement: Compute migration checksums over normalized line endings

The store MUST compute every migration checksum as SHA-256 over the migration
content with line endings normalized to LF (`\r\n` → `\n`), independent of the
working-tree line endings of the checkout. Checksum rows written by this
version MUST carry the normalized value, and verification MUST accept a stored
checksum equal to the normalized value or to a stale line-ending variant of the
same content. Existing databases MUST NOT be rewritten.

#### Scenario: CRLF and LF checkouts agree on the checksum

- **WHEN** the same migration content is hashed in a checkout whose working tree
  uses CRLF and in one whose working tree uses LF
- **THEN** both produce the identical checksum

#### Scenario: Open a store with stale CRLF checksum rows

- **WHEN** a store whose `schema_migrations` rows were recorded from CRLF bytes
  is opened by a binary hashing LF bytes
- **THEN** opening succeeds without a checksum mismatch error
- **AND** `store.verify` passes
- **AND** the stale rows are left unchanged

#### Scenario: Reject a checksum matching no known form

- **WHEN** a stored migration checksum equals neither the normalized nor the
  stale line-ending variant of the migration content
- **THEN** opening the store fails with the migration checksum mismatch error

#### Scenario: A new store records normalized checksums

- **WHEN** a project store is initialized or a migration row is written by this
  version
- **THEN** the recorded checksum equals the hash of the normalized content
