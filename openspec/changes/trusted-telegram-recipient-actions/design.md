# Design: trusted Telegram recipient actions

## Trust boundaries

1. The Telegram adapter validates callback queries using Telegram's authenticated update and extracts the sender's immutable Telegram user ID.
2. The user creates a short-lived, single-use link code locally through Todoing. The code is high entropy, expires, is stored only as a hash and is displayed once.
3. The user sends that code to the Telegram bot. The adapter submits the code and authenticated Telegram user ID to the local Todoing integration interface.
4. Todoing atomically consumes the code and binds the Telegram provider identity to the intended project recipient. A code cannot be reused or rebound.
5. Reminder messages carry a delivery-scoped, unguessable action capability. The adapter returns that capability with the authenticated Telegram sender ID when a button is pressed.
6. Todoing verifies that the capability belongs to the delivery and is bound to the same linked recipient before accepting the action. Raw user IDs and actor labels never authorize an action.

## Local integration boundary

The existing API contract forbids a network service. The initial implementation MUST therefore use a local adapter process and a local authenticated execution boundary; it MUST NOT expose a TCP listener or accept unauthenticated remote requests. The adapter's OS identity and access to its local credential material are part of the trust boundary. If this cannot be enforced with the current CLI/API process model, implementation MUST stop and request a separate security design rather than silently trusting request fields.

## Linking lifecycle

pending -> consumed or pending -> expired. Codes are single-use, time-limited and invalidated on successful linking. A provider identity is unique within a project. Re-linking requires an explicit unlink/recovery flow; it cannot silently move an identity between Todoing recipients.

## Action semantics

- acknowledge: records that the recipient saw the reminder; does not complete the task.
- complete: records completion of the reminder's underlying task/action only through an explicit supported domain transition; it must not infer task completion for event-only reminders.
- snooze: creates a one-off child delivery linked to the source occurrence; it does not modify the original alarm or recurrence.
- skip: records an explicit recipient decision to skip this reminder; it is distinct from scheduler busy-policy skip.

Every accepted action is append-only, attributed to the linked provider identity, and committed atomically with the delivery state change and API idempotency result. Repeated callbacks with the same request identity replay the original result.

## Open questions for implementation

- The current API derives its audit actor from OS identity and explicitly treats request actor_id as untrusted. Do not overload actor_id with Telegram identity. Store the verified provider identity as a separate immutable action attribution field.
- Confirm whether complete for task reminders should call the existing task completion transition or only complete the reminder action. Event-only reminders cannot complete a task.
