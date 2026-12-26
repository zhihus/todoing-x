# Alarm delivery

## Purpose

This capability defines durable, recipient-specific reminder delivery, recovery reporting, retry identity and user acknowledgement actions.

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

### Requirement: Use stable per-recipient idempotency keys

Each logical alarm-occurrence-recipient delivery MUST have a stable idempotency key. All retries of the same logical delivery MUST reuse that key. The external sink/adapter MUST deduplicate requests by this key to prevent duplicate user-visible delivery when a previous sink result was ambiguous.

#### Scenario: Retry after ambiguous sink outcome

- **WHEN** the sink may have accepted a delivery but Todoing did not persist the success result
- **THEN** Todoing retries using the same idempotency key
- **AND** the sink recognizes the retry as the same logical delivery and does not send a duplicate

### Requirement: Process due reminders durably and safely

The system MUST provide a tick operation that plans due occurrences, evaluates policies, claims due deliveries atomically, dispatches outside database write transactions and records results durably. A configurable recovery threshold (CLI `--recovery-threshold-seconds`, default 600 seconds) distinguishes routine scheduling delay from downtime: gaps at or below the threshold MUST leave due deliveries eligible for normal individual dispatch; only gaps strictly greater than the threshold enter recovery-summary processing. Repeated or concurrent ticks MUST NOT create duplicate logical deliveries or allow stale claims to overwrite newer results.

#### Scenario: Run tick after downtime

- **WHEN** tick runs after the machine or process was unavailable while alarms became due
- **THEN** it records each overdue reminder as missed with a reason
- **AND** creates one separate recovery summary per recipient for the recovery batch
- **AND** does not dispatch every stale reminder as an individual message

#### Scenario: Run concurrent ticks

- **WHEN** two tick processes attempt to claim the same due delivery
- **THEN** at most one current claim owns that delivery
- **AND** a stale claim cannot commit a result after a newer claim has been issued

### Requirement: Send a missed-reminder recovery summary

After scheduler recovery from downtime (a tick gap strictly greater than the configured recovery threshold), the system MUST send one separate summary message per affected recipient for missed reminders between the last successful tick and the current tick. The summary MUST state the number of missed reminders and their reasons. There MUST be exactly one batch per recipient key and recovery window; when snapshots differ within the window, use the snapshot from the latest scheduled missed delivery. Individual missed reminder records MUST remain available in the audit log. The recovery summary MUST itself be durably tracked and idempotent; retries after an ambiguous or failed summary delivery MUST reuse the same logical summary identity.

#### Scenario: Summarize missed reminders

- **WHEN** the scheduler detects missed reminders after downtime
- **THEN** it sends one separate summary to each affected recipient
- **AND** the summary includes the missed count and categorized reasons

### Requirement: Apply bounded retry policy

A delivery MUST use automatic retries with increasing delays for transient failures. The default retry schedule MUST be 1, 5, 15 and 30 minutes after the preceding failed attempt, followed by 1, 2, 4, 8 and 16 hours. The initial attempt counts toward the maximum of 10 total attempts. Permanent failures MUST transition to `failed` without further automatic retries. The system MUST stop automatic retries after 10 attempts and MUST expose a manual retry operation for failed deliveries. The sink contract MUST define how transient and permanent failures are classified.

#### Scenario: Retry a transient failure

- **WHEN** a sink reports a transient delivery failure
- **THEN** the delivery is scheduled using the configured increasing-delay retry schedule
- **AND** the same idempotency key is reused

#### Scenario: Stop after permanent failure or retry limit

- **WHEN** a sink reports a permanent failure or the tenth attempt fails
- **THEN** the delivery becomes `failed`
- **AND** automatic retries stop
- **AND** a manual retry remains available

### Requirement: Surface exhausted delivery failures and use configured fallback

