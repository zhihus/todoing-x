# Tasks: API discoverability

Test-first order: section 2 tests were written and observed failing before the section 3
implementation.

## 1. Embedded schemas

- [x] 1.1 `src/api.rs`: `include_str!` of `docs/api/v1/request.schema.json` and
      `docs/api/v1/response.schema.json`; helpers derive the operation enum and the
      envelope field lists from the embedded JSON. The unknown-operation check uses the
      embedded enum instead of a duplicated constant.

## 2. Failing tests first

- [x] 2.1 `tests/cli.rs`: `api_describe_lists_every_schema_operation_with_args_and_errors`
      (drift guard: every embedded-schema operation appears with its args and errors),
      `api_describe_covers_representative_operation_args` (task.create, task.get,
      task.status.set), `api_describe_documents_response_envelope`,
      `api_describe_json_reports_structured_catalog` (`--describe --json` shape),
      `api_unknown_operation_error_lists_known_operations`, and
      `api_help_mentions_describe_and_operation_contract`. Evidence: observed failing
      before section 3 (`unexpected argument '--describe'`, missing listing), passing
      after.

## 3. Implementation

- [x] 3.1 `src/api.rs`: compile-time `OPERATION_DOCS` table (required/optional args and
      error codes per operation, sourced from `docs/api/v1/operations.md`); `describe`
      renders the text catalog and the `--json` form.
- [x] 3.2 `src/main.rs`: `api` gains `--describe`; `after_help` mentions `--describe` and
      `docs/api/v1/operations.md`; the unknown-operation error message lists the known
      operations.
- [x] 3.3 `README.md` and `docs/api/v1/operations.md`: mention `--describe` as the
      binary-side discovery path. No API contract change.

## 4. Verification

- [x] 4.1 Gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
      `cargo test`, `openspec validate --all` all green; verbatim output recorded in the
      task report.
- [x] 4.2 This change is archived with spec sync into `openspec/specs/task-json-api/`
      and `openspec/specs/task-cli/` in the accompanying `chore(openspec)` commit.