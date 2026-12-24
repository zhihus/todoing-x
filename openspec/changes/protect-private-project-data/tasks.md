## Implementation

- [x] Add shared Git safety guard for private project data.
- [x] Run the guard before initialization creates `.todoing/`.
- [x] Run the guard before migration reads or writes private data.
- [x] Add regression tests for ignore setup and tracked-data refusal.
- [x] Correct README and product documentation.
- [x] Audit the current repository tree for private project data.

## Verification

- [x] Run formatting and the full Rust test suite on Windows (2026-12-24, HEAD 01d0f54): `cargo fmt --check` clean, `cargo test --release` green (212 unit + 3 bin + 56 integration). The Linux run is deferred to CI: WSL on this machine has no crates.io/registry access, so a Linux build cannot be produced locally.
- [ ] Verify GitHub CI passes after the change. No CI run exists after the 2026-11-26 commits (last run 2026-12-11 failed on an unrelated branch); this item needs a push and cannot be satisfied locally.
- [x] Verify no `.todoing/`, database, migration report, or snapshot files are tracked: `git ls-files .todoing` is empty and `.gitignore` carries `/.todoing/`.
- [ ] Sync the `specs/private-project-data/spec.md` delta into `openspec/specs/private-project-data/` before archiving — no main spec for this capability exists yet, and `openspec/config.yaml` requires delta requirements to be merged before a change is archived.
