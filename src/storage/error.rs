use std::{error::Error, fmt, io, path::PathBuf};

#[derive(Debug)]
pub enum StoreError {
    AlreadyExists(PathBuf),
    NotInitialized,
    TaskNotFound(i64),
    VersionNotFound {
        task_id: i64,
        version_no: i64,
    },
    InvalidTask(String),
    ApiIdempotencyReplay,
    ApiIdempotencyKeyReused,
    HistoryRecordFailed(String),
    InvalidConfig(String),
    InvalidStatus(String),
    InvalidStatusTransition(String),
    ReasonRequired {
        message: String,
        retry: Option<String>,
    },
    TargetStatusUnavailable {
        message: String,
        hint: String,
    },
    StateMismatch(String),
    TaskTerminal,
    TaskArchived,
    DependencyNotFound(i64),
    DependencyCycle,
    GroupInvalid(String),
    GroupNotFound(String),
    GroupAlreadyExists {
        group_id: String,
        hint: String,
    },
    GroupMemberNotFound {
        group_id: String,
        task_id: i64,
    },
    GroupLinkNotFound {
        group_id: String,
        link_id: String,
    },
    GroupMemberConflict {
        task_id: i64,
        group_id: String,
    },
    GroupReasonRequired,
    GroupRequiredLinkLimit,
    TaskLocked,
    LockCredentialRequired,
    LockExpired,
    StaleLock,
    ProjectIdMismatch {
        expected: String,
        actual: String,
    },
    UnsupportedSchemaVersion(u32),
    MigrationChecksumMismatch {
        version: u32,
    },
    IntegrityCheckFailed(String),
    ForeignKeyViolations(usize),
    MissingMetadata(String),
    InvalidMetadata(String),
    Sqlite(rusqlite::Error),
    Io(io::Error),
}

/// Which surface a refusal hint is phrased for (D6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintSurface {
    Cli,
    Api,
}

/// D6 hint for a live-lock `acquire` refusal: names the only way out
/// (explicit recovery), the wait window (lease + recovery grace, in
/// seconds) taken from the effective configuration, and how to set
/// `TODOING_SESSION_ID` as the client identity variable. Phrased per surface
/// like every other refusal hint.
pub fn task_locked_refusal_hint(
    surface: HintSurface,
    task_id: Option<i64>,
    lease_seconds: u64,
    grace_seconds: u64,
) -> String {
    let id = task_id
        .map(|value| value.to_string())
        .unwrap_or_else(|| "<ID>".to_owned());
    let wait = lease_seconds + grace_seconds;
    match surface {
        HintSurface::Cli => format!(
            "A live lock is never taken over by acquire. \
             Wait {wait} s (lease {lease_seconds} s + recovery grace {grace_seconds} s), \
             then run: todoing lock recover {id}. \
             Set TODOING_SESSION_ID to give this client its own lock identity; \
             a different value means a different lock client."
        ),
        HintSurface::Api => format!(
            "task.lock.acquire never takes over a live lock. \
             Wait {wait} s (lease {lease_seconds} s + recovery grace {grace_seconds} s), \
             then call task.lock.recover with task_id {id}. \
             Set TODOING_SESSION_ID to give this client its own lock identity; \
             a different value means a different lock client."
        ),
    }
}

