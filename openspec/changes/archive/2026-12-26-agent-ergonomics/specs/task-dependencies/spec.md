# Task dependencies delta

## ADDED Requirements

### Requirement: Report done-ness of each dependency

A dependency listing MUST report, for each dependency, its task id, `status_id`, `outcome`, and
`satisfied`. `satisfied` MUST be true only when the dependency's outcome is `completed`.

#### Scenario: List a completed, an open, and a cancelled dependency

- **WHEN** a client lists the dependencies of a task that depends on one completed, one open, and
  one cancelled task
- **THEN** each entry carries `task_id`, `status_id`, and `outcome`
- **AND** `satisfied` is true for the completed entry and false for the other two
