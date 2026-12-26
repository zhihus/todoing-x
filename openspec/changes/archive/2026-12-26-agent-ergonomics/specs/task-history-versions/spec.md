# Task history and versions delta

## ADDED Requirements

### Requirement: Print history events as text

The text form of `todoing history <id>` MUST print one line per recorded event with its operation,
actor, and time. The `--json` form MUST stay unchanged.

#### Scenario: Read history as text

- **WHEN** a user runs `todoing history <id>` without `--json`
- **THEN** every recorded event is printed
