# Design: agent-first status contract

## Design constraints

- Todoing stays a local-first Rust CLI with no external concepts in the core.
- Existing API v1 clients keep working: every JSON change is additive; no operation name is removed;
  `api_version` stays 1.
- No schema change and no data migration: existing stores open as-is, and rows that already
  contradict the new invariants stay readable (D8).
- The SQLite status pipeline is the subject; the legacy Markdown backend is untouched apart from
  its existing cancellation-reason behavior, which this change does not alter.
- Windows and Unix behavior stay covered by the existing CI matrix.

## D1. One base operation, three documented synonyms

`todoing status <ID> <STATUS_ID> [--reason]` and the API operation `task.status.set` are the only
status-write implementation. `complete`, `cancel`, and `reopen` — CLI subcommands and the API
operations `task.complete`, `task.cancel`, `task.reopen` — are synonyms that resolve a target status
and then execute the same code path. They are not separate implementations, and their help text,
API docs, and specs must call them synonyms and name the concrete resolution:

| Synonym | Resolves to |
|---|---|
| `complete` | first **enabled** status whose outcome is `completed` (declaration order) |
| `cancel` | first **enabled** status whose outcome is `cancelled` (declaration order) |
| `reopen` | first **enabled** status without an outcome (declaration order) |

`reopen` also accepts an explicit target (CLI `--status`, API `target_status_id`): the named status
must exist, be enabled, and carry no outcome; when it is omitted, the resolution above applies. An
explicit target is never silently ignored — that would report success for a different intent (D7).

Resolution happens per invocation from the current config. When the resolved target does not exist,
the operation fails with `target_status_unavailable` (D4) — it never silently keeps the old status.
History rows written by a synonym carry the base operation name `task.status.set`; the legacy
operation names in old rows are read-tolerated (see "Return counting"). `task.reopen` gains an
optional `reason` argument. CLI subcommands `complete`, `cancel`, `reopen` keep their current
argument shapes and gain `--reason` where the rule requires it (`reopen` gains it).

## D2. Free movement; `[[transitions]]` deprecated and ignored

A status change from any enabled status to any other enabled status is accepted. The only target
checks left are existence and enabledness: a target missing from or disabled in the configuration
fails with `invalid_status` (exit 2), exactly as today. `invalid_status_transition` (exit 4) is no
longer emitted by the status pipeline; the code stays defined for compatibility.

`[[transitions]]` stops restricting anything and stops being validated. A config whose transitions
reference unknown or disabled statuses, contain self-transitions, or contain duplicates MUST still
load: today such configs load only because valid ones pass `validate()`
(`src/config/mod.rs:109-135`); the new rule is that a deprecated key never blocks loading. The key
stays parseable (`ProjectConfig.transitions` keeps its type) and is still serialized in `to_toml()`
and the `config` JSON for compatibility, documented as deprecated and ignored. No config migration
rewrites user files.

Board order is the declaration order of `[[statuses]]`; disabled entries keep their position, so
positions are indices into the full declared list, not into the enabled sublist. Board order is
what "earlier" and "later" mean in D3(a) and D5. `is_transition_allowed` and
`allowed_transition_targets` lose their status-pipeline callers; they may stay as dead code or be
removed with the pipeline cleanup, without spec impact.

## D3. One reason rule

A reason is a non-empty string after trimming, limited by the existing `policy.max_cancel_reason_len`
(default 2000) — the same length policy today's `ensure_cancel_reason` applies. A reason that is
provided but blank-after-trim or over the limit fails with the same code as a missing mandatory
reason. Reasons are stored trimmed, in the history `details`, as today.

A reason is **mandatory** when any of these holds:

- (a) the target status is **earlier** than the source status by board order (D2);
- (b) the transition **removes or changes an existing terminal outcome** — in practice this is
  `reopen`, which always clears the outcome, so `reopen` on a task that has an outcome always
  requires a reason. (`reopen` on a task without an outcome changes no outcome; there the reason is
  optional subject to (a)/(c).)
- (c) the target status carries the **`cancelled`** outcome — here the existing
  `policy.require_cancel_reason` still governs: with the policy disabled, case (c) does not force a
  reason, but (a) and (b) still do.

Otherwise the reason is optional. All three mandatory cases emit the new code `reason_required`
(exit 2). `cancel_reason_required` disappears from emitted codes everywhere (CLI envelope, API
error, UI server HTTP mapping) but stays accepted when reading old history rows or old snapshots —
it is never re-emitted.

Every refusal names the exact flag in its hint: `--reason` for the CLI, `reason` for the API.

## D4. Terminal operations always land in their outcome status

