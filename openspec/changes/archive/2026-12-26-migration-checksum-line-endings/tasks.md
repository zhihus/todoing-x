# Tasks: migration-checksum-line-endings

Todoing task: #31 (group `g-sync-followup`). Defect found during acceptance:
migration checksums depend on working-tree line endings (`core.autocrlf=true`),
so a database recorded from CRLF bytes fails to open in an LF checkout.

## 1. Code

- [x] 1.1 Add a shared helper that normalizes `\r\n` → `\n` before SHA-256; all
      `*_schema_checksum()` functions delegate to it (insert path writes the
      normalized value only).
- [x] 1.2 `verify_migration_checksum` accepts the normalized checksum OR the
      stale line-ending variant (raw CRLF bytes; the LF reverse case is the
      normalized form itself). Error code/text unchanged; existing databases
      are not rewritten.

## 2. Repository hygiene

- [x] 2.1 Add `.gitattributes` pinning `migrations/*.sql` and
      `docs/architecture/sqlite-schema-v1.sql` to `text eol=lf`.
- [x] 2.2 `git add --renormalize .` leaves the index content unchanged
      (`git diff --cached --stat` empty for those files); working tree is LF.

## 3. Tests

- [x] 3.1 CRLF and LF versions of one content hash identically; the stale CRLF
      form differs from the normalized one.
- [x] 3.2 A store whose rows carry stale CRLF checksums opens without error and
      passes `verify`.
- [x] 3.3 A store with a genuinely wrong checksum is still rejected
      (existing drift test kept).
- [x] 3.4 A freshly initialized store records the normalized checksum.

## 4. Verification and publication

- [x] 4.1 `cargo fmt --check`, `cargo clippy --all-targets` (0 warnings),
      full `cargo test` green.
- [x] 4.2 Copy of the real project database opens with a freshly built binary
      (`ls`, `verify`); a fresh local clone builds and opens the same copy.
- [x] 4.3 Personal-data scan of the published diff; push `fix/add-default-status`
      and fast-forward `develop`.
