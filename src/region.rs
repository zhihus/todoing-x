use serde::Serialize;
use std::{collections::HashSet, sync::OnceLock};

/// Result of best-effort system region discovery.
///
/// Locale-derived values are candidates only. They are never authoritative
/// country settings and must be confirmed before being persisted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct SystemRegionDetection {
    pub country_code: Option<String>,
    pub subdivision_code: Option<String>,
    pub source: Option<String>,
    pub confidence: RegionConfidence,
    pub status: RegionDetectionStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionConfidence {
    Explicit,
    Candidate,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionDetectionStatus {
    Detected,
    Candidate,
    Unknown,
    Unsupported,
}

/// Detect a country candidate from the process locale exposed by the OS.
///
/// Rust's standard library has no cross-platform API for the OS' independent
/// country/region setting. Environment locale values are therefore explicitly
/// marked as candidates. No default locale, timezone, IP or geolocation
/// fallback is used.
pub fn detect_system_region() -> SystemRegionDetection {
    #[cfg(windows)]
    if let Some(country) = windows_explicit_country() {
        return SystemRegionDetection {
            country_code: Some(country),
            subdivision_code: None,
            source: Some("windows:user_default_geo_name".into()),
            confidence: RegionConfidence::Explicit,
            status: RegionDetectionStatus::Detected,
        };
    }

    detect_region_from_locale_sources(locale_sources())
}

fn detect_region_from_locale_sources(
    sources: impl IntoIterator<Item = (String, String)>,
) -> SystemRegionDetection {
    for (name, value) in sources {
        if let Some(country) = country_from_locale(&value).filter(|code| is_iso_country_code(code))
        {
            return SystemRegionDetection {
                country_code: Some(country),
                subdivision_code: None,
                source: Some(name),
                confidence: RegionConfidence::Candidate,
                status: RegionDetectionStatus::Candidate,
            };
        }
    }

    SystemRegionDetection {
        country_code: None,
        subdivision_code: None,
        source: None,
        confidence: RegionConfidence::None,
        status: RegionDetectionStatus::Unknown,
    }
}

const ISO_3166_1_ALPHA2: &str = "AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW";

pub fn is_iso_country_code(value: &str) -> bool {
    ISO_3166_1_ALPHA2
        .split_ascii_whitespace()
        .any(|code| code == value)
}

#[derive(serde::Deserialize)]
struct IsoSubdivisionCodeRegistry {
    format_version: u32,
    codes: Vec<String>,
}

#[derive(serde::Deserialize)]
struct NagerSubdivisionRegistry {
    format_version: u32,
    providers: Vec<NagerSubdivisionProvider>,
}

#[derive(serde::Deserialize)]
struct NagerSubdivisionProvider {
    country_code: String,
    subdivisions: Vec<String>,
}

#[derive(serde::Deserialize)]
struct RussianRegionalRegistry {
    format_version: u32,
    supported_subdivisions: Vec<RussianSupportedSubdivision>,
}

#[derive(serde::Deserialize)]
struct RussianSupportedSubdivision {
    subdivision_code: String,
}

fn iso_subdivision_codes() -> &'static HashSet<String> {
    static CODES: OnceLock<HashSet<String>> = OnceLock::new();
    CODES.get_or_init(|| {
        let registry: IsoSubdivisionCodeRegistry =
            serde_json::from_str(include_str!("../data/region/iso-3166-2.json"))
                .expect("embedded ISO 3166-2 registry must be valid JSON");
        assert_eq!(
            registry.format_version, 1,
            "unsupported ISO registry format"
        );
        registry.codes.into_iter().collect()
    })
}

fn nager_subdivision_codes() -> &'static HashSet<String> {
    static CODES: OnceLock<HashSet<String>> = OnceLock::new();
    CODES.get_or_init(|| {
        let registry: NagerSubdivisionRegistry =
            serde_json::from_str(include_str!("../data/region/nager-subdivisions.json"))
                .expect("embedded Nager subdivision registry must be valid JSON");
        assert_eq!(
            registry.format_version, 1,
            "unsupported Nager registry format"
        );
        registry
            .providers
            .into_iter()
            .flat_map(|provider| {
                let prefix = format!("{}-", provider.country_code);
                provider
                    .subdivisions
                    .into_iter()
                    .filter(move |code| code.starts_with(&prefix))
            })
            .collect()
    })
}

