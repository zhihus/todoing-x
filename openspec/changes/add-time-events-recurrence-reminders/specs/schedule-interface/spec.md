# Schedule CLI and JSON API

## Purpose

This capability exposes scheduling, event, recurrence and reminder behavior through stable, discoverable CLI and JSON contracts.

## ADDED Requirements

### Requirement: Expose schedule operations through the CLI

The CLI MUST provide machine-readable commands to manage scheduled task attributes, events, recurrence rules, alarms and recipients, and to query agenda, next alarms, busy intervals and overlaps. It MUST provide `tick` with an optional explicit RFC 3339 clock value for deterministic operation and testing.

#### Scenario: Run a deterministic tick

- **WHEN** an operator invokes `todoing tick --now <RFC3339>`
- **THEN** the scheduler evaluates due work against the supplied instant
- **AND** returns a structured summary of planned, claimed, delivered, deferred, skipped and failed deliveries

#### Scenario: Query an agenda from the CLI

- **WHEN** an agent requests an agenda for a bounded interval in JSON mode
- **THEN** the CLI returns stable entity/occurrence references, UTC instants and timezone context
- **AND** emits diagnostics only to stderr

### Requirement: Extend JSON API v1 additively

The JSON API MUST expose additive operations for event CRUD/cancellation, task scheduling, recurrence, alarm configuration, agenda, next alarms, busy/overlap, tick and delivery actions. Existing API v1 envelope fields and existing operation behavior MUST remain compatible. The `api_version` field MUST remain numeric.

#### Scenario: Call a new scheduling operation

- **WHEN** a client submits a valid new schedule operation using the existing API v1 envelope
- **THEN** the API returns one versioned JSON response
- **AND** echoes request_id when supplied
- **AND** does not change the behavior of existing operations

#### Scenario: Reject invalid schedule arguments

- **WHEN** a client submits unknown fields, invalid time values or unsupported recurrence parts
- **THEN** the API returns a stable machine-readable error
- **AND** performs no partial mutation

### Requirement: Publish operation schemas and capabilities

Every new API operation MUST have a documented request and response schema, stable error codes and contract tests. A capability-discovery operation MUST allow clients to detect schedule and reminder support without relying on binary version strings.

#### Scenario: Discover schedule support

- **WHEN** an agent queries capabilities
- **THEN** the response identifies supported scheduling, recurrence, event and alarm operations
- **AND** reports relevant limits and supported recurrence subset

### Requirement: Keep schedule data project-local

All schedule, recipient routing, recurrence, delivery and audit data MUST remain in the current project's private Todoing store. The API MUST enforce the same project identity guard as existing task operations.

#### Scenario: Reject a mismatched project

- **WHEN** a schedule operation supplies a project ID that does not match the active store
- **THEN** the API returns project_id_mismatch
- **AND** returns or changes no schedule data
