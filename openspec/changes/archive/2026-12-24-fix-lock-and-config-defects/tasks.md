# Tasks: fix lock and configuration defects

Test-first order; each commit shipped its regression tests together with the fix.

## D1 — reads ungated (commit d953779)

- [x] Write failing tests: read-only operation on a foreign-locked task succeeds; list/search (active, archived, all) return locked tasks with fields and IDs; version/history/dependency/review/external-ref list reads succeed; a credential on a read cannot cause stale_lock/lock_expired; dependency.list reports real states plus `locked: true`.
- [x] Remove lock gating from all read paths; keep write enforcement untouched.
- [x] Run `cargo test`.

## D4 — deterministic owner identity and self-held credential message (commit 1591472)

- [x] Write failing tests: CLI and JSON API derive the same owner ID for one OS user + project root; a self-held lock without a credential fails with `task_locked` and a message naming TODOING_LOCK_TOKEN and the top-level lock_token field; a foreign client still gets "Task is locked by another client".
- [x] Implement `owner_id_for_root` (domain-separated SHA-256 of OS user + canonical root, `session-<32 hex>`) and wire it into the CLI and API entry points; add the LockCredentialRequired refusal message.
- [x] Run `cargo test`.

## D2 — lock credential channels for `todoing api` (commit 34f6ff6)

- [x] Write failing tests: envelope `lock_token` drives writes through `todoing --json api`; `TODOING_LOCK_TOKEN` works when the envelope field is absent; the envelope field wins over the environment; the UI server ignores the environment; acquire/recover/store.init/store.migrate ignore the environment fallback; `lock_token` inside `args` is rejected with the explanatory message; the full lock cycle runs through `todoing --json api` alone.
- [x] Implement envelope-or-environment credential resolution in the stdin transport only (`execute_with_lock_fallback`), keep the no-fallback entry point for the UI server, and specialize the args-rejection message.
- [x] Run `cargo test`.

## D3 — config-derived status help and errors (commit d19ebda)

- [x] Write failing tests against a config whose IDs differ from built-ins: `status --help` lists the enabled configured IDs; the hardcoded list remains only for legacy/unreadable configs; `add` without `-s` uses the first enabled configured status; unknown/disabled target → `invalid_status` (exit 2) listing enabled IDs and allowed transitions; transition violation → `invalid_status_transition` (exit 4) listing allowed targets or `none`.
- [x] Implement help derivation and message/error-code routing.
- [x] Run `cargo test`.

## Verification

- [x] `cargo test` — full suite green at HEAD d19ebda.
- [x] Manual reproduction of the four "before" outputs from `temp/repro-defects/before.md` now shows the fixed behavior (read succeeds while locked; credential via envelope/env accepted by `todoing api`; config-derived help and error codes; self-held missing credential named).
- [x] Reviewer: re-run the reproduction commands on Windows (release 2.0.3, 2026-12-24): `temp/repro-defects/smoke-release.sh` shows the fixed behaviour for D1-D4 (read `ok: true` under a foreign lock, credential accepted from the envelope, config-derived help and error codes, self-held missing credential named). Linux was not re-run: WSL has no registry access on this machine, so the Linux half is deferred to CI, which runs the platform-independent suite.
