use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, Utc, Weekday};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;

const API_BASE: &str = "https://nagerholidays.com/api/v4/Holidays";
const SOURCE_ID: &str = "nager.date.community.api.v4";
const RUSSIA_SOURCE_ID: &str = "nager.date.community.api.v4+russia.working-days.v1";
const LEGACY_RUSSIA_SOURCE_ID: &str = "nager.date.community.api.v4+jollyday.ru.regional.v1";
const RUSSIA_RULES_SOURCE: &str = "focus-shift/jollyday";
const RUSSIA_CALENDAR_ENGINE_VERSION: &str = "russia-calendar-engine-v2";
const MAX_RESPONSE_BYTES: u64 = 1_048_576;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HolidayDate {
    pub date: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HolidayDataset {
    pub format_version: u32,
    pub source: String,
    pub country_code: String,
    pub subdivision_code: Option<String>,
    pub year: i32,
    pub dataset_version: String,
    pub source_payload_json: String,
    pub fetched_at: String,
    pub coverage_start: String,
    pub coverage_end: String,
    pub holidays: Vec<HolidayDate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CurrentPointer {
    format_version: u32,
    dataset_version: String,
    content_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HolidayRefreshReport {
    pub country_code: String,
    pub subdivision_code: Option<String>,
    pub year: i32,
    pub dataset_version: String,
    pub holiday_count: usize,
    pub fetched_at: String,
    pub coverage_start: String,
    pub coverage_end: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HolidayDatasetStatus {
    pub country_code: String,
    pub subdivision_code: Option<String>,
    pub year: i32,
    pub dataset_version: String,
    pub holiday_count: usize,
    pub fetched_at: String,
    pub coverage_start: String,
    pub coverage_end: String,
}

#[derive(Debug)]
pub enum HolidayError {
    RegionRequired,
    InvalidYear,
    InvalidRange,
    SourceUnavailable(String),
    InvalidDataset(String),
    CoverageMissing,
    CacheCorrupt(String),
    Io(String),
}

impl HolidayError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::RegionRequired => "holiday.region_required",
            Self::InvalidYear => "holiday.invalid_year",
            Self::InvalidRange => "holiday.invalid_range",
            Self::SourceUnavailable(_) => "holiday.source_unavailable",
            Self::InvalidDataset(_) => "holiday.dataset_invalid",
            Self::CoverageMissing => "holiday.coverage_missing",
            Self::CacheCorrupt(_) => "holiday.cache_corrupt",
            Self::Io(_) => "io_error",
        }
    }
}

impl std::fmt::Display for HolidayError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RegionRequired => {
                formatter.write_str("Configure a project country before refreshing holidays")
            }
            Self::InvalidYear => formatter.write_str("Holiday year must be between 1 and 9999"),
            Self::InvalidRange => {
                formatter.write_str("Holiday range start must not be after its end")
            }
            Self::SourceUnavailable(message)
            | Self::InvalidDataset(message)
            | Self::CacheCorrupt(message)
            | Self::Io(message) => formatter.write_str(message),
            Self::CoverageMissing => formatter.write_str(
                "No verified holiday dataset covers the requested project region and year",
            ),
        }
    }
}

impl std::error::Error for HolidayError {}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiHoliday {
    date: String,
    name: String,
    country_code: String,
    national_holiday: bool,
    subdivision_codes: Option<Vec<String>>,
    holiday_types: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RussiaHolidayProvenance {
    format_version: u32,
    national_source: String,
    national_payload_json: String,
    regional_source: Option<String>,
    regional_source_commit: Option<String>,
    #[serde(default, alias = "regional_rules_sha256")]
    calendar_snapshot_sha256: Option<String>,
    subdivision_code: Option<String>,
}

#[derive(Deserialize)]
struct RussiaRegionalRegistry {
    format_version: u32,
    source_commit: String,
    supported_subdivisions: Vec<RussiaRegionalSubdivision>,
}

#[derive(Deserialize)]
struct RussiaRegionalSubdivision {
    subdivision_code: String,
    rules: Vec<RussiaRegionalRule>,
}

#[derive(Deserialize)]
struct RussiaWorkingDaysRegistry {
    format_version: u32,
    workweek: String,
    statutory_basis: RussiaStatutoryBasis,
    fixed_public_holidays: Vec<RussiaFixedPublicHoliday>,
    years: Vec<RussiaWorkingYear>,
}

#[derive(Deserialize)]
struct RussiaFixedPublicHoliday {
    month: u32,
    day: u32,
    name: String,
    basis: String,
}

#[derive(Deserialize)]
struct RussiaStatutoryBasis {
    title: String,
    url: String,
}

#[derive(Deserialize)]
struct RussiaWorkingYear {
    year: i32,
    decree: RussiaWorkingDecree,
    transfers: Vec<RussiaDayTransfer>,
}

#[derive(Deserialize)]
struct RussiaWorkingDecree {
    number: u32,
    date: String,
    official_publication: String,
    url: String,
}

#[derive(Deserialize)]
struct RussiaDayTransfer {
    from: String,
    to: String,
    basis: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RussiaRegionalRule {
    Fixed {
        month: u32,
        day: u32,
        name: String,
        move_weekend_to_next_monday: bool,
    },
    OrthodoxEasterOffset {
        days: i64,
        name: String,
    },
    #[serde(rename = "last_monday_before_november_25")]
    LastMondayBeforeNovember25 {
        name: String,
    },
}

impl HolidayDataset {
    pub fn to_calendar(&self) -> Result<crate::recurrence::HolidayCalendar, HolidayError> {
        validate_dataset(self).map_err(|error| HolidayError::CacheCorrupt(error.to_string()))?;
        let dates = self
            .holidays
            .iter()
            .map(|holiday| {
                NaiveDate::parse_from_str(&holiday.date, "%Y-%m-%d")
                    .map_err(|error| HolidayError::CacheCorrupt(error.to_string()))
            })
            .collect::<Result<std::collections::HashSet<_>, _>>()?;
        Ok(crate::recurrence::HolidayCalendar {
            country_code: self.country_code.clone(),
            subdivision_code: self.subdivision_code.clone(),
            dataset_version: self.dataset_version.clone(),
            covered_from: NaiveDate::from_ymd_opt(self.year, 1, 1)
                .ok_or(HolidayError::InvalidYear)?,
            covered_through: NaiveDate::from_ymd_opt(self.year, 12, 31)
                .ok_or(HolidayError::InvalidYear)?,
            dates,
        })
    }

    fn status(&self) -> HolidayDatasetStatus {
        HolidayDatasetStatus {
            country_code: self.country_code.clone(),
            subdivision_code: self.subdivision_code.clone(),
            year: self.year,
            dataset_version: self.dataset_version.clone(),
            holiday_count: self.holidays.len(),
            fetched_at: self.fetched_at.clone(),
            coverage_start: self.coverage_start.clone(),
            coverage_end: self.coverage_end.clone(),
        }
    }
}

pub fn refresh_project_calendar(
    root: &Path,
    year: i32,
) -> Result<HolidayRefreshReport, HolidayError> {
    let region = crate::region::read_project_region(root)
        .map_err(HolidayError::InvalidDataset)?
        .ok_or(HolidayError::RegionRequired)?;
    let country = region
        .project_country_code
        .ok_or(HolidayError::RegionRequired)?;
    refresh_calendar(
        root,
        &country,
        region.project_subdivision_code.as_deref(),
        year,
    )
}

pub fn refresh_calendar(
    root: &Path,
    country_code: &str,
    subdivision_code: Option<&str>,
    year: i32,
) -> Result<HolidayRefreshReport, HolidayError> {
    validate_region(country_code, subdivision_code)?;
    validate_year(year)?;

    let url = format!("{API_BASE}/{country_code}/{year}");
    let payload = fetch_payload(&url)?;
    refresh_from_payload(root, country_code, subdivision_code, year, &payload)
}

fn refresh_from_payload(
    root: &Path,
    country_code: &str,
    subdivision_code: Option<&str>,
    year: i32,
    payload: &[u8],
) -> Result<HolidayRefreshReport, HolidayError> {
    validate_region(country_code, subdivision_code)?;
    validate_year(year)?;
    let dataset = parse_api_payload(payload, country_code, subdivision_code, year)?;
    install_dataset(root, dataset)
}

fn fetch_payload(url: &str) -> Result<Vec<u8>, HolidayError> {
    let client = Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("todoing/{}", crate::VERSION))
        .build()
        .map_err(|error| HolidayError::SourceUnavailable(error.to_string()))?;
    fetch_payload_with_client(&client, url)
}

fn fetch_payload_with_client(client: &Client, url: &str) -> Result<Vec<u8>, HolidayError> {
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| HolidayError::SourceUnavailable(error.to_string()))?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES)
    {
        return Err(HolidayError::InvalidDataset(
            "holiday response exceeds the 1 MiB size limit".into(),
        ));
    }
    let mut payload = Vec::new();
    response
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut payload)
        .map_err(|error| HolidayError::SourceUnavailable(error.to_string()))?;
    if payload.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(HolidayError::InvalidDataset(
            "holiday response exceeds the 1 MiB size limit".into(),
        ));
    }
    Ok(payload)
}