fn russian_regional_subdivision_codes() -> &'static HashSet<String> {
    static CODES: OnceLock<HashSet<String>> = OnceLock::new();
    CODES.get_or_init(|| {
        let registry: RussianRegionalRegistry =
            serde_json::from_str(include_str!("../data/region/russia-regional-rules.json"))
                .expect("embedded Russian regional rules must be valid JSON");
        assert_eq!(
            registry.format_version, 1,
            "unsupported Russian regional rules format"
        );
        registry
            .supported_subdivisions
            .into_iter()
            .map(|subdivision| subdivision.subdivision_code)
            .collect()
    })
}

/// Check the ISO 3166-2 syntax and country prefix without consulting the registry.
pub fn has_iso_subdivision_code_format(country_code: &str, subdivision_code: &str) -> bool {
    let Some(suffix) = subdivision_code.strip_prefix(&format!("{country_code}-")) else {
        return false;
    };
    (1..=3).contains(&suffix.len())
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

/// Check exact membership in the pinned ISO 3166-2 registry.
pub fn is_iso_subdivision_code(country_code: &str, subdivision_code: &str) -> bool {
    has_iso_subdivision_code_format(country_code, subdivision_code)
        && iso_subdivision_codes().contains(subdivision_code)
}

/// Check the intersection of ISO 3166-2 and the pinned Nager.Date provider registry.
pub fn is_nager_subdivision_supported(country_code: &str, subdivision_code: &str) -> bool {
    is_iso_subdivision_code(country_code, subdivision_code)
        && nager_subdivision_codes().contains(subdivision_code)
}

/// Check support from any pinned regional calendar provider.
pub fn is_calendar_subdivision_supported(country_code: &str, subdivision_code: &str) -> bool {
    is_iso_subdivision_code(country_code, subdivision_code)
        && (is_nager_subdivision_supported(country_code, subdivision_code)
            || is_russian_regional_subdivision_supported(country_code, subdivision_code))
}

/// Check support from the pinned Jollyday-derived Russian regional rules.
pub fn is_russian_regional_subdivision_supported(
    country_code: &str,
    subdivision_code: &str,
) -> bool {
    country_code == "RU" && russian_regional_subdivision_codes().contains(subdivision_code)
}

#[cfg(windows)]
fn windows_explicit_country() -> Option<String> {
    // GetUserDefaultGeoName reads the Windows Region setting, not the UI language.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultGeoName(geo_name: *mut u16, geo_name_count: i32) -> i32;
    }
    let mut buffer = [0u16; 8];
    // SAFETY: buffer is writable and its length is passed to the Win32 API.
    let written = unsafe { GetUserDefaultGeoName(buffer.as_mut_ptr(), buffer.len() as i32) };
    if written < 3 {
        return None;
    }
    let country = String::from_utf16(&buffer[..2]).ok()?.to_ascii_uppercase();
    is_iso_country_code(&country).then_some(country)
}

