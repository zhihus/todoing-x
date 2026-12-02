#!/usr/bin/env python3
"""Regenerate and verify the pinned ISO 3166-2 and Nager.Date region registries."""

from __future__ import annotations

import argparse
import concurrent.futures
import difflib
import json
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REGION_DIR = ROOT / "data" / "region"
ISO_OUTPUT_PATH = REGION_DIR / "iso-3166-2.json"
NAGER_OUTPUT_PATH = REGION_DIR / "nager-subdivisions.json"

ISO_SOURCE_URL = (
    "https://sources.debian.org/data/main/i/iso-codes/4.20.1-1/data/iso_3166-2.json"
)
ISO_SOURCE_VERSION = "4.20.1"
ISO_SOURCE_PACKAGE = "iso-codes 4.20.1-1"
ISO_SOURCE_FILE_SIZE = 498028
ISO_UPSTREAM = "https://salsa.debian.org/iso-codes-team/iso-codes"

NAGER_COMMIT = "39f683017c3ed49783a84ff142877e49dd95801e"
NAGER_API = "https://nagerholidays.com/api/v4/Holidays/{countryCode}/{year}"
PROVIDER_FILES = (
    "src/Nager.Date/HolidayProviders/FranceHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/MozambiqueHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/ItalyHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/BrazilHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/ElSalvadorHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/PortugalHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/AustriaHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/GermanyHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/MicronesiaHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/CanadaHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/ChileHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/SpainHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/CaribbeanNetherlandsHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/AustraliaHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/BosniaAndHerzegovinaHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/UnitedStatesHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/NewZealandHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/UnitedKingdomHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/SwitzerlandHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/SouthKoreaHolidayProvider.cs",
    "src/Nager.Date/HolidayProviders/SaintHelenaAscensionTristanDaCunhaHolidayProvider.cs",
)

METHOD_RE = re.compile(r"\bGetSubdivisionCodes\s*\(\s*\)\s*\{")
DICTIONARY_RE = re.compile(
    r"\breturn\s+new\s+Dictionary\s*<\s*string\s*,\s*string\s*>\s*\{"
)
ENTRY_RE = re.compile(
    r'\{\s*"([A-Z]{2}-[A-Z0-9]{1,3})"\s*,\s*"(?:\\.|[^"\\])*"\s*\}\s*,?'
)
COUNTRY_RE = re.compile(r":\s*base\s*\(\s*CountryCode\.([A-Z]{2})\s*\)")


def fetch_bytes(url: str) -> bytes:
    request = urllib.request.Request(
        url, headers={"User-Agent": "todoing-region-reference-generator"}
    )
    try:
        with urllib.request.urlopen(request, timeout=45) as response:
            return response.read()
    except (OSError, urllib.error.URLError) as error:
        raise RuntimeError(f"cannot fetch pinned source {url}: {error}") from error


def build_iso_snapshot() -> dict[str, object]:
    raw = fetch_bytes(ISO_SOURCE_URL)
    if len(raw) != ISO_SOURCE_FILE_SIZE:
        raise ValueError(
            f"Debian ISO source size changed: expected {ISO_SOURCE_FILE_SIZE}, got {len(raw)}"
        )
    payload = json.loads(raw.decode("utf-8"))
    records = payload.get("3166-2")
    if not isinstance(records, list) or not records:
        raise ValueError("Debian ISO source has no 3166-2 record list")

    codes = [record.get("code") for record in records if isinstance(record, dict)]
    if len(codes) != len(records) or any(not isinstance(code, str) for code in codes):
        raise ValueError("Debian ISO source contains a malformed subdivision record")
    if len(codes) != len(set(codes)):
        raise ValueError("Debian ISO source contains duplicate subdivision codes")
    if len(codes) != 5046:
        raise ValueError(f"Debian ISO source code count changed: expected 5046, got {len(codes)}")

    return {
        "format_version": 1,
        "source": "iso-codes",
        "upstream": ISO_UPSTREAM,
        "source_version": ISO_SOURCE_VERSION,
        "source_package": ISO_SOURCE_PACKAGE,
        "source_url": ISO_SOURCE_URL,
        "source_file": "data/iso_3166-2.json",
        "source_file_size_bytes": ISO_SOURCE_FILE_SIZE,
        "codes": sorted(codes),
    }


def strip_comments(source: str) -> str:
    """Remove C# comments without treating comment markers inside strings as comments."""
    output: list[str] = []
    index = 0
    state = "code"
    while index < len(source):
        current = source[index]
        following = source[index + 1] if index + 1 < len(source) else ""

        if state == "line_comment":
            if current == "\n":
                output.append("\n")
                state = "code"
            else:
                output.append(" ")
            index += 1
            continue

        if state == "block_comment":
            if current == "*" and following == "/":
                output.extend((" ", " "))
                state = "code"
                index += 2
            else:
                output.append("\n" if current == "\n" else " ")
                index += 1
            continue

        if state in ("string", "char"):
            output.append(current)
            if current == "\\" and index + 1 < len(source):
                output.append(source[index + 1])
                index += 2
                continue
            if (state == "string" and current == '"') or (
                state == "char" and current == "'"
            ):
                state = "code"
            index += 1
            continue

        if current == "/" and following == "/":
            output.extend((" ", " "))
            state = "line_comment"
            index += 2
        elif current == "/" and following == "*":
            output.extend((" ", " "))
            state = "block_comment"
            index += 2
        elif current == '"':
            output.append(current)
            state = "string"
            index += 1
        elif current == "'":
            output.append(current)
            state = "char"
            index += 1
        else:
            output.append(current)
            index += 1

    if state == "block_comment":
        raise ValueError("unterminated C# block comment")
    return "".join(output)


