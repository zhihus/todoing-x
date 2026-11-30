## 1. Tests first

- [ ] Add internal request-origin context and tests proving request fields cannot override it.
- [ ] Test CLI/API entry-point classification and current UI untrusted_local classification.
- [ ] Test that current UI task administration remains available and consumes no capacity.
- [ ] Test that unknown/untrusted local callers cannot start execution.
- [ ] Test store-wide default capacity 1, positive override, and invalid values.
- [ ] Test store.execution-config.set serialization against concurrent admission and detection of external edits.
- [ ] Test capacity query: empty/occupied stores, accurate remaining count, one consistent snapshot, no side effects, and secret redaction.
- [ ] Test explicit execution admission and atomic task-lock/reservation creation.
- [ ] Add multi-process final-slot race tests: exactly one winner.
- [ ] Test ordinary status changes, task metadata operations, and generic task locks do not consume capacity.
- [ ] Test idempotent retry after a committed admission response is lost.
- [ ] Test conflicting execution IDs, task IDs, and secrets; verify the client-generated secret also authenticates the execution-purpose task lock after a lost response.
- [ ] Test heartbeat, release, expiry, recovery, abort, fencing, stale-owner rejection, and crash/restart accounting.
- [ ] Test generic lock heartbeat/release/recovery cannot manage execution-purpose locks.
- [ ] Test operator recovery and abort require internal interactive-confirmation context that cannot be supplied in JSON.
- [ ] Test all execution-start paths reject execution without a reservation.
- [ ] Test SQLite busy/timeout separately from capacity exhaustion and bounded retry behavior.
- [ ] Test API v1 schemas, stable errors, existing-client compatibility, and CLI output.
- [ ] Test additive SQLite migration and rollback preserving existing data and lock generations.
- [ ] Add Linux and Windows multi-process integration tests.
- [ ] Record GUI authentication and GUI execution integration as deferred; do not mark them implemented.

## 2. Implementation

- [ ] Add typed, non-serializable request-origin context; assign cli at CLI/API ingress and untrusted_local at current UI ingress.
- [ ] Keep origin out of the JSON request envelope and reject any attempt to use caller fields as origin proof.
- [ ] Add [execution].max_concurrent with effective default 1 and strict positive-integer validation.
- [ ] Add store.execution-config.set, with atomic config-file publication under the same SQLite write boundary as admission.
- [ ] Add durable execution reservation storage and additive migration; do not count generic task locks.
- [ ] Add agent.capacity.get.
- [ ] Add agent.execution.acquire with client-generated execution ID/secret, idempotency, atomic lock/reservation creation, and history.
- [ ] Add execution heartbeat, release, recover, and operator-confirmed abort lifecycle operations.
- [ ] Add explicit edit/execution lock purpose; prevent generic lock heartbeat, release, and recovery from managing execution-purpose locks.
- [ ] Prevent all alternate execution paths from bypassing execution lifecycle rules.
- [ ] Add stable capacity_exceeded, execution_conflict, and execution_secret_invalid errors; distinguish store-busy.
- [ ] Update API v1 schemas, operation documentation, CLI mapping, and consumer documentation.
- [ ] Preserve current GUI task administration without introducing a GUI execution exemption.

## 3. Verification and completion

- [ ] Run OpenSpec validation.
- [ ] Run formatting, Clippy, and the complete Rust test suite.
- [ ] Run Linux and Windows CI, including multi-process capacity races and recovery.
- [ ] Verify admission is atomic and store-wide across CLI processes and OS accounts.
- [ ] Verify ordinary task administration, status changes, and generic locks never consume capacity.
- [ ] Verify idempotency, lease/fencing lifecycle, migration safety, and configuration update serialization.
- [ ] Verify all API v1 schemas and existing operations remain compatible.
- [ ] Verify the current UI remains unrestricted for ordinary task work but cannot start execution.
- [ ] Keep GUI authentication and GUI execution integration explicitly deferred.
- [ ] Synchronize main capability specs only after implementation and verification are complete.
- [ ] Archive this change only after implementation and verification are complete.
