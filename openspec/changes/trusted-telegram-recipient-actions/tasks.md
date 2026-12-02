## 1. Contract and threat model

- [ ] Implement a project-scoped adapter credential: generate locally, persist only its hash, validate in constant time, revoke/rotate, and never expose it in logs or command-line arguments.
- [ ] Define recipient identity, link-code expiry, unlink/recovery and provider uniqueness.
- [ ] Define action-capability generation, storage, rotation and revocation.
- [ ] Resolve complete semantics for task reminders versus event-only reminders.

## 2. Storage and migrations

- [ ] Add schema migration for pending link challenges and provider identity bindings.
- [ ] Add append-only delivery action history with update/delete prevention.
- [ ] Store only hashes of link codes and action capabilities.
- [ ] Add indexes, integrity checks and migration tests preserving existing delivery history.

## 3. API and local integration

- [ ] Add local operations to create/exchange link codes and unlink a provider identity.
- [ ] Add authenticated delivery-action operation with capability and linked-identity validation.
- [ ] Add acknowledge, complete, snooze and user skip semantics.
- [ ] Add operation request/response schemas, capability discovery and documentation.
- [ ] Ensure every mutation uses the existing atomic idempotency transaction contract.

## 4. Verification

- [ ] Test expiry, single-use, replay, brute-force resistance and identity uniqueness.
- [ ] Test forged identity, wrong delivery capability, wrong project and revoked binding.
- [ ] Test immutable action history and atomic rollback on injected failures.
- [ ] Test snooze does not alter recurrence and user skip differs from busy-policy skip.
- [ ] Run formatting, OpenSpec validation, Clippy, full Rust tests and Windows/Linux CI.