When a delivery reaches `failed` because of a permanent error or exhausted retries, the system MUST expose the failure and its reason in delivery history and make it visible to the user through the application interface. If an explicit fallback channel is configured, the system MUST issue a failure notification through that channel. The system MUST NOT select, infer or invent an unconfigured fallback channel. Failure state and fallback outcome MUST remain auditable.

#### Scenario: Final failure without fallback

- **WHEN** a delivery reaches `failed` and no fallback channel is configured
- **THEN** the failure is visible in the application interface and delivery history
- **AND** no alternate channel is selected automatically

#### Scenario: Final failure with configured fallback

- **WHEN** a delivery reaches `failed` and an explicit fallback channel is configured
- **THEN** Todoing sends a failure notification through that configured channel
- **AND** records the fallback delivery outcome separately

### Requirement: Snapshot recipients for each delivery

Each delivery MUST persist an immutable snapshot of its recipient. Changing an alarm's recipient list MUST affect only deliveries created after the change. Delivery status MUST be tracked independently for each recipient.

#### Scenario: Change recipients after delivery planning

- **WHEN** an alarm's recipient list changes after a delivery has been created
- **THEN** the existing delivery retains its original recipient
- **AND** future deliveries use the updated recipient list

### Requirement: Recalculate alarms after schedule changes

The system MUST support absolute-time alarms, alarms relative to occurrence start, and alarms relative to occurrence end. Rescheduling a source task/event/occurrence MUST recalculate pending unsent deliveries. Cancelling the source MUST cancel all unsent deliveries; already delivered messages MUST NOT be recalled.

#### Scenario: Reschedule a source occurrence

- **WHEN** a task or event occurrence is moved before its alarm is delivered
- **THEN** its pending alarm delivery is recalculated from the new schedule

#### Scenario: Cancel a source occurrence

- **WHEN** a task, event or occurrence is cancelled before delivery
- **THEN** its unsent deliveries become cancelled
- **AND** previously delivered records remain in history

### Requirement: Apply busy policies

Each delivery MUST apply one of three policies: deliver anyway, skip, or defer until free. Deliver anyway MUST be the default policy. Defer MUST target the end of the entire continuous merged busy interval and MUST be re-evaluated before dispatch.

#### Scenario: Defer across adjacent busy intervals

- **WHEN** an alarm is due during interval A and interval B overlaps or touches A before the user becomes free
- **THEN** the delivery remains pending until the end of the merged continuous interval
- **AND** the next tick re-evaluates whether another conflict extends that interval

#### Scenario: Skip during a busy interval

- **WHEN** the configured policy is skip and the alarm falls inside a busy interval
- **THEN** the delivery becomes skipped with a recorded reason and conflict reference

### Requirement: Define external sink delivery contract

Todoing MUST send a versioned payload to a configured external command or webhook. The payload MUST include the stable per-recipient idempotency key, alarm/entity/occurrence identity, text, recipient routing data, attempt number and original scheduled time. Todoing MUST NOT implement provider-specific messaging.

#### Scenario: Retry with the same key

- **WHEN** an external sink receives a retry for an already accepted logical delivery
- **THEN** it can identify the duplicate using the idempotency key
- **AND** avoids a second user-visible delivery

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

#### Scenario: Complete without inferring task state

- **WHEN** a recipient completes a delivered reminder
- **THEN** only the delivery record is marked completed
- **AND** no task or event state changes are inferred

#### Scenario: Repeat a user action

- **WHEN** a user action is repeated for a delivery already in that state
- **THEN** the response reports the unchanged state with `changed: false`
- **AND** no additional audit row is appended

#### Scenario: User skip is distinct from busy policy

- **WHEN** a user skips a pending reminder
- **THEN** the delivery becomes `skipped` with the user reason, defaulting to `user_skip`
- **AND** historical busy-policy rows keep their stored `cancelled` value while history projects `skipped`


### Requirement: Classify sink failures and retain dead-letter records