impl StoreError {
    /// The D6 refusal hint for status-pipeline errors: names the exact next
    /// command or field. Errors outside the pipeline stay hint-free. The task
    /// id is used when the caller has one, so the command in the hint can be
    /// pasted as-is; without it the hint keeps an `<ID>` placeholder. Group
    /// errors (D, #41) carry the same kind of hint: the generic arm names the
    /// read operation, the call site refines it with the failed call's
    /// arguments.
    pub fn refusal_hint(&self, surface: HintSurface, task_id: Option<i64>) -> Option<String> {
        let id = task_id
            .map(|value| value.to_string())
            .unwrap_or_else(|| "<ID>".to_owned());
        match self {
            Self::ReasonRequired { retry, .. } => match surface {
                HintSurface::Cli => Some(match retry {
                    Some(command) => format!("Retry with: {command}"),
                    None => "Retry with --reason \"...\" on the same command.".to_owned(),
                }),
                HintSurface::Api => {
                    Some("Pass a non-empty \"reason\" field with the request.".to_owned())
                }
            },
            Self::TargetStatusUnavailable { hint, .. } => Some(hint.clone()),
            Self::StateMismatch(_) => Some("Run: todoing verify --json".to_owned()),
            Self::TaskTerminal => Some(format!(
                "Run: todoing reopen {id} --reason \"...\" to move a terminal task."
            )),
            Self::TaskArchived => Some(format!(
                "Run: todoing restore {id} before changing an archived task."
            )),
            Self::InvalidStatus(_) => {
                Some("Run: todoing config to see the configured status ids.".to_owned())
            }
            Self::GroupNotFound(_) | Self::GroupAlreadyExists { .. } => Some(match surface {
                HintSurface::Cli => "Run: todoing group ls to see the existing groups.".to_owned(),
                HintSurface::Api => "Call group.list to see the existing groups.".to_owned(),
            }),
            Self::GroupMemberNotFound { group_id, .. } => Some(match surface {
                HintSurface::Cli => {
                    format!("Run: todoing group show {group_id} to see its members.")
                }
                HintSurface::Api => {
                    format!("Call group.get with group_id '{group_id}' to see its members.")
                }
            }),
            Self::GroupLinkNotFound { group_id, .. } => Some(match surface {
                HintSurface::Cli => {
                    format!("Run: todoing group link ls {group_id} to see its links.")
                }
                HintSurface::Api => {
                    format!("Call group.get with group_id '{group_id}' to see its links.")
                }
            }),
            _ => None,
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyExists(path) => write!(
                formatter,
                "Todoing store already exists: {}",
                path.display()
            ),
            Self::NotInitialized => formatter.write_str("Todoing store is not initialized"),
            Self::TaskNotFound(id) => write!(formatter, "Task #{id} was not found"),
            Self::VersionNotFound {
                task_id,
                version_no,
            } => write!(
                formatter,
                "Version {version_no} for task #{task_id} was not found"
            ),
            Self::InvalidTask(message) => write!(formatter, "Invalid task: {message}"),
            Self::ApiIdempotencyReplay => {
                formatter.write_str("API idempotency response already committed")
            }
            Self::ApiIdempotencyKeyReused => {
                formatter.write_str("API request ID was reused with a different payload")
            }
            Self::HistoryRecordFailed(message) => {
                write!(formatter, "Could not record rejected operation: {message}")
            }
            Self::InvalidConfig(message) => {
                write!(formatter, "Invalid project configuration: {message}")
            }
            Self::InvalidStatus(message) => write!(formatter, "Invalid status: {message}"),
            Self::InvalidStatusTransition(message) => {
                write!(formatter, "Invalid status transition: {message}")
            }
            Self::ReasonRequired { message, .. } => formatter.write_str(message),
            Self::TargetStatusUnavailable { message, .. } => formatter.write_str(message),
            Self::StateMismatch(message) => {
                write!(
                    formatter,
                    "Stored state does not match the requested change: {message}. \
                     Run 'todoing verify' to inspect the store."
                )
            }
            Self::TaskTerminal => formatter.write_str(
                "Task has a terminal outcome and must be reopened first. \
                 Run: todoing reopen <ID> --reason \"...\"",
            ),
            Self::TaskArchived => formatter.write_str(
                "Task is archived and must be restored before it can be changed. \
                 Run: todoing restore <ID>",
            ),
            Self::DependencyNotFound(id) => {
                write!(formatter, "Dependency task #{id} was not found")
            }
            Self::DependencyCycle => formatter.write_str("Dependency would create a cycle"),
            Self::GroupInvalid(message) => write!(formatter, "Invalid group: {message}"),
            Self::GroupNotFound(id) => write!(formatter, "Group '{id}' was not found"),
            Self::GroupAlreadyExists { group_id, hint } => {
                write!(formatter, "Group '{group_id}' already exists: {hint}")
            }
            Self::GroupMemberNotFound { group_id, task_id } => {
                write!(
                    formatter,
                    "Task #{task_id} is not a member of group '{group_id}'"
                )
            }
            Self::GroupLinkNotFound { group_id, link_id } => {
                write!(
                    formatter,
                    "Link '{link_id}' was not found in group '{group_id}'"
                )
            }
            Self::GroupMemberConflict { task_id, group_id } => {
                write!(
                    formatter,
                    "Task #{task_id} already belongs to group '{group_id}'"
                )
            }
            Self::GroupReasonRequired => {
                formatter.write_str("A non-empty reason is required for this group change")
            }
            Self::GroupRequiredLinkLimit => {
                formatter.write_str("A group can carry at most two required links")
            }
            Self::TaskLocked => formatter.write_str("Task is locked by another client"),
            Self::LockCredentialRequired => formatter.write_str(
                "Task is locked by this client, but the lock credential is missing. \
                 Pass the acquisition token via TODOING_LOCK_TOKEN (CLI) or the \
                 top-level lock_token request field (JSON API).",
            ),
            Self::LockExpired => formatter.write_str("Task lock lease has expired"),
            Self::StaleLock => formatter.write_str("Task lock ownership is stale or invalid"),
            Self::ProjectIdMismatch { expected, actual } => {
                write!(
                    formatter,
                    "Project ID mismatch: expected {expected}, found {actual}"
                )
            }
            Self::UnsupportedSchemaVersion(version) => {
                write!(formatter, "Unsupported Todoing schema version: {version}")
            }
            Self::MigrationChecksumMismatch { version } => {
                write!(
                    formatter,
                    "Checksum mismatch for database migration {version}"
                )
            }
            Self::IntegrityCheckFailed(result) => {
                write!(formatter, "SQLite integrity check failed: {result}")
            }
            Self::ForeignKeyViolations(count) => {
                write!(formatter, "SQLite reports {count} foreign-key violation(s)")
            }
            Self::MissingMetadata(key) => write!(formatter, "Missing store metadata: {key}"),
            Self::InvalidMetadata(key) => write!(formatter, "Invalid store metadata: {key}"),
            Self::Sqlite(error) => write!(formatter, "SQLite error: {error}"),
            Self::Io(error) => write!(formatter, "Filesystem error: {error}"),
        }
    }
}

impl Error for StoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Sqlite(error) => Some(error),
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
