use super::{ConfigError, PolicyConfig, ProjectConfig, StatusDefinition, StatusTransition};
use crate::domain::TaskOutcome;

fn sample() -> ProjectConfig {
    ProjectConfig {
        format_version: 1,
        locking: Default::default(),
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

#[test]
fn default_configuration_is_generic_and_valid() {
    let config = ProjectConfig::default();
    config.validate().unwrap();
    assert_eq!(config.statuses[0].id, "todo");
    assert_eq!(config.statuses[2].outcome, Some(TaskOutcome::Completed));
    // The deprecated [[transitions]] key stays parseable but no longer gates
    // movement, so the default configuration simply keeps its entries.
    assert_eq!(config.transitions.len(), 2);
}

#[test]
fn toml_round_trip_preserves_statuses_transitions_and_lock_settings() {
    let original = sample();
    let raw = original.to_toml().unwrap();
    let parsed = ProjectConfig::from_toml(&raw).unwrap();
    assert_eq!(parsed, original);
}

#[test]
fn rejects_unsupported_format_version() {
    let raw = sample()
        .to_toml()
        .unwrap()
        .replace("format_version = 1", "format_version = 2");
    assert!(matches!(
        ProjectConfig::from_toml(&raw),
        Err(ConfigError::UnsupportedFormatVersion(2))
    ));
}

#[test]
fn rejects_duplicate_status_ids() {
    let mut config = sample();
    config
        .statuses
        .push(StatusDefinition::new("todo", "Duplicate"));
    assert!(matches!(
        config.validate(),
        Err(ConfigError::DuplicateStatusId(_))
    ));
}

#[test]
fn rejects_invalid_status_ids() {
    let mut config = sample();
    config.statuses[0].id = "In Progress".into();
    assert!(matches!(
        config.validate(),
        Err(ConfigError::InvalidStatusId(_))
    ));
}

#[test]
fn rejects_empty_status_labels() {
    let mut config = sample();
    config.statuses[0].label = "  ".into();
    assert!(matches!(
        config.validate(),
        Err(ConfigError::EmptyStatusLabel(_))
    ));
}

#[test]
fn loads_config_with_unknown_transition_endpoints() {
    let mut config = sample();
    config
        .transitions
        .push(StatusTransition::new("missing", "done"));
    assert!(config.validate().is_ok());
    let raw = config.to_toml().unwrap();
    let parsed = ProjectConfig::from_toml(&raw).unwrap();
    assert_eq!(parsed.transitions, config.transitions);
}

#[test]
fn loads_config_with_transitions_into_disabled_statuses() {
    let mut config = sample();
    config.statuses[1].enabled = false;
    assert!(config.validate().is_ok());
}

#[test]
fn loads_config_with_self_and_duplicate_transitions() {
    let mut config = sample();
    config
        .transitions
        .push(StatusTransition::new("todo", "todo"));
    config
        .transitions
        .push(StatusTransition::new("todo", "in_progress"));
    assert!(config.validate().is_ok());
}

#[test]
fn config_serialization_keeps_deprecated_transitions_key() {
    let mut config = sample();
    // A stale duplicate must not block serialization: the deprecated key is
    // written back unchanged.
    config
        .transitions
        .push(StatusTransition::new("todo", "in_progress"));
    let raw = config.to_toml().unwrap();
    assert!(raw.contains("[[transitions]]"));
    assert!(raw.contains("from = \"todo\""));
    let value = serde_json::to_value(&config).unwrap();
    assert_eq!(value["transitions"].as_array().unwrap().len(), 3);
    assert_eq!(value["transitions"][2]["from"], "todo");
    assert_eq!(value["transitions"][2]["to"], "in_progress");
}

#[test]
fn rejects_configurations_without_enabled_statuses() {
    let mut config = sample();
    for status in &mut config.statuses {
        status.enabled = false;
    }
    assert!(matches!(
        config.validate(),
        Err(ConfigError::NoEnabledStatuses)
    ));
}

#[test]
fn validates_lock_timing_relationship() {
    let mut config = sample();
    config.locking.lease_seconds = 120;
    config.locking.heartbeat_seconds = 39;
    assert!(config.validate().is_ok());

    config.locking.heartbeat_seconds = 40;
    assert!(matches!(
        config.validate(),
        Err(ConfigError::InvalidLockSettings(_))
    ));
}

#[test]
fn rejects_unknown_toml_fields() {
    let raw = sample().to_toml().unwrap() + "\nunknown = true\n";
    assert!(matches!(
        ProjectConfig::from_toml(&raw),
        Err(ConfigError::Parse(_))
    ));
}

#[test]
fn omitted_optional_fields_use_documented_defaults() {
    let raw = r#"
format_version = 1

[[statuses]]
id = "open"
label = "Open"
"#;
    let config = ProjectConfig::from_toml(raw).unwrap();
    assert!(config.statuses[0].enabled);
    assert_eq!(config.statuses[0].outcome, None);
    assert!(config.transitions.is_empty());
    assert_eq!(config.locking.lease_seconds, 300);
    assert_eq!(config.locking.heartbeat_seconds, 60);
    assert_eq!(config.locking.recovery_grace_seconds, 60);
}

#[test]
fn enabled_ids_and_declaration_order_follow_custom_configuration() {
    let config = ProjectConfig::from_toml(
        r#"format_version = 1

[[statuses]]
id = "backlog"
label = "Backlog"

[[statuses]]
id = "in_progress"
label = "In Progress"

[[statuses]]
id = "completed"
label = "Completed"
outcome = "completed"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"

[[statuses]]
id = "archived"
label = "Archived"
enabled = false

[[transitions]]
from = "backlog"
to = "in_progress"

[[transitions]]
from = "in_progress"
to = "backlog"

[[transitions]]
from = "in_progress"
to = "completed"

[[transitions]]
from = "completed"
to = "in_progress"

[[transitions]]
from = "backlog"
to = "cancelled"

[[transitions]]
from = "in_progress"
to = "cancelled"

[[transitions]]
from = "completed"
to = "cancelled"
"#,
    )
    .unwrap();

    // Disabled ids stay out of the enabled list, configuration order is kept.
    assert_eq!(
        config.enabled_status_ids(),
        vec!["backlog", "in_progress", "completed", "cancelled"]
    );
    // Disabled entries keep their declared board position.
    assert_eq!(config.statuses.len(), 5);
    assert_eq!(
        config
            .statuses
            .iter()
            .position(|status| status.id == "archived"),
        Some(4)
    );
}

#[test]
fn synonym_resolution_prefers_enabled_status_over_earlier_disabled() {
    let mut config = sample();
    // A disabled completed-outcome status declared before the enabled one
    // must never win the resolution (D1: first *enabled* status).
    let mut disabled_done = StatusDefinition::with_outcome("done", "Done", TaskOutcome::Completed);
    disabled_done.enabled = false;
    config.statuses.insert(0, disabled_done);
    // Disable the sample board's own completed status so done2 is the only
    // enabled candidate.
    config.statuses[3].enabled = false;
    config.statuses.push(StatusDefinition::with_outcome(
        "done2",
        "Done 2",
        TaskOutcome::Completed,
    ));

    let resolved = config.first_enabled_status_with_outcome(TaskOutcome::Completed);
    assert_eq!(
        resolved.map(|id| id.as_str().to_owned()).as_deref(),
        Some("done2")
    );
}

#[test]
fn synonym_resolution_yields_none_when_outcome_exists_only_in_disabled_status() {
    let mut config = sample();
    // The sample board's only completed-outcome status, disabled: the
    // resolution must yield None (the operation layer then refuses with
    // target_status_unavailable).
    config.statuses[2].enabled = false;
    assert_eq!(
        config.first_enabled_status_with_outcome(TaskOutcome::Completed),
        None
    );
}
