# Design: migration-checksum-line-endings

## Context

`src/storage/store.rs` embeds each migration with `include_str!` and hashes the
string bytes (`Sha256::digest(SCHEMA.as_bytes())`) when inserting rows into
`schema_migrations` and when verifying them on open. `include_str!` reads the
working-tree file, whose line endings depend on `core.autocrlf`. The project
database recorded rows 1–16 from CRLF bytes and row 17 from LF bytes, proving
the checksum depends on checkout state rather than repository content.

## Decisions

1. **Single normalization point.** One helper normalizes `\r\n` → `\n` before
   hashing. Every `*_schema_checksum()` function delegates to it, so both the
   insert path and the verify path use the same value by construction.
2. **Accept both legacy forms during verification only.** A stored checksum is
   accepted if it equals the normalized (LF) hash or the stale variant computed
   by expanding `\n` → `\r\n` over the normalized content (the CRLF working-tree
   form). Because the normalized form *is* LF, the reverse stale case (LF bytes
   stored while the primary form is CRLF) is covered by the normalized hash
   itself. The mismatch error code and text are unchanged.
3. **No rewriting of existing databases.** Legacy checksum rows stay as they
   are; only rows written from now on (new migrations, fresh stores, upgraded
   rows re-inserted by the migration path) carry the normalized value.
4. **`LOCAL_GROUP_SCHEMA_V4_CHECKSUM` stays byte-exact.** It identifies a
   historical file version that no longer exists in the tree; its constant was
   recorded from one specific checkout and is not recomputed.
5. **`.gitattributes` with `text eol=lf`** for `migrations/*.sql` and
   `docs/architecture/sqlite-schema-v1.sql` (compared byte-for-byte with
   migration 0001 in tests). `git add --renormalize .` must not change index
   content: the index already stores LF for these files, so only the working
   tree normalizes.

## Alternatives considered

- Rewriting all stored checksums on open: rejected — mutates user data and
  breaks the "checksums are append-only history" property.
- Hashing from the git index instead of the working tree: rejected — not
  available to a released binary.
