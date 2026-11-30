## 1. Tests first

- [ ] Inspect existing security/ACL implementation and tests; document the actual trust boundary before selecting an identity mechanism.
- [ ] Add tests proving trusted CLI origin cannot be forged through request fields, environment variables, or CLI arguments.
- [ ] Add tests distinguishing CLI origin from caller role (Agent versus human/operator).
- [ ] Add tests proving unknown/unverifiable CLI roles fail closed for Agent-capable mutations.
- [ ] Add tests proving a CLI caller cannot claim GUI origin or human role to evade Agent enforcement.
- [ ] Add tests for default capacity 1, positive store-wide overrides shared across multiple agents, and invalid values.
- [ ] Add capacity-query API contract tests: empty/occupied stores, accurate remaining capacity, no reservation side effect, and secret redaction.
- [ ] Add Agent admission tests for available/exhausted capacity and structured `capacity_exceeded` details.
- [ ] Add multi-process race tests proving exactly one winner for the final slot.
- [ ] Add idempotent retry tests when an admission commits but its response is lost.
- [ ] Add tests distinguishing capacity exhaustion from SQLite busy/timeout and proving bounded retry behavior.
- [ ] Add consistent-snapshot tests for capacity limit, occupancy, free slots, and active execution details.
- [ ] Add tests proving every CLI/API execution-start path requires an execution reservation and no alternate status/API/CLI route bypasses admission.
- [ ] Add tests proving ordinary task administration and metadata edits do not consume execution capacity.
- [ ] Add tests proving generic task edit locks do not consume execution capacity.
- [ ] Add lease expiry, recovery grace, fencing, stale-owner, release, heartbeat, and crash/restart accounting tests.
- [ ] Add API v1 schema, stable error-code, CLI output, and backward-compatibility tests.
- [ ] Add SQLite migration and rollback tests preserving existing data and lock generations.
- [ ] Add Linux and Windows security/ACL and multi-process integration tests.
- [ ] Record GUI-origin integration as deferred; do not mark GUI authentication, GUI session, or GUI capacity-exemption tests as implemented in this phase.

## 2. Implementation

- [ ] Resolve the open decisions in `design.md` before selecting public config/API names or recovery semantics.
- [ ] Implement a trusted client-origin foundation with distinct CLI and reserved GUI origin values; do not trust request-supplied origin/role fields.
- [ ] Fully implement trusted CLI-origin classification using a verified local trust boundary; keep authorization roles separate from capacity policy.
- [ ] Keep GUI authentication/session issuance and GUI request integration explicitly out of scope; document the follow-up integration contract.
- [ ] Add the per-store capacity setting with effective default 1 and validation.
- [ ] Add the generic read-only capacity query to API v1 (or the explicitly approved API version).
- [ ] Implement an explicit atomic CLI execution-admission operation with a durable reservation distinct from generic task edit locks; coordinate a task lock in the same transaction only if execution requires it.
- [ ] Require a valid execution reservation for every CLI/API path that starts or resumes execution; keep ordinary task administration under existing authorization and lock rules.
- [ ] Add the stable `capacity_exceeded` response and update all API/CLI contracts.
- [ ] Add additive SQLite/config migration only if required by the selected representation; preserve all existing data and lock/fencing state.
- [ ] Update user and consumer documentation without introducing Manifest-specific behavior into Todoing.

## 3. Verification and completion

- [ ] Run OpenSpec validation.
- [ ] Run formatting, Clippy, and the complete Rust test suite.
- [ ] Run Linux and Windows CI, including multi-process capacity races and lock recovery.
- [ ] Verify trusted CLI origin and caller role cannot be spoofed, including when GUI and CLI share an OS account.
- [ ] Verify capacity query is store-scoped, informational, and does not reserve capacity.
- [ ] Verify direct JSON API and CLI calls cannot bypass CLI Agent admission.
- [ ] Verify default 1 and explicit store-wide override shared by all agents.
- [ ] Verify old stores without the setting use default 1 without data loss.
- [ ] Verify GUI integration remains explicitly deferred and is not represented as delivered.
- [ ] Synchronize main capability specs only after implementation and verification are complete.
- [ ] Archive this change only after all implementation and verification tasks are complete.

## 4. Deferred follow-up: GUI integration

- [ ] Design and implement trusted GUI-origin authentication/session propagation, distinct from CLI even under the same OS account.
- [ ] Connect GUI requests to the trusted origin model.
- [ ] Ensure authenticated human GUI operations remain unrestricted by Agent capacity and do not consume Agent slots.
- [ ] Preserve existing task-lock ownership and read/write isolation for GUI operations.
- [ ] Add GUI security, impersonation, and multi-task human-work integration tests.
