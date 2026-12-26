# Proposal: migration-checksum-line-endings

## Why

Migration checksums stored in `schema_migrations` are SHA-256 over the raw bytes
of `migrations/*.sql` as they appear in the working tree. With
`core.autocrlf=true` on Windows the working tree receives CRLF bytes while the
repository index holds LF, so two checkouts of the same commit can produce
different checksums for the same migration file. A database whose rows 1–16
were recorded from CRLF bytes then fails to open with a binary built in an
LF checkout (and vice versa), with `Checksum mismatch for database migration N`.
This breaks every fresh clone on Windows and cross-checkout store sharing.

## What Changes

- Migration checksums are computed over migration content with line endings
  normalized to LF (`\r\n` → `\n`) before hashing. All new checksum rows are
  written in this normalized form.
- Verification (open, `store.verify`, snapshot verify, reconcile) accepts a
  stored checksum when it equals the normalized checksum OR a stale
  line-ending variant (raw CRLF bytes, and the reverse LF variant when the
  primary form is CRLF). Existing databases are never rewritten.
- `.gitattributes` pins `migrations/*.sql` (and the schema document compared
  byte-for-byte with migration 0001) to LF in the working tree, so checkouts
  are consistent regardless of `core.autocrlf`.

## Impact

- Affected specs: `task-storage` (migration checksum requirements).
- Affected code: `src/storage/store.rs` (checksum helpers, `verify_migration_checksum`),
  storage tests, `.gitattributes` (new file).
- No data migration: existing stores keep their recorded checksums and open
  unchanged; the mismatch error text and behavior for genuinely wrong
  checksums are unchanged.
