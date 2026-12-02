# Todoing recurrence grammar

**Grammar version:** `1`  
**API discovery:** `api.capabilities.recurrence_grammar_version`  
**Compatibility:** This is a Todoing-specific subset, not full RFC 5545.

Clients MUST read the grammar version from `api.capabilities`. A client that does not support the advertised version must not assume that another RRULE dialect is accepted.

## Rule format

A rule is a semicolon-separated string. The first token is the frequency; subsequent tokens are unique `KEY=VALUE` components. Names and values are case-insensitive.

Supported frequencies:

| Form | Meaning | Required components |
|---|---|---|
| `DAILY` | Every day | none |
| `WEEKLY` | Selected weekdays | `BYDAY=MO,TU,...` |
| `MONTHLY` | Day of month | `BYMONTHDAY=1..31` |
| `MONTHLY` | Ordinal weekday in month | `BYDAY=1MO..5SU` or `BYDAY=-1MO..-1SU` |
| `YEARLY` | Fixed month and day | `BYMONTH=1..12;BYMONTHDAY=1..31` |
| `WEEKDAYS` | Monday through Friday, excluding configured public holidays | none |
| `WEEKEND` | Saturday and Sunday | none |

Weekday tokens are `MO`, `TU`, `WE`, `TH`, `FR`, `SA`, and `SU`. Weekly `BYDAY` accepts a comma-separated list without duplicates. Ordinal monthly `BYDAY` accepts one weekday with ordinal 1–5 or -1 (last).

Optional end condition: omit both `COUNT` and `UNTIL` for an unbounded series. Otherwise specify exactly one of `COUNT=<positive integer>` or `UNTIL=<YYYY-MM-DD or RFC3339 instant>`; they are mutually exclusive. Date-only expansion requires a date `UNTIL`; timed expansion uses an instant boundary. An unbounded series continues until the user cancels or edits it. If the user has not stated an end condition, the client must ask whether the series is indefinite, limited to a number of occurrences, or ends on a date.

## Examples

```text
DAILY\nDAILY;COUNT=10
WEEKLY;BYDAY=MO,WE,FR;UNTIL=2027-03-31
MONTHLY;BYMONTHDAY=15
MONTHLY;BYDAY=-1FR
YEARLY;BYMONTH=12;BYMONTHDAY=31
WEEKDAYS
WEEKEND;COUNT=8
```

## Explicitly unsupported

- Full RFC 5545 compatibility, including `INTERVAL`, `WKST`, `BYSETPOS`, `BYHOUR`, `BYMINUTE`, and `RDATE`.
- Multiple ordinal weekdays in one monthly rule.
- `BYMONTH` outside `YEARLY`.
- `BYMONTHDAY` outside `MONTHLY` and `YEARLY`.
- `BYDAY` outside `WEEKLY` and ordinal `MONTHLY`.
- `EXDATE` embedded in the rule string. Exclusions are supplied through the separate occurrence-exclusion API.
- Combining `COUNT` and `UNTIL`.

Unknown or duplicate components are rejected. Clients must not silently normalize unsupported components.

## Expansion policies

- `COUNT` counts matching candidates from DTSTART before EXDATE filtering and before clipping to a requested query window.
- `WEEKDAYS` requires a locally installed holiday dataset covering the required date range. Missing coverage fails closed with `holiday.coverage_missing`; expansion does not download data.
- For Russia, the local dataset combines Nager.Date federal dates, the Article 112 fixed holiday on 8 January, Government-approved weekend transfers for 2024–2027, statutory weekend substitutions outside the special January 1–8 procedure, and (when selected) the eight supported regional rule sets. Transfer schedules currently cover only 2024–2027 and a Monday–Friday week; other Russian years fail closed with `holiday.coverage_missing`. Six-day schedules and shortened workday hours are not modelled, so this is not a complete payroll calendar.
- For monthly days 29–31 that do not exist in a month, the caller must select the configured missing-day policy (ask, last day, or skip).
- For yearly 29 February, the caller must select the configured leap-day policy (ask, skip, February 28, or March 1).
- Expansion is bounded by the requested window and result limit.

## Errors

The parser exposes stable codes including `recurrence.invalid_rule`, `recurrence.unsupported_component`, and `recurrence.invalid_boundary`. Expansion may additionally return `recurrence.monthly_missing_day`, `recurrence.leap_day_policy_required`, `holiday.coverage_missing`, `validation.invalid_interval`, or `recurrence.result_limit_exceeded`.

The grammar version changes when accepted syntax or its interpretation changes incompatibly. Additive syntax that remains backward-compatible may be introduced under a documented compatibility policy; clients should still inspect the advertised version.
