#!/usr/bin/env python3
"""Regenerate the conservative Russian regional holiday rules from pinned Jollyday data."""

from __future__ import annotations

import argparse
import concurrent.futures
import difflib
import json
import sys
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ISO_PATH = ROOT / "data" / "region" / "iso-3166-2.json"
OUTPUT_PATH = ROOT / "data" / "region" / "russia-regional-rules.json"

JOLLYDAY_COMMIT = "f3e6d8364829b1bcb7813d088182356b901b174d"
JOLLYDAY_FILE = "jollyday-core/src/main/resources/holidays/Holidays_ru.xml"
JOLLYDAY_URL = (
    "https://raw.githubusercontent.com/focus-shift/jollyday/"
    f"{JOLLYDAY_COMMIT}/{JOLLYDAY_FILE}"
)
JOLLYDAY_LICENSE = "Apache-2.0"
NS = {"h": "https://focus_shift.de/jollyday/schema/holiday"}

# These eight regional rules are computable from standing regional laws.
# Tatarstan and Bashkortostan are deliberately deferred because their regional
# calendars also require annually announced Islamic dates.
SUPPORTED_NAMES = {
    "RU-CU": "Чувашская Республика",
    "RU-KL": "Республика Калмыкия",
    "RU-BEL": "Белгородская область",
    "RU-SE": "Республика Северная Осетия — Алания",
    "RU-KDA": "Краснодарский край",
    "RU-STA": "Ставропольский край",
    "RU-SAR": "Саратовская область",
    "RU-PNZ": "Пензенская область",
}
RUSSIAN_HOLIDAY_NAMES = {
    "REPUBLIC_DAY": "День Республики",
    "DEPORTATION_VICTIMS_MEMORIAL_DAY": "День памяти жертв депортации калмыцкого народа",
    "PROKHOROVKA_FIELD_DAY": "День Прохоровского поля",
    "DJEORGUYBA": "Джеоргуыба",
    "RADONITSA": "Радоница",
}
MONTHS = {
    "JANUARY": 1, "FEBRUARY": 2, "MARCH": 3, "APRIL": 4,
    "MAY": 5, "JUNE": 6, "JULY": 7, "AUGUST": 8,
    "SEPTEMBER": 9, "OCTOBER": 10, "NOVEMBER": 11, "DECEMBER": 12,
}


def fetch_source() -> bytes:
    request = urllib.request.Request(
        JOLLYDAY_URL, headers={"User-Agent": "todoing-russia-region-generator"}
    )
    try:
        with urllib.request.urlopen(request, timeout=45) as response:
            return response.read()
    except (OSError, urllib.error.URLError) as error:
        raise RuntimeError(f"cannot fetch pinned Jollyday source: {error}") from error


def parse_rule(element: ET.Element) -> dict[str, object]:
    kind = element.tag.rsplit("}", 1)[-1]
    description_key = element.get("descriptionPropertiesKey")
    if description_key not in RUSSIAN_HOLIDAY_NAMES:
        raise ValueError(f"unsupported or unmapped Russian holiday name: {description_key}")
    name = RUSSIAN_HOLIDAY_NAMES[description_key]

    if kind == "Fixed":
        month_name = element.get("month")
        if month_name not in MONTHS:
            raise ValueError(f"unsupported month in fixed rule: {month_name}")
        moving = element.findall("h:MovingCondition", NS)
        move_to_monday = False
        if moving:
            expected = {("SATURDAY", "NEXT", "MONDAY"), ("SUNDAY", "NEXT", "MONDAY")}
            actual = {
                (item.get("substitute"), item.get("with"), item.get("weekday"))
                for item in moving
            }
            if actual != expected:
                raise ValueError("unsupported weekend transfer rule")
            move_to_monday = True
        return {
            "kind": "fixed",
            "month": MONTHS[month_name],
            "day": int(element.attrib["day"]),
            "name": name,
            "move_weekend_to_next_monday": move_to_monday,
        }

    if kind == "RelativeToEasterSunday":
        chronology = element.findtext("h:chronology", default="", namespaces=NS)
        days = int(element.findtext("h:days", default="0", namespaces=NS))
        if chronology != "JULIAN" or days != 9:
            raise ValueError("unsupported Easter-relative rule")
        return {"kind": "orthodox_easter_offset", "days": days, "name": name}

    if kind == "FixedWeekdayRelativeToFixed":
        if (
            element.get("which") != "FIRST"
            or element.get("weekday") != "MONDAY"
            or element.get("when") != "BEFORE"
        ):
            raise ValueError("unsupported weekday-relative rule")
        anchor = element.find("h:day", NS)
        if anchor is None or anchor.get("month") != "NOVEMBER" or anchor.get("day") != "25":
            raise ValueError("unsupported Djeorguyba anchor")
        return {"kind": "last_monday_before_november_25", "name": name}

    raise ValueError(f"unsupported Russian regional rule type: {kind}")


