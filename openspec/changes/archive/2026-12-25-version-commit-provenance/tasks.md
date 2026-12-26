# Tasks: version output with build commit provenance and release tags

Test-first order: section 2 tests were written and observed failing before the section 3
implementation.

## 1. Build-time commit capture

- [x] 1.1 Added `build.rs`: runs `git rev-parse --short HEAD`, exposes the result as
      `TODOING_BUILD_COMMIT` via `cargo:rustc-env`; on any git failure it emits nothing so the
      commit stays unknown, and the build never fails. Rerun triggers watch the current branch
      ref (a commit moves the branch ref, not `.git/HEAD`), so the recorded commit stays fresh.
- [x] 1.2 `src/lib.rs`: added `BUILD_COMMIT: Option<&str>` from `option_env!` and `version_line()`
      returning `todoing <semver> (<sha>)` or `todoing <semver>`.

## 2. Failing tests first

- [x] 2.1 `tests/cli.rs`: `version_subcommand_prints_bare_semver_only` — plain `todoing version`
      stdout is exactly `<semver>\n`, with no commit or parentheses. Evidence: passes before and
      after implementation (compatibility pin for `resolve-todoing.sh` parsing).
- [x] 2.2 `tests/cli.rs`: `version_flag_and_json_report_build_commit` — `todoing --version`
      equals `todoing <semver> (<sha>)` (or without parentheses when unknown); `todoing
      version --json` carries `data.commit` equal to the compiled build commit or null. Evidence:
      observed failing before section 3 (`left: "todoing 2.2.0"`, `right: "todoing 2.2.0
      (6cab75f)"`), passing after. Expectations compare against `todoing::BUILD_COMMIT` (same
      build as the binary under test), not against a live `git rev-parse`, which goes stale
      between commits.

## 3. Implementation

- [x] 3.1 `src/main.rs`: clap `version` attribute uses `todoing::version_line()` (requires the
      clap `string` feature for dynamic values); all three `version` handlers keep printing bare
      semver to stdout for humans and add `"commit"` to their JSON payloads.
- [x] 3.2 Full test suite green: 277 lib + 3 doc + 72 cli passed, 0 failed.

## 4. Documentation and tags

- [x] 4.1 `README.md`: new "Version and release provenance" section documents the `--version` /
      `version` / `version --json` output shapes, the unknown-commit fallback, and the annotated
      release tags.
- [x] 4.2 Annotated tags `v2.0.3` (613e563) and `v2.1.0` (1e18150) created at their
      version-bump commits; `v2.2.0` created at the final commit of this change. Acceptance
      (2026-12-25) backfilled the remaining released bumps: `v1.2.0` (126e56b), `v1.3.0`
      (2bcee91), `v2.0.0` (5014150), `v2.0.1` (bf33142), `v2.0.2` (b5f4833), `v2.0.4`
      (a04d27f). Verified with `git tag -n`. No push.

## 5. Verification

- [x] 5.1 Gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`,
      `openspec validate --all` all green; verbatim output recorded in the task report.
- [x] 5.2 This change is archived with spec sync into `openspec/specs/task-cli/spec.md` in the
      accompanying `chore(openspec)` commit.