# Task CLI delta

## ADDED Requirements

### Requirement: Read task bodies from a file or stdin

The `add`, `body`, and `append` commands MUST accept `--body-file <PATH>`, where `-`
reads stdin; the content is read as UTF-8 and used exactly as read, including any
trailing newline. For `add`, `-b/--body` and `--body-file` MUST be mutually exclusive,
and for `body`/`append` exactly one of the positional text or `--body-file` MUST be
supplied. The on-disk format and the JSON API MUST NOT change.

#### Scenario: Store a long body from a file

- **WHEN** the user runs `add`, `body`, or `append` with `--body-file` pointing at a
  multi-line file containing quotes
- **THEN** the task body equals the file content exactly, without truncation or
  normalization

#### Scenario: Read the body from stdin

- **WHEN** the user pipes content into `add`, `body`, or `append` with `--body-file -`
- **THEN** the piped content is used as the body exactly as read

#### Scenario: Reject conflicting or missing body sources

- **WHEN** the user supplies both a positional text and `--body-file`, both `-b/--body`
  and `--body-file`, or neither for `body`/`append`
- **THEN** the command fails with exit code 2 and the stable code `invalid_request`
- **AND** no task is created or modified

#### Scenario: Reject an unreadable or invalid body file

- **WHEN** the `--body-file` path does not exist, cannot be read, or is not valid UTF-8
- **THEN** the command fails with exit code 5 and the stable code `io_error`
- **AND** the task is unchanged

#### Scenario: Keep positional body text working

- **WHEN** the user runs `body <ID> <TEXT>` or `append <ID> <TEXT>` as before
- **THEN** the body is replaced or appended exactly as it was before this requirement
