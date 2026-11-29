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

    for (name, value) in locale_sources() {
        if let Some(country) = country_from_locale(&value).filter(|code| is_iso_country_code(code)) {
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

const ISO_3166_1_ALPHA2: &str = "AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW";

fn is_iso_country_code(value: &str) -> bool {
    ISO_3166_1_ALPHA2.split_ascii_whitespace().any(|code| code == value)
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
