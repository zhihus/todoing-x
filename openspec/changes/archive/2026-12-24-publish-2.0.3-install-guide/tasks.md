# Tasks: publish 2.0.3 and document the consumer install step

Test-first order is applied where automated checks exist; the version bump itself is verified by grep and by the existing suite staying green.

## Version bump

- [x] Define the verification check first: `grep -rn "2\.0\.2" Cargo.toml Cargo.lock ui/package.json ui/package-lock.json` must show no hit for the `todoing` package, and `grep -rn "2\.0\.3" ...` must show every bumped site.
- [x] Bump `Cargo.toml` `[package] version` to `2.0.3`.
- [x] Bump the `[[package]] name = "todoing"` block in `Cargo.lock` to `2.0.3` (hand-edited; no dependency changes).
- [x] Bump `ui/package.json` `"version"` to `2.0.3`.
- [x] Bump both top-of-file occurrences in `ui/package-lock.json` (root `"version"` and `packages."".version`) to `2.0.3`.
- [x] Run the grep checks from the first task; confirm no `todoing`-owned `2.0.2` remains.

## Documentation (separate slice, same change)

- [x] Add a copy-pasteable install + smoke-check section to `docs/integrations/consumer-contract.md` (section 0: Linux and Windows/Git Bash install blocks, rollback, smoke check).
- [x] Add a pointer to that section in `README.md`.

## Release

- [x] The release build (`cargo build --release`) and installing the binary over `~/.local/bin/todoing.exe` are performed by the release owner, not by tests. Smoke-check the installed binary with `todoing --version` (expected: `2.0.3`) and one create/read cycle. Installed 2026-12-24 (5 866 496 bytes); previous binary kept as `~/.local/bin/todoing.exe.bak-20261224-135916`.

## Verification

- [x] Grep checks above executed; results recorded in the change report.
- [x] No behaviour, dependency, or data-format changes: diff touches only version strings.