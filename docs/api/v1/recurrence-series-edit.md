# Recurrence series edit API

The API has two distinct edit paths:

- One occurrence: `recurrence.occurrence.override` — immediate, atomic, and limited to one occurrence.
- A recurrence definition: `recurrence.series.edit.preview` followed by `recurrence.series.edit.commit`.

The series-edit operations accept only `series` and `this_and_following` scopes. An `occurrence` scope is invalid here.

## Preview

Send the canonical proposal and a bounded half-open evaluation window.

All-day example:

```json
{
  "series_id": "series-123",
  "scope": "this_and_following",
  "boundary_recurrence_id": "2027-03-28",
  "recurrence_rule": "WEEKLY;BYDAY=MO",
  "range_start": "2027-03-27",
  "range_end": "2027-04-30",
  "max_results": 500
}
```

Timed example:

```json
{
  "series_id": "series-456",
  "scope": "series",
  "recurrence_rule": "DAILY;COUNT=30",
  "range_start": "2027-03-27T00:00:00+01:00",
  "range_end": "2027-04-30T00:00:00+02:00",
  "max_results": 500
}
```

Rules:

- Date-only series use `YYYY-MM-DD` window bounds and date-only recurrence IDs.
- Timed series use RFC 3339 window bounds; recurrence IDs remain local wall-clock values in the series timezone.
- `this_and_following` requires `boundary_recurrence_id`, the last original recurrence candidate that remains on the old rule. The new DTSTART is the first valid candidate strictly after it.
- `series` targets the root series ID and retains the original DTSTART.
- `this_and_following` can target the root or the latest active child segment. A non-latest or inactive segment fails closed.
- Optional proposal fields: `timezone_id`, `dtstart`, `duration_seconds`, `duration_days`, `monthly_missing_day_policy`, `leap_day_policy`. All-day series reject `dtstart`; timed series scope retains the exact original DTSTART. For timed `this_and_following`, a supplied DTSTART date must equal the first candidate date after the boundary.
- `max_results` defaults to 500. If the affected/pinned set or candidate expansion exceeds the bound, the result is `needs_input` with `mutation_applied: false`.

A successful preview returns `status: "preview"`, deterministic `preview_id`, fingerprint, canonical proposal, effective DTSTART, pinned occurrences and new candidates. Preview is read-only and does not materialize occurrences.

## Commit

Send the same canonical proposal and evaluation window, adding the returned `preview_id`:

```json
{
  "series_id": "series-123",
  "scope": "this_and_following",
  "boundary_recurrence_id": "2027-03-28",
  "recurrence_rule": "WEEKLY;BYDAY=MO",
  "range_start": "2027-03-27",
  "range_end": "2027-04-30",
  "max_results": 500,
  "preview_id": "returned-preview-id"
}
```

Commit recomputes the preview and fingerprint inside a SQLite IMMEDIATE transaction. A changed series, occurrence, override or EXDATE state returns `recurrence.preview_stale` with `mutation_applied: false`. Reusing a committed preview ID with a different canonical request is rejected. Repeating the exact commit returns its original result.

No occurrences, overrides, EXDATEs, planned deliveries or lifecycle history are moved or deleted. A `this_and_following` commit creates a child segment under the root series. A whole-series commit deactivates child segments (`segment_active=0`) but retains their rows and occurrence data.

## Segment discovery and expansion

`recurrence.series.get` returns the selected series plus a `segments` array. Each segment includes its `series_id`, start/boundary recurrence IDs and `segment_active`.

Expand the root and each active child segment as required. Expanding an inactive child segment returns `needs_input`; root expansion checks all linked segments for already-materialized recurrence identities and EXDATEs, preventing duplicates and preserving pinned occurrences.

## Error behavior

- `needs_input`: unsupported/ambiguous policy, invalid boundary, inactive/non-latest segment or bounded evaluation limit; no mutation.
- `recurrence.preview_stale`: preview state changed before commit; no mutation.
- `validation.invalid_field`: malformed or unsupported request fields.