pub fn read_project_calendar(
    root: &Path,
    year: i32,
) -> Result<crate::recurrence::HolidayCalendar, HolidayError> {
    validate_year(year)?;
    read_project_calendar_range(
        root,
        NaiveDate::from_ymd_opt(year, 1, 1).ok_or(HolidayError::InvalidYear)?,
        NaiveDate::from_ymd_opt(year, 12, 31).ok_or(HolidayError::InvalidYear)?,
    )
}

pub fn read_project_calendar_range(
    root: &Path,
    range_start: NaiveDate,
    range_end: NaiveDate,
) -> Result<crate::recurrence::HolidayCalendar, HolidayError> {
    if range_start > range_end {
        return Err(HolidayError::InvalidRange);
    }
    let region = crate::region::read_project_region(root)
        .map_err(HolidayError::InvalidDataset)?
        .ok_or(HolidayError::RegionRequired)?;
    let country = region
        .project_country_code
        .ok_or(HolidayError::RegionRequired)?;
    let subdivision = region.project_subdivision_code;
    let first_year = range_start.year();
    let last_year = range_end.year();
    validate_year(first_year)?;
    validate_year(last_year)?;
    let mut dates = std::collections::HashSet::new();
    let mut version_material = String::new();

    for year in first_year..=last_year {
        let dataset = load_current_dataset(root, &country, subdivision.as_deref(), year)?;
        let calendar = dataset.to_calendar()?;
        dates.extend(calendar.dates);
        version_material.push_str(&format!("{year}:{}\n", dataset.dataset_version));
    }

    Ok(crate::recurrence::HolidayCalendar {
        country_code: country,
        subdivision_code: subdivision,
        dataset_version: hex::encode(Sha256::digest(version_material.as_bytes())),
        covered_from: NaiveDate::from_ymd_opt(first_year, 1, 1).ok_or(HolidayError::InvalidYear)?,
        covered_through: NaiveDate::from_ymd_opt(last_year, 12, 31)
            .ok_or(HolidayError::InvalidYear)?,
        dates,
    })
}

pub fn list_project_calendars(root: &Path) -> Result<Vec<HolidayDatasetStatus>, HolidayError> {
    let base = root.join(".todoing").join("holidays");
    let countries = match fs::read_dir(&base) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(HolidayError::Io(error.to_string())),
    };
    let mut results = Vec::new();
    for country_entry in countries {
        let country_entry = country_entry.map_err(|error| HolidayError::Io(error.to_string()))?;
        if !country_entry
            .file_type()
            .map_err(|error| HolidayError::Io(error.to_string()))?
            .is_dir()
        {
            continue;
        }
        let country = country_entry.file_name().to_string_lossy().into_owned();
        for subdivision_entry in fs::read_dir(country_entry.path())
            .map_err(|error| HolidayError::Io(error.to_string()))?
        {
            let subdivision_entry =
                subdivision_entry.map_err(|error| HolidayError::Io(error.to_string()))?;
            if !subdivision_entry
                .file_type()
                .map_err(|error| HolidayError::Io(error.to_string()))?
                .is_dir()
            {
                continue;
            }
            let subdivision_dir = subdivision_entry.file_name().to_string_lossy().into_owned();
            let subdivision = (subdivision_dir != "_").then_some(subdivision_dir);
            for year_entry in fs::read_dir(subdivision_entry.path())
                .map_err(|error| HolidayError::Io(error.to_string()))?
            {
                let year_entry = year_entry.map_err(|error| HolidayError::Io(error.to_string()))?;
                if !year_entry
                    .file_type()
                    .map_err(|error| HolidayError::Io(error.to_string()))?
                    .is_dir()
                {
                    continue;
                }
                let year = year_entry
                    .file_name()
                    .to_string_lossy()
                    .parse::<i32>()
                    .map_err(|_| {
                        HolidayError::CacheCorrupt("invalid holiday cache year directory".into())
                    })?;
                if !year_entry.path().join("current.json").is_file() {
                    continue;
                }
                let dataset = load_current_dataset(root, &country, subdivision.as_deref(), year)?;
                results.push(dataset.status());
            }
        }
    }
    results.sort_by(|left, right| {
        (&left.country_code, &left.subdivision_code, left.year).cmp(&(
            &right.country_code,
            &right.subdivision_code,
            right.year,
        ))
    });
    Ok(results)
}

fn parse_api_payload(
    payload: &[u8],
    country_code: &str,
    subdivision_code: Option<&str>,
    year: i32,
) -> Result<HolidayDataset, HolidayError> {
    let source: Vec<ApiHoliday> = serde_json::from_slice(payload)
        .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
    let mut holidays = Vec::new();
    for item in source {
        if item.country_code != country_code {
            return Err(HolidayError::InvalidDataset(
                "holiday response country code does not match the requested country".into(),
            ));
        }
        let date = NaiveDate::parse_from_str(&item.date, "%Y-%m-%d")
            .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
        if date.year() != year || item.name.trim().is_empty() {
            return Err(HolidayError::InvalidDataset(
                "holiday date or name is invalid for the requested year".into(),
            ));
        }
        if !item.holiday_types.iter().any(|kind| kind == "Public") {
            continue;
        }
        let subdivisions = item.subdivision_codes.unwrap_or_default();
        if item.national_holiday && !subdivisions.is_empty() {
            return Err(HolidayError::InvalidDataset(
                "national holiday unexpectedly lists subdivisions".into(),
            ));
        }
        if !item.national_holiday && subdivisions.is_empty() {
            return Err(HolidayError::InvalidDataset(
                "regional public holiday has no subdivision coverage".into(),
            ));
        }

        let mut supported_subdivisions = Vec::new();
        for code in &subdivisions {
            if !crate::region::has_iso_subdivision_code_format(country_code, code) {
                return Err(HolidayError::InvalidDataset(
                    "holiday response contains a malformed or wrong-country subdivision code"
                        .into(),
                ));
            }
            if !crate::region::is_iso_subdivision_code(country_code, code) {
                // Some Nager providers currently publish local identifiers that are not ISO 3166-2.
                // Keep country-wide holidays usable, but never treat these identifiers as ISO regions.
                continue;
            }
            if !crate::region::is_nager_subdivision_supported(country_code, code) {
                return Err(HolidayError::InvalidDataset(
                    "holiday response subdivision is absent from the pinned Nager provider registry"
                        .into(),
                ));
            }
            supported_subdivisions.push(code.as_str());
        }
        if !item.national_holiday && supported_subdivisions.is_empty() {
            continue;
        }
        if !item.national_holiday && subdivision_code.is_none() {
            return Err(HolidayError::RegionRequired);
        }
        let applies = item.national_holiday
            || subdivision_code.is_some_and(|selected| supported_subdivisions.contains(&selected));
        if applies {
            holidays.push(HolidayDate {
                date: item.date,
                name: item.name,
            });
        }
    }

    holidays.sort_by(|left, right| (&left.date, &left.name).cmp(&(&right.date, &right.name)));
    holidays.dedup_by(|left, right| left.date == right.date && left.name == right.name);

    let dataset_version = hex::encode(Sha256::digest(payload));
    let coverage_start = format!("{year:04}-01-01");
    let coverage_end = format!("{year:04}-12-31");
    let mut dataset = HolidayDataset {
        format_version: 1,
        source: SOURCE_ID.into(),
        country_code: country_code.into(),
        subdivision_code: subdivision_code.map(str::to_owned),
        year,
        dataset_version,
        source_payload_json: String::from_utf8(payload.to_vec())
            .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?,
        fetched_at: Utc::now().to_rfc3339(),
        coverage_start,
        coverage_end,
        holidays,
    };
    if country_code == "RU" {
        augment_russian_calendar(&mut dataset, subdivision_code)?;
    }
    validate_dataset(&dataset)?;
    Ok(dataset)
}

fn install_dataset(
    root: &Path,
    dataset: HolidayDataset,
) -> Result<HolidayRefreshReport, HolidayError> {
    validate_dataset(&dataset)?;
    let directory = cache_directory(
        root,
        &dataset.country_code,
        dataset.subdivision_code.as_deref(),
        dataset.year,
    );
    fs::create_dir_all(directory.join("versions"))
        .map_err(|error| HolidayError::Io(error.to_string()))?;

    let version_path = directory
        .join("versions")
        .join(format!("{}.json", dataset.dataset_version));
    let installed = if version_path.exists() {
        let bytes = fs::read(&version_path).map_err(|error| HolidayError::Io(error.to_string()))?;
        let existing: HolidayDataset = serde_json::from_slice(&bytes)
            .map_err(|error| HolidayError::CacheCorrupt(error.to_string()))?;
        validate_dataset(&existing)
            .map_err(|error| HolidayError::CacheCorrupt(error.to_string()))?;
        if existing.dataset_version != dataset.dataset_version {
            return Err(HolidayError::CacheCorrupt(
                "holiday dataset version does not match its immutable path".into(),
            ));
        }
        existing
    } else {
        let serialized = serde_json::to_vec_pretty(&dataset)
            .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
        write_immutable(&version_path, &serialized)?;
        dataset
    };
    let serialized = serde_json::to_vec_pretty(&installed)
        .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
    let content_sha256 = hex::encode(Sha256::digest(&serialized));
    let pointer = CurrentPointer {
        format_version: 1,
        dataset_version: installed.dataset_version.clone(),
        content_sha256,
    };
    let pointer_bytes = serde_json::to_vec_pretty(&pointer)
        .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
    write_atomic(&directory.join("current.json"), &pointer_bytes)?;

    Ok(installed.status().into())
}