Network failures, timeouts and HTTP 408/429/5xx MUST be classified as transient. Other HTTP 4xx, invalid configuration and invalid recipients MUST be permanent unless an adapter returns an explicit classification. After the tenth total attempt, the delivery MUST enter failed/dead-letter state; its record and attempt history MUST be retained. Manual retry MUST create an auditable retry cycle for the same logical delivery and preserve its idempotency key.

#### Scenario: Retain a permanently failed delivery

- **WHEN** a sink returns a permanent error
- **THEN** the delivery enters failed/dead-letter state without another automatic attempt
- **AND** its error classification and complete attempt history remain available

### Requirement: Isolate recovery summary partial success

A recovery summary MUST have a deterministic identity derived from its recovery window and recipient. Each recipient's summary delivery MUST be independent. A successful recipient MUST NOT receive the summary again because another recipient failed; only unsuccessful recipient deliveries may be retried, using their original summary identity and key.

#### Scenario: One recovery recipient fails

- **WHEN** a recovery summary succeeds for one recipient and fails for another
- **THEN** the successful recipient remains delivered
- **AND** only the failed recipient is retried with its original summary identity

### Requirement: Bound fallback delivery

Fallback MUST run only after the primary delivery reaches terminal failed state, and only through an explicitly configured channel. Fallback MUST be one hop, have its own delivery history and idempotency key, and MUST NOT trigger another fallback if it fails.

#### Scenario: Fallback delivery fails

- **WHEN** the configured fallback channel also fails
- **THEN** Todoing records the fallback failure
- **AND** does not create another fallback delivery

### Requirement: Enforce the versioned sink security contract

The sink contract MUST be versioned as todoing.sink.v1. Executables MUST use absolute allowlisted paths and separate argument arrays without shell interpretation. Webhooks MUST use HTTPS and an explicit host allowlist; loopback, private, link-local, multicast and reserved IP destinations MUST be blocked after DNS resolution and on every request. Timeouts and response-size limits are mandatory. Secrets MUST be referenced through environment/secret references and MUST NOT be stored in plaintext configuration or logs.

#### Scenario: Reject an unsafe webhook destination

- **WHEN** a configured webhook resolves to a loopback, private, link-local, multicast or reserved IP address
- **THEN** Todoing rejects the request before sending data
- **AND** records a safe configuration error without exposing secrets


### Requirement: Apply retry limits per retry cycle

The maximum of ten attempts MUST apply to one delivery cycle and include its initial attempt. A manual retry of a terminal failed delivery MUST create a new audited cycle with a new cycle ID and attempt counter reset to zero, while retaining the same logical delivery ID and outbound idempotency key. A manual retry MUST NOT repeat deliveries already successful for other recipients.

The retry delays after failed attempts 1 through 9 MUST be 1, 5, 15, 30 minutes, then 1, 2, 4, 8 and 16 hours. Network/connection/TLS failures, timeouts, HTTP 408, 429 and 5xx are transient. Other HTTP 4xx, invalid configuration and invalid recipients are permanent unless an adapter explicitly classifies otherwise. Permanent failures go directly to failed/dead-letter state. Attempt and cycle history is retained.

#### Scenario: Manually retry an exhausted delivery

- **WHEN** a failed delivery is manually retried
- **THEN** a new retry cycle is recorded with its own attempt count
- **AND** the logical delivery ID and outbound idempotency key remain unchanged
- **AND** successful recipient deliveries are not repeated

### Requirement: Use a fixed recovery window and recipient-specific watermark

A recovery batch MUST cover the half-open interval `(last_successful_tick_at, current_tick_at]`. The scheduler MUST atomically persist the recovery window, missed occurrence records and watermark before dispatching summaries. The first run MUST use scheduler initialization time as its baseline. No legacy reminder import or alternate import-supplied baseline is part of this change. Each recipient summary MUST have a deterministic identity derived from project, window and recipient. Partial success MUST be isolated per recipient; successful recipients MUST never be resent because another recipient failed.

#### Scenario: Retry a partially delivered recovery batch

