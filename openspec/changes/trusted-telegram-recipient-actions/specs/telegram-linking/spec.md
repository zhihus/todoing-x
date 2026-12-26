# Telegram recipient linking and actions

## ADDED Requirements

### Requirement: Bind a Telegram account through a one-time code

Todoing MUST support generating a high-entropy, short-lived, single-use link code for a project recipient. Only the code hash may be persisted. A successful exchange MUST atomically consume the code and bind the authenticated provider identity to that recipient. A code MUST NOT be reusable, transferable or silently rebound.

#### Scenario: Link a Telegram account

- **WHEN** a user creates a link code in Todoing and sends it to the Telegram adapter
- **AND** the adapter submits the code with the Telegram user ID authenticated from the callback/update
- **THEN** Todoing binds that provider identity to the intended recipient
- **AND** invalidates the code
- **AND** does not create a Todoing password or general user account

#### Scenario: Reuse or expire a link code

- **WHEN** a code has expired or was already consumed
- **THEN** Todoing rejects the exchange without changing any binding

### Requirement: Authenticate reminder actions against a linked recipient

A raw provider user ID or caller-supplied actor label MUST NOT authorize a reminder action. Each actionable delivery MUST carry an unguessable, delivery-scoped capability. Todoing MUST verify the capability, project, delivery, linked provider identity and requested action before accepting a callback.

#### Scenario: Reject a forged Telegram identity

- **WHEN** a callback supplies a Telegram user ID that does not match the linked recipient for the delivery capability
- **THEN** Todoing rejects the action
- **AND** leaves delivery state and action history unchanged

### Requirement: Record immutable reminder actions

Todoing MUST support acknowledge, complete, snooze and user skip actions. Each accepted action MUST be appended to immutable history and atomically committed with the applicable delivery state change and API idempotency result. User skip MUST remain distinct from busy-policy skip.

#### Scenario: Acknowledge without completing

- **WHEN** a linked recipient acknowledges a reminder
- **THEN** the action is recorded and the delivery becomes acknowledged
- **AND** the underlying task remains incomplete

#### Scenario: Snooze one occurrence

- **WHEN** a linked recipient snoozes a recurring reminder
- **THEN** Todoing creates a one-off child delivery linked to the source occurrence
- **AND** leaves the recurrence rule and original alarm trigger unchanged

#### Scenario: Skip a reminder

- **WHEN** a linked recipient explicitly skips a reminder
- **THEN** Todoing records a user skip action
- **AND** does not misclassify it as a busy-policy skip

### Requirement: Keep Telegram transport outside Todoing

Todoing MUST NOT host a Telegram bot, call the Telegram Bot API or expose a public network listener for this capability. Telegram update validation, webhook/polling transport and button rendering MUST remain in an external adapter. The adapter MUST use a local authenticated integration boundary to invoke Todoing.

#### Scenario: Telegram adapter handles a callback

- **WHEN** Telegram delivers a button callback to the adapter
- **THEN** the adapter authenticates the Telegram update and invokes the local Todoing integration
- **AND** Todoing validates the delivery-scoped capability and linked identity
- **AND** no public Todoing network endpoint is required
