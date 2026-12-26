use crate::domain::{StatusId, TaskOutcome};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

#[cfg(test)]
mod tests;

const FORMAT_VERSION: u32 = 1;

fn default_enabled() -> bool {
    true
}

fn default_require_cancel_reason() -> bool {
    true
}

fn default_max_cancel_reason_len() -> usize {
    2000
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfig {
    pub format_version: u32,
    #[serde(default)]
    pub locking: LockConfig,
    pub statuses: Vec<StatusDefinition>,
    /// Deprecated: parsed and serialized unchanged for compatibility, but
    /// ignored for movement decisions and no longer validated.
    #[serde(default)]
    pub transitions: Vec<StatusTransition>,
    #[serde(default)]
    pub policy: PolicyConfig,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            locking: LockConfig::default(),
            statuses: vec![
                StatusDefinition::new("todo", "To Do"),
                StatusDefinition::new("in_progress", "In Progress"),
                StatusDefinition::with_outcome("done", "Done", TaskOutcome::Completed),
            ],
            transitions: vec![
                StatusTransition::new("todo", "in_progress"),
                StatusTransition::new("in_progress", "done"),
            ],
            policy: PolicyConfig::default(),
        }
    }
}

impl ProjectConfig {
    pub fn from_toml(source: &str) -> Result<Self, ConfigError> {
        let config: Self =
            toml::from_str(source).map_err(|error| ConfigError::Parse(error.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn to_toml(&self) -> Result<String, ConfigError> {
        self.validate()?;
        toml::to_string_pretty(self).map_err(|error| ConfigError::Serialize(error.to_string()))
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.format_version != FORMAT_VERSION {
            return Err(ConfigError::UnsupportedFormatVersion(self.format_version));
        }

        if self.statuses.is_empty() {
            return Err(ConfigError::NoStatuses);
        }

        if self.policy.max_cancel_reason_len == 0 {
            return Err(ConfigError::InvalidPolicySettings(
                "policy.max_cancel_reason_len must be greater than zero".into(),
            ));
        }

        if self.locking.lease_seconds < 60
            || self.locking.heartbeat_seconds == 0
            || (self.locking.heartbeat_seconds as u128) * 3 >= self.locking.lease_seconds as u128
        {
            return Err(ConfigError::InvalidLockSettings(
                "lease must be at least 60 seconds and heartbeat must be positive and less than one third of the lease".into(),
            ));
        }

        let mut statuses = HashMap::new();
        for status in &self.statuses {
            if StatusId::new(status.id.clone()).is_err() {
                return Err(ConfigError::InvalidStatusId(status.id.clone()));
            }
            if status.label.trim().is_empty() {
                return Err(ConfigError::EmptyStatusLabel(status.id.clone()));
            }
            if statuses.insert(status.id.as_str(), status).is_some() {
                return Err(ConfigError::DuplicateStatusId(status.id.clone()));
            }
        }

        if !self.statuses.iter().any(|status| status.enabled) {
            return Err(ConfigError::NoEnabledStatuses);
        }

        // The deprecated [[transitions]] key is deliberately not validated:
        // stale entries must never block loading (D2).
        Ok(())
    }

    pub fn outcome_for_status(&self, status_id: &str) -> Option<TaskOutcome> {
        self.statuses
            .iter()
            .find(|status| status.id == status_id)
            .and_then(|status| status.outcome)
    }

    pub fn first_enabled_status(&self) -> Option<&StatusDefinition> {
        self.statuses.iter().find(|status| status.enabled)
    }

    /// Ids of every enabled status in configuration order.
    pub fn enabled_status_ids(&self) -> Vec<&str> {
        self.statuses
            .iter()
            .filter(|status| status.enabled)
            .map(|status| status.id.as_str())
            .collect()
    }

    /// Position of `status_id` in the declared board order. Disabled entries
    /// keep their position; ids missing from the configuration yield `None`.
    pub fn status_position(&self, status_id: &StatusId) -> Option<usize> {
        self.statuses
            .iter()
            .position(|status| status.id == status_id.as_str())
    }

    /// First enabled status carrying `outcome`, in declaration order.
    pub fn first_enabled_status_with_outcome(&self, outcome: TaskOutcome) -> Option<StatusId> {
        self.first_enabled_status_satisfying(|status| status.outcome == Some(outcome))
    }

    /// First enabled status without an outcome, in declaration order.
    pub fn first_enabled_status_without_outcome(&self) -> Option<StatusId> {
        self.first_enabled_status_satisfying(|status| status.outcome.is_none())
    }

    fn first_enabled_status_satisfying(
        &self,
        predicate: impl Fn(&StatusDefinition) -> bool,
    ) -> Option<StatusId> {
        self.statuses
            .iter()
            .filter(|status| status.enabled && predicate(status))
            .find_map(|status| StatusId::new(status.id.clone()).ok())
    }

    /// D6 machine-readable status guidance. Shared by `todoing config --json`
    /// and the API `store.info` payload through [`ProjectConfig::to_json`].
    pub fn status_hint(&self) -> serde_json::Value {
        let statuses: Vec<serde_json::Value> = self
            .statuses
            .iter()
            .map(|status| {
                serde_json::json!({
                    "id": status.id,
                    "label": status.label,
                    "outcome": status.outcome,
                    "enabled": status.enabled,
                })
            })
            .collect();
        let complete = self
            .first_enabled_status_with_outcome(TaskOutcome::Completed)
            .map(|id| id.as_str().to_owned());
        let cancel = self
            .first_enabled_status_with_outcome(TaskOutcome::Cancelled)
            .map(|id| id.as_str().to_owned());
        let reopen = self.first_enabled_status_without_outcome();
        let reopen = reopen.map(|id| id.as_str().to_owned());

        let complete_clause = match &complete {
            Some(id) => format!("todoing complete <ID> closes a task in {id}"),
            None => "todoing complete is unavailable: add an enabled [[statuses]] entry with outcome = \"completed\" to .todoing/config.toml".to_owned(),
        };
        let cancel_clause = match &cancel {
            Some(id) => format!("todoing cancel <ID> --reason \"...\" cancels it in {id}"),
            None => "todoing cancel is unavailable: add an enabled [[statuses]] entry with outcome = \"cancelled\" to .todoing/config.toml".to_owned(),
        };
        let reopen_clause = match &reopen {
            Some(id) => format!("todoing reopen <ID> --reason \"...\" returns it to {id}"),
            None => "todoing reopen is unavailable: add an enabled [[statuses]] entry without an outcome to .todoing/config.toml".to_owned(),
        };

        serde_json::json!({
            "statuses": statuses,
            "synonyms": {
                "complete": complete,
                "cancel": cancel,
                "reopen": reopen,
            },
            "next": format!("{complete_clause}; {cancel_clause}; {reopen_clause}."),
        })
    }

    /// Plain-language status-hint lines printed after the TOML by the human
    /// `todoing config` output; they mirror [`ProjectConfig::status_hint`].
    pub fn status_hint_lines(&self) -> Vec<String> {
        let mut lines = vec!["Board order:".to_owned()];
        for status in &self.statuses {
            let mut entry = format!("  {} ({})", status.id, status.label);
            if let Some(outcome) = status.outcome {
                entry.push_str(&format!(", {outcome}"));
            }
            if !status.enabled {
                entry.push_str(", disabled");
            }
            lines.push(entry);
        }
        for (name, outcome) in [
            ("complete", TaskOutcome::Completed),
            ("cancel", TaskOutcome::Cancelled),
        ] {
            match self.first_enabled_status_with_outcome(outcome) {
                Some(id) => lines.push(format!("{name} -> {}", id.as_str())),
                None => lines.push(format!(
                    "{name} is unavailable: add an enabled [[statuses]] entry with outcome = \"{outcome}\" to use todoing {name}"
                )),
            }
        }
        match self.first_enabled_status_without_outcome() {
            Some(id) => lines.push(format!("reopen -> {}", id.as_str())),
            None => lines.push(
                "reopen is unavailable: add an enabled [[statuses]] entry without an outcome to use todoing reopen"
                    .to_owned(),
            ),
        }
        lines
    }

    /// The single shared serialization of the config for JSON surfaces:
    /// `todoing config --json` `data` and the API `store.info` `config` are
    /// produced here so they can never drift.
    pub fn to_json(&self) -> serde_json::Value {
        let mut value =
            serde_json::to_value(self).expect("project config always serializes to JSON");
        value
            .as_object_mut()
            .expect("project config serializes to an object")
            .insert("status_hint".to_owned(), self.status_hint());
        value
    }
}

/// Cancellation policy enforced by the task repository for every entry point.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyConfig {
    #[serde(default = "default_require_cancel_reason")]
    pub require_cancel_reason: bool,
    #[serde(default = "default_max_cancel_reason_len")]
    pub max_cancel_reason_len: usize,
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            require_cancel_reason: default_require_cancel_reason(),
            max_cancel_reason_len: default_max_cancel_reason_len(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockConfig {
    #[serde(default = "default_lease_seconds")]
    pub lease_seconds: u64,
    #[serde(default = "default_heartbeat_seconds")]
    pub heartbeat_seconds: u64,
    #[serde(default = "default_recovery_grace_seconds")]
    pub recovery_grace_seconds: u64,
}

impl Default for LockConfig {
    fn default() -> Self {
        Self {
            lease_seconds: default_lease_seconds(),
            heartbeat_seconds: default_heartbeat_seconds(),
            recovery_grace_seconds: default_recovery_grace_seconds(),
        }
    }
}

fn default_lease_seconds() -> u64 {
    300
}
fn default_heartbeat_seconds() -> u64 {
    60
}
fn default_recovery_grace_seconds() -> u64 {
    60
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusDefinition {
    pub id: String,
    pub label: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TaskOutcome>,
}

impl StatusDefinition {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            enabled: true,
            outcome: None,
        }
    }

    pub fn with_outcome(
        id: impl Into<String>,
        label: impl Into<String>,
        outcome: TaskOutcome,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            enabled: true,
            outcome: Some(outcome),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusTransition {
    pub from: String,
    pub to: String,
}

impl StatusTransition {
    pub fn new(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigError {
    Parse(String),
    Serialize(String),
    UnsupportedFormatVersion(u32),
    NoStatuses,
    NoEnabledStatuses,
    DuplicateStatusId(String),
    InvalidStatusId(String),
    EmptyStatusLabel(String),
    InvalidLockSettings(String),
    InvalidPolicySettings(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(message) => write!(formatter, "Invalid TOML configuration: {message}"),
            Self::Serialize(message) => {
                write!(formatter, "Cannot serialize configuration: {message}")
            }
            Self::UnsupportedFormatVersion(version) => {
                write!(formatter, "Unsupported config format version: {version}")
            }
            Self::NoStatuses => formatter.write_str("At least one status must be configured"),
            Self::NoEnabledStatuses => formatter.write_str("At least one status must be enabled"),
            Self::DuplicateStatusId(id) => write!(formatter, "Duplicate status ID: {id}"),
            Self::InvalidStatusId(id) => write!(formatter, "Invalid status ID: {id}"),
            Self::EmptyStatusLabel(id) => write!(formatter, "Status label cannot be empty: {id}"),
            Self::InvalidLockSettings(message) => {
                write!(formatter, "Invalid lock settings: {message}")
            }
            Self::InvalidPolicySettings(message) => {
                write!(formatter, "Invalid policy settings: {message}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<ConfigError> for crate::domain::AppError {
    fn from(error: ConfigError) -> Self {
        Self::new(crate::domain::ErrorCode::ConfigInvalid, error.to_string())
    }
}
