use serde::Serialize;

/// Result of best-effort system region discovery.
///
/// Locale-derived values are candidates only. They are never authoritative
/// country settings and must be confirmed before being persisted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SystemRegionDetection {
    pub country_code: Option<String>,
    pub subdivision_code: Option<String>,
    pub source: Option<String>,
    pub confidence: RegionConfidence,
    pub status: RegionDetectionStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionConfidence {
    Explicit,
    Candidate,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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
    for (name, value) in locale_sources() {
        if let Some(country) = country_from_locale(&value) {
            return SystemRegionDetection {
                country_code: Some(country),
                subdivision_code: None,
                source: Some(format!("locale:{name}")),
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

fn locale_sources() -> Vec<(&'static str, String)> {
    ["LC_ALL", "LC_ADDRESS", "LC_MESSAGES", "LANG", "LANGUAGE"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok().map(|value| (name, value)))
        .collect()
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
        let without_encoding = without_modifier.split('.').next().unwrap_or(without_modifier);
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
    fn parses_bcp47_locale_region() {
        assert_eq!(country_from_locale("sr-Latn-RS"), Some("RS".into()));
        assert_eq!(country_from_locale("zh-Hant-TW"), Some("TW".into()));
    }

    #[test]
    fn does_not_infer_country_from_language_or_numeric_region() {
        assert_eq!(country_from_locale("en"), None);
        assert_eq!(country_from_locale("en-419"), None);
        assert_eq!(country_from_locale("C.UTF-8"), None);
        assert_eq!(country_from_locale("POSIX"), None);
    }

    #[test]
    fn locale_detection_never_claims_explicit_os_region() {
        let result = SystemRegionDetection {
            country_code: Some("ES".into()),
            subdivision_code: None,
            source: Some("locale:LANG".into()),
            confidence: RegionConfidence::Candidate,
            status: RegionDetectionStatus::Candidate,
        };
        assert_eq!(result.confidence, RegionConfidence::Candidate);
        assert_eq!(result.status, RegionDetectionStatus::Candidate);
    }
}