impl From<HolidayDatasetStatus> for HolidayRefreshReport {
    fn from(status: HolidayDatasetStatus) -> Self {
        Self {
            country_code: status.country_code,
            subdivision_code: status.subdivision_code,
            year: status.year,
            dataset_version: status.dataset_version,
            holiday_count: status.holiday_count,
            fetched_at: status.fetched_at,
            coverage_start: status.coverage_start,
            coverage_end: status.coverage_end,
        }
    }
}

fn load_current_dataset(
    root: &Path,
    country_code: &str,
    subdivision_code: Option<&str>,
    year: i32,
) -> Result<HolidayDataset, HolidayError> {
    validate_region(country_code, subdivision_code)?;
    validate_year(year)?;
    let directory = cache_directory(root, country_code, subdivision_code, year);
    let pointer_bytes = fs::read(directory.join("current.json")).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            HolidayError::CoverageMissing
        } else {
            HolidayError::Io(error.to_string())
        }
    })?;
    let pointer: CurrentPointer = serde_json::from_slice(&pointer_bytes)
        .map_err(|error| HolidayError::CacheCorrupt(error.to_string()))?;
    if pointer.format_version != 1
        || !is_sha256(&pointer.dataset_version)
        || !is_sha256(&pointer.content_sha256)
    {
        return Err(HolidayError::CacheCorrupt(
            "invalid holiday cache pointer".into(),
        ));
    }
    let bytes = fs::read(
        directory
            .join("versions")
            .join(format!("{}.json", pointer.dataset_version)),
    )
    .map_err(|error| HolidayError::CacheCorrupt(error.to_string()))?;
    if hex::encode(Sha256::digest(&bytes)) != pointer.content_sha256 {
        return Err(HolidayError::CacheCorrupt(
            "holiday cache content checksum mismatch".into(),
        ));
    }
    let dataset: HolidayDataset = serde_json::from_slice(&bytes)
        .map_err(|error| HolidayError::CacheCorrupt(error.to_string()))?;
    if dataset.dataset_version != pointer.dataset_version
        || dataset.country_code != country_code
        || dataset.subdivision_code.as_deref() != subdivision_code
        || dataset.year != year
    {
        return Err(HolidayError::CacheCorrupt(
            "holiday cache identity does not match its directory".into(),
        ));
    }

    // Upgrade old Russian caches offline from their retained source payload.
    // The target transfer schedule and (when selected) regional rules are
    // reapplied; the old immutable version is intentionally preserved.
    let legacy_cache = dataset.country_code == "RU"
        && (dataset.source == SOURCE_ID
            || dataset.source == LEGACY_RUSSIA_SOURCE_ID
            || (dataset.source == RUSSIA_SOURCE_ID
                && serde_json::from_str::<RussiaHolidayProvenance>(&dataset.source_payload_json)
                    .is_ok_and(|provenance| {
                        provenance.format_version < 4
                            || provenance.calendar_snapshot_sha256.as_deref()
                                != Some(russian_calendar_snapshot_sha256().as_str())
                    })));
    if legacy_cache {
        let payload = validate_legacy_russian_dataset(&dataset)?;
        let upgraded = parse_api_payload(payload.as_bytes(), country_code, subdivision_code, year)
            .map_err(|error| match error {
                HolidayError::CoverageMissing => HolidayError::CoverageMissing,
                other => HolidayError::CacheCorrupt(format!(
                    "legacy Russian holiday cache cannot be upgraded: {other}"
                )),
            })?;
        install_dataset(root, upgraded.clone()).map_err(|error| match error {
            HolidayError::CoverageMissing => HolidayError::CoverageMissing,
            other => HolidayError::CacheCorrupt(format!(
                "legacy Russian holiday cache upgrade failed: {other}"
            )),
        })?;
        return Ok(upgraded);
    }

    validate_dataset(&dataset).map_err(|error| HolidayError::CacheCorrupt(error.to_string()))?;
    Ok(dataset)
}

fn validate_dataset(dataset: &HolidayDataset) -> Result<(), HolidayError> {
    validate_region(&dataset.country_code, dataset.subdivision_code.as_deref())?;
    validate_year(dataset.year)?;
    validate_dataset_source(dataset)?;
    if dataset.format_version != 1
        || !is_sha256(&dataset.dataset_version)
        || hex::encode(Sha256::digest(dataset.source_payload_json.as_bytes()))
            != dataset.dataset_version
        || dataset.fetched_at.parse::<chrono::DateTime<Utc>>().is_err()
        || dataset.coverage_start != format!("{:04}-01-01", dataset.year)
        || dataset.coverage_end != format!("{:04}-12-31", dataset.year)
    {
        return Err(HolidayError::InvalidDataset(
            "holiday dataset metadata is invalid".into(),
        ));
    }
    let mut previous: Option<(&str, &str)> = None;
    for holiday in &dataset.holidays {
        let date = NaiveDate::parse_from_str(&holiday.date, "%Y-%m-%d")
            .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
        if date.year() != dataset.year || holiday.name.trim().is_empty() {
            return Err(HolidayError::InvalidDataset(
                "holiday date or name is invalid".into(),
            ));
        }
        if let Some((previous_date, previous_name)) = previous
            && (holiday.date.as_str(), holiday.name.as_str()) < (previous_date, previous_name)
        {
            return Err(HolidayError::InvalidDataset(
                "holiday dates are not sorted".into(),
            ));
        }
        previous = Some((&holiday.date, &holiday.name));
    }
    Ok(())
}

fn validate_dataset_source(dataset: &HolidayDataset) -> Result<(), HolidayError> {
    match dataset.source.as_str() {
        SOURCE_ID => {
            if dataset.country_code == "RU" {
                return Err(HolidayError::InvalidDataset(
                    "Russian holiday dataset is missing its statutory transfer-day calendar".into(),
                ));
            }
        }
        RUSSIA_SOURCE_ID => {
            if dataset.country_code != "RU" {
                return Err(HolidayError::InvalidDataset(
                    "Russian holiday provider was used for a non-Russian dataset".into(),
                ));
            }
            if dataset.subdivision_code.as_deref().is_some_and(|code| {
                !crate::region::is_russian_regional_subdivision_supported("RU", code)
            }) {
                return Err(HolidayError::InvalidDataset(
                    "Russian regional dataset has an unsupported region".into(),
                ));
            }

            let provenance: RussiaHolidayProvenance =
                serde_json::from_str(&dataset.source_payload_json)
                    .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
            let expected_snapshot_hash = russian_calendar_snapshot_sha256();
            let expected_regional_registry = if dataset.subdivision_code.is_some() {
                Some(russian_regional_registry()?)
            } else {
                None
            };
            let expected_regional_source = expected_regional_registry
                .as_ref()
                .map(|_| RUSSIA_RULES_SOURCE);
            let expected_regional_commit = expected_regional_registry
                .as_ref()
                .map(|registry| registry.source_commit.as_str());

            if provenance.format_version != 4
                || provenance.national_source != SOURCE_ID
                || provenance.regional_source.as_deref() != expected_regional_source
                || provenance.regional_source_commit.as_deref() != expected_regional_commit
                || provenance.calendar_snapshot_sha256.as_deref()
                    != Some(expected_snapshot_hash.as_str())
                || provenance.subdivision_code.as_deref() != dataset.subdivision_code.as_deref()
                || serde_json::from_str::<Vec<ApiHoliday>>(&provenance.national_payload_json)
                    .is_err()
            {
                return Err(HolidayError::InvalidDataset(
                    "Russian holiday dataset provenance is invalid".into(),
                ));
            }
            // A cache cannot claim annual coverage when the pinned five-day
            // transfer schedule does not contain that year.
            russian_nonworking_weekdays(dataset.year)?;
        }
        _ => {
            return Err(HolidayError::InvalidDataset(
                "unknown holiday dataset source".into(),
            ));
        }
    }
    Ok(())
}

