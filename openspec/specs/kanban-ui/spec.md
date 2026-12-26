# kanban-ui Specification

## Purpose

TBD - created by archiving change require-cancel-reason. Update Purpose after archive.

## Requirements

### Requirement: Require a cancellation reason when dragging to a cancelled column

The embedded Kanban board MUST ask for a cancellation reason before moving a task into a column whose status maps to the cancelled outcome, and MUST send that reason with the status change.

#### Scenario: Drag a card to a cancelled column

- **WHEN** a user drags a task card into a cancelled-outcome column and provides a reason
- **THEN** the task moves to that column
- **AND** the reason reaches the store as part of the status change

#### Scenario: Refuse the move without a reason

- **WHEN** a user drags a task card into a cancelled-outcome column but provides no reason (empty input or dismissed prompt)
- **THEN** no status change is sent
- **AND** the board shows an error explaining that a reason is required
- **AND** the card remains in its original column
