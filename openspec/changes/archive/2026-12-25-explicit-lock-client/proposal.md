# Explicit lock client identity via `TODOING_SESSION_ID`

## Why

The lock owner id is derived deterministically from the OS user and the canonical
project root (`owner_id_for_root`, `src/storage/lock.rs`): every process of one OS
user inside one repository collapses into a single lock client. Two agents working
in the same checkout on one machine are therefore the same client: they cannot be
told apart in `lock` responses (`owner_id`, `is_me`), and the "this client holds
the lock, the credential is missing" refusal fires for the *other* agent too,
hiding the fact that a different session owns the lock. The owner id cannot be
changed per process without breaking the cross-surface (CLI / JSON API)
recognition guarantee, because both surfaces derive it the same way.

## What Changes

- An optional environment variable `TODOING_SESSION_ID` selects the client
  identity. When it is unset, empty, or whitespace-only, the owner id stays
  exactly the current deterministic value (backward compatible; no migration, no
  schema change). When set to a non-empty value, the trimmed value is mixed into
  the owner-id derivation, so two clients on the same machine and in the same
  repository with different values get different owner ids and therefore
  different locks, with no manual database edits.
- Ownership checks (`is_me`, the self-held vs. foreign-client refusal choice,
  acquire/recover/heartbeat/release owner matching) use the selected identity.
  Locks are never stolen: a client with identity B cannot acquire, heartbeat,
  release, or write under a live lock owned by identity A; refusals keep the
  existing error contract (`task_locked` "Task is locked by another client" for
  a foreign client without a credential).
- The live-lock acquire refusal hint (CLI `Hint:` on stderr, JSON `error.hint`)
  names `TODOING_SESSION_ID` as the variable that distinguishes clients, in the
  style of the existing hints. Codes, exit codes, and retryable flags are
  unchanged.
- `lock recover` semantics are unchanged: recovery stays impossible until the
  lease plus the configured recovery grace elapses, regardless of identity.
- The variable is read in storage-facing code shared by both surfaces, so it
  works through the CLI and the JSON API alike; no API schema change.

## Out of scope

- Changing lease, heartbeat, or recovery-grace values or defaults.
- New CLI flags; the environment variable is the only new input.
- API schema changes (request/response fields), lock token format changes,
  owner-id format changes (still `session-<32 hex>`), database migration.
- The embedded UI server's credential handling and the legacy Markdown backend.
- Persisting session ids anywhere: the id only shapes the derived owner id.

## Decisions

- Accepted: the session value is trimmed and, when non-empty, appended as an
  extra domain-separated component of the existing SHA-256 digest input (OS
  user + canonical root + session), keeping the `session-<32 hex>` format and
  the cross-surface recognition rule (same session value on both surfaces =
  same owner).
- Accepted: unset, empty, and whitespace-only all mean "no session" and select
  the legacy identity; this keeps single-agent behavior byte-identical to today.
- Accepted: precedence — `TODOING_SESSION_ID` only affects owner-id derivation;
  `TODOING_LOCK_TOKEN` (credential) is untouched and independent.
- Accepted: the acquire refusal hint gains one sentence naming
  `TODOING_SESSION_ID`; existing hint content (recovery command, wait window)
  is kept verbatim so existing assertions stay valid.
- Preliminary: the derivation lives in `owner_id_for_root`'s module so CLI and
  API cannot drift; tests assert observable CLI/JSON behavior, not the digest.

## Open questions

- None blocking. Whether future surfaces (e.g. the embedded UI server) should
  expose a per-request session id instead of the environment is deferred.