fn validate_legacy_russian_dataset(dataset: &HolidayDataset) -> Result<String, HolidayError> {
    if dataset.country_code != "RU"
        || dataset.format_version != 1
        || !is_sha256(&dataset.dataset_version)
        || hex::encode(Sha256::digest(dataset.source_payload_json.as_bytes()))
            != dataset.dataset_version
        || dataset.fetched_at.parse::<chrono::DateTime<Utc>>().is_err()
        || dataset.coverage_start != format!("{:04}-01-01", dataset.year)
        || dataset.coverage_end != format!("{:04}-12-31", dataset.year)
    {
        return Err(HolidayError::CacheCorrupt(
            "legacy Russian holiday dataset metadata is invalid".into(),
        ));
    }
    match dataset.source.as_str() {
        SOURCE_ID if dataset.subdivision_code.is_none() => {
            serde_json::from_str::<Vec<ApiHoliday>>(&dataset.source_payload_json)
                .map_err(|error| HolidayError::CacheCorrupt(error.to_string()))?;
            Ok(dataset.source_payload_json.clone())
        }
        LEGACY_RUSSIA_SOURCE_ID | RUSSIA_SOURCE_ID => {
            let provenance: RussiaHolidayProvenance =
                serde_json::from_str(&dataset.source_payload_json)
                    .map_err(|error| HolidayError::CacheCorrupt(error.to_string()))?;
            let regional_metadata_matches = match dataset.subdivision_code.as_deref() {
                Some(subdivision) => {
                    let registry = russian_regional_registry()?;
                    provenance.regional_source.as_deref() == Some(RUSSIA_RULES_SOURCE)
                        && provenance.regional_source_commit.as_deref()
                            == Some(registry.source_commit.as_str())
                        && provenance.subdivision_code.as_deref() == Some(subdivision)
                }
                None => {
                    provenance.regional_source.is_none()
                        && provenance.regional_source_commit.is_none()
                        && provenance.subdivision_code.is_none()
                }
            };
            if !matches!(provenance.format_version, 1 | 2 | 3 | 4)
                || provenance.national_source != SOURCE_ID
                || !regional_metadata_matches
                || serde_json::from_str::<Vec<ApiHoliday>>(&provenance.national_payload_json)
                    .is_err()
            {
                return Err(HolidayError::CacheCorrupt(
                    "legacy Russian holiday cache provenance is invalid".into(),
                ));
            }
            Ok(provenance.national_payload_json)
        }
        _ => Err(HolidayError::CacheCorrupt(
            "unsupported legacy Russian holiday cache source".into(),
        )),
    }
}

fn validate_region(country_code: &str, subdivision_code: Option<&str>) -> Result<(), HolidayError> {
    if !crate::region::is_iso_country_code(country_code) {
        return Err(HolidayError::InvalidDataset(
            "invalid ISO 3166-1 alpha-2 country code".into(),
        ));
    }
    if subdivision_code
        .is_some_and(|code| !crate::region::is_iso_subdivision_code(country_code, code))
    {
        return Err(HolidayError::InvalidDataset(
            "invalid ISO 3166-2 subdivision code".into(),
        ));
    }
    if subdivision_code
        .is_some_and(|code| !crate::region::is_calendar_subdivision_supported(country_code, code))
    {
        return Err(HolidayError::InvalidDataset(
            "subdivision has no verified regional holiday provider coverage".into(),
        ));
    }
    Ok(())
}

fn russian_regional_registry() -> Result<RussiaRegionalRegistry, HolidayError> {
    let registry: RussiaRegionalRegistry =
        serde_json::from_str(include_str!("../data/region/russia-regional-rules.json"))
            .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
    if registry.format_version != 1 {
        return Err(HolidayError::InvalidDataset(
            "unsupported Russian regional rules format".into(),
        ));
    }
    Ok(registry)
}

fn russian_working_days_registry() -> Result<RussiaWorkingDaysRegistry, HolidayError> {
    let registry: RussiaWorkingDaysRegistry =
        serde_json::from_str(include_str!("../data/region/russia-working-days.json"))
            .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
    if registry.format_version != 1
        || registry.workweek != "monday_friday"
        || registry.statutory_basis.title.trim().is_empty()
        || !registry.statutory_basis.url.starts_with("https://")
    {
        return Err(HolidayError::InvalidDataset(
            "unsupported Russian working-day transfer registry".into(),
        ));
    }
    let mut fixed_dates = std::collections::HashSet::new();
    for holiday in &registry.fixed_public_holidays {
        if NaiveDate::from_ymd_opt(2024, holiday.month, holiday.day).is_none()
            || holiday.name.trim().is_empty()
            || holiday.basis != "labor_code_article_112"
            || !fixed_dates.insert((holiday.month, holiday.day))
        {
            return Err(HolidayError::InvalidDataset(
                "Russian statutory fixed holiday registry is invalid".into(),
            ));
        }
    }
    Ok(registry)
}

fn russian_calendar_snapshot_sha256() -> String {
    let mut digest = Sha256::new();
    digest.update(RUSSIA_CALENDAR_ENGINE_VERSION.as_bytes());
    digest.update([0]);
    digest.update(include_bytes!("../data/region/russia-regional-rules.json"));
    digest.update([0]);
    digest.update(include_bytes!("../data/region/russia-working-days.json"));
    hex::encode(digest.finalize())
}

fn russian_nonworking_weekdays(year: i32) -> Result<Vec<HolidayDate>, HolidayError> {
    let registry = russian_working_days_registry()?;
    let schedule = registry
        .years
        .iter()
        .find(|schedule| schedule.year == year)
        .ok_or(HolidayError::CoverageMissing)?;
    let decree_date = NaiveDate::parse_from_str(&schedule.decree.date, "%Y-%m-%d")
        .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
    let publication_date =
        NaiveDate::parse_from_str(&schedule.decree.official_publication, "%Y-%m-%d")
            .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
    if decree_date.year() >= year
        || publication_date.year() >= year
        || !schedule
            .decree
            .url
            .starts_with("https://publication.pravo.gov.ru/Document/View/")
    {
        return Err(HolidayError::InvalidDataset(
            "Russian annual transfer decree metadata is invalid".into(),
        ));
    }

    let mut result =
        Vec::with_capacity(schedule.transfers.len() + registry.fixed_public_holidays.len());
    for holiday in &registry.fixed_public_holidays {
        let date = NaiveDate::from_ymd_opt(year, holiday.month, holiday.day).ok_or_else(|| {
            HolidayError::InvalidDataset(
                "Russian statutory fixed holiday is invalid for requested year".into(),
            )
        })?;
        result.push(HolidayDate {
            date: date.format("%Y-%m-%d").to_string(),
            name: holiday.name.clone(),
        });
    }
    let mut seen_targets = std::collections::HashSet::new();
    for transfer in &schedule.transfers {
        let source_date = NaiveDate::parse_from_str(&transfer.from, "%Y-%m-%d")
            .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
        let target_date = NaiveDate::parse_from_str(&transfer.to, "%Y-%m-%d")
            .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
        if source_date.year() != year
            || target_date.year() != year
            || source_date.weekday().num_days_from_monday() < 5
            || target_date.weekday().num_days_from_monday() > 4
            || !seen_targets.insert(transfer.to.as_str())
        {
            return Err(HolidayError::InvalidDataset(
                "Russian annual transfer dates are invalid or duplicated".into(),
            ));
        }
        let name = match transfer.basis.as_str() {
            "government_decree" => format!(
                "Перенос выходного дня по постановлению Правительства РФ №{}",
                schedule.decree.number
            ),
            "labor_code_article_112" => "Перенос выходного дня по статье 112 ТК РФ".to_string(),
            _ => {
                return Err(HolidayError::InvalidDataset(
                    "unknown Russian annual transfer legal basis".into(),
                ));
            }
        };
        result.push(HolidayDate {
            date: transfer.to.clone(),
            name,
        });
    }
    result.sort_by(|left, right| (&left.date, &left.name).cmp(&(&right.date, &right.name)));
    Ok(result)
}

fn augment_russian_calendar(
    dataset: &mut HolidayDataset,
    subdivision_code: Option<&str>,
) -> Result<(), HolidayError> {
    let transfer_days = russian_nonworking_weekdays(dataset.year)?;
    dataset.holidays.extend(transfer_days);
    let regional_registry = if let Some(subdivision) = subdivision_code {
        if !crate::region::is_russian_regional_subdivision_supported("RU", subdivision) {
            return Err(HolidayError::InvalidDataset(
                "Russian regional holiday rules are not available for this subdivision".into(),
            ));
        }
        let registry = russian_regional_registry()?;
        let rules = registry
            .supported_subdivisions
            .iter()
            .find(|item| item.subdivision_code == subdivision)
            .ok_or_else(|| {
                HolidayError::InvalidDataset(
                    "Russian regional subdivision is absent from the embedded rules".into(),
                )
            })?;
        for rule in &rules.rules {
            let (date, name) = russian_regional_rule_date(dataset.year, rule)?;
            dataset.holidays.push(HolidayDate {
                date: date.format("%Y-%m-%d").to_string(),
                name,
            });
        }
        Some(registry)
    } else {
        None
    };

    dataset
        .holidays
        .sort_by(|left, right| (&left.date, &left.name).cmp(&(&right.date, &right.name)));
    dataset
        .holidays
        .dedup_by(|left, right| left.date == right.date && left.name == right.name);

    let provenance = RussiaHolidayProvenance {
        format_version: 4,
        national_source: SOURCE_ID.into(),
        national_payload_json: dataset.source_payload_json.clone(),
        regional_source: regional_registry
            .as_ref()
            .map(|_| RUSSIA_RULES_SOURCE.into()),
        regional_source_commit: regional_registry
            .as_ref()
            .map(|registry| registry.source_commit.clone()),
        calendar_snapshot_sha256: Some(russian_calendar_snapshot_sha256()),
        subdivision_code: subdivision_code.map(str::to_owned),
    };
    dataset.source_payload_json = serde_json::to_string(&provenance)
        .map_err(|error| HolidayError::InvalidDataset(error.to_string()))?;
    dataset.dataset_version = hex::encode(Sha256::digest(dataset.source_payload_json.as_bytes()));
    dataset.source = RUSSIA_SOURCE_ID.into();
    Ok(())
}

