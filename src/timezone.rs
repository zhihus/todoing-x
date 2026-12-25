use chrono::{DateTime, Duration, LocalResult, NaiveDateTime, Offset, TimeZone};
use chrono_tz::Tz;
use serde::Serialize;
use std::str::FromStr;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ResolvedLocalDateTime {
    pub requested_local: String,
    pub resolved_local: String,
    pub timezone_id: String,
    pub instant: String,
    pub resolution: LocalTimeResolution,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalTimeResolution {
    Exact,
    AmbiguousFirstOccurrence,
    GapShiftedForward,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimezoneError {
    SystemTimezoneUnavailable(String),
    InvalidTimezone(String),
    UnresolvableLocalTime(String),
    InvalidTimezoneConfig(String),
    Io(String),
}

impl std::fmt::Display for TimezoneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SystemTimezoneUnavailable(message) => {
                write!(
                    f,
                    "Cannot reliably determine the system IANA timezone: {message}"
                )
            }
            Self::InvalidTimezone(value) => write!(f, "Unknown IANA timezone: {value}"),
            Self::UnresolvableLocalTime(value) => {
                write!(f, "Cannot resolve local date-time: {value}")
            }
            Self::InvalidTimezoneConfig(message) => {
                write!(f, "Invalid project timezone configuration: {message}")
            }
            Self::Io(message) => write!(f, "Timezone configuration I/O error: {message}"),
        }
    }
}

impl std::error::Error for TimezoneError {}

pub fn detect_system_timezone() -> Result<String, TimezoneError> {
    let value = iana_time_zone::get_timezone()
        .map_err(|error| TimezoneError::SystemTimezoneUnavailable(error.to_string()))?;
    parse_timezone(&value)?;
    Ok(value)
}

pub fn parse_timezone(value: &str) -> Result<Tz, TimezoneError> {
    Tz::from_str(value).map_err(|_| TimezoneError::InvalidTimezone(value.to_owned()))
}

pub fn resolve_local_datetime(
    timezone_id: &str,
    local: NaiveDateTime,
) -> Result<ResolvedLocalDateTime, TimezoneError> {
    let timezone = parse_timezone(timezone_id)?;
    let requested_local = local.format("%Y-%m-%dT%H:%M:%S%.f").to_string();

    let (resolved, resolution) = match timezone.from_local_datetime(&local) {
        LocalResult::Single(value) => (value, LocalTimeResolution::Exact),
        LocalResult::Ambiguous(first, second) => {
            let first = if first.timestamp() <= second.timestamp() {
                first
            } else {
                second
            };
            (first, LocalTimeResolution::AmbiguousFirstOccurrence)
        }
        LocalResult::None => {
            let before = find_valid_local(&timezone, local, -1, &requested_local)?;
            let after = find_valid_local(&timezone, local, 1, &requested_local)?;
            let gap_seconds =
                after.offset().fix().local_minus_utc() - before.offset().fix().local_minus_utc();
            if gap_seconds <= 0 {
                return Err(TimezoneError::UnresolvableLocalTime(requested_local));
            }
            let shifted = local
                .checked_add_signed(Duration::seconds(i64::from(gap_seconds)))
                .ok_or_else(|| TimezoneError::UnresolvableLocalTime(requested_local.clone()))?;
            let value = match timezone.from_local_datetime(&shifted) {
                LocalResult::Single(value) => value,
                LocalResult::Ambiguous(first, second) => {
                    if first.timestamp() <= second.timestamp() {
                        first
                    } else {
                        second
                    }
                }
                LocalResult::None => {
                    return Err(TimezoneError::UnresolvableLocalTime(requested_local));
                }
            };
            (value, LocalTimeResolution::GapShiftedForward)
        }
    };

    Ok(ResolvedLocalDateTime {
        requested_local,
        resolved_local: resolved
            .naive_local()
            .format("%Y-%m-%dT%H:%M:%S%.f")
            .to_string(),
        timezone_id: timezone_id.to_owned(),
        instant: resolved.to_rfc3339(),
        resolution,
    })
}

