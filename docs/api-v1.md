# JSON API v1

The JSON API accepts one request object per invocation.

## Request envelope

- `api_version`: required, exactly `1`.
- `project_id`, `actor_id`, `operation`, `args`: required.
- `request_id`: required for every mutating operation except `store.init` and `store.migrate`; MUST be UUIDv4 or UUIDv7. Optional for read-only operations.
- `lock_token`: optional; required for owner-scoped task writes when a lock is held.
- `method`: not part of the envelope; a request carrying `method` instead of `operation` is rejected as `invalid_request` (exit 2) with a hint naming `operation`.

The complete operation registry and envelope constraints are defined in [api-v1.schema.json](../schemas/api-v1.schema.json). Response envelopes are defined in [api-v1-response.schema.json](../schemas/api-v1-response.schema.json). Operation-specific argument objects are strict: unknown properties are rejected by the Rust request types.

## Request idempotency

For initialized stores, mutating requests require UUIDv4/UUIDv7 `request_id`. Current implementation scopes the ledger by `project_id + actor_id + request_id`; operation and OS-authenticated actor scoping remain implementation gaps tracked in the active OpenSpec change. Read-only operations are not cached; their `request_id` remains a correlation identifier.

- The first accepted request records a durable processing claim before executing.
- A completed request with the same canonical payload replays its stored successful response.
- Reusing the key with a different payload returns `idempotency_key_reused`.
- A duplicate while the original request is processing returns retryable `request_in_progress`.
- A request that returns an error keeps its processing claim. A corrected or deliberately retried operation must use a new request ID after the caller has checked whether the original attempt produced side effects.

The processing claim is deliberately fail-closed. The claim, domain mutation and cached response are currently persisted in separate transactions; this is a known conformance gap, not an atomicity guarantee. If the operation returns an error, or the process terminates after the claim is committed but before a final response is stored, the same request ID remains blocked with `request_in_progress`; the system will not blindly repeat a possibly completed mutation. This state requires operator investigation. The original error is returned to the first caller but is not cached for replay.

`store.init` and `store.migrate` are bootstrap operations and are not recorded in the request ledger: `store.init` creates the ledger, while `store.migrate` can run before an initialized store exists. Both rely on their own atomic initialization/migration and backup protections.

## Capability discovery

Call `api.capabilities` with an empty `args` object to retrieve the supported operation registry, current schema version and feature flags. Clients should use this response rather than infer support from the installed binary version.

## Delivery operations

### `delivery.history.list`

Arguments:

- `delivery_id`: required.
- `before_started_at`: optional RFC3339 cursor.
- `limit`: optional, default 100, maximum 500.

Returns current delivery state and attempt history. The response includes outcome, error code and timestamps, but deliberately omits free-form diagnostics.

### `delivery.retry`

Arguments:

- `delivery_id`: required.

Only `failed` and `dead_letter` deliveries can be retried. The operation atomically:
- moves the existing delivery back to `pending`;
- starts a new cycle with a new cycle ID while preserving the logical delivery's outbound idempotency key;
- resets the current-cycle attempt counter;
- preserves all prior attempt records;
- cancels a still-pending fallback notice for the same failed parent.

A retry of a delivery that is already pending, sending, delivered or cancelled is rejected with `delivery_not_retryable`.

## Structured clarification

Current implementation returns some clarifications as `data.status = "needs_input"`. This legacy shape is not the target contract: the active OpenSpec requirement specifies a top-level `status: "needs_input"` response with explicit option IDs/labels, context and `mutation_applied: false`. Until implemented, clients must treat the nested form as transitional.