A terminal operation (resolved `complete`/`cancel`, or a direct `status` move into an
outcome-carrying status that sets the outcome) always lands in a status carrying its outcome. If the
config has **no enabled status** with the needed outcome, the operation fails with the new code
`target_status_unavailable` (exit 2). The message and hint list the enabled statuses and the exact
`[[statuses]]` entry to add, e.g.:

```toml
[[statuses]]
id = "done"
label = "Done"
outcome = "completed"
```

The same rule applies to `reopen` when no explicit target is given: when no enabled status without
an outcome exists, it fails with `target_status_unavailable`. An explicit `reopen` target that
carries an outcome fails the same way, because the operation cannot clear the outcome there. The state "outcome set, position stale" — produced today by
`set_terminal_outcome`'s keep-status fallback (`src/storage/task_repository.rs:1121-1136`) —
becomes unreachable through the tool. Existing rows may still hold it (D8); reads tolerate it.

`task_terminal` (exit 4) still rejects changing the status of a task that already has an outcome —
the agent must `reopen` first — and `task_archived` (exit 4) still rejects archived tasks. Both keep
their codes; both gain hints (D6).

## D5. Full history, derived `returns`

Every successful status change writes one history event recording: from-status, to-status, reason
(when present), actor, timestamp. The from/to statuses go into the existing `details_json`
(`{"reason": ..., "from_status": ..., "to_status": ...}`); no new column is added to
`operation_history` and nothing is backfilled. Synonym operations write the base operation name
`task.status.set` (D1).

The task projection gains `returns`: the number of **successful** status changes whose target is
earlier than the source by the **current** board order, derived from history at read time.
`returns` appears in:

- the `see` frontmatter — the `returns: N` line is printed only when N > 0;
- `see --json` and the API `task.get`/`task.list` task objects — always, as an integer (0 included).

History keeps the per-change reason, so an agent can always reconstruct why a task was returned.

## D6. Discoverability: `status_hint` and refusal hints

`todoing config --json` (the `data` object) and the `config` object returned by `store.info` gain a
`status_hint` object:

```json
"status_hint": {
  "statuses": [
    {"id": "todo", "label": "To Do", "outcome": null, "enabled": true},
    {"id": "in_progress", "label": "In Progress", "outcome": null, "enabled": true},
    {"id": "done", "label": "Done", "outcome": "completed", "enabled": true},
    {"id": "cancelled", "label": "Cancelled", "outcome": "cancelled", "enabled": true}
  ],
  "synonyms": {"complete": "done", "cancel": "cancelled", "reopen": "todo"},
  "next": "todoing complete <ID> closes a task; todoing cancel <ID> --reason \"...\" cancels it; todoing reopen <ID> --reason \"...\" returns it to work."
}
```

`statuses` is the ordered (declaration-order) list including disabled entries; each synonym target
is the resolved status id or `null` when no enabled status resolves; `next` is one line of guidance
naming which command closes, cancels, and returns a task — when a synonym resolves to `null`, the
line names the `[[statuses]]` entry to add instead. Human `todoing config` prints the same content
as plain lines after the TOML. `store.info` reuses the CLI serialization, so the two can never
drift (the existing equality test `tests/cli.rs:748` is extended, not replaced).

Every refusal in the status pipeline carries a `hint` with the exact next command:

- the CLI failure envelope gains `"hint"` inside `error` (additive; `details` stays), and stderr
  prints `Hint: <text>` after `Error: <message>`;
- the API error object gains an optional `hint` string.

Hint texts: `reason_required` -> `todoing status <ID> <TARGET> --reason "..."` (CLI) / the `reason`
field (API); `target_status_unavailable` -> the enabled status list plus the exact `[[statuses]]`
entry; `state_mismatch` -> `todoing verify`; `task_terminal` -> `todoing reopen <ID> --reason "..."`;
`task_archived` -> `todoing restore <ID>`; `invalid_status` -> `todoing config` plus the enabled
status ids.

## D7. Verify the write against the intent

An operation reports success only if the stored state matches the requested intent. After the
`UPDATE`, within the same transaction, the repository re-reads the task row and compares its
`status_id` and `outcome` with the intended target and outcome. A mismatch rolls the transaction
back and fails with the new code `state_mismatch` (exit 70, the `internal_error` class) and a hint
to run `todoing verify`. A matching write commits as today.

## D8. No data migration

