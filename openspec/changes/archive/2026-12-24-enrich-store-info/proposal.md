# Enrich store.info with binary version and project config

## Why

API-only consumers cannot learn which binary they are talking to or how the project is configured. `store.info` returns only `project_id`, `schema_version`, `api_version`, and `task_count`; the binary version and the configured statuses/transitions/policy/locking are reachable only through the CLI (`todoing config --json`) or by reading `.todoing/config.toml` directly, neither of which is part of the JSON API contract.

## What Changes

- The `store.info` result gains exactly two additive fields: `todoing_version` (the serving binary's version, `crate::VERSION`) and `config` (the effective project configuration).
- `config` reuses the existing serialization of `ProjectConfig`, so it has the same shape as `todoing config --json`: `format_version`, `statuses` (id, label, enabled, outcome when set), `transitions`, `policy`, `locking`. CLI and API cannot drift; a parity test compares the two outputs byte-for-byte as JSON values.
- `api_version` stays 1; no existing field changes meaning. An older consumer that ignores unknown response fields keeps working.
- `docs/api/v1/operations.md` §2 updated: the `store.info` row and a short paragraph describing the new fields.

## Out of scope

- No request/response schema changes (`data` is a free-form object in `response.schema.json`).
- No new operations, no changes to `todoing config --json` output, no docs/integrations changes.

## Impact

- Affected spec: `task-json-api`.
- Backward compatible: additive response fields only; previously accepted requests and previously returned fields are unchanged.