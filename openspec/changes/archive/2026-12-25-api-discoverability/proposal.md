# API discoverability: `api --describe`, help links, and a listing unknown-operation error

## Why

Backlog tasks #1, #4, and #5 (absorbed by #21): a JSON API consumer cannot discover the
interface from the binary alone. `todoing api` reads one request from stdin and offers no
way to list operations, their arguments, or their error codes; the `api --help` text does
not mention `--describe` (which does not exist yet) nor point at
`docs/api/v1/operations.md`; and an unknown operation name is rejected with
`Unknown operation '<x>'` naming only the bad value. The normative schemas
(`docs/api/v1/request.schema.json`, `docs/api/v1/response.schema.json`) live only in the
repository, so a binary-only consumer cannot see the operation enum or the envelope.

## What Changes

- Embed both normative v1 schemas in the binary (`include_str!`) and derive the operation
  enum and the envelope description from them, so `todoing api --describe` works without
  repository files.
- Add `todoing api --describe`: prints every operation with its required args, optional
  args, and stable error codes, plus the request/response envelope. `--describe --json`
  prints the same information as structured JSON. Per-operation args and error codes come
  from a compile-time table in `src/api.rs` kept in step with `docs/api/v1/operations.md`;
  a test fails when the embedded schema enum and the describe output drift.
- `todoing api --help` mentions `--describe` and points to `docs/api/v1/operations.md`
  (clap `after_help`).
- The `Unknown operation '<x>'` error message lists the known operations (from the
  embedded schema enum) and repeats them in `details.operations`.
- `request_id` echoing is already implemented (verified; no change).
- Documentation: `README.md` (JSON API section) and `docs/api/v1/operations.md` mention
  `--describe` as the binary-side discovery path. The API contract is unchanged.

## Out of scope

- Any change to the v1 wire contract, operation semantics, error codes, or exit codes.
- The embedded UI server and the legacy Markdown backend.
- Runtime schema fetching from the repository or network; the binary stays self-contained.

## Decisions

- Accepted: the operation list, envelope, and drift check are derived from the embedded
  schemas; the per-operation args/error table is compile-time code, acceptable per the
  task, guarded by the drift test.
- Accepted: `--describe` prints to stdout and exits 0 without touching the store; it is
  not a request, so it emits no response envelope.
- Preliminary: no `design.md`; the change is CLI surface plus documentation with no
  storage, migration, or platform-specific behavior.