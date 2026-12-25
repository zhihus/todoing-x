# CLI-first guidance: recommend the CLI for simple operations, reserve the JSON API

## Why

Consumer feedback: for simple task operations (`add`, `ls`, `see`, `body`, `append`,
`status`, `label`, `commit`, `complete`, `archive`, `restore`, `cancel`, `reopen`,
`depends`, `history`, `version`, `lock`) the plain CLI — with `--json` for machine
output and `--actor` for attribution — is more convenient than building a JSON API
v1 envelope per request.

Current state (verified against the built binary, `todoing --help` and
`todoing api --describe`):

- The CLI exposes every command listed above, plus `init`, `migrate`, `config`,
  `verify`, `snapshot*`, `group`, and `api`.
- JSON API v1 exposes 47 operations. Eight have no CLI command at all:
  `task.external-ref.add/list/remove`, `task.review.add/list`,
  `task.commit.finalize`, `task.version.approve`, and `task.version.compare`.
- The lock lifecycle is available on both surfaces: the CLI provides
  `lock acquire/heartbeat/release/recover` (owner credential via
  `TODOING_LOCK_TOKEN`), and the API envelope provides the top-level `lock_token`
  field. External orchestrator code that manages lock credentials programmatically
  uses the API transport.

The gap: the documentation describes both surfaces (README.md, SKILL.md,
docs/integrations/consumer-contract.md, docs/api/v1/operations.md) but never
recommends one for a given class of operation. Readers must infer that simple
operations are better served by the CLI and that the JSON API is mainly for the
operations without a CLI equivalent and for orchestrator-level lock handling.

## What Changes

Documentation only:

- `README.md` (JSON API section): recommend the CLI as the default for simple
  operations (`--json`/`--actor` for machine output), list the operations that
  exist only in the JSON API, and reserve direct `todoing api` use for those plus
  programmatic lock heartbeat/fencing/recovery.
- `.agents/skills/todoing/SKILL.md` (JSON interface section and agent operating
  rules): the same recommendation in the skill's voice, without contradicting the
  existing "Use the CLI or JSON API" rule.
- `docs/integrations/consumer-contract.md` (section 3, JSON API v1): the same
  recommendation for consumers, consistent with the existing structure.
- `docs/api/v1/operations.md`: corrected one stale sentence under
  `task.version.approve` that claimed a human CLI command with interactive
  confirmation; no CLI command exposes that operation. The normative contract
  itself is unchanged; interface guidance belongs in README.md per PRODUCT.md §8.

## Out of scope

- Any change to runtime behavior, CLI commands, flags, or the JSON wire contract.
- Error codes, exit codes, and operation semantics.
- Restructuring `docs/api/v1/operations.md`; beyond the one stale-sentence
  correction above, its content is unchanged.
- Main specs under `openspec/specs/` (archive step syncs them; none needs syncing
  here — see Decisions).

## Decisions

- Accepted: no delta spec. The main specs (`task-cli`, `task-json-api`) state
  observable runtime requirements (commands exist, envelopes are versioned, locks
  gate writes). Documentation recommendation is not runtime behavior: no command,
  flag, response field, or error code changes, so there is no new observable
  requirement to express in MUST language. The doc edits must stay consistent with
  the existing specs, and they do: every command named exists, and the
  no-CLI-equivalent list was verified against `todoing api --describe`.
- Accepted: the recommendation names only operations verified to lack a CLI
  command. Lock heartbeat/release/recovery are NOT listed as "no CLI equivalent"
  because `todoing lock heartbeat/release/recover` exist; the JSON API is framed
  as the transport for orchestrator-managed lock credentials (envelope
  `lock_token`) instead.
- Preliminary: no `design.md`; the change is documentation with no storage,
  migration, or platform-specific behavior.
- Open questions: none.