fn locale_sources() -> Vec<(String, String)> {
    if let Ok(value) = std::env::var("LC_ALL") {
        return vec![("env:LC_ALL".into(), value)];
    }

    #[allow(unused_mut)]
    let mut values: Vec<(String, String)> = ["LC_ADDRESS", "LC_MESSAGES", "LANG", "LANGUAGE"]
        .into_iter()
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| (format!("env:{name}"), value))
        })
        .collect();

    #[cfg(target_os = "linux")]
    for path in ["/etc/locale.conf", "/etc/default/locale"] {
        if let Ok(source) = std::fs::read_to_string(path) {
            for line in source.lines() {
                let Some((name, raw)) = line.split_once('=') else {
                    continue;
                };
                let name = name.trim();
                if matches!(name, "LC_ALL" | "LC_ADDRESS" | "LC_MESSAGES" | "LANG") {
                    let value = raw.trim().trim_matches('"').trim_matches('\'');
                    values.push((format!("system:{path}:{name}"), value.to_owned()));
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    if let Ok(output) = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLocale"])
        .output()
        && output.status.success()
        && let Ok(value) = String::from_utf8(output.stdout)
    {
        values.push(("macos:AppleLocale".into(), value.trim().to_owned()));
    }

    values
}

fn country_from_locale(raw: &str) -> Option<String> {
    // LANGUAGE may contain a colon-separated preference list.
    for locale in raw.split(':') {
        let locale = locale.trim();
        if locale.is_empty()
            || locale.eq_ignore_ascii_case("C")
            || locale.eq_ignore_ascii_case("POSIX")
        {
            continue;
        }

        // Accept POSIX locale (ll_CC.encoding@modifier) and BCP 47 (ll-CC).
        let without_modifier = locale.split('@').next().unwrap_or(locale);
        let without_encoding = without_modifier
            .split('.')
            .next()
            .unwrap_or(without_modifier);
        let normalized = without_encoding.replace('_', "-");
        let mut subtags = normalized.split('-');
        let language = subtags.next().unwrap_or_default();
        if language.len() < 2 || !language.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            continue;
        }

        for subtag in subtags {
            if subtag.len() == 2 && subtag.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                return Some(subtag.to_ascii_uppercase());
            }
            // A three-digit UN M.49 region is not an ISO 3166-1 alpha-2 code.
            if subtag.len() == 4 && subtag.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                continue;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_posix_locale_as_unconfirmed_candidate() {
        assert_eq!(country_from_locale("de_DE.UTF-8"), Some("DE".into()));
        let parsed = country_from_locale("en_US@euro");
        assert_eq!(parsed, Some("US".into()));
    }

    #[test]
    fn pinned_subdivision_registries_require_exact_iso_and_nager_membership() {
        assert!(is_iso_subdivision_code("IT", "IT-21"));
        assert!(is_iso_subdivision_code("ES", "ES-CE"));
        assert!(!is_iso_subdivision_code("IT", "IT-999"));
        assert!(!is_iso_subdivision_code("MZ", "MZ-CD"));
        assert!(!is_iso_subdivision_code("KR", "KR-51"));

        assert!(is_nager_subdivision_supported("IT", "IT-21"));
        assert!(!is_nager_subdivision_supported("ES", "ES-CE"));
        assert!(!is_nager_subdivision_supported("MZ", "MZ-CD"));
        assert!(!is_nager_subdivision_supported("KR", "KR-51"));

        assert!(is_iso_subdivision_code("RU", "RU-CU"));
        assert!(is_iso_subdivision_code("RU", "RU-AD"));
        assert!(!is_nager_subdivision_supported("RU", "RU-CU"));
        assert!(is_russian_regional_subdivision_supported("RU", "RU-CU"));
        assert!(!is_russian_regional_subdivision_supported("RU", "RU-AD"));
        assert!(!is_russian_regional_subdivision_supported("RU", "RU-TA"));
        assert!(!is_russian_regional_subdivision_supported("RU", "RU-BA"));
        assert!(is_calendar_subdivision_supported("RU", "RU-CU"));
        assert!(!is_calendar_subdivision_supported("RU", "RU-TA"));

        assert_eq!(iso_subdivision_codes().len(), 5046);
        assert_eq!(nager_subdivision_codes().len(), 308);
        assert_eq!(
            iso_subdivision_codes()
                .iter()
                .filter(|code| code.starts_with("RU-"))
                .count(),
            83
        );
        assert_eq!(russian_regional_subdivision_codes().len(), 8);
    }

    #[test]
    fn parses_bcp47_locale_region() {
        assert_eq!(country_from_locale("sr-Latn-RS"), Some("RS".into()));
        assert_eq!(country_from_locale("zh-Hant-TW"), Some("TW".into()));
        assert!(is_iso_country_code("ES"));
        assert!(!is_iso_country_code("ZZ"));
    }

    #[test]
    fn does_not_infer_country_from_language_or_numeric_region() {
        assert_eq!(country_from_locale("en"), None);
        assert_eq!(country_from_locale("en-419"), None);
        assert_eq!(country_from_locale("C.UTF-8"), None);
        assert_eq!(country_from_locale("POSIX"), None);
    }

    #[test]
    fn locale_detection_returns_unconfirmed_candidate_with_source() {
        let result =
            detect_region_from_locale_sources([("env:LC_ALL".into(), "de_DE.UTF-8".into())]);
        assert_eq!(result.country_code.as_deref(), Some("DE"));
        assert_eq!(result.source.as_deref(), Some("env:LC_ALL"));
        assert_eq!(result.confidence, RegionConfidence::Candidate);
        assert_eq!(result.status, RegionDetectionStatus::Candidate);
    }

    #[test]
    fn locale_detection_skips_unmappable_values_and_reports_unknown() {
        let result = detect_region_from_locale_sources([
            ("env:LC_ALL".into(), "C.UTF-8".into()),
            ("env:LANG".into(), "en_419.UTF-8".into()),
            ("system:/etc/locale.conf:LANG".into(), "not-a-locale".into()),
        ]);
        assert_eq!(result.country_code, None);
        assert_eq!(result.source, None);
        assert_eq!(result.confidence, RegionConfidence::None);
        assert_eq!(result.status, RegionDetectionStatus::Unknown);
    }

    #[test]
    fn locale_detection_uses_first_valid_source_without_promoting_it() {
        let result = detect_region_from_locale_sources([
            ("env:LC_ADDRESS".into(), "not-a-locale".into()),
            ("env:LANG".into(), "es_ES.UTF-8".into()),
        ]);
        assert_eq!(result.country_code.as_deref(), Some("ES"));
        assert_eq!(result.source.as_deref(), Some("env:LANG"));
        assert_eq!(result.confidence, RegionConfidence::Candidate);
        assert_eq!(result.status, RegionDetectionStatus::Candidate);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectRegionConfig {
    pub format_version: u32,
    pub project_country_code: Option<String>,
    pub project_subdivision_code: Option<String>,
    pub system_region_at_init: SystemRegionDetection,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProjectRegionStatus {
    pub project_country_code: Option<String>,
    pub project_subdivision_code: Option<String>,
    pub current_system_region: SystemRegionDetection,
    pub system_region_changed: bool,
    pub warning: Option<String>,
}

impl ProjectRegionConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.format_version != 1 {
            return Err(format!(
                "unsupported region config format_version {}",
                self.format_version
            ));
        }
        if let Some(country) = &self.project_country_code
            && !is_iso_country_code(country)
        {
            return Err(format!(
                "invalid ISO 3166-1 alpha-2 country code: {country}"
            ));
        }
        if let Some(country) = &self.system_region_at_init.country_code
            && !is_iso_country_code(country)
        {
            return Err(format!(
                "invalid detected ISO 3166-1 alpha-2 country code: {country}"
            ));
        }
        if let Some(source) = &self.system_region_at_init.source
            && source.trim().is_empty()
        {
            return Err("system region detection source must not be empty".into());
        }
        if self.system_region_at_init.country_code.is_none()
            && self.system_region_at_init.subdivision_code.is_some()
        {
            return Err("detected subdivision requires a detected country code".into());
        }
        if let (Some(country), Some(subdivision)) = (
            self.system_region_at_init.country_code.as_deref(),
            self.system_region_at_init.subdivision_code.as_deref(),
        ) && !is_iso_subdivision_code(country, subdivision)
        {
            return Err(format!(
                "invalid detected ISO 3166-2 subdivision code: {subdivision}"
            ));
        }
        if let Some(subdivision) = &self.project_subdivision_code {
            let Some(country) = self.project_country_code.as_deref() else {
                return Err("subdivision requires an explicit project country code".into());
            };
            if !is_iso_subdivision_code(country, subdivision) {
                return Err(format!(
                    "invalid ISO 3166-2 subdivision code: {subdivision}"
                ));
            }
            if !is_calendar_subdivision_supported(country, subdivision) {
                return Err(format!(
                    "subdivision has no verified regional holiday provider coverage: {subdivision}"
                ));
            }
        }
        Ok(())
    }
}

pub fn initialize_project_region(
    root: &std::path::Path,
    requested_country_code: Option<&str>,
    requested_subdivision_code: Option<&str>,
) -> Result<ProjectRegionConfig, String> {
    use std::io::Write;

    let directory = root.join(".todoing");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let path = directory.join("region.toml");
    if path.exists() {
        let existing = read_project_region(root)?
            .ok_or_else(|| "region configuration file disappeared".to_string())?;
        if requested_country_code
            .is_some_and(|value| Some(value) != existing.project_country_code.as_deref())
            || requested_subdivision_code
                .is_some_and(|value| Some(value) != existing.project_subdivision_code.as_deref())
        {
            return Err(
                "existing project region is configured; refusing to replace it during init".into(),
            );
        }
        return Ok(existing);
    }

    let country = requested_country_code.map(str::to_ascii_uppercase);
    let subdivision = requested_subdivision_code.map(str::to_ascii_uppercase);
    let config = ProjectRegionConfig {
        format_version: 1,
        project_country_code: country,
        project_subdivision_code: subdivision,
        system_region_at_init: detect_system_region(),
    };
    config.validate()?;
    let source = toml::to_string_pretty(&config).map_err(|error| error.to_string())?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(&directory).map_err(|error| error.to_string())?;
    temporary
        .write_all(source.as_bytes())
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    match temporary.persist_noclobber(&path) {
        Ok(_) => Ok(config),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let existing = read_project_region(root)?
                .ok_or_else(|| "region configuration file disappeared".to_string())?;
            Ok(existing)
        }
        Err(error) => Err(error.error.to_string()),
    }
}

pub fn set_project_region(
    root: &std::path::Path,
    country_code: &str,
    subdivision_code: Option<&str>,
) -> Result<ProjectRegionConfig, String> {
    use std::io::Write;

    let existing = read_project_region(root)?;
    let config = ProjectRegionConfig {
        format_version: 1,
        project_country_code: Some(country_code.trim().to_ascii_uppercase()),
        project_subdivision_code: subdivision_code.map(|value| value.trim().to_ascii_uppercase()),
        system_region_at_init: existing
            .map(|value| value.system_region_at_init)
            .unwrap_or_else(detect_system_region),
    };
    config.validate()?;

    let directory = root.join(".todoing");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let path = directory.join("region.toml");
    let source = toml::to_string_pretty(&config).map_err(|error| error.to_string())?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(&directory).map_err(|error| error.to_string())?;
    temporary
        .write_all(source.as_bytes())
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    temporary
        .persist(&path)
        .map_err(|error| error.error.to_string())?;
    Ok(config)
}

pub fn read_project_region(root: &std::path::Path) -> Result<Option<ProjectRegionConfig>, String> {
    let path = root.join(".todoing").join("region.toml");
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let config: ProjectRegionConfig = toml::from_str(&source).map_err(|error| error.to_string())?;
    config.validate()?;
    Ok(Some(config))
}

pub fn project_region_status(
    root: &std::path::Path,
) -> Result<Option<ProjectRegionStatus>, String> {
    let Some(config) = read_project_region(root)? else {
        return Ok(None);
    };
    let current = detect_system_region();
    let initial = &config.system_region_at_init;
    let changed = initial.country_code != current.country_code
        || initial.subdivision_code != current.subdivision_code;
    let warning = changed.then(|| {
        format!(
            "System region changed from {:?} to {:?}. Project region remains unchanged.",
            initial.country_code, current.country_code
        )
    });
    Ok(Some(ProjectRegionStatus {
        project_country_code: config.project_country_code,
        project_subdivision_code: config.project_subdivision_code,
        current_system_region: current,
        system_region_changed: changed,
        warning,
    }))
}

#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn explicit_project_region_is_persisted_separately_from_system_candidate() {
        let root = tempfile::tempdir().unwrap();
        let config = initialize_project_region(root.path(), Some("es"), Some("ES-MD")).unwrap();
        assert_eq!(config.project_country_code.as_deref(), Some("ES"));
        assert_eq!(config.project_subdivision_code.as_deref(), Some("ES-MD"));
        let loaded = read_project_region(root.path()).unwrap().unwrap();
        assert_eq!(loaded, config);
    }

    #[test]
    fn locale_candidate_is_not_promoted_to_project_region() {
        let root = tempfile::tempdir().unwrap();
        let config = initialize_project_region(root.path(), None, None).unwrap();
        assert_eq!(config.project_country_code, None);
        assert_eq!(config.project_subdivision_code, None);
    }

    #[test]
    fn subdivision_requires_matching_explicit_country() {
        let root = tempfile::tempdir().unwrap();
        assert!(initialize_project_region(root.path(), None, Some("ES-MD")).is_err());
        assert!(initialize_project_region(root.path(), Some("US"), Some("ES-MD")).is_err());
    }

    #[test]
    fn rejects_iso_subdivision_without_nager_provider_support() {
        let root = tempfile::tempdir().unwrap();
        assert!(initialize_project_region(root.path(), Some("ES"), Some("ES-CE")).is_err());
    }

    #[test]
    fn accepts_only_russian_regions_with_verified_regional_rules() {
        let root = tempfile::tempdir().unwrap();
        let config = initialize_project_region(root.path(), Some("RU"), Some("RU-CU")).unwrap();
        assert_eq!(config.project_country_code.as_deref(), Some("RU"));
        assert_eq!(config.project_subdivision_code.as_deref(), Some("RU-CU"));

        let unsupported = tempfile::tempdir().unwrap();
        assert!(initialize_project_region(unsupported.path(), Some("RU"), Some("RU-AD")).is_err());

        let deferred = tempfile::tempdir().unwrap();
        assert!(initialize_project_region(deferred.path(), Some("RU"), Some("RU-TA")).is_err());
    }

    #[test]
    fn invalid_country_code_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        assert!(initialize_project_region(root.path(), Some("ZZ"), None).is_err());
    }

    #[test]
    fn explicit_region_set_updates_project_region_and_preserves_system_baseline() {
        let root = tempfile::tempdir().unwrap();
        let initial = initialize_project_region(root.path(), Some("ES"), None).unwrap();
        let updated = set_project_region(root.path(), "ES", Some("ES-MD")).unwrap();
        assert_eq!(updated.project_country_code.as_deref(), Some("ES"));
        assert_eq!(updated.project_subdivision_code.as_deref(), Some("ES-MD"));
        assert_eq!(updated.system_region_at_init, initial.system_region_at_init);
        assert_eq!(read_project_region(root.path()).unwrap().unwrap(), updated);
    }

    #[test]
    fn explicit_region_set_rejects_invalid_codes_without_overwriting_current_region() {
        let root = tempfile::tempdir().unwrap();
        let initial = set_project_region(root.path(), "ES", Some("ES-MD")).unwrap();
        assert!(set_project_region(root.path(), "ES", Some("ES-@@")).is_err());
        assert_eq!(read_project_region(root.path()).unwrap().unwrap(), initial);
    }

    #[test]
    fn rejects_invalid_system_region_baseline_without_persisting_it() {
        let root = tempfile::tempdir().unwrap();
        let mut config = initialize_project_region(root.path(), Some("ES"), None).unwrap();
        config.system_region_at_init.country_code = Some("ZZ".into());
        let error = config.validate().unwrap_err();
        assert!(error.contains("detected ISO 3166-1"));
    }

    #[test]
    fn rejects_system_subdivision_without_country_or_with_wrong_prefix() {
        let root = tempfile::tempdir().unwrap();
        let mut config = initialize_project_region(root.path(), Some("ES"), None).unwrap();
        config.system_region_at_init.country_code = None;
        config.system_region_at_init.subdivision_code = Some("ES-MD".into());
        assert!(
            config
                .validate()
                .unwrap_err()
                .contains("requires a detected country")
        );

        config.system_region_at_init.country_code = Some("ES".into());
        config.system_region_at_init.subdivision_code = Some("BE-BRU".into());
        assert!(
            config
                .validate()
                .unwrap_err()
                .contains("detected ISO 3166-2")
        );
    }

    #[test]
    fn rejects_blank_system_region_source() {
        let root = tempfile::tempdir().unwrap();
        let mut config = initialize_project_region(root.path(), Some("ES"), None).unwrap();
        config.system_region_at_init.source = Some("  ".into());
        assert!(
            config
                .validate()
                .unwrap_err()
                .contains("source must not be empty")
        );
    }

    #[test]
    fn reinitialization_does_not_replace_project_region() {
        let root = tempfile::tempdir().unwrap();
        initialize_project_region(root.path(), Some("ES"), None).unwrap();
        assert!(initialize_project_region(root.path(), Some("BE"), None).is_err());
    }
}
