# Alarm delivery

## ADDED Requirements

### Requirement: Configure multiple alarms and recipients

A task, event or recurrence series MUST support multiple independently configured alarms. Each alarm MUST define its trigger, recipient set, busy policy and enabled state. Recipient routing data MUST remain opaque to Todoing.

#### Scenario: Configure multiple alarms

- **WHEN** a client configures more than one alarm for an entity
- **THEN** each alarm is independently scheduled and can have its own recipients and busy policy

### Requirement: Persist delivery independently per recipient

The system MUST create an independently tracked delivery for each alarm recipient. Success or failure for one recipient MUST NOT overwrite another recipient's state or cause a successful recipient to be resent merely because another recipient failed.

#### Scenario: One recipient succeeds and another fails

- **WHEN** an alarm is dispatched to two recipients and only one delivery succeeds
- **THEN** the successful recipient remains delivered
- **AND** only the failed recipient is eligible for retry

### Requirement: Process due reminders durably and safely

The system MUST provide a tick operation that plans due occurrences, evaluates policies, claims due deliveries atomically, dispatches outside database write transactions and records results durably. Repeated or concurrent ticks MUST NOT create duplicate logical deliveries or allow stale claims to overwrite newer results.

#### Scenario: Run tick after downtime

- **WHEN** tick runs after the machine or process was unavailable while alarms became due
- **THEN** it applies the configured catch-up policy to each overdue delivery
- **AND** records whether a delivery is late, expired or dispatched

#### Scenario: Run concurrent ticks

- **WHEN** two tick processes attempt to claim the same due delivery
- **THEN** at most one current claim owns that delivery
- **AND** a stale claim cannot commit a result after a newer claim has been issued

### Requirement: Apply busy policies

Each delivery MUST apply one of three policies: deliver anyway, skip, or defer until free. Defer MUST target the end of the entire continuous merged busy interval and MUST be re-evaluated before dispatch.

#### Scenario: Defer across adjacent busy intervals

- **WHEN** an alarm is due during interval A and interval B overlaps or touches A before the user becomes free
- **THEN** the delivery remains pending until the end of the merged continuous interval
- **AND** the next tick re-evaluates whether another conflict extends that interval

#### Scenario: Skip during a busy interval

- **WHEN** the configured policy is skip and the alarm falls inside a busy interval
- **THEN** the delivery becomes skipped with a recorded reason and conflict reference

### Requirement: Define external sink delivery contract

Todoing MUST send a versioned payload to a configured external command or webhook. The payload MUST include a stable idempotency key, alarm/entity/occurrence identity, text, recipient routing data, attempt number and original scheduled time. Todoing MUST NOT implement provider-specific messaging.

#### Scenario: Retry after ambiguous sink outcome

- **WHEN** the sink may have accepted a delivery but Todoing did not persist the success result
- **THEN** Todoing may retry using the same idempotency key
- **AND** documents at-least-once delivery semantics and the sink's deduplication responsibility

### Requirement: Record acknowledgement and user actions

The system MUST distinguish delivery, acknowledgement, completion, snooze and skip. Snooze MUST create a one-off delivery linked to the source occurrence and MUST NOT modify the recurrence rule or original alarm trigger. User actions MUST be recorded in immutable audit history.

#### Scenario: Snooze a recurring reminder

- **WHEN** a user snoozes one occurrence of a recurring alarm
- **THEN** a one-off child delivery is created for the requested future time
- **AND** later recurrence occurrences remain unchanged

#### Scenario: Acknowledge without completing

- **WHEN** a recipient acknowledges a reminder
- **THEN** the delivery is marked acknowledged
- **AND** the underlying task/action remains incomplete
