#!/usr/bin/env python3
"""Regenerate the pinned Russian five-day-week transfer calendar."""

from __future__ import annotations

import argparse
import json
import sys
from datetime import date
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "data" / "region" / "russia-working-days.json"

DATA = {
  "format_version": 1,
  "workweek": "monday_friday",
  "fixed_public_holidays": [
    {
      "month": 1,
      "day": 8,
      "name": "Новогодние каникулы",
      "basis": "labor_code_article_112"
    }
  ],
  "statutory_basis": {
    "title": "Трудовой кодекс Российской Федерации, статья 112",
    "url": "https://www.consultant.ru/document/Cons_doc_LAW_34683/98ef2900507766e70ff29c0b9d8e2353ea80a1cf/"
  },
  "years": [
    {
      "year": 2024,
      "decree": {
        "number": 1314,
        "date": "2023-08-10",
        "official_publication": "2023-08-18",
        "url": "https://publication.pravo.gov.ru/Document/View/0001202308180053"
      },
      "transfers": [
        {
          "from": "2024-01-06",
          "to": "2024-05-10",
          "basis": "government_decree"
        },
        {
          "from": "2024-01-07",
          "to": "2024-12-31",
          "basis": "government_decree"
        },
        {
          "from": "2024-04-27",
          "to": "2024-04-29",
          "basis": "government_decree"
        },
        {
          "from": "2024-11-02",
          "to": "2024-04-30",
          "basis": "government_decree"
        },
        {
          "from": "2024-12-28",
          "to": "2024-12-30",
          "basis": "government_decree"
        }
      ]
    },
    {
      "year": 2025,
      "decree": {
        "number": 1335,
        "date": "2024-10-04",
        "official_publication": "2024-10-04",
        "url": "https://publication.pravo.gov.ru/Document/View/0001202410040023"
      },
      "transfers": [
        {
          "from": "2025-01-04",
          "to": "2025-05-02",
          "basis": "government_decree"
        },
        {
          "from": "2025-01-05",
          "to": "2025-12-31",
          "basis": "government_decree"
        },
        {
          "from": "2025-02-23",
          "to": "2025-05-08",
          "basis": "government_decree"
        },
        {
          "from": "2025-03-08",
          "to": "2025-06-13",
          "basis": "government_decree"
        },
        {
          "from": "2025-11-01",
          "to": "2025-11-03",
          "basis": "government_decree"
        }
      ]
    },
    {
      "year": 2026,
      "decree": {
        "number": 1466,
        "date": "2025-09-24",
        "official_publication": "2025-09-24",
        "url": "https://publication.pravo.gov.ru/Document/View/0001202509240023"
      },
      "transfers": [
        {
          "from": "2026-01-03",
          "to": "2026-01-09",
          "basis": "government_decree"
        },
        {
          "from": "2026-01-04",
          "to": "2026-12-31",
          "basis": "government_decree"
        },
        {
          "from": "2026-03-08",
          "to": "2026-03-09",
          "basis": "labor_code_article_112"
        },
        {
          "from": "2026-05-09",
          "to": "2026-05-11",
          "basis": "labor_code_article_112"
        }
      ]
    },
    {
      "year": 2027,
      "decree": {
        "number": 1187,
        "date": "2026-09-17",
        "official_publication": "2026-09-18",
        "url": "https://publication.pravo.gov.ru/Document/View/0001202609180037"
      },
      "transfers": [
        {
          "from": "2027-01-02",
          "to": "2027-11-05",
          "basis": "government_decree"
        },
        {
          "from": "2027-01-03",
          "to": "2027-12-31",
          "basis": "government_decree"
        },
        {
          "from": "2027-02-20",
          "to": "2027-02-22",
          "basis": "government_decree"
        },
        {
          "from": "2027-05-01",
          "to": "2027-05-03",
          "basis": "labor_code_article_112"
        },
        {
          "from": "2027-05-09",
          "to": "2027-05-10",
          "basis": "labor_code_article_112"
        },
        {
          "from": "2027-06-12",
          "to": "2027-06-14",
          "basis": "labor_code_article_112"
        }
      ]
    }
  ]
}

def validate() -> None:
    if DATA["format_version"] != 1 or DATA["workweek"] != "monday_friday":
        raise SystemExit("unsupported Russian working-day registry format")
    fixed_dates: set[tuple[int, int]] = set()
    for holiday in DATA["fixed_public_holidays"]:
        month, day = holiday["month"], holiday["day"]
        date(2024, month, day)
        if (month, day) in fixed_dates or not holiday["name"].strip():
            raise SystemExit(f"invalid or duplicate fixed Russian public holiday: {holiday}")
        if holiday["basis"] != "labor_code_article_112":
            raise SystemExit(f"unknown fixed Russian holiday basis: {holiday['basis']}")
        fixed_dates.add((month, day))

    seen_years: set[int] = set()
    for year_record in DATA["years"]:
        year = year_record["year"]
        if year in seen_years:
            raise SystemExit(f"duplicate transfer schedule for {year}")
        seen_years.add(year)
        decree_date = date.fromisoformat(year_record["decree"]["date"])
        publication_date = date.fromisoformat(year_record["decree"]["official_publication"])
        if decree_date.year >= year or publication_date.year >= year:
            raise SystemExit(f"decree for {year} was not adopted/published before its target year")
        seen_targets: set[str] = set()
        for transfer in year_record["transfers"]:
            source = date.fromisoformat(transfer["from"])
            target = date.fromisoformat(transfer["to"])
            if source.year != year or target.year != year:
                raise SystemExit(f"transfer date outside target year {year}: {transfer}")
            if source.weekday() < 5 or target.weekday() > 4:
                raise SystemExit(f"transfer must move a weekend day to a weekday: {transfer}")
            if transfer["to"] in seen_targets:
                raise SystemExit(f"duplicate non-working target date: {transfer['to']}")
            seen_targets.add(transfer["to"])
            if transfer["basis"] not in ("government_decree", "labor_code_article_112"):
                raise SystemExit(f"unknown transfer basis: {transfer['basis']}")
        url = year_record["decree"]["url"]
        if not url.startswith("https://publication.pravo.gov.ru/Document/View/"):
            raise SystemExit(f"non-official resolution URL for {year}")

def render() -> str:
    return json.dumps(DATA, ensure_ascii=False, indent=2) + "\n"

def main() -> int:
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--write", action="store_true")
    args = parser.parse_args()
    validate()
    expected = render()
    if args.write:
        OUTPUT.parent.mkdir(parents=True, exist_ok=True)
        OUTPUT.write_text(expected, encoding="utf-8", newline="\n")
        print(f"wrote {OUTPUT.relative_to(ROOT)}")
        return 0
    actual = OUTPUT.read_text(encoding="utf-8") if OUTPUT.exists() else ""
    if actual != expected:
        print(f"{OUTPUT.relative_to(ROOT)} is stale; run with --write", file=sys.stderr)
        return 1
    print("Russian working-day transfer registry is up to date")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
