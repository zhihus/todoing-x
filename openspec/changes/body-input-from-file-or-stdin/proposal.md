# Body input from a file or stdin

## Why

Backlog task #3 (consumer feedback): to record a 3714-character body with quotes and
newlines, the consumer had to write the text to a temp file and assemble the JSON via a
Python subprocess. Verified: `todoing body <ID> <TEXT>` and `todoing append <ID> <TEXT>`
accepted only a positional string (`src/main.rs` `BodyArgs`/`AppendArgs`), and
`todoing add -b <BODY>` is a string flag. No file or stdin option existed or was
documented, so long or quote-heavy bodies were awkward to pass through a shell.

## What Changes

- Add a uniform, explicit `--body-file <PATH>` option to `add`, `body`, and `append` in
  both backends. `PATH` `-` means stdin.
- `add` keeps `-b/--body`; `-b/--body` and `--body-file` are mutually exclusive.
- For `body` and `append` the positional TEXT becomes optional, but exactly one of TEXT
  or `--body-file` is required; passing both is a clear usage error (exit 2,
  `invalid_request`).
- The file/stdin is read as UTF-8 and the content is used exactly as read, including any
  trailing newline. A missing file, an unreadable file, or invalid UTF-8 fails with
  `io_error` (exit 5, matching the existing `edit` read behavior) and never creates or
  modifies a task.
- Document the option in the clap help (`add`/`body`/`append` examples via `after_help`),
  `README.md`, and `docs/api/v1/operations.md` (note that the JSON API always receives
  the body as a string; only the CLI reads a file/stdin).

## Out of scope

- The on-disk data format, the API v1 operations, and the existing positional behavior.
  The JSON API and the embedded UI are unchanged: they already carry the body as a JSON
  string.
- Any trimming or normalization of the read content. (The legacy Markdown backend has
  always trimmed surrounding whitespace from bodies when reading task files back; that
  pre-existing storage behavior is not changed and is documented.)
- `--body-file` for `edit` (the editor workflow) or for group fields.

## Decisions

- Accepted: flag name `--body-file <PATH>` with `-` as the stdin sentinel, per the task
  suggestion; no short alias (keeps `-b` for `--body` unambiguous).
- Accepted: read failures use the existing stable code `io_error` with exit 5, the same
  mapping the SQLite `edit` command already uses for an unreadable or invalid-UTF-8 file;
  usage conflicts (both sources, or neither for `body`/`append`) use `invalid_request`
  with exit 2.
- Accepted: content is used exactly as read (recommended trailing-newline policy); the
  help text and README state this.
- Preliminary: no `design.md`; the change is a CLI input-surface addition with no
  storage, migration, or Windows/Unix-specific behavior beyond the file/stdin read,
  which `std::fs` and `std::io` handle on both platform families.
