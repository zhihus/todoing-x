# Region reference data

The application embeds two pinned, local reference snapshots. Runtime validation performs no network request.

## ISO 3166-2

- Source of record: Debian Sources, package `iso-codes 4.20.1-1`.
- Published source file: https://sources.debian.org/src/iso-codes/4.20.1-1/data/iso_3166-2.json
- Upstream project: https://salsa.debian.org/iso-codes-team/iso-codes
- Debian source file size: 498,028 bytes.
- Embedded projection: 5,046 distinct subdivision codes, stored in `iso-3166-2.json`.
- License: LGPL-2.1-or-later. See `data/region/licenses/iso-codes-LGPL-2.1-or-later.txt`.

The old third-party GitHub mirror is not used as the provenance authority. The pinned data version is the Debian-published 4.20.1 source package.

## Nager.Date subdivision support

- Source: `nager/Nager.Date`, commit `39f683017c3ed49783a84ff142877e49dd95801e`.
- Provider interface: `ISubdivisionCodesProvider.GetSubdivisionCodes()`.
- Embedded providers: 21.
- Source codes: 308.
- Source codes also present in the pinned ISO registry: 295.
- Source codes excluded because they are not in the ISO registry: 13.
- License: MIT. See `data/region/licenses/Nager.Date-MIT.txt`.

The Nager list is generated from the literal dictionaries in the 21 pinned provider source files by `scripts/update-region-reference-data.py`. The generator fetches files by immutable commit SHA, strips C# comments safely, rejects unsupported/dynamic dictionary expressions and verifies each country prefix. A region can therefore have zero regional public holidays in a given year and still have confirmed provider coverage.

Run the generator check with:

```sh
python scripts/update-region-reference-data.py --check
```

Regenerate the committed JSON after deliberately changing the pinned source commit/provider list with:

```sh
python scripts/update-region-reference-data.py --write
```

CI runs the check against the pinned source files. A mismatch fails the check; it does not silently rewrite the committed registry.

## Validation rule

A configured subdivision is accepted only when its exact code is present in both snapshots: ISO 3166-2 and the pinned Nager provider list. Nager codes absent from the ISO snapshot remain visible in `nager-subdivisions.json` under `excluded_codes`, but are never accepted as ISO codes.

Current discrepancies are deliberate fail-closed exclusions:

- Mozambique provider codes `MZ-CD`, `MZ-GZ`, `MZ-IH`, `MZ-MA`, `MZ-MP`, `MZ-MT`, `MZ-NA`, `MZ-NI`, `MZ-SO`, `MZ-TE`, `MZ-ZA` do not match ISO 3166-2 codes for Mozambique.
- South Korea provider codes `KR-51` and `KR-52` are absent from this ISO snapshot.

When refreshing a holiday dataset, regional entries whose subdivision identifiers are not ISO codes are ignored; valid ISO identifiers not listed by the pinned Nager provider manifest cause the response to fail validation. A selected region must be in the intersection before its year dataset can be installed.

Never mark a region supported merely because a year payload contains a matching holiday.
