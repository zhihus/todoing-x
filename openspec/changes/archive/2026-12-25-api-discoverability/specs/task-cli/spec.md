# Task CLI delta

## ADDED Requirements

### Requirement: Point the api help at API discovery

The `todoing api` help MUST mention the `--describe` option and MUST point at
`docs/api/v1/operations.md` as the operation contract.

#### Scenario: Discover the interface from help

- **WHEN** the user runs `todoing api --help`
- **THEN** the output mentions `--describe`
- **AND** the output references `docs/api/v1/operations.md`