- **WHEN** one recipient received a recovery summary and another recipient's delivery failed
- **THEN** only the failed recipient remains eligible for retry
- **AND** both deliveries retain their original summary identity and idempotency key

### Requirement: Enforce the complete sink v1 envelope

Every sink request MUST include schema, delivery/idempotency/attempt/cycle IDs, kind, project/alarm/entity/occurrence IDs, scheduled instant, IANA timezone, text, opaque recipient and creation timestamp. The response MUST be a versioned JSON object with accepted, classification, stable error code and safe diagnostic fields. Executable stdout MUST contain only the response JSON; stderr is diagnostic only. Executables MUST use absolute allowlisted paths, fixed argument arrays and no shell. Default limits: 30-second executable timeout, 256 KiB request and 64 KiB response. Webhooks MUST use HTTPS, host allowlist, TLS validation, no redirects by default, per-request DNS/IP validation and SSRF blocking; limits are 15-second timeout, 256 KiB request and 64 KiB response. Secrets MUST be injected by reference and never stored or logged in plaintext.

#### Scenario: Reject an invalid sink response

- **WHEN** a sink returns malformed JSON or omits required response fields
- **THEN** Todoing classifies the attempt as a sink protocol failure
- **AND** stores a safe diagnostic without treating the delivery as accepted

### Requirement: Bound fallback to one transition

A fallback delivery MUST be created only after the primary delivery reaches terminal failed state and only when an explicit fallback sink is configured. It MUST have separate history and idempotency key. A fallback failure MUST NOT create another fallback.

#### Scenario: Do not chain fallback deliveries

- **WHEN** a fallback delivery reaches terminal failed state
- **THEN** its failure is retained in history
- **AND** no further delivery is created


### Requirement: Enforce the complete sink v1 success response

Every command and webhook adapter MUST use the same strict `todoing.sink.v1` response validator. A successful response MUST be a JSON object with `schema = todoing.sink.v1`, `accepted = true` and `classification = success`. A rejected response MUST have `accepted = false`, classification `transient` or `permanent`, and non-empty stable `error_code` and safe `message`. Empty command stdout, malformed JSON, unknown response fields and webhook 2xx without a valid response body MUST NOT be treated as acceptance.

The request MUST include project, delivery and idempotency identities, attempt and cycle IDs, alarm/entity/occurrence identity, scheduled instant, IANA timezone, human-readable text, opaque recipient snapshot and creation timestamp. Request/response limits MUST be 256 KiB/64 KiB. Default command/webhook timeouts MUST be 30/15 seconds.

#### Scenario: Command exits successfully without protocol output

- **WHEN** a configured command exits with code zero but emits no stdout JSON
- **THEN** the attempt is recorded as a permanent sink protocol failure
- **AND** the delivery is not marked accepted

#### Scenario: Webhook returns HTTP 2xx with malformed body

- **WHEN** a webhook returns a successful HTTP status but the body is not a valid sink v1 response
- **THEN** the attempt is recorded as a permanent sink protocol failure
- **AND** the delivery is not marked accepted

### Requirement: Apply busy policy during delivery planning

A due alarm with `skip` policy MUST be recorded as skipped with timestamp and reason. A due alarm with `defer_until_free` MUST be scheduled at the end of the entire continuous busy interval, where overlapping and touching intervals are merged. The next tick MUST re-evaluate the interval and extend the deferred time if a new or extended busy interval touches it. The alarm's own source item MUST be excluded from this calculation.

#### Scenario: Defer across touching busy intervals

- **WHEN** a due reminder is inside one busy interval and another interval begins exactly at the first interval's end
- **THEN** the reminder is deferred until the end of the merged continuous interval
- **AND** no sink request is dispatched before that instant

#### Scenario: Skip while busy

- **WHEN** a due reminder uses `skip` policy and overlaps a busy interval
- **THEN** the delivery history reports `status: skipped`, `skipped_at` and reason `busy_policy`