fn find_valid_local(
    timezone: &Tz,
    local: NaiveDateTime,
    direction: i64,
    original: &str,
) -> Result<DateTime<Tz>, TimezoneError> {
    for minute in 1..=24 * 60 {
        let candidate = local
            .checked_add_signed(Duration::minutes(minute * direction))
            .ok_or_else(|| TimezoneError::UnresolvableLocalTime(original.to_owned()))?;
        match timezone.from_local_datetime(&candidate) {
            LocalResult::Single(value) => return Ok(value),
            LocalResult::Ambiguous(first, second) => {
                return Ok(if first.timestamp() <= second.timestamp() {
                    first
                } else {
                    second
                });
            }
            LocalResult::None => {}
        }
    }
    Err(TimezoneError::UnresolvableLocalTime(original.to_owned()))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectTimezoneConfig {
    pub format_version: u32,
    pub project_timezone_id: String,
    pub system_timezone_id_at_init: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProjectTimezoneStatus {
    pub project_timezone_id: String,
    pub system_timezone_id_at_init: Option<String>,
    pub current_system_timezone_id: Option<String>,
    pub system_timezone_changed: bool,
    pub warning: Option<String>,
}

impl ProjectTimezoneConfig {
    pub fn validate(&self) -> Result<(), TimezoneError> {
        if self.format_version != 1 {
            return Err(TimezoneError::InvalidTimezoneConfig(format!(
                "unsupported format_version {}",
                self.format_version
            )));
        }
        parse_timezone(&self.project_timezone_id)?;
        if let Some(value) = &self.system_timezone_id_at_init {
            parse_timezone(value)?;
        }
        Ok(())
    }
}

pub fn initialize_project_timezone(
    root: &std::path::Path,
    requested_timezone_id: Option<&str>,
) -> Result<ProjectTimezoneConfig, TimezoneError> {
    use std::io::Write;

    let directory = root.join(".todoing");
    std::fs::create_dir_all(&directory).map_err(|error| TimezoneError::Io(error.to_string()))?;
    let path = directory.join("timezone.toml");

    if path.exists() {
        let existing = read_project_timezone(root)?
            .ok_or_else(|| TimezoneError::InvalidTimezoneConfig("file disappeared".into()))?;
        if requested_timezone_id.is_some_and(|requested| requested != existing.project_timezone_id)
        {
            return Err(TimezoneError::InvalidTimezoneConfig(format!(
                "existing project timezone is {}; refusing to replace it",
                existing.project_timezone_id
            )));
        }
        return Ok(existing);
    }

    let detected_system_timezone = detect_system_timezone().ok();
    let project_timezone_id = match requested_timezone_id {
        Some(value) => {
            parse_timezone(value)?;
            value.to_owned()
        }
        None => detected_system_timezone.clone().ok_or_else(|| {
            TimezoneError::SystemTimezoneUnavailable(
                "pass --timezone-id with an IANA timezone such as Europe/Berlin".into(),
            )
        })?,
    };

    let config = ProjectTimezoneConfig {
        format_version: 1,
        project_timezone_id,
        system_timezone_id_at_init: detected_system_timezone,
    };
    config.validate()?;
    let source = toml::to_string_pretty(&config)
        .map_err(|error| TimezoneError::InvalidTimezoneConfig(error.to_string()))?;
    let mut temporary = tempfile::NamedTempFile::new_in(&directory)
        .map_err(|error| TimezoneError::Io(error.to_string()))?;
    temporary
        .write_all(source.as_bytes())
        .map_err(|error| TimezoneError::Io(error.to_string()))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| TimezoneError::Io(error.to_string()))?;
    match temporary.persist_noclobber(&path) {
        Ok(_) => Ok(config),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let existing = read_project_timezone(root)?
                .ok_or_else(|| TimezoneError::InvalidTimezoneConfig("file disappeared".into()))?;
            if existing.project_timezone_id != config.project_timezone_id {
                return Err(TimezoneError::InvalidTimezoneConfig(
                    "another initializer selected a different project timezone".into(),
                ));
            }
            Ok(existing)
        }
        Err(error) => Err(TimezoneError::Io(error.error.to_string())),
    }
}

pub fn read_project_timezone(
    root: &std::path::Path,
) -> Result<Option<ProjectTimezoneConfig>, TimezoneError> {
    let path = root.join(".todoing").join("timezone.toml");
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(TimezoneError::Io(error.to_string())),
    };
    let config: ProjectTimezoneConfig = toml::from_str(&source)
        .map_err(|error| TimezoneError::InvalidTimezoneConfig(error.to_string()))?;
    config.validate()?;
    Ok(Some(config))
}

pub fn project_timezone_status(
    root: &std::path::Path,
) -> Result<Option<ProjectTimezoneStatus>, TimezoneError> {
    let Some(config) = read_project_timezone(root)? else {
        return Ok(None);
    };
    let current = detect_system_timezone().ok();
    Ok(Some(build_timezone_status(config, current)))
}

