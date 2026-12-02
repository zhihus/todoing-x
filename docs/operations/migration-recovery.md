# Migration and recovery operations

This guide covers the existing Markdown-to-SQLite migration and SQLite snapshot/recovery commands. It does not replace a tested backup policy or authorize destructive manual database edits.

## 1. Before migration

1. Work from the project root.
2. Keep the project directory and its legacy Markdown files under version control or make an independent copy.
3. Confirm that `.todoing/` is not tracked by Git. It is private project data.
4. Inspect any existing `.todoing/config.toml`. A custom configuration is preserved and must contain the expected legacy status definitions and terminal outcome mappings.
5. Run the non-mutating validation:

```bash
todoing migrate --project-id <stable-project-id> --dry-run
```

Review the report and warnings. Resolve invalid task data or configuration conflicts before proceeding.

## 2. Perform migration

Run:

```bash
todoing migrate --project-id <stable-project-id>
```

Migration reads Markdown task files directly; it does not rebuild or rewrite `index.json`. Source Markdown and index files are retained. The migration report records warnings and SHA-256 hashes of source files. A compatibility `config.toml` is created only when one does not already exist.

Migration refuses to overwrite an existing SQLite database. If validation or migration fails, do not delete the source Markdown files or manually edit the database to force activation. Correct the reported source/configuration issue and repeat the dry run first.

After migration, run:

```bash
todoing verify
todoing ls
todoing history <task-id>
```

Compare representative task IDs, statuses/outcomes, bodies, labels and commit references with the retained Markdown source and migration report. Keep the source files until the migrated project has been reviewed.

## 3. Create and verify a backup

Create snapshots outside the source repository, preferably on a separate storage volume:

```bash
todoing snapshot <backup-path>
todoing snapshot-verify <backup-path>
```

Record the returned SHA-256 digest with the backup. Snapshot creation uses SQLite Online Backup API and verifies the resulting database. It is rejected while any task lock is active. Do not copy the live `.todoing/todoing.db` file as a substitute for a snapshot.

A snapshot is a complete Todoing store backup. It does not include Git state, OpenSpec files, external sink configuration outside the store, or other consumer-owned artifacts. Back those up separately.

## 4. Restore a verified snapshot

Restore only after confirming the project root and selecting a snapshot belonging to the same project:

```bash
todoing snapshot-verify <backup-path>
todoing snapshot-restore <backup-path> --sha256 <expected-sha256>
todoing verify
```

The expected digest should be the value recorded when the snapshot was created. Restore requires a matching project ID and a schema version supported by the running binary; it does not perform automatic schema downgrade or upgrade. It is rejected while task locks are active and requires an exclusive SQLite database lock.

Before mutation, Todoing creates and retains a verified safety snapshot under `.todoing/backups/`. If restore or post-restore verification fails, Todoing attempts to restore that safety snapshot before returning the original error. The safety snapshot is retained after successful restore as well.

Restore changes only Todoing's SQLite store. It does not roll back Git commits, OpenSpec changes, external sink side effects, or other systems. Reconcile those systems separately.

## 5. Interrupted maintenance and restart

Snapshot/restore API operations that require filesystem work use a durable maintenance journal and staged files. On the next store open, Todoing checks and recovers pending maintenance journals before opening the database and applying schema migrations.

Operational response:

1. Preserve the complete `.todoing/` directory, including journal/staging files and backups. Do not remove individual files to clear an error.
2. Ensure no other Todoing process is still performing maintenance.
3. Re-run a read-only integrity check with `todoing verify` only after the store opens successfully.
4. If open/recovery fails, stop writes and preserve the directory plus diagnostic output for investigation. Do not manually rename, replace or edit the database, journal, or staged files.
5. If a verified external snapshot is available, use the controlled restore procedure above after the underlying issue is understood.

Automatic journal recovery is part of store opening; it is not a guarantee that every arbitrary filesystem or hardware failure can be repaired. Keep independent verified backups.

## 6. Operator checklist

- [ ] Correct project root and stable project ID confirmed.
- [ ] Legacy source and config reviewed; `migrate --dry-run` completed without unresolved errors.
- [ ] Migration report retained; source Markdown and `index.json` retained.
- [ ] `todoing verify` succeeds after migration.
- [ ] Snapshot stored outside the repository; SHA-256 recorded.
- [ ] `snapshot-verify` succeeds before restore or archival of a backup.
- [ ] Restore uses the expected SHA-256 and same-project snapshot.
- [ ] Post-restore `todoing verify` succeeds.
- [ ] Git/OpenSpec and external integrations backed up/reconciled separately.
- [ ] `.todoing/` remains excluded from Git and other public synchronization.
