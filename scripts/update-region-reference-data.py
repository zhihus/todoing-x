#!/usr/bin/env python3
"""Regenerate the pinned Nager.Date subdivision registry."""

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
ISO_PATH = REGION_DIR / "iso-3166-2.json"
OUTPUT_PATH = REGION_DIR / "nager-subdivisions.json"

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


def fetch_source(path: str) -> str:
    url = f"https://raw.githubusercontent.com/nager/Nager.Date/{NAGER_COMMIT}/{path}"
    request = urllib.request.Request(
        url, headers={"User-Agent": "todoing-region-reference-generator"}
    )
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return response.read().decode("utf-8")
    except (OSError, UnicodeDecodeError, urllib.error.URLError) as error:
        raise RuntimeError(f"cannot fetch pinned source {path}: {error}") from error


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


def build_registry() -> dict[str, object]:
    iso_payload = json.loads(ISO_PATH.read_text(encoding="utf-8"))
    iso_codes = iso_payload.get("codes")
    if not isinstance(iso_codes, list) or not iso_codes:
        raise ValueError(f"{ISO_PATH}: missing ISO code list")
    if len(iso_codes) != len(set(iso_codes)):
        raise ValueError(f"{ISO_PATH}: duplicate ISO subdivision codes")
    iso_set = set(iso_codes)

    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as executor:
        sources = list(executor.map(fetch_source, PROVIDER_FILES))
    providers = [
        parse_provider(path, source)
        for path, source in zip(PROVIDER_FILES, sources, strict=True)
    ]

    all_codes = [
        code for provider in providers for code in provider["subdivisions"]
    ]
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
        if code not in iso_set
    ]

    return {
        "format_version": 1,
        "source": "nager/Nager.Date",
        "source_commit": NAGER_COMMIT,
        "api": NAGER_API,
        "providers": providers,
        "excluded_codes": excluded,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="verify the committed JSON")
    mode.add_argument("--write", action="store_true", help="write the generated JSON")
    args = parser.parse_args()

    try:
        generated = json.dumps(build_registry(), ensure_ascii=False, indent=2) + "\n"
        if args.write:
            OUTPUT_PATH.write_text(generated, encoding="utf-8", newline="\n")
            print(f"Updated {OUTPUT_PATH.relative_to(ROOT)}")
            return 0

        current = OUTPUT_PATH.read_text(encoding="utf-8")
        if current == generated:
            print("PASS: Nager.Date subdivision registry matches pinned provider sources")
            return 0

        diff = difflib.unified_diff(
            current.splitlines(),
            generated.splitlines(),
            fromfile=str(OUTPUT_PATH.relative_to(ROOT)),
            tofile="generated",
            lineterm="",
        )
        print("\n".join(diff), file=sys.stderr)
        print(
            "ERROR: registry is stale; run "
            "python scripts/update-region-reference-data.py --write",
            file=sys.stderr,
        )
        return 1
    except (OSError, ValueError, RuntimeError, json.JSONDecodeError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
