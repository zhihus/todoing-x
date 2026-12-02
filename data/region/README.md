# Region reference data

The application embeds two pinned, local reference snapshots. Runtime validation performs no network request.

## ISO 3166-2

- Source: Debian `iso-codes`, version `4.20.1`.
- Upstream: https://salsa.debian.org/iso-codes-team/iso-codes
- Mirror snapshot commit: `74623235ae99f6e835e1e465017ce4c544ae6b53`.
- Source file: `data/iso_3166-2.json`.
- Embedded records: 5,046 subdivision codes.
- License: LGPL-2.1-or-later. See `data/region/licenses/iso-codes-LGPL-2.1-or-later.txt`.

## Nager.Date subdivision support

- Source: `nager/Nager.Date`, commit `39f683017c3ed49783a84ff142877e49dd95801e`.
- Provider interface: `ISubdivisionCodesProvider.GetSubdivisionCodes()`.
- Embedded providers: 21.
- Source codes: 308.
- Source codes also present in the pinned ISO registry: 295.
- Source codes excluded because they are not in the ISO registry: 13.
- License: MIT. See `data/region/licenses/Nager.Date-MIT.txt`.

The Nager list is extracted from each provider's `GetSubdivisionCodes()` implementation, not inferred from a year's holiday response. A region can therefore have zero regional public holidays in a given year and still have confirmed provider coverage.

## Validation rule

A configured subdivision is accepted only when its exact code is present in both snapshots: ISO 3166-2 and the pinned Nager provider list. Nager codes absent from the ISO snapshot remain visible in `nager-subdivisions.json` under `excluded_codes`, but are never accepted as ISO codes.

Current discrepancies are deliberate fail-closed exclusions:

- Mozambique provider codes `MZ-CD`, `MZ-GZ`, `MZ-IH`, `MZ-MA`, `MZ-MP`, `MZ-MT`, `MZ-NA`, `MZ-NI`, `MZ-SO`, `MZ-TE`, `MZ-ZA` do not match ISO 3166-2 codes for Mozambique.
- South Korea provider codes `KR-51` and `KR-52` are absent from this ISO snapshot.

When refreshing a holiday dataset, regional entries whose subdivision identifiers are not ISO codes are ignored; valid ISO identifiers not listed by the pinned Nager provider manifest cause the response to fail validation. A selected region must be in the intersection before its year dataset can be installed.

## Updating snapshots

To update either source, pin a new immutable upstream tag/commit, regenerate the JSON from the source data/provider implementations, review every newly added or removed code and every cross-source discrepancy, then update this document and the focused registry tests. Never mark a region supported merely because a year payload contains a matching holiday.