def matching_brace(source: str, opening: int) -> int:
    """Return the matching closing brace, ignoring braces inside C# literals."""
    depth = 0
    state = "code"
    index = opening
    while index < len(source):
        current = source[index]
        if state in ("string", "char"):
            if current == "\\":
                index += 2
                continue
            if (state == "string" and current == '"') or (
                state == "char" and current == "'"
            ):
                state = "code"
            index += 1
            continue
        if current == '"':
            state = "string"
        elif current == "'":
            state = "char"
        elif current == "{":
            depth += 1
        elif current == "}":
            depth -= 1
            if depth == 0:
                return index
        index += 1
    raise ValueError("unbalanced C# braces")


def fetch_provider_source(path: str) -> str:
    url = f"https://raw.githubusercontent.com/nager/Nager.Date/{NAGER_COMMIT}/{path}"
    return fetch_bytes(url).decode("utf-8")


def parse_provider(path: str, source: str) -> dict[str, object]:
    source = strip_comments(source)
    if "ISubdivisionCodesProvider" not in source:
        raise ValueError(f"{path}: provider no longer implements ISubdivisionCodesProvider")

    method_matches = list(METHOD_RE.finditer(source))
    if len(method_matches) != 1:
        raise ValueError(f"{path}: expected exactly one GetSubdivisionCodes method")

    method_open = method_matches[0].end() - 1
    method_close = matching_brace(source, method_open)
    method_body = source[method_open + 1 : method_close]

    dictionary_match = DICTIONARY_RE.search(method_body)
    if dictionary_match is None:
        raise ValueError(f"{path}: unsupported GetSubdivisionCodes implementation")

    dictionary_open = dictionary_match.end() - 1
    dictionary_close = matching_brace(method_body, dictionary_open)
    dictionary_body = method_body[dictionary_open + 1 : dictionary_close]

    pairs = list(ENTRY_RE.finditer(dictionary_body))
    residual = ENTRY_RE.sub("", dictionary_body)
    if re.sub(r"[\s,]", "", residual):
        raise ValueError(f"{path}: dictionary contains non-literal or unparsed entries")
    codes = [match.group(1) for match in pairs]
    if not codes:
        raise ValueError(f"{path}: subdivision dictionary is empty")
    if len(codes) != len(set(codes)):
        raise ValueError(f"{path}: subdivision dictionary contains duplicate codes")

    country_matches = list(COUNTRY_RE.finditer(source))
    if len(country_matches) != 1:
        raise ValueError(f"{path}: expected exactly one CountryCode in the base constructor")
    country_code = country_matches[0].group(1)
    if any(not code.startswith(f"{country_code}-") for code in codes):
        raise ValueError(f"{path}: a subdivision code has the wrong country prefix")

    return {
        "country_code": country_code,
        "source_file": path,
        "subdivisions": sorted(codes),
    }


def build_nager_registry(iso_codes: set[str]) -> dict[str, object]:
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as executor:
        sources = list(executor.map(fetch_provider_source, PROVIDER_FILES))
    providers = [
        parse_provider(path, source)
        for path, source in zip(PROVIDER_FILES, sources, strict=True)
    ]

    all_codes = [code for provider in providers for code in provider["subdivisions"]]
    if len(all_codes) != len(set(all_codes)):
        raise ValueError("Nager.Date provider sources contain duplicate subdivision codes")

    excluded = [
        {
            "country_code": provider["country_code"],
            "code": code,
            "source_file": provider["source_file"],
            "reason": (
                "Present in the pinned Nager.Date provider source but absent from "
                "the pinned ISO 3166-2 registry; not accepted as an ISO subdivision."
            ),
        }
        for provider in providers
        for code in provider["subdivisions"]
        if code not in iso_codes
    ]

    return {
        "format_version": 1,
        "source": "nager/Nager.Date",
        "source_commit": NAGER_COMMIT,
        "api": NAGER_API,
        "providers": providers,
        "excluded_codes": excluded,
    }


def serialized(payload: dict[str, object]) -> str:
    return json.dumps(payload, ensure_ascii=False, indent=2) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="verify the committed JSON files")
    mode.add_argument("--write", action="store_true", help="write the generated JSON files")
    args = parser.parse_args()

    try:
        iso_snapshot = build_iso_snapshot()
        nager_registry = build_nager_registry(set(iso_snapshot["codes"]))
        generated = {
            ISO_OUTPUT_PATH: serialized(iso_snapshot),
            NAGER_OUTPUT_PATH: serialized(nager_registry),
        }

        if args.write:
            for path, content in generated.items():
                path.write_text(content, encoding="utf-8", newline="\n")
                print(f"Updated {path.relative_to(ROOT)}")
            return 0

        stale = False
        for path, expected in generated.items():
            current = path.read_text(encoding="utf-8")
            if current == expected:
                continue
            stale = True
            diff = difflib.unified_diff(
                current.splitlines(),
                expected.splitlines(),
                fromfile=str(path.relative_to(ROOT)),
                tofile="generated",
                lineterm="",
            )
            print("\n".join(diff), file=sys.stderr)

        if stale:
            print(
                "ERROR: region reference data is stale; run "
                "python scripts/update-region-reference-data.py --write",
                file=sys.stderr,
            )
            return 1

        print(
            "PASS: ISO 3166-2 snapshot and Nager.Date subdivision registry "
            "match their pinned upstream sources"
        )
        return 0
    except (OSError, ValueError, RuntimeError, json.JSONDecodeError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
