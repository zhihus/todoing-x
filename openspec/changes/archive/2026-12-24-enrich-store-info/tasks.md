# Tasks: enrich store.info

Test-first order; tests were written and observed failing before the implementation.

- [x] Write failing tests: on a store with a non-default config (custom status ids, custom policy/locking), `store.info` returns `todoing_version == env!("CARGO_PKG_VERSION")` and a `config` object matching the config file exactly (concrete statuses/transitions/policy/locking values); `config` in `store.info` equals the `todoing config --json` `data` object as a JSON value.
- [x] Implement: `store.info` adds `todoing_version` and `config`, serializing the existing `ProjectConfig` instead of hand-building JSON.
- [x] Update `docs/api/v1/operations.md` §2 (the `store.info` row plus a short paragraph).
- [x] Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --release`; all green.
- [x] `openspec validate enrich-store-info` passes.

## Release

- [x] Version bumped to 2.0.4 for this change — the first bump since the installed 2.0.3. The local binary is rebuilt and installed over `~/.local/bin/todoing.exe` on the second bump of the pair, per the cadence recorded in `release/RELEASE.md`.