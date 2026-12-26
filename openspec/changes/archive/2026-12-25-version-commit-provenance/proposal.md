# Version output with build commit provenance and release tags

## Why

Registry task #7 (tz-rezultat-hz) records that binary provenance is not provable:

1. `todoing --version` prints the bare semver (`todoing 2.2.0`) with no build commit, so an
   installed binary cannot be tied to a repository commit. The implementation contract for
   consumer builds requires a provable commit (`653788a` or a descendant).
2. `todoing version --json` returns only `{"version": ...}`, so scripts that pin a build have
   no machine-readable commit.
3. Only one release tag exists (`v1.1.0`); the 2.x version bumps (`a04d27f` 2.0.4, `613e563`
   2.0.3, `1e18150` 2.1.0, `a09865e` 2.2.0) carry no tags, so releases are not addressable.

The `task.commit.finalize` behavior itself was triaged on 2026-12-24 and works
(`src/api.rs`, `src/storage/`); this change covers only build provenance and release tags.

## What Changes

- Add a `build.rs` that captures `git rev-parse --short HEAD` at build time and exposes it as
  `TODOING_BUILD_COMMIT`. When git metadata is unavailable (packaged or source-only builds) the
  build still succeeds and the commit is simply unknown.
- `todoing --version` prints `todoing <semver> (<short-sha>)` when the build commit is known and
  `todoing <semver>` when it is unknown (no empty parentheses).
- `todoing version` (subcommand) keeps printing exactly the bare semver on stdout, unchanged.
  `C:\WorkProjects\Manifest\scripts\resolve-todoing.sh` parses that stdout with a dotted-numeric
  comparison, so any other output would break external consumers. A regression test pins this.
- `todoing version --json` gains a `commit` field next to `version` (null when unknown). The
  existing API v1 envelope shape is unchanged; the field is additive.
- Create annotated local tags `v2.0.3`, `v2.1.0` at their version-bump commits and `v2.2.0` at
  the final commit of this change. No pushes.
- Document the provenance behavior and the tag set in `README.md`.

## Out of scope

- Dirty-tree markers in the version string (short hash only; a dirty build is still identifiable
  by its commit, and the marker would complicate the compatibility contract).
- Any change to task data, the `commit` command, `task.commit.finalize`, the schema, or the API
  envelope structure.
- Pushing tags or publishing to a registry (prohibited for this work).
- `todoing --json --version`: clap's built-in `--version` flag prints plain text; it is left as
  plain text (the JSON channel is `todoing version --json`).

## Decisions

- Accepted: plain `todoing version` stdout stays the bare semver (hard compatibility rule).
- Accepted: unknown commit degrades to omission in `--version` and `null` in JSON, never an
  error or panic.
- Final (acceptance, 2026-12-25): every version-bump commit is tagged. The original set
  (`v2.0.3`, `v2.1.0`, `v2.2.0`) was extended with `v1.2.0`, `v1.3.0`, `v2.0.0`, `v2.0.1`,
  `v2.0.2`, and `v2.0.4`, because the task body names the missing `v1.3.0` tag and the Why
  section lists the 2.0.4 bump among the untagged releases.