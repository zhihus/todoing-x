# Publish 2.0.3 and document the consumer install step

## Why

The 2.0.2 build shipped with the lock/read-only and configuration-driven status defects fixed in `fix-lock-and-config-defects` still on disk for consumers, and there is no copy-pasteable way for a consumer to install the corrected binary or verify it works. Without a distinct version number, a consumer cannot tell whether their `todoing.exe` has the fixed behaviour, and `docs/integrations/consumer-contract.md` does not tell them where to get the binary or how to smoke-check an installation.

## What Changes

- Crate version bumped 2.0.2 -> 2.0.3 in `Cargo.toml`, `Cargo.lock`, `ui/package.json`, and `ui/package-lock.json`, so the release binary with the fixed lock/status behaviour is distinguishable from the broken 2.0.2 build. The release build is installed over `~/.local/bin/todoing.exe` on 2026-12-24 by the release owner (see `tasks.md`).
- Consumer install documentation: `docs/integrations/consumer-contract.md` gains a copy-pasteable install + smoke-check section, and `README.md` gains a pointer to it.
- Pure version bump plus documentation: no behaviour change, no dependency changes, no data-format or wire-format changes.

## Out of scope

- Any code or behavioural change; the fixes themselves belong to `fix-lock-and-config-defects` and are already implemented and tested.
- Dependency updates of any kind.
- Changes to `docs/` or `README.md` beyond the install-guide additions described above.
- Publishing to any external registry; distribution stays local-file based.

## Impact

- Affected specs: none — this change introduces no new or modified observable behaviour, so no `specs/` delta is required.
- Backward compatible by construction: same binary behaviour as the fixed 2.0.2-era code, only the version string differs.