fn build_timezone_status(
    config: ProjectTimezoneConfig,
    current_system_timezone_id: Option<String>,
) -> ProjectTimezoneStatus {
    let system_timezone_changed = matches!(
        (&config.system_timezone_id_at_init, &current_system_timezone_id),
        (Some(initial), Some(current)) if initial != current
    );
    let warning = system_timezone_changed.then(|| {
        format!(
            "System timezone changed from {} to {}. Project timezone remains {} and was not changed automatically.",
            config.system_timezone_id_at_init.as_deref().unwrap_or_default(),
            current_system_timezone_id.as_deref().unwrap_or_default(),
            config.project_timezone_id
        )
    });
    ProjectTimezoneStatus {
        project_timezone_id: config.project_timezone_id,
        system_timezone_id_at_init: config.system_timezone_id_at_init,
        current_system_timezone_id,
        system_timezone_changed,
        warning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(value: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    #[test]
    fn timezone_change_warning_does_not_change_project_timezone() {
        let config = ProjectTimezoneConfig {
            format_version: 1,
            project_timezone_id: "Europe/Berlin".into(),
            system_timezone_id_at_init: Some("Europe/Berlin".into()),
        };
        let status = build_timezone_status(config, Some("America/New_York".into()));
        assert!(status.system_timezone_changed);
        assert_eq!(status.project_timezone_id, "Europe/Berlin");
        assert!(
            status
                .warning
                .unwrap()
                .contains("was not changed automatically")
        );
    }

    #[test]
    fn initializes_and_reads_project_timezone_configuration() {
        let root = tempfile::tempdir().unwrap();
        let config = initialize_project_timezone(root.path(), Some("Europe/Berlin")).unwrap();
        assert_eq!(config.project_timezone_id, "Europe/Berlin");
        assert_eq!(read_project_timezone(root.path()).unwrap(), Some(config));
    }

    #[test]
    fn rejects_invalid_explicit_project_timezone() {
        let root = tempfile::tempdir().unwrap();
        assert!(matches!(
            initialize_project_timezone(root.path(), Some("Not/A_Timezone")),
            Err(TimezoneError::InvalidTimezone(_))
        ));
        assert!(!root.path().join(".todoing/timezone.toml").exists());
    }

    #[test]
    fn detects_a_valid_system_iana_timezone() {
        let timezone = detect_system_timezone().unwrap();
        parse_timezone(&timezone).unwrap();
    }

    #[test]
    fn resolves_normal_local_time_without_adjustment() {
        let result = resolve_local_datetime("Europe/Berlin", local("2027-02-15T12:30:00")).unwrap();
        assert_eq!(result.resolution, LocalTimeResolution::Exact);
        assert_eq!(result.resolved_local, "2027-02-15T12:30:00");
        assert_eq!(result.instant, "2027-02-15T12:30:00+01:00");
    }

    #[test]
    fn shifts_nonexistent_dst_time_by_the_exact_gap() {
        let result = resolve_local_datetime("Europe/Berlin", local("2027-03-28T02:30:00")).unwrap();
        assert_eq!(result.resolution, LocalTimeResolution::GapShiftedForward);
        assert_eq!(result.resolved_local, "2027-03-28T03:30:00");
        assert_eq!(result.instant, "2027-03-28T03:30:00+02:00");
    }

    #[test]
    fn chooses_first_occurrence_of_ambiguous_dst_time() {
        let result = resolve_local_datetime("Europe/Berlin", local("2027-10-31T02:30:00")).unwrap();
        assert_eq!(
            result.resolution,
            LocalTimeResolution::AmbiguousFirstOccurrence
        );
        assert_eq!(result.instant, "2027-10-31T02:30:00+02:00");
    }

    #[test]
    fn supports_non_hour_dst_gaps() {
        let result =
            resolve_local_datetime("Australia/Lord_Howe", local("2027-10-03T02:15:00")).unwrap();
        assert_eq!(result.resolution, LocalTimeResolution::GapShiftedForward);
        assert_eq!(result.resolved_local, "2027-10-03T02:45:00");
    }

    #[test]
    fn rejects_unknown_timezone_instead_of_guessing() {
        assert!(matches!(
            parse_timezone("Not/A_Timezone"),
            Err(TimezoneError::InvalidTimezone(_))
        ));
    }
}
