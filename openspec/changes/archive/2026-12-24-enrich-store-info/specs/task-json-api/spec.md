# Task JSON API delta

## ADDED Requirements

### Requirement: Report binary version and project configuration in store info

`store.info` MUST include `todoing_version`, the version of the binary serving the request, and `config`, the effective project configuration, in addition to the existing fields. `config` MUST match the `todoing config --json` shape: `format_version`, `statuses` (id, label, enabled, outcome when set), `transitions`, `policy`, and `locking`. The fields MUST be additive: `api_version` stays 1 and no existing field changes meaning.

#### Scenario: An API-only consumer learns the binary version and project configuration

- **WHEN** a client sends `store.info` to a project whose `.todoing/config.toml` defines custom statuses, transitions, policy, and locking
- **THEN** the result contains `todoing_version` equal to the serving binary's version
- **AND** `config` reports exactly the configured statuses (with labels, enabled flags, and outcomes), transitions, policy settings, and locking settings

#### Scenario: The API config never drifts from the CLI

- **WHEN** a client compares the `config` object of a `store.info` result with the `data` object of `todoing config --json` for the same project
- **THEN** the two JSON values are equal