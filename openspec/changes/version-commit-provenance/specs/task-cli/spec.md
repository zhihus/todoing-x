# Task CLI delta

## ADDED Requirements

### Requirement: Report the build commit in version output

The CLI MUST report the Git commit captured at build time as provenance for the running binary.
When the commit is unknown (for example, a packaged build without Git metadata), the CLI MUST
still run and MUST omit the commit rather than fail. The `todoing version` subcommand stdout MUST
remain the bare semver so dotted-numeric consumer parsing keeps working.

#### Scenario: Version flag with a known build commit

- **WHEN** the user runs `todoing --version` on a binary built from a Git checkout
- **THEN** the output starts with `todoing <semver> (` and contains the short build sha
- **AND** the output ends with `)`

#### Scenario: Version flag without Git metadata

- **WHEN** the user runs `todoing --version` on a binary whose build captured no commit
- **THEN** the output is exactly `todoing <semver>` with no parentheses

#### Scenario: Subcommand output stays bare semver

- **WHEN** the user runs `todoing version`
- **THEN** stdout is exactly the bare semver followed by one newline
- **AND** the output contains no commit sha or parentheses

#### Scenario: JSON version reports the commit

- **WHEN** the user runs `todoing version --json`
- **THEN** the success envelope's `data` contains `version` and `commit`
- **AND** `commit` equals the short build sha when known and is null otherwise