def build_registry() -> dict[str, object]:
    iso_payload = json.loads(ISO_PATH.read_text(encoding="utf-8"))
    iso_codes = set(iso_payload["codes"])
    root = ET.fromstring(fetch_source())
    if root.tag != f"{{{NS['h']}}}Configuration" or root.get("hierarchy") != "ru":
        raise ValueError("pinned Jollyday file is not the Russian configuration")

    source_regions = root.findall("h:SubConfigurations", NS)
    mapped_codes = [f"RU-{item.attrib['hierarchy'].upper()}" for item in source_regions]
    if len(source_regions) != 83 or len(mapped_codes) != len(set(mapped_codes)):
        raise ValueError("expected exactly 83 unique Russian federal-subject codes")
    if set(mapped_codes) != {code for code in iso_codes if code.startswith("RU-")}:
        missing = sorted({code for code in iso_codes if code.startswith("RU-")} - set(mapped_codes))
        extra = sorted(set(mapped_codes) - iso_codes)
        raise ValueError(f"Russian subdivisions do not match ISO snapshot; missing={missing}, extra={extra}")

    supported = []
    by_code = {f"RU-{item.attrib['hierarchy'].upper()}": item for item in source_regions}
    for code, russian_name in SUPPORTED_NAMES.items():
        element = by_code[code]
        holidays = element.find("h:Holidays", NS)
        if holidays is None:
            raise ValueError(f"{code}: missing Holidays element")
        rules = [parse_rule(child) for child in list(holidays)]
        if code == "RU-KL":
            for rule in rules:
                if rule.get("name") == "День Республики":
                    rule["name"] = "День Республики Калмыкия"
        if not rules:
            raise ValueError(f"{code}: expected at least one regional holiday rule")
        sources = []
        sources_node = element.find("h:Sources", NS)
        if sources_node is None:
            raise ValueError(f"{code}: legal sources are missing")
        for source in sources_node.findall("h:Source", NS):
            url = (source.text or "").strip()
            law = source.get("of", "").strip()
            if not url.startswith("https://") or not law:
                raise ValueError(f"{code}: incomplete legal source entry")
            sources.append({"law": law, "url": url})
        if not sources:
            raise ValueError(f"{code}: legal sources are empty")
        supported.append({
            "subdivision_code": code,
            "name": russian_name,
            "rules": rules,
            "legal_sources": sources,
        })

    supported.sort(key=lambda item: item["subdivision_code"])
    return {
        "format_version": 1,
        "source": "focus-shift/jollyday",
        "source_commit": JOLLYDAY_COMMIT,
        "source_file": JOLLYDAY_FILE,
        "license": JOLLYDAY_LICENSE,
        "russian_subdivisions_total": len(mapped_codes),
        "supported_subdivisions": supported,
        "deferred_subdivisions": [
            {
                "subdivision_code": "RU-BA",
                "reason": "The regional calendar also includes annually announced Islamic holidays; those dates are not generated by this Rust provider yet.",
            },
            {
                "subdivision_code": "RU-TA",
                "reason": "The regional calendar also includes annually announced Islamic holidays; those dates are not generated by this Rust provider yet.",
            },
        ],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="verify the committed JSON")
    mode.add_argument("--write", action="store_true", help="write the generated JSON")
    args = parser.parse_args()
    try:
        expected = json.dumps(build_registry(), ensure_ascii=False, indent=2) + "\n"
        if args.write:
            OUTPUT_PATH.write_text(expected, encoding="utf-8", newline="\n")
            print(f"Updated {OUTPUT_PATH.relative_to(ROOT)}")
            return 0
        actual = OUTPUT_PATH.read_text(encoding="utf-8")
        if actual == expected:
            print("PASS: Russian regional rules match the pinned Jollyday source and ISO registry")
            return 0
        diff = difflib.unified_diff(
            actual.splitlines(), expected.splitlines(),
            fromfile=str(OUTPUT_PATH.relative_to(ROOT)), tofile="generated", lineterm=""
        )
        print("\n".join(diff), file=sys.stderr)
        print("ERROR: run python scripts/update-russian-region-reference.py --write", file=sys.stderr)
        return 1
    except (OSError, ValueError, RuntimeError, KeyError, ET.ParseError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
