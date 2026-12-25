# Tasks: CLI-first guidance

Documentation-only change: no implementation tasks, so TEST FIRST does not apply
(no code or test behavior changes; the gates in section 3 still run).

## 1. Documentation edits

- [x] 1.1 `README.md` (JSON API section): add the recommendation — CLI is the
      default for simple operations, `--json`/`--actor` for machine output;
      direct `todoing api` is for the operations with no CLI command
      (`task.external-ref.*`, `task.review.*`, `task.commit.finalize`,
      `task.version.approve`) and for orchestrator-managed lock
      heartbeat/fencing/recovery. Keep existing wording unchanged.
- [x] 1.2 `.agents/skills/todoing/SKILL.md`: state the same recommendation in the
      JSON interface section and add one agent-operating-rules bullet; the
      existing "Use the CLI or JSON API; do not edit SQLite files directly" rule
      stays as is.
- [x] 1.3 `docs/integrations/consumer-contract.md` (section 3): add the consumer
      recommendation consistent with the existing structure; no section renumber.
- [x] 1.4 `docs/api/v1/operations.md`: correct the stale `task.version.approve`
      sentence claiming a human CLI command with interactive confirmation; the
      operation has no CLI command. No other contract text changes.

## 2. Consistency verification

- [x] 2.1 Every command named in the new text exists in `todoing --help` output
      (add, ls, see, body, append, status, label, commit, complete, archive,
      restore, cancel, reopen, depends, history, version, lock; plus
      `lock heartbeat/release/recover`).
- [x] 2.2 The no-CLI-equivalent list matches `todoing api --describe`: exactly
      `task.external-ref.add/list/remove`, `task.review.add/list`,
      `task.commit.finalize`, `task.version.approve`, `task.version.compare`
      have no CLI command.
- [x] 2.3 The three edited documents use the same terminology and do not
      contradict each other or the existing help text.

## 3. Gates

- [x] 3.1 `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
      `cargo test`, `openspec validate --all` all green; verbatim output recorded
      in the task report. (Docs-only change: code gates must be unaffected.)
- [x] 3.2 `git status --short` and `git diff --stat` show only the intended files.