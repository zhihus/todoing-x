# Region reference data

The application embeds pinned, local reference snapshots. Runtime validation performs no network request.

## ISO 3166-2

- Source of record: Debian Sources, package `iso-codes 4.20.1-1`.
- Published source file: https://sources.debian.org/src/iso-codes/4.20.1-1/data/iso_3166-2.json
- Raw source used by the verifier: https://sources.debian.org/data/main/i/iso-codes/4.20.1-1/data/iso_3166-2.json
- Upstream project: https://salsa.debian.org/iso-codes-team/iso-codes
- Debian source file size: 498,028 bytes.
- Embedded projection: 5,046 distinct subdivision codes, including 83 Russian federal subjects.
- License: LGPL-2.1-or-later. See `data/region/licenses/iso-codes-LGPL-2.1-or-later.txt`.

The pinned data version is the Debian-published 4.20.1 source package. CI fetches this exact source file, verifies its size and record count, and regenerates the embedded ISO code projection.

## Nager.Date subdivision support

- Source: `nager/Nager.Date`, commit `39f683017c3ed49783a84ff142877e49dd95801e`.
- Provider interface: `ISubdivisionCodesProvider.GetSubdivisionCodes()`.
- Embedded providers: 21.
- Source codes: 308.
- Source codes also present in the pinned ISO registry: 295.
- Source codes excluded because they are not in the ISO registry: 13.
- License: MIT. See `data/region/licenses/Nager.Date-MIT.txt`.

The Nager list is generated from literal dictionaries in the 21 pinned provider source files by `scripts/update-region-reference-data.py`. The generator fetches files by immutable commit SHA, strips C# comments safely, rejects unsupported/dynamic dictionary expressions and verifies each country prefix. Nager.Date does **not** provide Russian regional subdivision calendars; its Russia provider is national-only.

## Russian regional calendars

Russia is handled separately using the Apache-2.0 Jollyday Russian calendar rules, pinned at commit `f3e6d8364829b1bcb7813d088182356b901b174d`.

- All 83 Russian ISO 3166-2 subdivision codes are reconciled against the pinned Debian ISO source.
- Eight subjects currently have computable, statute-based regional rules implemented: Belgorod Oblast (`RU-BEL`), Chuvashia (`RU-CU`), Krasnodar Krai (`RU-KDA`), Kalmykia (`RU-KL`), Penza Oblast (`RU-PNZ`), Saratov Oblast (`RU-SAR`), North Ossetia-Alania (`RU-SE`) and Stavropol Krai (`RU-STA`).
- Regional dates are added to the Nager national holiday dataset before it is installed in the local immutable cache.
- Regional rules retain their source commit and legal act URLs in the generated snapshot.
- Tatarstan (`RU-TA`) and Bashkortostan (`RU-BA`) are explicitly deferred: their permanent regional calendar also includes annually announced Islamic holidays, which are not yet calculated by this Rust provider.
- The other 73 subjects are not marked as regionally covered. ISO membership alone is not proof of an applicable regional holiday calendar.

The pinned Jollyday rules include fixed dates, weekend substitution, Radonitsa (Julian Orthodox Easter + 9 days) and the North Ossetian Djeorguyba rule. Tests pin known calculated dates for 2024–2026. The imported regional law references are carried over from Jollyday and have not yet been independently audited against each region's official publication portal. **Known completeness gap: Kalmykia (`RU-KL`) currently embeds only 5 July and 28 December. Law No. 156-III-Z also establishes the annually announced non-working holidays Tsagan Sar, Buddha's birthday and Zul; these dates are not represented in the current rule snapshot. Until the annual decrees are incorporated and tested, `RU-KL` must not be described as a complete regional working-day calendar.**

### Russian five-day weekday calendar

The pinned Nager.Date Russia provider [source](https://github.com/nager/Nager.Date/blob/39f683017c3ed49783a84ff142877e49dd95801e/src/Nager.Date/HolidayProviders/RussiaHolidayProvider.cs) supplies fixed federal holiday dates but has no regional subdivision provider or annual transfer schedule. The local Russian calendar combines those dates with the Article 112 fixed holiday on 8 January, a pinned weekday-transfer registry, and (when a subdivision is selected) the eight Jollyday-derived regional rule sets listed above.

The transfer registry records Government resolutions for 2024–2027: No. 1314, No. 1335, No. 1466 and No. 1187. It also contains Article 112 substitutions for federal holidays that fall on a weekend outside the special 1–8 January transfer procedure. Source publication links and transfer pairs are stored in `russia-working-days.json`. Both country-only and regional Russian datasets apply these dates.

**Coverage is limited to 2024–2027 and a Monday–Friday workweek.** Other Russian years fail closed with `holiday.coverage_missing` until their transfer schedule is pinned. This is not a complete payroll calendar: six-day schedules, working Saturdays, shortened workday hours and regional holidays outside the eight listed subjects are not represented. Tatarstan and Bashkortostan remain deferred; the other 73 subjects are not marked covered. The eight imported regional law references still need independent verification against official regional publication portals.

The Russian cache fingerprint covers the calendar-engine version and both embedded JSON snapshots (`russia-regional-rules.json` and `russia-working-days.json`). Legacy national and regional Russian caches are rebuilt offline from their retained Nager payload; the previous immutable version is retained and the current pointer advances to the new snapshot. CI Run [#1785](https://github.com/zhihus/todoing-x/actions/runs/46956157407) passed on both Linux and Windows: all three reference generators, `cargo fmt --check`, `cargo check --all-targets`, and the focused region/holiday tests (7 + 12 + 33 tests per OS). The full Rust test job, Clippy, OpenSpec validation and release packaging are skipped for Draft PRs and remain unverified. The separate production-calendar fixture and regional-law audits remain open.
Check all Russian reference inputs:

```sh
python scripts/update-russian-region-reference.py --check
python scripts/update-russian-working-days.py --check
```

Regenerate the corresponding snapshot only after verifying and intentionally changing its pinned legal/source input:

```sh
python scripts/update-russian-region-reference.py --write
python scripts/update-russian-working-days.py --write
```

## Verification commands

```sh
python scripts/update-region-reference-data.py --check
python scripts/update-russian-region-reference.py --check
python scripts/update-russian-working-days.py --check
```

CI runs all three reference-data generator checks and the focused Rust region/holiday tests on Linux and Windows for draft PRs.

## Validation rule

A configured subdivision is accepted only when its exact ISO code exists and a pinned regional calendar provider covers it: Nager.Date for its provider regions, or the Jollyday-derived rules for the eight listed Russian subjects. A configured region is not accepted merely because its ISO code exists or a year payload happens to contain a matching holiday.

Nager codes absent from the ISO snapshot remain visible in `nager-subdivisions.json` under `excluded_codes`. The runtime remains local and fail-closed; annual holiday presence is never used as a proxy for provider support.
