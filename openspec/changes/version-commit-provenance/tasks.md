# Tasks: version output with build commit provenance and release tags

Test-first order: section 2 tests are written and observed failing before the section 3
implementation.

## 1. Build-time commit capture

- [ ] 1.1 Add `build.rs`: run `git rev-parse --short HEAD`, expose the result as
      `TODOING_BUILD_COMMIT` via `cargo:rustc-env`; on any git failure emit nothing so the
      commit stays unknown. Never fail the build.
- [ ] 1.2 `src/lib.rs`: add `BUILD_COMMIT: Option<&str>` from `option_env!` and a `version_line()`
      helper returning `todoing <semver> (<sha>)` or `todoing <semver>`.

## 2. Failing tests first

- [ ] 2.1 `tests/cli.rs`: `version_subcommand_prints_bare_semver_only` — plain `todoing version`
      stdout is exactly `<semver>\n`, with no commit or parentheses. Evidence: passes before and
      after implementation (compatibility pin).
- [ ] 2.2 `tests/cli.rs`: `version_flag_and_json_report_build_commit` — `todoing --version`
      contains the semver and, when `todoing::BUILD_COMMIT` is known, the short sha in
      parentheses; `todoing version --json` carries a `commit` field equal to the build commit or
      null. Evidence: fails before section 3 (no commit in `--version`, no `commit` key in JSON),
      passes after.

## 3. Implementation

- [ ] 3.1 `src/main.rs`: clap `version` attribute uses `version_line()`; both `version` handlers
      keep printing bare semver to stdout for humans and add `"commit"` to their JSON payloads.
- [ ] 3.2 Run the full test suite; section 2 tests pass, no existing test changes.

## 4. Documentation and tags

- [ ] 4.1 `README.md`: document `--version`/`version` output shapes, the unknown-commit fallback,
      and the annotated release tags `v2.0.3`, `v2.1.0`, `v2.2.0`.
- [ ] 4.2 Create annotated tags `v2.0.3` (613e563) and `v2.1.0` (1e18150) at their version-bump
      commits and `v2.2.0` at the final commit of this change. Verify with `git tag -n`. No push.

## 5. Verification

- [ ] 5.1 Gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`,
      `openspec validate --all` all green; verbatim output recorded in the task report.
- [ ] 5.2 Archive this change with spec sync into `openspec/specs/task-cli/spec.md`.