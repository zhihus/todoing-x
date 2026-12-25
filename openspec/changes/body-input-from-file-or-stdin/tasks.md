# Tasks: body input from a file or stdin

Test-first order: section 2 tests were written and observed failing before the section 3
implementation.

## 1. CLI option

- [x] 1.1 `src/main.rs`: add `--body-file <PATH>` to `AddArgs`, `BodyArgs`, and
      `AppendArgs`; `-` reads stdin. `add` keeps `-b/--body` (now optional); the two
      sources are mutually exclusive. `body`/`append` positional TEXT becomes optional
      with "exactly one source" enforced.
- [x] 1.2 `src/main.rs`: shared `resolve_body_source`/`read_body_source` helpers read
      UTF-8 exactly as read; conflicts and missing sources fail with `invalid_request`
      (exit 2), unreadable files, missing files, and invalid UTF-8 fail with `io_error`
      (exit 5) before any task is created or modified. Wired into both the legacy and
      SQLite handlers of `add`, `body`, and `append`.

## 2. Failing tests first

- [x] 2.1 `tests/cli.rs`: `add_body_file_stores_long_multiline_body_verbatim` (3714-char
      body with quotes and newlines), `body_and_append_accept_body_file_with_multiline_quoted_text`,
      `body_file_dash_reads_stdin_for_add_body_and_append` (stdin via the existing
      `run_with_input` helper), `positional_body_text_still_works_alongside_body_file_option`
      (regression pin), `body_source_conflicts_and_missing_input_are_rejected_without_changes`
      (TEXT+file, `-b`+file, no source, missing file, invalid UTF-8, task unchanged), and
      `sqlite_mode_body_file_options_store_verbatim_bodies`. Evidence: observed failing
      before section 3 (`unexpected argument '--body-file'`, wrong exit codes), passing
      after.

## 3. Documentation

- [x] 3.1 `src/main.rs`: clap help strings for `--body-file` plus `after_help` examples on
      `add`, `body`, and `append` (file and stdin forms, exact-content note).
- [x] 3.2 `README.md`: CLI examples and a paragraph on `--body-file`, the stdin sentinel,
      the verbatim-content policy, the error codes, and the exclusivity rules.
- [x] 3.3 `docs/api/v1/operations.md`: notes under `task.create` and `task.update` that
      the API receives the body as a JSON string (long bodies need no file); the CLI
      reads a file/stdin before sending.

## 4. Verification

- [x] 4.1 Gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
      `cargo test`, `openspec validate --all` all green; verbatim output recorded in the
      task report.
- [x] 4.2 This change is archived with spec sync into `openspec/specs/task-cli/spec.md`
      in the accompanying `chore(openspec)` commit.
