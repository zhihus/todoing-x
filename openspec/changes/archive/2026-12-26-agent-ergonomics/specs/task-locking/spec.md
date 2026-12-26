# Task locking delta

## ADDED Requirements

### Requirement: Describe the lock release command in help

The help of `lock release` MUST show an example that provides the token through
`TODOING_LOCK_TOKEN`, and the help of `lock acquire` MUST describe its `<ID>` argument.

#### Scenario: Read the release help

- **WHEN** a user runs `todoing lock release --help`
- **THEN** an example sets `TODOING_LOCK_TOKEN` and names the three positional arguments