fn russian_regional_rule_date(
    year: i32,
    rule: &RussiaRegionalRule,
) -> Result<(NaiveDate, String), HolidayError> {
    match rule {
        RussiaRegionalRule::Fixed {
            month,
            day,
            name,
            move_weekend_to_next_monday,
        } => {
            let date = NaiveDate::from_ymd_opt(year, *month, *day).ok_or_else(|| {
                HolidayError::InvalidDataset("invalid fixed Russian regional holiday date".into())
            })?;
            let observed = if *move_weekend_to_next_monday {
                match date.weekday() {
                    Weekday::Sat => date + ChronoDuration::days(2),
                    Weekday::Sun => date + ChronoDuration::days(1),
                    _ => date,
                }
            } else {
                date
            };
            Ok((observed, name.clone()))
        }
        RussiaRegionalRule::OrthodoxEasterOffset { days, name } => {
            let easter = orthodox_easter_gregorian(year)?;
            Ok((easter + ChronoDuration::days(*days), name.clone()))
        }
        RussiaRegionalRule::LastMondayBeforeNovember25 { name } => {
            let mut date = NaiveDate::from_ymd_opt(year, 11, 24).ok_or_else(|| {
                HolidayError::InvalidDataset("invalid Djeorguyba calendar date".into())
            })?;
            while date.weekday() != Weekday::Mon {
                date -= ChronoDuration::days(1);
            }
            Ok((date, name.clone()))
        }
    }
}

fn orthodox_easter_gregorian(year: i32) -> Result<NaiveDate, HolidayError> {
    let a = year % 4;
    let b = year % 7;
    let c = year % 19;
    let d = (19 * c + 15) % 30;
    let e = (2 * a + 4 * b - d + 34) % 7;
    let month = ((d + e + 114) / 31) as u32;
    let day = ((d + e + 114) % 31 + 1) as u32;
    let julian_easter = NaiveDate::from_ymd_opt(year, month, day).ok_or_else(|| {
        HolidayError::InvalidDataset("invalid Julian Orthodox Easter date".into())
    })?;
    let julian_to_gregorian_days = i64::from(year / 100 - year / 400 - 2);
    Ok(julian_easter + ChronoDuration::days(julian_to_gregorian_days))
}

#[cfg(test)]
pub(crate) fn install_test_dataset(
    root: &Path,
    country_code: &str,
    year: i32,
    holiday_dates: &[(&str, &str)],
) -> Result<(), HolidayError> {
    let source_payload_json = "todoing-test-holiday-fixture".to_string();
    let mut holidays = holiday_dates
        .iter()
        .map(|(date, name)| HolidayDate {
            date: (*date).to_string(),
            name: (*name).to_string(),
        })
        .collect::<Vec<_>>();
    holidays.sort_by(|left, right| (&left.date, &left.name).cmp(&(&right.date, &right.name)));
    let dataset = HolidayDataset {
        format_version: 1,
        source: SOURCE_ID.into(),
        country_code: country_code.to_string(),
        subdivision_code: None,
        year,
        dataset_version: hex::encode(Sha256::digest(source_payload_json.as_bytes())),
        source_payload_json,
        fetched_at: Utc::now().to_rfc3339(),
        coverage_start: format!("{year:04}-01-01"),
        coverage_end: format!("{year:04}-12-31"),
        holidays,
    };
    install_dataset(root, dataset).map(|_| ())
}

