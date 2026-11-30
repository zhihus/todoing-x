# External sink protocol

Todoing owns alarm scheduling, retry identity and delivery history. Message transports remain external. A configured command or webhook implements the versioned **`todoing.sink.v1`** contract.

## Request

Every delivery request is one JSON object with the following fields:

| Field | Meaning |
|---|---|
| `schema` | Exact protocol identifier: `todoing.sink.v1` |
| `project_id` | Local Todoing project identity |
| `delivery_id` | Stable logical delivery identity |
| `idempotency_key` | Stable key reused for every retry of the logical delivery |
| `attempt_number` | Attempt number in the current delivery cycle |
| `cycle_id` | Stable identity of the automatic or manual retry cycle |
| `kind` | `reminder`, `recovery_summary` or `fallback_notice` |
| `parent_delivery_id` | Primary delivery ID for a fallback notice; otherwise null |
| `failure_code` | Primary terminal failure code for a fallback notice; otherwise null |
| `alarm_id` | Alarm configuration identity |
| `entity_id` | Task, event, occurrence or recovery-batch identity |
| `occurrence_id` | Recurrence occurrence identity when applicable; otherwise null |
| `scheduled_at` | Original scheduled instant in RFC 3339 |
| `timezone_id` | IANA timezone used for local interpretation |
| `text` | Human-readable source text or recovery-summary text |
| `recipient_key` | Opaque recipient identity |
| `recipient_snapshot` | Immutable opaque routing snapshot |
| `created_at` | Delivery record creation timestamp |
| `payload` | Optional structured aggregate, used by recovery summaries |

The recipient snapshot is routing data, not a credential store. Sink secrets are provided only through configured environment/secret references.

## Response

The executable's **stdout** and every successful webhook HTTP response body MUST contain exactly one valid JSON response object. Empty stdout, malformed JSON, unknown fields, a missing schema, or an incompatible response MUST NOT be interpreted as success.

Accepted response:

```json
{
  "schema": "todoing.sink.v1",
  "accepted": true,
  "classification": "success"
}
```

Rejected response:

```json
{
  "schema": "todoing.sink.v1",
  "accepted": false,
  "classification": "transient",
  "error_code": "provider_unavailable",
  "message": "The provider is temporarily unavailable"
}
```

For a rejected response, `classification` MUST be `transient` or `permanent`; `error_code` and `message` MUST be non-empty. Diagnostics MUST be safe to persist: do not include tokens, credentials, private routing values or full request bodies.

The adapter MUST persistently deduplicate successful deliveries by `idempotency_key`. A timeout or lost response can cause the same logical request to be retried. Exactly-once user-visible delivery therefore depends on the external adapter's durable deduplication.

## Executable adapter

- Executable path MUST be absolute and present in the configured allowlist.
- Arguments are passed as a fixed argument array. Todoing does not invoke a shell.
- The process receives the JSON request on stdin. Stdout is protocol-only; stderr is diagnostic.
- The inherited environment is cleared. Only explicitly configured secret/environment references and required platform variables are passed.
- Default timeout: **30 seconds**.
- Maximum request: **256 KiB**. Maximum response: **64 KiB**.
- Empty stdout is a protocol failure, not an implicit success.

## Webhook adapter

- URL MUST use HTTPS and its hostname MUST exactly match the configured host allowlist.
- DNS is resolved and every resolved destination is checked. Loopback, private, link-local, multicast, reserved and otherwise non-public IP destinations are rejected, including after DNS changes and on every request.
- TLS certificate validation is required. Redirects are disabled by default.
- Default timeout: **15 seconds**.
- Maximum request: **256 KiB**. Maximum response: **64 KiB**.
- A 2xx status is not sufficient: its body MUST pass the same `todoing.sink.v1` response validation.

## Failure classification and retries

Transient failures include network/connection/TLS failures, timeouts, HTTP 408/429 and HTTP 5xx. Other HTTP 4xx, invalid configuration and invalid recipients are permanent unless an adapter returns an explicit classification.

The default retry schedule is 1, 5, 15 and 30 minutes, then 1, 2, 4, 8 and 16 hours. The initial attempt counts toward the maximum of 10 attempts per cycle. A manual retry creates a new audited cycle but retains the logical delivery ID and outbound idempotency key.

An unknown sink ID, malformed response or protocol-version mismatch is a permanent protocol/configuration failure. A failed fallback remains terminal and MUST NOT spawn another fallback.