Existing stores open as-is: no schema change, no rewrite of task rows, history, or configs. Rows
that already contradict the new invariants — a non-terminal status carrying a terminal outcome,
history rows whose `details_json` lacks from/to statuses, old `cancel_reason_required` rejection
rows — stay readable. The projection and the `returns` count skip anything they cannot interpret
without failing: a contradictory task row reads with its stored status and outcome as-is, and a
history event without recoverable from/to statuses simply does not contribute to `returns`.

## Mechanics summary

### Target resolution

1. Resolve the entry point: `status` takes the explicit `STATUS_ID`; a synonym resolves per the D1
   table (fail `target_status_unavailable` when nothing resolves).
2. The target must exist and be enabled; otherwise `invalid_status` (exit 2).
3. No transition check exists anymore (D2).
4. Archived task -> `task_archived`; task with an outcome and a non-reopen operation ->
   `task_terminal` (exit 4).
5. Reason gate (D3): mandatory cases (a)/(b)/(c); missing/blank/over-limit -> `reason_required`.
6. Outcome gate (D4): the landed status must carry the intended outcome, else
   `target_status_unavailable`.
7. Write task + version + history (`task.status.set`, details with from/to/reason) in one
   transaction, then re-read and compare (D7) -> `state_mismatch` on divergence.

`task.update` changing `status_id` (`src/storage/task_repository.rs:656-714`) runs steps 2-7
identically; it must not become a side door around the reason, target, or outcome rules.

### Error codes and exit codes

| Code | Exit | Emitted when | Status |
|---|---|---|---|
| `reason_required` | 2 | mandatory reason missing/blank/over limit (a, b, c) | new |
| `target_status_unavailable` | 2 | no enabled status resolves the synonym / carries the outcome | new |
| `state_mismatch` | 70 | post-write re-read diverges from intent | new |
| `cancel_reason_required` | — | never emitted again; read-tolerated in old rows | removed from emission |
| `invalid_status` | 2 | target missing or disabled | unchanged |
| `invalid_status_transition` | 4 | never emitted by the status pipeline | dormant |
| `task_terminal` / `task_archived` | 4 | unchanged gates, now with hints | unchanged |

Exit codes follow `src/domain/error.rs:55-73` (`reason_required` and `target_status_unavailable`
join the 2 class, `state_mismatch` the 70 class), `api_exit_code` (`src/api.rs:1509-1546`), and the
UI server HTTP mapping: `reason_required`/`target_status_unavailable` -> 400 (client errors),
`state_mismatch` -> 500 (internal class).

### Hint shape

CLI: `error.hint` (string) in the failure envelope; stderr `Hint: ...`. API: optional `hint` on the
error object. Both additive; absent hints never break a strict reader that accepts unknown
properties, and `docs/api/v1/response.schema.json` must allow the new code strings and the optional
`hint` property.

### Return counting

At read time, for one task: scan its `operation_history` rows; count rows whose operation is
`task.status.set`, outcome successful, and whose `details_json` carries both `from_status` and
`to_status` with positions known in the **current** config's declared order; count the row when
`pos(to) < pos(from)`. Rows from legacy operations (`task.complete`, `task.cancel`, `task.reopen`)
or rows missing either status, and status ids no longer in the config, are skipped silently. No
column, no backfill, no failure path (D8).

## Alternatives rejected

- **Keeping `complete`/`cancel`/`reopen` as separate code paths** (today's shape): the divergent
  gates are exactly the ambiguity D1 removes; synonyms with one resolution table are predictable
  and testable.
- **Keeping the keep-status fallback in `set_terminal_outcome`** (today, pinned by
  `terminal_operation_keeps_status_without_a_matching_outcome_status`): it creates the
  "outcome set, position stale" state that no operation can explain; D4 makes it unreachable and
  fails loudly instead.
- **Keeping `[[transitions]]` as a validation subject**: a deprecated key that bricks a project on
  load is worse than one that is ignored; D2 keeps the key parseable and serialized so old configs
  and old writers keep working.
- **Removing `complete`/`cancel`/`reopen` subcommands and API operations outright**: breaking for
  existing agents and docs for no gain; synonyms document themselves in help.
- **Storing `returns` as a task column with a backfill**: contradicts D8 (no migration), and the
  history already holds every fact needed; read-time derivation keeps one source of truth.
- **Counting returns from task versions instead of history**: versions snapshot content, not
  per-change reasons and operation boundaries; history is the append-only audit trail (D5).
- **Reusing `cancel_reason_required` for the new mandatory-reason cases**: the name lies for
  backward moves and reopen; one honest code (`reason_required`) plus read-tolerance of the old one
  in history rows is cheaper than code archaeology for agents.
- **Auto-migrating contradictory rows or configs on open**: unbounded write behavior on a read
  path; D8 keeps stores untouched and the projection tolerant.