fn validate_year(year: i32) -> Result<(), HolidayError> {
    if !(1..=9999).contains(&year)
        || NaiveDate::from_ymd_opt(year, 1, 1).is_none()
        || NaiveDate::from_ymd_opt(year, 12, 31).is_none()
    {
        return Err(HolidayError::InvalidYear);
    }
    Ok(())
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn cache_directory(root: &Path, country: &str, subdivision: Option<&str>, year: i32) -> PathBuf {
    root.join(".todoing")
        .join("holidays")
        .join(country)
        .join(subdivision.unwrap_or("_"))
        .join(year.to_string())
}

fn write_immutable(path: &Path, bytes: &[u8]) -> Result<(), HolidayError> {
    if path.exists() {
        let existing = fs::read(path).map_err(|error| HolidayError::Io(error.to_string()))?;
        if existing != bytes {
            return Err(HolidayError::CacheCorrupt(
                "immutable holiday dataset version already exists with different content".into(),
            ));
        }
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| HolidayError::Io("holiday cache path has no parent".into()))?;
    let mut temporary =
        NamedTempFile::new_in(parent).map_err(|error| HolidayError::Io(error.to_string()))?;
    temporary
        .write_all(bytes)
        .map_err(|error| HolidayError::Io(error.to_string()))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| HolidayError::Io(error.to_string()))?;
    match temporary.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let existing =
                fs::read(path).map_err(|read_error| HolidayError::Io(read_error.to_string()))?;
            if existing == bytes {
                Ok(())
            } else {
                Err(HolidayError::CacheCorrupt(
                    "immutable holiday dataset version already exists with different content"
                        .into(),
                ))
            }
        }
        Err(error) => Err(HolidayError::Io(error.error.to_string())),
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), HolidayError> {
    let parent = path
        .parent()
        .ok_or_else(|| HolidayError::Io("holiday cache path has no parent".into()))?;
    fs::create_dir_all(parent).map_err(|error| HolidayError::Io(error.to_string()))?;
    let mut temporary =
        NamedTempFile::new_in(parent).map_err(|error| HolidayError::Io(error.to_string()))?;
    temporary
        .write_all(bytes)
        .map_err(|error| HolidayError::Io(error.to_string()))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| HolidayError::Io(error.to_string()))?;
    temporary
        .persist(path)
        .map_err(|error| HolidayError::Io(error.error.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAYLOAD: &str = r#"[
      {"date":"2026-01-01","name":"New Year","countryCode":"ES","nationalHoliday":true,"subdivisionCodes":null,"holidayTypes":["Public"]},
      {"date":"2026-03-19","name":"Regional Day","countryCode":"ES","nationalHoliday":false,"subdivisionCodes":["ES-MD"],"holidayTypes":["Public"]},
      {"date":"2026-04-02","name":"School Day","countryCode":"ES","nationalHoliday":true,"subdivisionCodes":null,"holidayTypes":["School"]}
    ]"#;

    const NATIONAL_PAYLOAD: &str = r#"[
      {"date":"2026-01-01","name":"New Year","countryCode":"ES","nationalHoliday":true,"subdivisionCodes":null,"holidayTypes":["Public"]}
    ]"#;

    fn parse(subdivision: Option<&str>) -> HolidayDataset {
        let payload = if subdivision.is_some() {
            PAYLOAD
        } else {
            NATIONAL_PAYLOAD
        };
        parse_api_payload(payload.as_bytes(), "ES", subdivision, 2026).unwrap()
    }

    #[test]
    fn bounded_http_fetch_reads_payload_and_rejects_non_success_status() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = server.server_addr().to_ip().unwrap();
        let thread = std::thread::spawn(move || {
            let request = server
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap();
            request
                .respond(tiny_http::Response::from_string(PAYLOAD))
                .unwrap();
        });
        let client = Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        let payload =
            fetch_payload_with_client(&client, &format!("http://{address}/holidays")).unwrap();
        thread.join().unwrap();
        assert_eq!(payload, PAYLOAD.as_bytes());

        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = server.server_addr().to_ip().unwrap();
        let thread = std::thread::spawn(move || {
            let request = server.recv().unwrap();
            request
                .respond(
                    tiny_http::Response::from_string("unavailable")
                        .with_status_code(tiny_http::StatusCode(503)),
                )
                .unwrap();
        });
        let client = Client::builder().no_proxy().build().unwrap();
        assert_eq!(
            fetch_payload_with_client(&client, &format!("http://{address}/holidays"))
                .unwrap_err()
                .code(),
            "holiday.source_unavailable"
        );
        thread.join().unwrap();
    }

    #[test]
    fn bounded_http_fetch_rejects_oversized_response() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = server.server_addr().to_ip().unwrap();
        let body = "x".repeat((MAX_RESPONSE_BYTES + 1) as usize);
        let thread = std::thread::spawn(move || {
            let request = server.recv().unwrap();
            request
                .respond(tiny_http::Response::from_string(body))
                .unwrap();
        });
        let client = Client::builder().no_proxy().build().unwrap();
        assert_eq!(
            fetch_payload_with_client(&client, &format!("http://{address}/holidays"))
                .unwrap_err()
                .code(),
            "holiday.dataset_invalid"
        );
        thread.join().unwrap();
    }

    #[test]
    fn filters_only_public_holidays_applicable_to_selected_region() {
        let national = parse(None);
        assert_eq!(national.holidays.len(), 1);
        assert_eq!(national.holidays[0].date, "2026-01-01");

        let madrid = parse(Some("ES-MD"));
        assert_eq!(madrid.holidays.len(), 2);
        assert!(
            madrid
                .holidays
                .iter()
                .any(|holiday| holiday.date == "2026-03-19")
        );
    }

    #[test]
    fn country_only_dataset_requires_confirmation_when_regional_public_holidays_exist() {
        assert_eq!(
            parse_api_payload(PAYLOAD.as_bytes(), "ES", None, 2026)
                .unwrap_err()
                .code(),
            "holiday.region_required"
        );
    }

    #[test]
    fn valid_empty_source_dataset_still_confirms_full_year_coverage() {
        let dataset = parse_api_payload(b"[]", "AQ", None, 2026).unwrap();
        assert!(dataset.holidays.is_empty());
        let calendar = dataset.to_calendar().unwrap();
        assert!(calendar.dates.is_empty());
        assert_eq!(
            calendar.covered_from,
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()
        );
    }

    #[test]
    fn selected_region_coverage_comes_from_pinned_provider_registry() {
        let empty = parse_api_payload(b"[]", "ES", Some("ES-MD"), 2026).unwrap();
        assert!(empty.holidays.is_empty());

        let national =
            parse_api_payload(NATIONAL_PAYLOAD.as_bytes(), "ES", Some("ES-MD"), 2026).unwrap();
        assert_eq!(national.holidays.len(), 1);

        let other_subdivision = PAYLOAD.replace("ES-MD", "ES-CT");
        let madrid =
            parse_api_payload(other_subdivision.as_bytes(), "ES", Some("ES-MD"), 2026).unwrap();
        assert_eq!(madrid.holidays.len(), 1);
    }

    #[test]
    fn cache_validation_rejects_subdivision_without_nager_provider_support() {
        let root = tempfile::tempdir().unwrap();
        let mut dataset = parse(Some("ES-MD"));
        dataset.subdivision_code = Some("ES-CE".to_string());

        assert_eq!(
            install_dataset(root.path(), dataset).unwrap_err().code(),
            "holiday.dataset_invalid"
        );
        assert!(list_project_calendars(root.path()).unwrap().is_empty());
    }

    #[test]
    fn non_iso_nager_region_identifiers_are_not_treated_as_iso_regions() {
        let payload = r#"[
          {"date":"2026-01-01","name":"National","countryCode":"MZ","nationalHoliday":true,"subdivisionCodes":null,"holidayTypes":["Public"]},
          {"date":"2026-02-01","name":"Local identifier","countryCode":"MZ","nationalHoliday":false,"subdivisionCodes":["MZ-CD"],"holidayTypes":["Public"]}
        ]"#;
        let dataset = parse_api_payload(payload.as_bytes(), "MZ", None, 2026).unwrap();
        assert_eq!(dataset.holidays.len(), 1);
        assert_eq!(dataset.holidays[0].name, "National");
    }

    #[test]
    fn russian_regional_rules_are_combined_with_national_holidays() {
        let payload = r#"[
          {"date":"2026-01-01","name":"Новый год","countryCode":"RU","nationalHoliday":true,"subdivisionCodes":null,"holidayTypes":["Public"]}
        ]"#;

        let chuvashia = parse_api_payload(payload.as_bytes(), "RU", Some("RU-CU"), 2026).unwrap();
        assert_eq!(chuvashia.source, RUSSIA_SOURCE_ID);
        assert!(chuvashia.holidays.iter().any(|holiday| {
            holiday.date == "2026-01-01" && holiday.name == "Новый год"
        }));
        assert!(chuvashia.holidays.iter().any(|holiday| {
            holiday.date == "2026-06-24" && holiday.name == "День Республики"
        }));

        let root = tempfile::tempdir().unwrap();
        install_dataset(root.path(), chuvashia.clone()).unwrap();
        let restored = load_current_dataset(root.path(), "RU", Some("RU-CU"), 2026).unwrap();
        assert_eq!(restored, chuvashia);

        let calendar = restored.to_calendar().unwrap();
        assert!(
            calendar
                .dates
                .contains(&NaiveDate::from_ymd_opt(2026, 6, 24).unwrap())
        );
    }

    #[test]
    fn russian_dataset_version_tracks_all_embedded_calendar_snapshots() {
        let dataset = parse_api_payload(b"[]", "RU", Some("RU-CU"), 2026).unwrap();
        let provenance: RussiaHolidayProvenance =
            serde_json::from_str(&dataset.source_payload_json).unwrap();
        let expected_snapshot_hash = russian_calendar_snapshot_sha256();

        assert_eq!(provenance.format_version, 4);
        assert_eq!(
            provenance.calendar_snapshot_sha256.as_deref(),
            Some(expected_snapshot_hash.as_str())
        );
        assert_eq!(
            dataset.dataset_version,
            hex::encode(Sha256::digest(dataset.source_payload_json.as_bytes()))
        );
    }

    #[test]
    fn russian_dataset_validation_rejects_a_stale_calendar_snapshot_hash() {
        let mut dataset = parse_api_payload(b"[]", "RU", Some("RU-CU"), 2026).unwrap();
        let mut provenance: RussiaHolidayProvenance =
            serde_json::from_str(&dataset.source_payload_json).unwrap();
        provenance.calendar_snapshot_sha256 = Some("00".repeat(32));
        dataset.source_payload_json = serde_json::to_string(&provenance).unwrap();
        dataset.dataset_version =
            hex::encode(Sha256::digest(dataset.source_payload_json.as_bytes()));

        assert_eq!(
            validate_dataset(&dataset).unwrap_err().code(),
            "holiday.dataset_invalid"
        );
    }

    #[test]
    fn russian_national_calendar_includes_fixed_and_transferred_nonworking_days() {
        let dataset = parse_api_payload(b"[]", "RU", None, 2026).unwrap();
        for date in [
            "2026-01-08",
            "2026-01-09",
            "2026-03-09",
            "2026-05-11",
            "2026-12-31",
        ] {
            assert!(dataset.holidays.iter().any(|holiday| holiday.date == date));
        }
        assert_eq!(dataset.source, RUSSIA_SOURCE_ID);
    }

    #[test]
    fn russian_transfer_schedules_cover_pinned_years_and_fail_closed_elsewhere() {
        let expected = [
            (2024, "2024-04-29"),
            (2025, "2025-05-08"),
            (2026, "2026-05-11"),
            (2027, "2027-11-05"),
        ];
        for (year, date) in expected {
            let dataset = parse_api_payload(b"[]", "RU", None, year).unwrap();
            assert!(dataset.holidays.iter().any(|holiday| holiday.date == date));
        }
        assert_eq!(
            parse_api_payload(b"[]", "RU", None, 2028)
                .unwrap_err()
                .code(),
            "holiday.coverage_missing"
        );
    }

    #[test]
    fn legacy_russian_cache_is_upgraded_offline_and_keeps_immutable_history() {
        let root = tempfile::tempdir().unwrap();
        let mut legacy = parse_api_payload(b"[]", "RU", Some("RU-CU"), 2026).unwrap();
        legacy.source = LEGACY_RUSSIA_SOURCE_ID.into();
        let mut legacy_json: serde_json::Value =
            serde_json::from_str(&legacy.source_payload_json).unwrap();
        legacy_json["format_version"] = serde_json::json!(1);
        legacy_json
            .as_object_mut()
            .unwrap()
            .remove("calendar_snapshot_sha256");
        legacy.source_payload_json = legacy_json.to_string();
        legacy.dataset_version = hex::encode(Sha256::digest(legacy.source_payload_json.as_bytes()));
        let legacy_version = legacy.dataset_version.clone();

        let directory = cache_directory(root.path(), "RU", Some("RU-CU"), 2026);
        fs::create_dir_all(directory.join("versions")).unwrap();
        let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
        let legacy_path = directory
            .join("versions")
            .join(format!("{legacy_version}.json"));
        fs::write(&legacy_path, &legacy_bytes).unwrap();
        let pointer = CurrentPointer {
            format_version: 1,
            dataset_version: legacy_version.clone(),
            content_sha256: hex::encode(Sha256::digest(&legacy_bytes)),
        };
        fs::write(
            directory.join("current.json"),
            serde_json::to_vec(&pointer).unwrap(),
        )
        .unwrap();

        let upgraded = load_current_dataset(root.path(), "RU", Some("RU-CU"), 2026).unwrap();
        let upgraded_provenance: RussiaHolidayProvenance =
            serde_json::from_str(&upgraded.source_payload_json).unwrap();

        assert_eq!(upgraded_provenance.format_version, 4);
        let expected_snapshot_hash = russian_calendar_snapshot_sha256();
        assert_eq!(
            upgraded_provenance.calendar_snapshot_sha256.as_deref(),
            Some(expected_snapshot_hash.as_str())
        );
        assert_ne!(upgraded.dataset_version, legacy_version);
        assert!(legacy_path.is_file());

        let pointer: CurrentPointer =
            serde_json::from_slice(&fs::read(directory.join("current.json")).unwrap()).unwrap();
        assert_eq!(pointer.dataset_version, upgraded.dataset_version);
    }

    #[test]
    fn stale_russian_calendar_snapshot_is_rebuilt_from_retained_national_payload() {
        let root = tempfile::tempdir().unwrap();
        let mut stale = parse_api_payload(b"[]", "RU", Some("RU-CU"), 2026).unwrap();
        let mut provenance: RussiaHolidayProvenance =
            serde_json::from_str(&stale.source_payload_json).unwrap();
        provenance.format_version = 4;
        provenance.calendar_snapshot_sha256 = Some("11".repeat(32));
        stale.source_payload_json = serde_json::to_string(&provenance).unwrap();
        stale.dataset_version = hex::encode(Sha256::digest(stale.source_payload_json.as_bytes()));
        let stale_version = stale.dataset_version.clone();

        let directory = cache_directory(root.path(), "RU", Some("RU-CU"), 2026);
        fs::create_dir_all(directory.join("versions")).unwrap();
        let stale_bytes = serde_json::to_vec(&stale).unwrap();
        fs::write(
            directory
                .join("versions")
                .join(format!("{stale_version}.json")),
            &stale_bytes,
        )
        .unwrap();
        let pointer = CurrentPointer {
            format_version: 1,
            dataset_version: stale_version.clone(),
            content_sha256: hex::encode(Sha256::digest(&stale_bytes)),
        };
        fs::write(
            directory.join("current.json"),
            serde_json::to_vec(&pointer).unwrap(),
        )
        .unwrap();

        let refreshed = load_current_dataset(root.path(), "RU", Some("RU-CU"), 2026).unwrap();
        assert_ne!(refreshed.dataset_version, stale_version);
        assert!(
            refreshed
                .holidays
                .iter()
                .any(|holiday| holiday.date == "2026-01-08")
        );
        assert!(
            directory
                .join("versions")
                .join(format!("{stale_version}.json"))
                .is_file()
        );
    }

    #[test]
    fn stale_v3_russian_national_cache_is_rebuilt_offline() {
        let root = tempfile::tempdir().unwrap();
        let mut stale = parse_api_payload(b"[]", "RU", None, 2026).unwrap();
        let mut provenance: RussiaHolidayProvenance =
            serde_json::from_str(&stale.source_payload_json).unwrap();
        provenance.format_version = 3;
        provenance.calendar_snapshot_sha256 = Some("22".repeat(32));
        stale.source_payload_json = serde_json::to_string(&provenance).unwrap();
        stale.dataset_version = hex::encode(Sha256::digest(stale.source_payload_json.as_bytes()));
        let stale_version = stale.dataset_version.clone();

        let directory = cache_directory(root.path(), "RU", None, 2026);
        fs::create_dir_all(directory.join("versions")).unwrap();
        let stale_bytes = serde_json::to_vec(&stale).unwrap();
        fs::write(
            directory
                .join("versions")
                .join(format!("{stale_version}.json")),
            &stale_bytes,
        )
        .unwrap();
        let pointer = CurrentPointer {
            format_version: 1,
            dataset_version: stale_version.clone(),
            content_sha256: hex::encode(Sha256::digest(&stale_bytes)),
        };
        fs::write(
            directory.join("current.json"),
            serde_json::to_vec(&pointer).unwrap(),
        )
        .unwrap();

        let refreshed = load_current_dataset(root.path(), "RU", None, 2026).unwrap();
        assert_ne!(refreshed.dataset_version, stale_version);
        assert!(
            refreshed
                .holidays
                .iter()
                .any(|holiday| holiday.date == "2026-01-08")
        );
        assert!(
            directory
                .join("versions")
                .join(format!("{stale_version}.json"))
                .is_file()
        );
    }

    #[test]
    fn legacy_russian_cache_without_transfer_schedule_returns_coverage_missing() {
        let root = tempfile::tempdir().unwrap();
        let mut legacy = parse_api_payload(b"[]", "ES", None, 2026).unwrap();
        legacy.country_code = "RU".into();
        legacy.year = 2028;
        legacy.source = SOURCE_ID.into();
        legacy.source_payload_json = "[]".into();
        legacy.dataset_version = hex::encode(Sha256::digest(legacy.source_payload_json.as_bytes()));
        legacy.coverage_start = "2028-01-01".into();
        legacy.coverage_end = "2028-12-31".into();

        let directory = cache_directory(root.path(), "RU", None, 2028);
        fs::create_dir_all(directory.join("versions")).unwrap();
        let bytes = serde_json::to_vec(&legacy).unwrap();
        let version = legacy.dataset_version.clone();
        fs::write(
            directory.join("versions").join(format!("{version}.json")),
            &bytes,
        )
        .unwrap();
        let pointer = CurrentPointer {
            format_version: 1,
            dataset_version: version,
            content_sha256: hex::encode(Sha256::digest(&bytes)),
        };
        fs::write(
            directory.join("current.json"),
            serde_json::to_vec(&pointer).unwrap(),
        )
        .unwrap();

        assert_eq!(
            load_current_dataset(root.path(), "RU", None, 2028)
                .unwrap_err()
                .code(),
            "holiday.coverage_missing"
        );
    }

    #[test]
    fn russian_regional_weekend_substitution_matches_pinned_rules() {
        let payload = br#"[]"#;

        let kalmykia = parse_api_payload(payload, "RU", Some("RU-KL"), 2026).unwrap();
        assert!(
            kalmykia
                .holidays
                .iter()
                .any(|holiday| holiday.date == "2026-07-06")
        );
        assert!(
            kalmykia
                .holidays
                .iter()
                .any(|holiday| holiday.date == "2026-12-28")
        );

        let belgorod = parse_api_payload(payload, "RU", Some("RU-BEL"), 2026).unwrap();
        assert!(
            belgorod
                .holidays
                .iter()
                .any(|holiday| holiday.date == "2026-07-13")
        );
    }

    #[test]
    fn russian_computed_regional_dates_match_jollyday_fixtures() {
        let payload = br#"[]"#;
        for (year, expected) in [
            (2024, "2024-05-14"),
            (2025, "2025-04-29"),
            (2026, "2026-04-21"),
        ] {
            let krasnodar = parse_api_payload(payload, "RU", Some("RU-KDA"), year).unwrap();
            assert!(
                krasnodar
                    .holidays
                    .iter()
                    .any(|holiday| holiday.date == expected)
            );
        }

        for (year, expected) in [
            (2024, "2024-11-18"),
            (2025, "2025-11-24"),
            (2026, "2026-11-23"),
        ] {
            let north_ossetia = parse_api_payload(payload, "RU", Some("RU-SE"), year).unwrap();
            assert!(
                north_ossetia
                    .holidays
                    .iter()
                    .any(|holiday| holiday.date == expected)
            );
        }
    }

    #[test]
    fn russian_regions_without_complete_verified_rules_are_rejected() {
        assert_eq!(
            parse_api_payload(b"[]", "RU", Some("RU-TA"), 2026)
                .unwrap_err()
                .code(),
            "holiday.dataset_invalid"
        );
        assert_eq!(
            parse_api_payload(b"[]", "RU", Some("RU-AD"), 2026)
                .unwrap_err()
                .code(),
            "holiday.dataset_invalid"
        );
    }

    #[test]
    fn rejects_iso_region_in_payload_when_not_in_pinned_nager_manifest() {
        let payload = PAYLOAD.replace("ES-MD", "ES-CE");
        assert_eq!(
            parse_api_payload(payload.as_bytes(), "ES", Some("ES-MD"), 2026)
                .unwrap_err()
                .code(),
            "holiday.dataset_invalid"
        );
    }

    #[test]
    fn rejects_country_year_and_regional_coverage_mismatches() {
        let wrong_country = PAYLOAD.replace("\"countryCode\":\"ES\"", "\"countryCode\":\"PT\"");
        assert_eq!(
            parse_api_payload(wrong_country.as_bytes(), "ES", None, 2026)
                .unwrap_err()
                .code(),
            "holiday.dataset_invalid"
        );
        let wrong_year = PAYLOAD.replace("2026-01-01", "2027-01-01");
        assert_eq!(
            parse_api_payload(wrong_year.as_bytes(), "ES", None, 2026)
                .unwrap_err()
                .code(),
            "holiday.dataset_invalid"
        );
        let no_subdivision = PAYLOAD.replace(
            "\"subdivisionCodes\":[\"ES-MD\"]",
            "\"subdivisionCodes\":null",
        );
        assert_eq!(
            parse_api_payload(no_subdivision.as_bytes(), "ES", Some("ES-MD"), 2026)
                .unwrap_err()
                .code(),
            "holiday.dataset_invalid"
        );
    }

    #[test]
    fn immutable_versions_and_current_pointer_round_trip() {
        let root = tempfile::tempdir().unwrap();
        let dataset = parse(Some("ES-MD"));
        let version = dataset.dataset_version.clone();
        let report = install_dataset(root.path(), dataset).unwrap();
        assert_eq!(report.dataset_version, version);

        let loaded = load_current_dataset(root.path(), "ES", Some("ES-MD"), 2026).unwrap();
        assert_eq!(loaded.dataset_version, version);
        let calendar = loaded.to_calendar().unwrap();
        assert_eq!(calendar.country_code, "ES");
        assert_eq!(calendar.subdivision_code.as_deref(), Some("ES-MD"));
        assert_eq!(calendar.dates.len(), 2);

        let statuses = list_project_calendars(root.path()).unwrap();
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].dataset_version, version);
    }

    #[test]
    fn new_refresh_retains_the_previous_immutable_version() {
        let root = tempfile::tempdir().unwrap();
        let first = parse(None);
        let first_version = first.dataset_version.clone();
        install_dataset(root.path(), first).unwrap();

        let changed_payload = NATIONAL_PAYLOAD.replace("New Year", "New Year's Day");
        let second = parse_api_payload(changed_payload.as_bytes(), "ES", None, 2026).unwrap();
        let second_version = second.dataset_version.clone();
        assert_ne!(first_version, second_version);
        install_dataset(root.path(), second).unwrap();

        let current = load_current_dataset(root.path(), "ES", None, 2026).unwrap();
        assert_eq!(current.dataset_version, second_version);
        let versions = cache_directory(root.path(), "ES", None, 2026).join("versions");
        assert_eq!(fs::read_dir(versions).unwrap().count(), 2);
        assert!(
            cache_directory(root.path(), "ES", None, 2026)
                .join("versions")
                .join(format!("{first_version}.json"))
                .is_file()
        );
    }

    #[test]
    fn source_payload_hash_is_verified_before_installation() {
        let root = tempfile::tempdir().unwrap();
        let mut dataset = parse(None);
        dataset.source_payload_json.push(' ');
        assert_eq!(
            install_dataset(root.path(), dataset).unwrap_err().code(),
            "holiday.dataset_invalid"
        );
        assert!(list_project_calendars(root.path()).unwrap().is_empty());
    }

    #[test]
    fn unchanged_refresh_reuses_the_existing_immutable_version() {
        let root = tempfile::tempdir().unwrap();
        let dataset = parse(None);
        let version = dataset.dataset_version.clone();
        let first = install_dataset(root.path(), dataset.clone()).unwrap();
        let mut refreshed = dataset;
        refreshed.fetched_at = "2026-11-30T00:00:00+00:00".into();
        let second = install_dataset(root.path(), refreshed).unwrap();
        assert_eq!(first.dataset_version, version);
        assert_eq!(second.dataset_version, version);
        assert_eq!(second.fetched_at, first.fetched_at);
        let versions = cache_directory(root.path(), "ES", None, 2026).join("versions");
        assert_eq!(fs::read_dir(versions).unwrap().count(), 1);
    }

    #[test]
    fn installed_dataset_drives_weekday_expansion_without_network() {
        let root = tempfile::tempdir().unwrap();
        crate::region::initialize_project_region(root.path(), Some("ES"), Some("ES-MD")).unwrap();
        install_dataset(root.path(), parse(Some("ES-MD"))).unwrap();
        let calendar = read_project_calendar(root.path(), 2026).unwrap();
        let rule = crate::recurrence::RecurrenceRule::parse("WEEKDAYS").unwrap();
        let exclusions = std::collections::HashSet::new();
        let expanded = crate::recurrence::expand_dates(
            &rule,
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            crate::recurrence::ExpansionOptions {
                range_start: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                range_end: NaiveDate::from_ymd_opt(2026, 1, 2).unwrap(),
                exdates: &exclusions,
                monthly_missing_day_policy: crate::recurrence::MonthlyMissingDayPolicy::Ask,
                leap_day_policy: crate::recurrence::LeapDayPolicy::Ask,
                holidays: Some(&calendar),
                max_results: 10,
            },
        )
        .unwrap();
        assert_eq!(
            expanded.dates,
            vec![NaiveDate::from_ymd_opt(2026, 1, 2).unwrap()]
        );
        assert_eq!(
            expanded.holiday_dataset_version.as_deref(),
            Some(calendar.dataset_version.as_str())
        );
    }

    #[test]
    fn range_calendar_rejects_reversed_date_windows() {
        let root = tempfile::tempdir().unwrap();
        let start = NaiveDate::from_ymd_opt(2026, 2, 2).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 2, 1).unwrap();
        assert_eq!(
            read_project_calendar_range(root.path(), start, end)
                .unwrap_err()
                .code(),
            "holiday.invalid_range"
        );
    }

    #[test]
    fn range_calendar_merges_years_for_cross_year_weekday_expansion() {
        let root = tempfile::tempdir().unwrap();
        crate::region::initialize_project_region(root.path(), Some("ES"), None).unwrap();
        install_dataset(root.path(), parse(None)).unwrap();
        let payload_2027 = NATIONAL_PAYLOAD.replace("2026-", "2027-");
        let next_year = parse_api_payload(payload_2027.as_bytes(), "ES", None, 2027).unwrap();
        install_dataset(root.path(), next_year).unwrap();

        let start = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let end = NaiveDate::from_ymd_opt(2027, 1, 2).unwrap();
        let calendar = read_project_calendar_range(root.path(), start, end).unwrap();
        let rule = crate::recurrence::RecurrenceRule::parse("WEEKDAYS").unwrap();
        let exclusions = std::collections::HashSet::new();
        let expanded = crate::recurrence::expand_dates(
            &rule,
            start,
            crate::recurrence::ExpansionOptions {
                range_start: start,
                range_end: end,
                exdates: &exclusions,
                monthly_missing_day_policy: crate::recurrence::MonthlyMissingDayPolicy::Ask,
                leap_day_policy: crate::recurrence::LeapDayPolicy::Ask,
                holidays: Some(&calendar),
                max_results: 10,
            },
        )
        .unwrap();
        assert_eq!(expanded.dates, vec![start]);
        assert_eq!(calendar.covered_from.year(), 2026);
        assert_eq!(calendar.covered_through.year(), 2027);
    }

    #[test]
    fn missing_cache_is_not_fetched_implicitly() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            read_project_calendar(root.path(), 2026).unwrap_err().code(),
            "holiday.region_required"
        );
        crate::region::initialize_project_region(root.path(), Some("ES"), None).unwrap();
        assert_eq!(
            read_project_calendar(root.path(), 2026).unwrap_err().code(),
            "holiday.coverage_missing"
        );
    }

    #[test]
    fn failed_refresh_keeps_the_previous_current_pointer() {
        let root = tempfile::tempdir().unwrap();
        install_dataset(root.path(), parse(None)).unwrap();
        let pointer_path = cache_directory(root.path(), "ES", None, 2026).join("current.json");
        let before = fs::read(&pointer_path).unwrap();
        let invalid = PAYLOAD.replace(r#""countryCode":"ES""#, r#""countryCode":"PT""#);
        assert_eq!(
            refresh_from_payload(root.path(), "ES", None, 2026, invalid.as_bytes())
                .unwrap_err()
                .code(),
            "holiday.dataset_invalid"
        );
        assert_eq!(fs::read(&pointer_path).unwrap(), before);
        assert!(load_current_dataset(root.path(), "ES", None, 2026).is_ok());
    }

    #[test]
    fn corrupt_cache_pointer_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let dataset = parse(None);
        install_dataset(root.path(), dataset).unwrap();
        let pointer = cache_directory(root.path(), "ES", None, 2026).join("current.json");
        fs::write(pointer, b"{").unwrap();
        assert_eq!(
            load_current_dataset(root.path(), "ES", None, 2026)
                .unwrap_err()
                .code(),
            "holiday.cache_corrupt"
        );
    }

    #[test]
    fn cross_year_calendar_fails_closed_when_any_year_is_missing() {
        let root = tempfile::tempdir().unwrap();
        crate::region::initialize_project_region(root.path(), Some("ES"), None).unwrap();
        install_dataset(root.path(), parse(None)).unwrap();

        let start = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let end = NaiveDate::from_ymd_opt(2027, 1, 2).unwrap();
        assert_eq!(
            read_project_calendar_range(root.path(), start, end)
                .unwrap_err()
                .code(),
            "holiday.coverage_missing"
        );
    }
}
