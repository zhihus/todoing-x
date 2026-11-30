## 1. Tests first

- [ ] Add configuration tests for absent setting (default 1), positive overrides, and invalid values.
- [ ] Add trusted-actor tests proving Agent vs human role cannot be spoofed through JSON fields; fail closed for unknown roles.
- [ ] Add capacity-query API contract tests, including empty and occupied stores, no reservation side effect, and secret redaction.
- [ ] Add agent admission tests for available and exhausted capacity, including explicit `capacity_exceeded` details.
- [ ] Add multi-process race tests proving exactly one winner for the final slot.
- [ ] Add tests proving every Agent task mutation path requires a valid execution lock/reservation, including when the task is otherwise unlocked.
- [ ] Add tests proving human UI operations do not consume or get blocked by agent capacity while existing lock ownership remains enforced.
- [ ] Add lease expiry, recovery grace, fencing, stale-owner, release, heartbeat, and crash/restart capacity-accounting tests.
- [ ] Add API v1 request/response schema, stable error-code, CLI, and backward-compatibility tests.
- [ ] Add SQLite migration and rollback tests preserving existing data and lock generations.
- [ ] Add Linux and Windows security/ACL and multi-process integration tests.

## 2. Implementation

- [ ] Resolve the open decisions in `design.md` before selecting public config/API names or recovery semantics.
- [ ] Implement trusted caller-role propagation using the approved OS trust boundary; do not trust request-supplied role fields.
- [ ] Add the per-store capacity setting with effective default 1 and validation.
- [ ] Add the generic read-only capacity query to API v1 (or the explicitly approved API version).
- [ ] Implement atomic Agent admission integrated with task-lock acquisition.
- [ ] Require valid admitted execution ownership for all Agent task mutations across API and CLI.
- [ ] Add the stable `capacity_exceeded` response and update all API/CLI contracts.
- [ ] Add additive SQLite/config migration only if required by the selected representation; preserve all existing data and lock/fencing state.
- [ ] Update user and consumer documentation without introducing Manifest-specific behavior into Todoing.

## 3. Verification and completion

- [ ] Run OpenSpec validation.
- [ ] Run formatting, Clippy, and the complete Rust test suite.
- [ ] Run Linux and Windows CI, including multi-process capacity races and lock recovery.
- [ ] Verify the API capacity query is store-scoped and does not reserve capacity.
- [ ] Verify direct JSON API and CLI calls cannot bypass Agent admission.
- [ ] Verify human operations remain exempt.
- [ ] Verify old stores without the setting use default 1 without data loss.
- [ ] Synchronize main capability specs only after implementation and verification are complete.
- [ ] Archive this change only after all implementation and verification tasks are complete.
