## Implementation

- [x] Add shared Git safety guard for private project data.
- [x] Run the guard before initialization creates `.todoing/`.
- [x] Run the guard before migration reads or writes private data.
- [x] Add regression tests for ignore setup and tracked-data refusal.
- [x] Correct README and product documentation.
- [x] Audit the current repository tree for private project data.

## Verification

- [x] Run formatting and the full Rust test suite on the local machine (Windows, 2026-12-24): `cargo fmt --check` clean, `cargo test --release` green (212 unit + 3 bin + 56 integration). A Linux run is not available locally (WSL cannot reach the crate registry) and remote CI is not used by this project, so cross-platform validation is out of scope for this change.
- [x] Verify the local CI equivalent passes on the local machine: `cargo fmt --check` (exit 0), `cargo clippy --all-targets -- -D warnings` (exit 0, no warnings), `cargo test --release` (212 + 3 + 56 passed, 0 failed). GitHub workflows are not used for this project; the local run is the acceptance gate.
- [x] Verify no `.todoing/`, database, migration report, or snapshot files are tracked: `git ls-files .todoing` is empty and `.gitignore` carries `/.todoing/`.
- [x] Sync the `specs/private-project-data/spec.md` delta into `openspec/specs/private-project-data/` before archiving — done by `openspec archive`, which merges deltas into the main specs.
