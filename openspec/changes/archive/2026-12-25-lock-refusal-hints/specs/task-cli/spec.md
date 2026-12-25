# Task CLI delta

## ADDED Requirements

### Requirement: Document lock recovery in the lock help

`todoing lock --help` MUST state that acquisition never takes over a live lock and MUST name
`lock recover` as the command that takes the lock over once its lease plus the recovery grace
period has elapsed.

#### Scenario: Lock help documents the recovery path

- **WHEN** the user runs `todoing lock --help`
- **THEN** the help states that acquisition never takes over a live lock
- **AND** the help names `lock recover` as the takeover command after the lease plus the
  recovery grace period has elapsed