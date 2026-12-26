use crate::{
    config::ProjectConfig,
    domain::{ActorContext, ActorId, ProjectId, StatusId, TaskId},
    recurrence::{
        self, Frequency, HolidayCalendar, LeapDayPolicy, MonthlyMissingDayPolicy, RecurrenceRule,
        TimedExpansionOptions, UntilBoundary,
    },
    schedule_queries::{self, Exclusion},
    storage::{
        ApiIdempotencyContext, Group, GroupInput, GroupRepository, GroupUpdate, HintSurface,
        LockGrant, NewTask, Store, StoreError, Task, TaskRepository, owner_id_for_root,
        task_locked_refusal_hint,
    },
};
use chrono::{DateTime, Datelike, NaiveDateTime, SecondsFormat, Utc};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::{
    fs,
    io::{self, Read},
    path::Path,
    process::Command,
};

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Request {
    api_version: u32,
    #[serde(default)]
    request_id: Option<String>,
    project_id: String,
    // Retained in the v1 request envelope for backward compatibility. It is an
    // untrusted client label and is never trusted as an identity credential.
    #[allow(dead_code)]
    actor_id: String,
    operation: String,
    args: Value,
    #[serde(default)]
    lock_token: Option<String>,
}

#[derive(Serialize)]
struct Success {
    api_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    ok: bool,
    data: Value,
}

#[derive(Serialize)]
struct Failure {
    api_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    ok: bool,
    error: ApiError,
}

#[derive(Debug, Serialize)]
struct ApiError {
    code: &'static str,
    message: String,
    retryable: bool,
    details: Value,
    /// D6 refusal hint: names the exact next command or field. Omitted for
    /// errors outside the status pipeline.
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
}

/// Normative v1 schemas embedded in the binary so a binary-only consumer can
/// discover the operation enum and the envelope without repository files.
const REQUEST_SCHEMA: &str = include_str!("../docs/api/v1/request.schema.json");
const RESPONSE_SCHEMA: &str = include_str!("../docs/api/v1/response.schema.json");

/// Per-operation request form and error codes, sourced from
/// docs/api/v1/operations.md. The drift test in tests/cli.rs fails when this
/// table and the embedded request-schema operation enum diverge.
struct OperationDoc {
    operation: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
    errors: &'static [&'static str],
}

const OPERATION_DOCS: &[OperationDoc] = &[
    OperationDoc {
        operation: "store.init",
        required: &[],
        optional: &[],
        errors: &[
            "config_invalid",
            "io_error",
            "internal_error",
            "migration_required",
            "store_already_initialized",
        ],
    },
    OperationDoc {
        operation: "store.info",
        required: &[],
        optional: &[],
        errors: &["config_invalid", "io_error", "store_corrupt"],
    },
    OperationDoc {
        operation: "store.verify",
        required: &[],
        optional: &["deep"],
        errors: &["io_error", "store_corrupt"],
    },
    OperationDoc {
        operation: "store.migrate",
        required: &[],
        optional: &["dry_run"],
        errors: &[
            "config_invalid",
            "io_error",
            "migration_conflict",
            "store_busy",
        ],
    },
    OperationDoc {
        operation: "store.snapshot",
        required: &["output_path"],
        optional: &["overwrite"],
        errors: &["io_error", "store_busy", "store_corrupt"],
    },
    OperationDoc {
        operation: "store.snapshot.verify",
        required: &["snapshot_path"],
        optional: &["expected_sha256"],
        errors: &["io_error", "snapshot_checksum_mismatch", "store_corrupt"],
    },
    OperationDoc {
        operation: "store.snapshot.restore",
        required: &["snapshot_path"],
        optional: &["expected_sha256"],
        errors: &[
            "io_error",
            "lock_expired",
            "snapshot_checksum_mismatch",
            "store_busy",
            "task_locked",
        ],
    },
    OperationDoc {
        operation: "task.create",
        required: &["title"],
        optional: &["status_id", "body", "labels", "reason"],
        errors: &["config_invalid", "invalid_status", "reason_required"],
    },
    OperationDoc {
        operation: "task.list",
        required: &[],
        optional: &[
            "status_id",
            "outcome",
            "labels",
            "query",
            "limit",
            "reverse",
            "archive_state",
        ],
        errors: &[],
    },
    OperationDoc {
        operation: "task.get",
        required: &["task_id"],
        optional: &[],
        errors: &["task_not_found"],
    },
    OperationDoc {
        operation: "task.archive",
        required: &["task_id"],
        optional: &[],
        errors: &[
            "lock_expired",
            "stale_lock",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.restore",
        required: &["task_id"],
        optional: &[],
        errors: &[
            "lock_expired",
            "stale_lock",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.update",
        required: &["task_id", "patch"],
        optional: &[],
        errors: &[
            "lock_expired",
            "stale_lock",
            "task_archived",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.status.set",
        required: &["task_id", "status_id"],
        optional: &["reason"],
        errors: &[
            "invalid_status",
            "lock_expired",
            "reason_required",
            "stale_lock",
            "state_mismatch",
            "target_status_unavailable",
            "task_archived",
            "task_locked",
        ],
    },
    OperationDoc {
        operation: "task.complete",
        required: &["task_id"],
        optional: &[],
        errors: &[
            "lock_expired",
            "stale_lock",
            "target_status_unavailable",
            "task_locked",
            "task_terminal",
        ],
    },
    OperationDoc {
        operation: "task.cancel",
        required: &["task_id", "reason"],
        optional: &[],
        errors: &[
            "lock_expired",
            "reason_required",
            "stale_lock",
            "target_status_unavailable",
            "task_locked",
        ],
    },
    OperationDoc {
        operation: "task.reopen",
        required: &["task_id"],
        optional: &["target_status_id", "reason"],
        errors: &[
            "lock_expired",
            "stale_lock",
            "target_status_unavailable",
            "task_locked",
        ],
    },
    OperationDoc {
        operation: "task.label.add",
        required: &["task_id", "label"],
        optional: &[],
        errors: &[
            "lock_expired",
            "stale_lock",
            "task_archived",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.label.remove",
        required: &["task_id", "label"],
        optional: &[],
        errors: &[
            "lock_expired",
            "stale_lock",
            "task_archived",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.commit.add",
        required: &["task_id", "revision"],
        optional: &[],
        errors: &[
            "io_error",
            "lock_expired",
            "stale_lock",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.dependency.add",
        required: &["task_id", "depends_on_task_id"],
        optional: &[],
        errors: &[
            "dependency_cycle",
            "lock_expired",
            "stale_lock",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.dependency.remove",
        required: &["task_id", "depends_on_task_id"],
        optional: &[],
        errors: &[
            "dependency_not_found",
            "lock_expired",
            "stale_lock",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.dependency.list",
        required: &["task_id"],
        optional: &[],
        errors: &["task_not_found"],
    },
    OperationDoc {
        operation: "task.history.list",
        required: &["task_id"],
        optional: &["before_event_id", "limit"],
        errors: &["task_not_found"],
    },
    OperationDoc {
        operation: "task.version.list",
        required: &["task_id"],
        optional: &["before_version_no", "limit"],
        errors: &["task_not_found"],
    },
    OperationDoc {
        operation: "task.version.get",
        required: &["task_id", "version_no"],
        optional: &[],
        errors: &["task_not_found", "version_not_found"],
    },
    OperationDoc {
        operation: "task.version.compare",
        required: &["task_id", "from_version_no", "to_version_no"],
        optional: &[],
        errors: &["task_not_found", "version_not_found"],
    },
    OperationDoc {
        operation: "task.version.approve",
        required: &["task_id", "version_no"],
        optional: &[],
        errors: &["task_not_found", "version_not_found"],
    },
    OperationDoc {
        operation: "task.lock.acquire",
        required: &["task_id"],
        optional: &[],
        errors: &["task_locked"],
    },
    OperationDoc {
        operation: "task.lock.heartbeat",
        required: &["task_id", "owner_id", "fencing_generation"],
        optional: &[],
        errors: &["lock_expired", "stale_lock", "task_not_found"],
    },
    OperationDoc {
        operation: "task.lock.release",
        required: &["task_id", "owner_id", "fencing_generation"],
        optional: &[],
        errors: &["lock_expired", "stale_lock", "task_not_found"],
    },
    OperationDoc {
        operation: "task.lock.recover",
        required: &["task_id"],
        optional: &[],
        errors: &["task_locked"],
    },
    OperationDoc {
        operation: "task.external-ref.add",
        required: &["task_id", "namespace", "value", "relation"],
        optional: &["scope"],
        errors: &[
            "external_ref_conflict",
            "lock_expired",
            "stale_lock",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.external-ref.list",
        required: &["task_id"],
        optional: &["include_removed"],
        errors: &["task_not_found"],
    },
    OperationDoc {
        operation: "task.external-ref.remove",
        required: &["task_id", "reference_id"],
        optional: &[],
        errors: &[
            "external_ref_not_found",
            "lock_expired",
            "stale_lock",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.review.add",
        required: &["task_id", "review_id", "version_no", "reviewer", "outcome"],
        optional: &["comments"],
        errors: &[
            "lock_expired",
            "review_id_conflict",
            "review_version_not_found",
            "stale_lock",
            "task_locked",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "task.review.list",
        required: &["task_id"],
        optional: &["before_record_id", "limit"],
        errors: &["task_not_found"],
    },
    OperationDoc {
        operation: "task.commit.finalize",
        required: &["task_id", "revision"],
        optional: &[],
        errors: &["io_error", "task_not_found", "task_terminal"],
    },
    OperationDoc {
        operation: "group.create",
        required: &["group_id", "title", "goal", "done_when"],
        optional: &[],
        errors: &["group_already_exists"],
    },
    OperationDoc {
        operation: "group.update",
        required: &["group_id"],
        optional: &["title", "goal", "done_when", "reason"],
        errors: &["group_not_found", "group_reason_required"],
    },
    OperationDoc {
        operation: "group.list",
        required: &[],
        optional: &[],
        errors: &[],
    },
    OperationDoc {
        operation: "group.get",
        required: &["group_id"],
        optional: &[],
        errors: &["group_not_found"],
    },
    OperationDoc {
        operation: "group.member.add",
        required: &["group_id", "task_id", "position"],
        optional: &["reason"],
        errors: &[
            "group_member_conflict",
            "group_not_found",
            "group_reason_required",
            "task_archived",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "group.member.move",
        required: &["group_id", "task_id"],
        optional: &["position", "target_group_id", "reason"],
        errors: &[
            "group_member_not_found",
            "group_not_found",
            "group_reason_required",
            "task_not_found",
            "task_archived",
        ],
    },
    OperationDoc {
        operation: "group.member.remove",
        required: &["group_id", "task_id"],
        optional: &["reason"],
        errors: &[
            "group_member_not_found",
            "group_not_found",
            "group_reason_required",
            "task_not_found",
        ],
    },
    OperationDoc {
        operation: "group.link.add",
        required: &["group_id", "kind", "path", "answers", "open_when"],
        optional: &["anchor", "required", "position", "link_id", "reason"],
        errors: &[
            "group_link_not_found",
            "group_not_found",
            "group_reason_required",
            "group_required_link_limit",
        ],
    },
    OperationDoc {
        operation: "group.link.remove",
        required: &["group_id", "link_id"],
        optional: &["reason"],
        errors: &[
            "group_link_not_found",
            "group_not_found",
            "group_reason_required",
        ],
    },
    // Operations added by the online-develop line (time events, recurrence,
    // alarms, delivery and capability discovery). The drift test in
    // tests/cli.rs requires one entry per enum member of the request schema.
    OperationDoc {
        operation: "api.capabilities",
        required: &[],
        optional: &[],
        errors: &["io_error", "store_corrupt"],
    },
    OperationDoc {
        operation: "task.temporal.set",
        required: &["task_id"],
        optional: &[
            "start_at",
            "due_at",
            "timezone_id",
            "all_day",
            "start_date",
            "due_date",
            "duration_seconds",
            "time_blocking",
        ],
        errors: &["task_not_found"],
    },
    OperationDoc {
        operation: "alarm.create",
        required: &["alarm_id", "trigger_type", "recipients"],
        optional: &[
            "task_id",
            "event_id",
            "occurrence_id",
            "trigger_at",
            "offset_seconds",
            "enabled",
            "busy_policy",
        ],
        errors: &["alarm_already_exists"],
    },
    OperationDoc {
        operation: "alarm.update",
        required: &["alarm_id", "trigger_type", "recipients"],
        optional: &[
            "task_id",
            "event_id",
            "occurrence_id",
            "trigger_at",
            "offset_seconds",
            "enabled",
            "busy_policy",
        ],
        errors: &["alarm_not_found"],
    },
    OperationDoc {
        operation: "alarm.get",
        required: &["alarm_id"],
        optional: &["task_id", "event_id", "occurrence_id"],
        errors: &["alarm_not_found"],
    },
    OperationDoc {
        operation: "alarm.list",
        required: &[],
        optional: &["alarm_id", "task_id", "event_id", "occurrence_id"],
        errors: &[],
    },
    OperationDoc {
        operation: "delivery.history.list",
        required: &["delivery_id"],
        optional: &["before_started_at", "limit"],
        errors: &["delivery_not_found"],
    },
    OperationDoc {
        operation: "delivery.retry",
        required: &["delivery_id"],
        optional: &[],
        errors: &["delivery_not_found", "delivery_not_retryable"],
    },
    OperationDoc {
        operation: "delivery.acknowledge",
        required: &["delivery_id"],
        optional: &[],
        errors: &["delivery_not_found", "delivery_not_actionable"],
    },
    OperationDoc {
        operation: "delivery.complete",
        required: &["delivery_id"],
        optional: &[],
        errors: &["delivery_not_found", "delivery_not_actionable"],
    },
    OperationDoc {
        operation: "delivery.snooze",
        required: &["delivery_id", "snooze_until"],
        optional: &["reason"],
        errors: &["delivery_not_found", "delivery_not_actionable"],
    },
    OperationDoc {
        operation: "delivery.skip",
        required: &["delivery_id"],
        optional: &["reason"],
        errors: &["delivery_not_found", "delivery_not_actionable"],
    },
    OperationDoc {
        operation: "calendar.event.create",
        required: &["event_id", "title", "timezone_id"],
        optional: &[
            "description",
            "start_at",
            "end_at",
            "start_date",
            "end_date",
            "participants",
        ],
        errors: &[],
    },
    OperationDoc {
        operation: "calendar.event.update",
        required: &["event_id", "title", "timezone_id"],
        optional: &[
            "description",
            "start_at",
            "end_at",
            "start_date",
            "end_date",
            "participants",
        ],
        errors: &[],
    },
    OperationDoc {
        operation: "calendar.event.get",
        required: &["event_id"],
        optional: &[],
        errors: &["event_not_found"],
    },
    OperationDoc {
        operation: "calendar.event.list",
        required: &[],
        optional: &["include_cancelled", "limit"],
        errors: &[],
    },
    OperationDoc {
        operation: "calendar.event.cancel",
        required: &["event_id"],
        optional: &[],
        errors: &["event_not_found"],
    },
    OperationDoc {
        operation: "recurrence.series.create",
        required: &[
            "series_id",
            "recurrence_rule",
            "timezone_id",
            "dtstart",
            "range_start",
            "range_end",
        ],
        optional: &[
            "task_id",
            "event_id",
            "all_day",
            "duration_seconds",
            "duration_days",
            "monthly_missing_day_policy",
            "leap_day_policy",
            "max_results",
        ],
        errors: &[],
    },
    OperationDoc {
        operation: "recurrence.series.get",
        required: &["series_id"],
        optional: &[],
        errors: &[],
    },
    OperationDoc {
        operation: "recurrence.series.expand",
        required: &["series_id", "range_start", "range_end"],
        optional: &["max_results"],
        errors: &[],
    },
    OperationDoc {
        operation: "recurrence.series.edit.preview",
        required: &[
            "series_id",
            "scope",
            "recurrence_rule",
            "range_start",
            "range_end",
        ],
        optional: &[
            "boundary_recurrence_id",
            "timezone_id",
            "dtstart",
            "duration_seconds",
            "duration_days",
            "monthly_missing_day_policy",
            "leap_day_policy",
            "max_results",
        ],
        errors: &[],
    },
    OperationDoc {
        operation: "recurrence.series.edit.commit",
        required: &[
            "series_id",
            "scope",
            "recurrence_rule",
            "range_start",
            "range_end",
        ],
        optional: &[
            "boundary_recurrence_id",
            "timezone_id",
            "dtstart",
            "duration_seconds",
            "duration_days",
            "monthly_missing_day_policy",
            "leap_day_policy",
            "max_results",
            "preview_id",
        ],
        errors: &[],
    },
    OperationDoc {
        operation: "recurrence.occurrence.exclude",
        required: &["occurrence_id"],
        optional: &[],
        errors: &[],
    },
    OperationDoc {
        operation: "recurrence.occurrence.override",
        required: &["occurrence_id"],
        optional: &[
            "start_at",
            "end_at",
            "start_date",
            "end_date",
            "due_at",
            "title",
            "description",
        ],
        errors: &[],
    },
    OperationDoc {
        operation: "recurrence.occurrence.status.set",
        required: &["occurrence_id", "status"],
        optional: &[],
        errors: &[],
    },
    OperationDoc {
        operation: "schedule.agenda",
        required: &["start_at", "end_at"],
        optional: &[],
        errors: &[],
    },
    OperationDoc {
        operation: "schedule.busy",
        required: &["start_at", "end_at"],
        optional: &[],
        errors: &[],
    },
    OperationDoc {
        operation: "schedule.overlaps",
        required: &[],
        optional: &[
            "start_at",
            "end_at",
            "start_date",
            "end_date",
            "timezone_id",
            "task_id",
            "event_id",
            "occurrence_id",
        ],
        errors: &[],
    },
];

/// The operation enum of the embedded request schema; the single runtime
/// source for the unknown-operation check and for `--describe`.
fn schema_operations() -> Vec<String> {
    let schema: Value =
        serde_json::from_str(REQUEST_SCHEMA).expect("embedded request schema must be valid JSON");
    schema["properties"]["operation"]["enum"]
        .as_array()
        .expect("embedded request schema must declare the operation enum")
        .iter()
        .map(|value| {
            value
                .as_str()
                .expect("operation enum entries must be strings")
                .to_string()
        })
        .collect()
}

/// Envelope field lists derived from the embedded schemas.
fn envelope_value() -> Value {
    let request: Value =
        serde_json::from_str(REQUEST_SCHEMA).expect("embedded request schema must be valid JSON");
    let response: Value =
        serde_json::from_str(RESPONSE_SCHEMA).expect("embedded response schema must be valid JSON");
    let required: Vec<String> = request["required"]
        .as_array()
        .expect("request schema must declare required fields")
        .iter()
        .map(|value| value.as_str().unwrap().to_string())
        .collect();
    let optional: Vec<String> = request["properties"]
        .as_object()
        .expect("request schema must declare properties")
        .keys()
        .filter(|key| !required.contains(key))
        .cloned()
        .collect();
    json!({
        "request_required": required,
        "request_optional": optional,
        "success_fields": response["oneOf"][0]["required"],
        "error_fields": response["oneOf"][1]["required"],
        "error_object_fields": response["oneOf"][1]["properties"]["error"]["required"],
    })
}

fn join_list(items: &[&str]) -> String {
    if items.is_empty() {
        "none".into()
    } else {
        items.join(", ")
    }
}

fn join_values(value: &Value) -> String {
    let items: Vec<&str> = value
        .as_array()
        .expect("envelope field list must be an array")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    join_list(&items)
}

/// Print the operation catalog (`todoing api --describe`). Works without a
/// store and emits no response envelope.
pub fn describe(as_json: bool) {
    let envelope = envelope_value();
    if as_json {
        let operations: Vec<Value> = OPERATION_DOCS
            .iter()
            .map(|doc| {
                json!({
                    "operation": doc.operation,
                    "required": doc.required,
                    "optional": doc.optional,
                    "errors": doc.errors,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string(&json!({
                "api_version": 1,
                "docs": "docs/api/v1/operations.md",
                "schemas": [
                    "docs/api/v1/request.schema.json",
                    "docs/api/v1/response.schema.json",
                ],
                "envelope": envelope,
                "operations": operations,
            }))
            .expect("describe serialization")
        );
        return;
    }
    println!("Todoing JSON API v1 operations ({}).", OPERATION_DOCS.len());
    println!("Contract: docs/api/v1/operations.md");
    println!("Schemas: docs/api/v1/request.schema.json, docs/api/v1/response.schema.json");
    println!();
    println!(
        "Envelope (request): required {}; optional {}; request_id is echoed unchanged in the response.",
        join_values(&envelope["request_required"]),
        join_values(&envelope["request_optional"]),
    );
    println!(
        "Envelope (success): {}.",
        join_values(&envelope["success_fields"])
    );
    println!(
        "Envelope (error): {} with error fields {}.",
        join_values(&envelope["error_fields"]),
        join_values(&envelope["error_object_fields"]),
    );
    println!("Every operation may also fail with invalid_request (exit 2).");
    println!();
    for doc in OPERATION_DOCS {
        println!("{}", doc.operation);
        println!("  required: {}", join_list(doc.required));
        println!("  optional: {}", join_list(doc.optional));
        println!("  errors: {}", join_list(doc.errors));
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InitArgs {
    #[serde(default)]
    timezone_id: Option<String>,
    #[serde(default)]
    country_code: Option<String>,
    #[serde(default)]
    subdivision_code: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateArgs {
    title: String,
    #[serde(default)]
    status_id: Option<String>,
    #[serde(default)]
    body: String,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskIdArgs {
    task_id: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    #[serde(default)]
    status_id: Option<String>,
    #[serde(default)]
    outcome: Option<String>,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    reverse: bool,
    #[serde(default)]
    archive_state: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateArgs {
    task_id: i64,
    patch: UpdatePatch,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdatePatch {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    body: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleRangeArgs {
    start_at: String,
    end_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleOverlapArgs {
    start_at: Option<String>,
    end_at: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
    #[serde(default)]
    timezone_id: Option<String>,
    #[serde(default)]
    task_id: Option<i64>,
    #[serde(default)]
    event_id: Option<String>,
    #[serde(default)]
    occurrence_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskTemporalArgs {
    task_id: i64,
    #[serde(default)]
    start_at: Option<String>,
    #[serde(default)]
    due_at: Option<String>,
    #[serde(default)]
    timezone_id: Option<String>,
    #[serde(default)]
    all_day: bool,
    #[serde(default)]
    start_date: Option<String>,
    #[serde(default)]
    due_date: Option<String>,
    #[serde(default)]
    duration_seconds: Option<i64>,
    #[serde(default)]
    time_blocking: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventParticipantInput {
    participant_id: String,
    display_label: String,
    #[serde(default)]
    routing_key: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventWriteArgs {
    event_id: String,
    title: String,
    #[serde(default)]
    description: String,
    timezone_id: String,
    #[serde(default)]
    start_at: Option<String>,
    #[serde(default)]
    end_at: Option<String>,
    #[serde(default)]
    start_date: Option<String>,
    #[serde(default)]
    end_date: Option<String>,
    #[serde(default)]
    participants: Vec<EventParticipantInput>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventIdArgs {
    event_id: String,
}
fn valid_fallback_snapshot(snapshot: &Value) -> bool {
    let Some(fallback) = snapshot.get("fallback") else {
        return true;
    };
    let Some(primary_sink_id) = snapshot.get("sink_id").and_then(Value::as_str) else {
        return false;
    };
    let Some(fallback_sink_id) = fallback.get("sink_id").and_then(Value::as_str) else {
        return false;
    };
    let Some(fallback_snapshot) = fallback.get("recipient_snapshot") else {
        return false;
    };
    !primary_sink_id.trim().is_empty()
        && primary_sink_id.len() <= 128
        && !fallback_sink_id.trim().is_empty()
        && fallback_sink_id.len() <= 128
        && fallback_sink_id != primary_sink_id
        && fallback_snapshot.is_object()
        && fallback_snapshot.get("sink_id").and_then(Value::as_str) == Some(fallback_sink_id)
        && fallback_snapshot.get("fallback").is_none()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AlarmRecipientInput {
    recipient_key: String,
    recipient_snapshot: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AlarmWriteArgs {
    alarm_id: String,
    #[serde(default)]
    task_id: Option<i64>,
    #[serde(default)]
    event_id: Option<String>,
    #[serde(default)]
    occurrence_id: Option<String>,
    trigger_type: String,
    #[serde(default)]
    trigger_at: Option<String>,
    #[serde(default)]
    offset_seconds: Option<i64>,
    #[serde(default = "default_alarm_enabled")]
    enabled: bool,
    #[serde(default = "default_busy_policy")]
    busy_policy: String,
    recipients: Vec<AlarmRecipientInput>,
}

fn default_alarm_enabled() -> bool {
    true
}

fn default_busy_policy() -> String {
    "deliver_anyway".into()
}

fn public_busy_policy(value: &str) -> &'static str {
    match value {
        "deliver" => "deliver_anyway",
        "defer" => "defer_until_free",
        _ => "skip",
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AlarmQueryArgs {
    #[serde(default)]
    alarm_id: Option<String>,
    #[serde(default)]
    task_id: Option<i64>,
    #[serde(default)]
    event_id: Option<String>,
    #[serde(default)]
    occurrence_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeliveryHistoryArgs {
    delivery_id: String,
    #[serde(default)]
    before_started_at: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeliveryRetryArgs {
    delivery_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeliveryActionArgs {
    delivery_id: String,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeliverySnoozeArgs {
    delivery_id: String,
    snooze_until: String,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RecurrenceSeriesEditArgs {
    series_id: String,
    scope: String,
    #[serde(default)]
    boundary_recurrence_id: Option<String>,
    recurrence_rule: String,
    #[serde(default)]
    timezone_id: Option<String>,
    #[serde(default)]
    dtstart: Option<String>,
    #[serde(default)]
    duration_seconds: Option<i64>,
    #[serde(default)]
    duration_days: Option<u32>,
    #[serde(default)]
    monthly_missing_day_policy: Option<String>,
    #[serde(default)]
    leap_day_policy: Option<String>,
    range_start: String,
    range_end: String,
    #[serde(default = "default_series_edit_max_results")]
    max_results: usize,
    #[serde(default)]
    preview_id: Option<String>,
}

fn default_series_edit_max_results() -> usize {
    500
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventListArgs {
    #[serde(default)]
    include_cancelled: bool,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusArgs {
    task_id: i64,
    status_id: String,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelArgs {
    task_id: i64,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReopenArgs {
    task_id: i64,
    #[serde(default)]
    target_status_id: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DependencyArgs {
    task_id: i64,
    depends_on_task_id: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionArgs {
    task_id: i64,
    version_no: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionListArgs {
    task_id: i64,
    #[serde(default)]
    before_version_no: Option<i64>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryArgs {
    task_id: i64,
    #[serde(default)]
    before_event_id: Option<i64>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LabelArgs {
    task_id: i64,
    label: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommitArgs {
    task_id: i64,
    revision: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalReferenceAddArgs {
    task_id: i64,
    namespace: String,
    value: String,
    relation: String,
    #[serde(default = "default_reference_scope")]
    scope: String,
}
fn default_reference_scope() -> String {
    "task".into()
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalReferenceListArgs {
    task_id: i64,
    #[serde(default)]
    include_removed: bool,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalReferenceRemoveArgs {
    task_id: i64,
    reference_id: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewAddArgs {
    task_id: i64,
    review_id: String,
    version_no: i64,
    reviewer: String,
    outcome: String,
    #[serde(default)]
    comments: Vec<Value>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewListArgs {
    task_id: i64,
    #[serde(default)]
    before_record_id: Option<i64>,
    #[serde(default)]
    limit: Option<usize>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FinalCommitArgs {
    task_id: i64,
    revision: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareArgs {
    task_id: i64,
    from_version_no: i64,
    to_version_no: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LockArgs {
    task_id: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotArgs {
    output_path: String,
    #[serde(default)]
    overwrite: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotPathArgs {
    snapshot_path: String,
    #[serde(default)]
    expected_sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MigrateArgs {
    #[serde(default)]
    dry_run: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LockOwnerArgs {
    task_id: i64,
    owner_id: String,
    fencing_generation: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupCreateArgs {
    group_id: String,
    title: String,
    goal: String,
    done_when: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupUpdateArgs {
    group_id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    goal: Option<String>,
    #[serde(default)]
    done_when: Option<String>,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupIdArgs {
    group_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupMemberArgs {
    group_id: String,
    task_id: i64,
    position: i64,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupMemberMoveArgs {
    group_id: String,
    task_id: i64,
    #[serde(default)]
    position: Option<i64>,
    #[serde(default)]
    target_group_id: Option<String>,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupMemberRemoveArgs {
    group_id: String,
    task_id: i64,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupLinkAddArgs {
    group_id: String,
    #[serde(default)]
    link_id: Option<String>,
    kind: String,
    path: String,
    answers: String,
    open_when: String,
    #[serde(default)]
    anchor: Option<String>,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    position: Option<i64>,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupLinkRemoveArgs {
    group_id: String,
    link_id: String,
    #[serde(default)]
    reason: String,
}

fn parse_args<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| {
        let message = error.to_string();
        if message.contains("unknown field `lock_token`") {
            "Invalid operation arguments: `lock_token` is a top-level request field \
             (or the TODOING_LOCK_TOKEN environment variable) and is not accepted \
             inside `args`"
                .to_string()
        } else {
            format!("Invalid operation arguments: {message}")
        }
    })
}

fn id(raw: i64) -> Result<TaskId, String> {
    TaskId::new(raw).map_err(|error| error.to_string())
}

fn migration_error(error: StoreError) -> ApiError {
    let code = match &error {
        StoreError::AlreadyExists(_) | StoreError::InvalidTask(_) => "migration_conflict",
        StoreError::InvalidConfig(_) => "config_invalid",
        StoreError::Io(_) => "io_error",
        _ => return store_error(error),
    };
    ApiError {
        code,
        message: error.to_string(),
        retryable: false,
        details: json!({}),
        hint: None,
    }
}

fn initialization_error(error: StoreError) -> ApiError {
    let (code, retryable) = match &error {
        StoreError::AlreadyExists(_) => ("store_already_initialized", false),
        StoreError::InvalidConfig(_) => ("config_invalid", false),
        StoreError::InvalidTask(_) => ("migration_required", false),
        StoreError::Io(_) => ("io_error", false),
        _ => ("internal_error", false),
    };
    ApiError {
        code,
        message: error.to_string(),
        retryable,
        details: json!({}),
        hint: None,
    }
}

fn store_error(error: StoreError) -> ApiError {
    store_error_with_task(error, None)
}

fn store_error_for_task(error: StoreError, task_id: i64) -> ApiError {
    store_error_with_task(error, Some(task_id))
}

fn store_error_with_task(error: StoreError, task_id: Option<i64>) -> ApiError {
    let (code, retryable) = match &error {
        StoreError::ApiIdempotencyReplay => ("idempotency_replay", true),
        StoreError::ApiIdempotencyKeyReused => ("idempotency_key_reused", false),
        StoreError::TaskNotFound(_) => ("task_not_found", false),
        StoreError::TaskTerminal => ("task_terminal", false),
        StoreError::TaskArchived => ("task_archived", false),
        StoreError::TaskLocked | StoreError::LockCredentialRequired => ("task_locked", true),
        StoreError::LockExpired => ("lock_expired", false),
        StoreError::StaleLock => ("stale_lock", false),
        StoreError::InvalidStatus(_) => ("invalid_status", false),
        StoreError::InvalidStatusTransition(_) => ("invalid_status_transition", false),
        StoreError::ReasonRequired { .. } => ("reason_required", false),
        StoreError::TargetStatusUnavailable { .. } => ("target_status_unavailable", false),
        StoreError::StateMismatch(_) => ("state_mismatch", false),
        StoreError::DependencyNotFound(_) => ("dependency_not_found", false),
        StoreError::DependencyCycle => ("dependency_cycle", false),
        StoreError::GroupNotFound(_) => ("group_not_found", false),
        StoreError::GroupMemberNotFound { .. } => ("group_member_not_found", false),
        StoreError::GroupLinkNotFound { .. } => ("group_link_not_found", false),
        StoreError::GroupReasonRequired => ("group_reason_required", false),
        StoreError::GroupMemberConflict { .. } => ("group_member_conflict", false),
        StoreError::GroupAlreadyExists { .. } => ("group_already_exists", false),
        StoreError::GroupRequiredLinkLimit => ("group_required_link_limit", false),
        StoreError::VersionNotFound { .. } => ("version_not_found", false),
        StoreError::InvalidTask(message) if message == "external_ref_conflict" => {
            ("external_ref_conflict", false)
        }
        StoreError::InvalidTask(message) if message == "external_ref_not_found" => {
            ("external_ref_not_found", false)
        }
        StoreError::InvalidTask(message) if message == "review_id_conflict" => {
            ("review_id_conflict", false)
        }
        StoreError::InvalidTask(message) if message == "review_version_not_found" => {
            ("review_version_not_found", false)
        }
        StoreError::InvalidTask(message) if message == "snapshot_checksum_mismatch" => {
            ("snapshot_checksum_mismatch", false)
        }
        StoreError::ProjectIdMismatch { .. } => ("project_id_mismatch", false),
        StoreError::InvalidConfig(_) => ("config_invalid", false),
        StoreError::HistoryRecordFailed(_) => ("history_record_failed", false),
        StoreError::AlreadyExists(_) => ("migration_conflict", false),
        StoreError::IntegrityCheckFailed(_)
        | StoreError::ForeignKeyViolations(_)
        | StoreError::MigrationChecksumMismatch { .. }
        | StoreError::InvalidMetadata(_)
        | StoreError::MissingMetadata(_)
        | StoreError::UnsupportedSchemaVersion(_) => ("store_corrupt", false),
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
            if code.code == rusqlite::ErrorCode::DatabaseBusy
                || code.code == rusqlite::ErrorCode::DatabaseLocked =>
        {
            ("store_busy", true)
        }
        StoreError::Io(_) => ("io_error", false),
        _ => ("invalid_request", false),
    };
    let mut api_error = ApiError {
        code,
        message: error.to_string(),
        retryable,
        details: json!({}),
        hint: None,
    };
    if let StoreError::GroupAlreadyExists { group_id, hint } = &error {
        api_error.details = json!({"group_id": group_id, "hint": hint});
    }
    // D6: status-pipeline refusals name the exact next command or field.
    api_error.hint = error.refusal_hint(HintSurface::Api, task_id);
    api_error
}

/// Group refusals (D, #41) carry a hint built from the arguments of the
/// failed call; `hint` wins over the generic per-error hint.
fn group_store_error(
    error: StoreError,
    hint: impl FnOnce(&StoreError) -> Option<String>,
) -> ApiError {
    let hint = hint(&error).or_else(|| error.refusal_hint(HintSurface::Api, None));
    let mut api_error = store_error(error);
    api_error.hint = hint;
    api_error
}

const API_OPERATIONS: &[&str] = &[
    "api.capabilities",
    "store.init",
    "store.migrate",
    "store.info",
    "store.verify",
    "store.snapshot",
    "store.snapshot.verify",
    "store.snapshot.restore",
    "task.temporal.set",
    "task.create",
    "task.archive",
    "task.restore",
    "task.status.set",
    "task.complete",
    "task.cancel",
    "task.reopen",
    "task.dependency.add",
    "task.dependency.remove",
    "task.version.approve",
    "task.external-ref.add",
    "task.external-ref.remove",
    "task.review.add",
    "task.commit.finalize",
    "task.update",
    "task.label.add",
    "task.label.remove",
    "task.commit.add",
    "alarm.create",
    "alarm.update",
    "alarm.get",
    "alarm.list",
    "delivery.history.list",
    "delivery.retry",
    "delivery.acknowledge",
    "delivery.complete",
    "delivery.snooze",
    "delivery.skip",
    "calendar.event.create",
    "calendar.event.update",
    "calendar.event.get",
    "calendar.event.list",
    "calendar.event.cancel",
    "schedule.agenda",
    "schedule.busy",
    "schedule.overlaps",
    "recurrence.series.create",
    "recurrence.series.get",
    "recurrence.series.expand",
    "recurrence.series.edit.preview",
    "recurrence.series.edit.commit",
    "recurrence.occurrence.exclude",
    "recurrence.occurrence.override",
    "recurrence.occurrence.status.set",
    "task.list",
    "task.get",
    "task.dependency.list",
    "task.history.list",
    "task.version.list",
    "task.version.get",
    "task.version.compare",
    "task.lock.acquire",
    "task.lock.heartbeat",
    "task.lock.release",
    "task.lock.recover",
    "task.external-ref.list",
    "task.review.list",
    // Group operations (local line contract; never idempotency-gated).
    "group.create",
    "group.update",
    "group.list",
    "group.get",
    "group.member.add",
    "group.member.move",
    "group.member.remove",
    "group.link.add",
    "group.link.remove",
];

pub(crate) fn is_registered_operation(operation: &str) -> bool {
    API_OPERATIONS.contains(&operation)
}

const API_IDEMPOTENT_WRITE_OPERATIONS: &[&str] = &[
    "store.snapshot",
    "store.snapshot.restore",
    "task.temporal.set",
    "alarm.create",
    "alarm.update",
    "delivery.retry",
    "delivery.acknowledge",
    "delivery.complete",
    "delivery.snooze",
    "delivery.skip",
    "calendar.event.create",
    "calendar.event.update",
    "calendar.event.cancel",
    "recurrence.series.create",
    "recurrence.series.expand",
    "recurrence.series.edit.commit",
    "recurrence.occurrence.exclude",
    "recurrence.occurrence.override",
    "recurrence.occurrence.status.set",
    "task.create",
    "task.archive",
    "task.restore",
    "task.update",
    "task.status.set",
    "task.complete",
    "task.cancel",
    "task.reopen",
    "task.label.add",
    "task.label.remove",
    "task.commit.add",
    "task.dependency.add",
    "task.dependency.remove",
    "task.version.approve",
    "task.lock.acquire",
    "task.lock.heartbeat",
    "task.lock.release",
    "task.lock.recover",
    "task.external-ref.add",
    "task.external-ref.remove",
    "task.review.add",
    "task.commit.finalize",
];

// SQL handlers commit the claim, domain mutation, audit and response in one transaction.
// Snapshot/restore use a durable file journal recovered by Store::open before API dispatch.
const API_ATOMIC_WRITE_OPERATIONS: &[&str] = &[
    "task.create",
    "task.archive",
    "task.restore",
    "task.status.set",
    "task.complete",
    "task.cancel",
    "task.reopen",
    "task.dependency.add",
    "task.dependency.remove",
    "task.version.approve",
    "task.external-ref.add",
    "task.external-ref.remove",
    "task.review.add",
    "task.commit.finalize",
    "task.lock.acquire",
    "task.lock.heartbeat",
    "task.lock.release",
    "task.lock.recover",
    "store.snapshot",
    "store.snapshot.restore",
    "task.update",
    "task.label.add",
    "task.label.remove",
    "task.commit.add",
    "task.temporal.set",
    "alarm.create",
    "alarm.update",
    "delivery.retry",
    "delivery.acknowledge",
    "delivery.complete",
    "delivery.snooze",
    "delivery.skip",
    "calendar.event.create",
    "calendar.event.update",
    "calendar.event.cancel",
    "recurrence.series.create",
    "recurrence.series.expand",
    "recurrence.series.edit.commit",
    "recurrence.occurrence.exclude",
    "recurrence.occurrence.override",
    "recurrence.occurrence.status.set",
];

fn valid_mutation_request_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36
        || ![8, 13, 18, 23]
            .into_iter()
            .all(|index| bytes[index] == b'-')
    {
        return false;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| [8, 13, 18, 23].contains(&index) || byte.is_ascii_hexdigit())
    {
        return false;
    }
    matches!(bytes[14], b'4' | b'7')
        && matches!(bytes[19].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b')
}

fn validate_delivery_action_reason(reason: Option<String>) -> Result<Option<String>, ApiError> {
    match reason {
        None => Ok(None),
        Some(reason) => {
            let trimmed = reason.trim();
            if trimmed.is_empty() || trimmed.chars().count() > 512 {
                return Err(invalid(
                    "reason must contain 1 to 512 characters when provided".into(),
                ));
            }
            Ok(Some(trimmed.to_string()))
        }
    }
}

/// Append one row to the immutable delivery_actions audit history. The table
/// rejects UPDATE/DELETE through triggers; every effective user action is
/// recorded exactly once, in the same transaction as the delivery change.
fn record_delivery_action(
    tx: &rusqlite::Transaction,
    delivery_id: &str,
    action: &str,
    actor_id: &str,
    reason: Option<&str>,
    payload_json: Option<&Value>,
    created_at: &str,
) -> Result<(), ApiError> {
    tx.execute(
        "INSERT INTO delivery_actions(delivery_id,action,actor_id,reason,payload_json,created_at)
         VALUES (?1,?2,?3,?4,?5,?6)",
        rusqlite::params![
            delivery_id,
            action,
            actor_id,
            reason,
            payload_json.map(|value| value.to_string()),
            created_at
        ],
    )
    .map_err(|error| store_error(error.into()))?;
    Ok(())
}

/// Execute a request without any fallback lock credential. This is the
/// entry point for the embedded UI server and the unit tests: a server
/// process environment must never leak the owner credential to requests.
fn execute(request: Request, root: &Path) -> Result<Value, ApiError> {
    execute_with_lock_fallback(request, root, None)
}

/// Execute a request; when the envelope carries no `lock_token`, fall back
/// to `fallback` (the `TODOING_LOCK_TOKEN` environment variable read by the
/// CLI stdin transport). The explicit envelope field always wins.
fn execute_with_lock_fallback(
    request: Request,
    root: &Path,
    fallback: Option<&str>,
) -> Result<Value, ApiError> {
    if request.operation != "store.init" {
        let secured = if request.operation == "store.migrate" {
            crate::security::prepare_project_store(root)
        } else {
            crate::security::secure_project_store(root)
        };
        if let Err(message) = secured {
            crate::security::record_denial(root, "api", &request.operation, &message);
            return Err(ApiError {
                hint: None,
                code: "auth.store_acl_invalid",
                message,
                retryable: false,
                details: json!({}),
            });
        }
        // Unknown operation names are not part of the ACL contract: the local
        // line has always answered them with invalid_request (exit 2) from the
        // dispatch table, and older binaries never saw them at all.
        if is_registered_operation(&request.operation)
            && let Err(message) = crate::security::authorize_operation(root, &request.operation)
        {
            crate::security::record_denial(root, "api", &request.operation, &message);
            let code = if message.starts_with("auth.permission_denied") {
                "auth.permission_denied"
            } else if message.starts_with("auth.operation_not_authorized") {
                "auth.operation_not_authorized"
            } else {
                "auth.store_acl_invalid"
            };
            return Err(ApiError {
                hint: None,
                code,
                message,
                retryable: false,
                details: json!({}),
            });
        }
    }
    execute_internal(request, root, fallback)
}

fn persist_api_response_in_transaction(
    transaction: &Transaction<'_>,
    context: Option<&ApiIdempotencyContext>,
    response: &Value,
) -> Result<(), ApiError> {
    let context = context.ok_or_else(|| ApiError {
        hint: None,
        code: "idempotency_context_missing",
        message: "A mutating API handler cannot commit without an idempotency context".into(),
        retryable: false,
        details: json!({}),
    })?;
    context
        .persist_in_transaction(transaction, response)
        .map_err(store_error)
}

fn normalize_needs_input_response(mut data: Value, request_id: Option<String>) -> Value {
    if data.get("status").and_then(Value::as_str) != Some("needs_input") {
        return data;
    }
    if let Some(object) = data.as_object_mut() {
        object.insert("api_version".into(), json!(1));
        object.insert(
            "request_id".into(),
            request_id.map_or(Value::Null, |value| json!(value)),
        );
    }
    data
}

fn replay_completed_api_response(
    store: &Store,
    project_id: &str,
    actor_id: &str,
    operation: &str,
    request_id: &str,
    request_hash: &str,
) -> Result<Option<Value>, ApiError> {
    let connection = store.connection().map_err(store_error)?;
    let existing: Option<(String, String, Option<String>)> = connection
        .query_row(
            "SELECT request_hash,state,response_json FROM api_requests
             WHERE project_id=?1 AND actor_id=?2 AND operation=?3 AND request_id=?4",
            rusqlite::params![project_id, actor_id, operation, request_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|error| store_error(error.into()))?;
    let Some((stored_hash, state, response_json)) = existing else {
        return Ok(None);
    };
    if stored_hash != request_hash {
        return Err(ApiError {
            hint: None,
            code: "idempotency_key_reused",
            message: "request_id was already used with a different request payload".into(),
            retryable: false,
            details: json!({}),
        });
    }
    if state != "completed" {
        return Ok(None);
    }
    let response = response_json.ok_or_else(|| ApiError {
        hint: None,
        code: "store_corrupt",
        message: "Completed API request has no stored response".into(),
        retryable: false,
        details: json!({}),
    })?;
    serde_json::from_str(&response)
        .map(Some)
        .map_err(|error| ApiError {
            hint: None,
            code: "store_corrupt",
            message: format!("Stored API response is invalid JSON: {error}"),
            retryable: false,
            details: json!({}),
        })
}

fn execute_internal(
    request: Request,
    root: &Path,
    fallback: Option<&str>,
) -> Result<Value, ApiError> {
    if API_IDEMPOTENT_WRITE_OPERATIONS.contains(&request.operation.as_str())
        && !request
            .request_id
            .as_deref()
            .is_some_and(valid_mutation_request_id)
    {
        return Err(ApiError {
            hint: None,
            code: "invalid_request",
            message: "Mutating API operations require a UUIDv4 or UUIDv7 request_id".into(),
            retryable: false,
            details: json!({"field":"request_id","accepted":["UUIDv4","UUIDv7"]}),
        });
    }
    if request.operation == "store.init"
        || request.operation == "store.migrate"
        || !API_IDEMPOTENT_WRITE_OPERATIONS.contains(&request.operation.as_str())
        || request.api_version != 1
        || request
            .request_id
            .as_ref()
            .is_some_and(|value| value.is_empty() || value.chars().count() > 128)
        || ProjectId::new(request.project_id.clone()).is_err()
    {
        let request_id = request.request_id.clone();
        return execute_once(request, root, fallback)
            .map(|data| normalize_needs_input_response(data, request_id));
    }

    let project_id = ProjectId::new(request.project_id.clone()).map_err(|error| ApiError {
        hint: None,
        code: "invalid_request",
        message: error.to_string(),
        retryable: false,
        details: json!({}),
    })?;
    let store = Store::open(root, Some(&project_id)).map_err(store_error)?;
    let request_id = request.request_id.clone().unwrap_or_default();
    let atomic_request = API_ATOMIC_WRITE_OPERATIONS.contains(&request.operation.as_str());
    let actor_id = crate::identity::actor_key("api").map_err(|message| ApiError {
        hint: None,
        code: "actor_identity_unavailable",
        message,
        retryable: false,
        details: json!({}),
    })?;
    let operation = request.operation.clone();
    let canonical_request = serde_json::to_vec(&json!({
        "api_version": request.api_version,
        "project_id": request.project_id,
        "client_type": "api",
        "operation": request.operation,
        "args": request.args,
        "lock_token": request.lock_token
    }))
    .map_err(|error| ApiError {
        hint: None,
        code: "internal_error",
        message: format!("Cannot canonicalize API request: {error}"),
        retryable: false,
        details: json!({}),
    })?;
    let request_hash = hex::encode(Sha256::digest(&canonical_request));
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
    {
        let mut connection = store.connection().map_err(store_error)?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| store_error(error.into()))?;
        let legacy_started_at: Option<String> = transaction
            .query_row(
                "SELECT started_at FROM api_requests_legacy_v16
                 WHERE project_id=?1 AND request_id=?2 LIMIT 1",
                rusqlite::params![request.project_id, request_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| store_error(error.into()))?;
        if let Some(started_at) = legacy_started_at {
            return Err(ApiError {
                hint: None,
                code: "idempotency_key_legacy_scope",
                message: "request_id was used before operation-scoped idempotency; use a new UUID"
                    .into(),
                retryable: false,
                details: json!({"started_at": started_at, "migration": "v16_to_v18"}),
            });
        }
        let existing: Option<(String, String, Option<String>, String)> = transaction
            .query_row(
                "SELECT request_hash,state,response_json,started_at
                 FROM api_requests WHERE project_id=?1 AND actor_id=?2 AND operation=?3 AND request_id=?4",
                rusqlite::params![request.project_id, actor_id, operation, request_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|error| store_error(error.into()))?;
        if let Some((stored_hash, state, response_json, started_at)) = existing {
            if stored_hash != request_hash {
                return Err(ApiError {
                    hint: None,
                    code: "idempotency_key_reused",
                    message: "request_id was already used with a different request payload".into(),
                    retryable: false,
                    details: json!({}),
                });
            }
            if state == "completed" {
                let response = response_json.ok_or_else(|| ApiError {
                    hint: None,
                    code: "store_corrupt",
                    message: "Completed API request has no stored response".into(),
                    retryable: false,
                    details: json!({}),
                })?;
                return serde_json::from_str(&response).map_err(|error| ApiError {
                    hint: None,
                    code: "store_corrupt",
                    message: format!("Stored API response is invalid JSON: {error}"),
                    retryable: false,
                    details: json!({}),
                });
            }
            // New atomic handlers never commit a provisional claim: a surviving
            // processing row was created by an older implementation and must fail closed.
            return Err(ApiError {
                hint: None,
                code: "request_in_progress",
                message: "The request was accepted earlier and has no recorded final response"
                    .into(),
                retryable: true,
                details: json!({"started_at":started_at}),
            });
        }
        // SQL-domain writes store their completed claim inside the domain transaction.
        // File maintenance operations still need a separate processing reservation
        // until their recoverable file journal is implemented.
        if !atomic_request {
            transaction
                .execute(
                    "INSERT INTO api_requests(project_id,actor_id,operation,request_id,request_hash,state,started_at,transaction_mode)
                     VALUES (?1,?2,?3,?4,?5,'processing',?6,'legacy')",
                    rusqlite::params![
                        request.project_id,
                        actor_id,
                        operation,
                        request_id,
                        request_hash,
                        now
                    ],
                )
                .map_err(|error| store_error(error.into()))?;
        }
        transaction
            .commit()
            .map_err(|error| store_error(error.into()))?;
    }

    match execute_once(request, root, fallback) {
        Ok(response) => {
            if response.get("status").and_then(Value::as_str) == Some("needs_input") {
                if !atomic_request {
                    let mut connection = store.connection().map_err(store_error)?;
                    let transaction = connection
                        .transaction_with_behavior(TransactionBehavior::Immediate)
                        .map_err(|error| store_error(error.into()))?;
                    transaction.execute(
                        "DELETE FROM api_requests WHERE project_id=?1 AND actor_id=?2 AND operation=?3 AND request_id=?4 AND state='processing'",
                        rusqlite::params![project_id.as_str(), actor_id, operation, request_id],
                    ).map_err(|error| store_error(error.into()))?;
                    transaction
                        .commit()
                        .map_err(|error| store_error(error.into()))?;
                }
                return Ok(normalize_needs_input_response(response, Some(request_id)));
            }
            if atomic_request {
                return replay_completed_api_response(
                    &store,
                    project_id.as_str(),
                    &actor_id,
                    &operation,
                    &request_id,
                    &request_hash,
                )?
                .ok_or_else(|| ApiError { hint: None,
                    code: "idempotency_transaction_missing",
                    message: "Atomic handler returned success without committing its idempotency response with the domain mutation".into(),
                    retryable: false,
                    details: json!({}),
                });
            }
            let response_json = serde_json::to_string(&response).map_err(|error| ApiError {
                hint: None,
                code: "internal_error",
                message: format!("Cannot persist API response: {error}"),
                retryable: false,
                details: json!({}),
            })?;
            let connection = store.connection().map_err(store_error)?;
            let changed = connection
                .execute(
                    "UPDATE api_requests SET state='completed',response_json=?1,completed_at=?2
                     WHERE project_id=?3 AND actor_id=?4 AND operation=?5 AND request_id=?6 AND state='processing'",
                    rusqlite::params![
                        response_json,
                        now,
                        project_id.as_str(),
                        actor_id,
                        operation,
                        request_id
                    ],
                )
                .map_err(|error| store_error(error.into()))?;
            if changed != 1 {
                return Err(ApiError {
                    hint: None,
                    code: "idempotency_claim_lost",
                    message: "File maintenance operation lost its processing claim".into(),
                    retryable: false,
                    details: json!({}),
                });
            }
            Ok(response)
        }
        Err(error) => {
            if atomic_request
                && let Some(response) = replay_completed_api_response(
                    &store,
                    project_id.as_str(),
                    &actor_id,
                    &operation,
                    &request_id,
                    &request_hash,
                )?
            {
                return Ok(response);
            }
            if !atomic_request && error.code == "invalid_request" {
                // File maintenance validation failed before the file operation;
                // release its legacy processing reservation.
                let mut connection = store.connection().map_err(store_error)?;
                let transaction = connection
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|error| store_error(error.into()))?;
                transaction
                    .execute(
                        "DELETE FROM api_requests
                         WHERE project_id=?1 AND actor_id=?2 AND operation=?3
                           AND request_id=?4 AND state='processing'",
                        rusqlite::params![project_id.as_str(), actor_id, operation, request_id],
                    )
                    .map_err(|error| store_error(error.into()))?;
                transaction
                    .commit()
                    .map_err(|error| store_error(error.into()))?;
            }
            Err(error)
        }
    }
}

#[rustfmt::skip]
fn execute_once(request: Request, root: &Path, fallback: Option<&str>) -> Result<Value, ApiError> {
    if request.api_version != 1 {
        return Err(ApiError {
            code: "unsupported_api_version",
            message: format!("Unsupported API version: {}", request.api_version),
            retryable: false,
            details: json!({"supported": [1]}),
            hint: None,
        });
    }
    if request
        .request_id
        .as_ref()
        .is_some_and(|value| value.is_empty() || value.chars().count() > 128)
    {
        return Err(ApiError {
            code: "invalid_request",
            message: "request_id must contain 1 to 128 characters".into(),
            retryable: false,
            details: json!({}),
            hint: None,
        });
    }
    let mut operations = schema_operations();
    for operation in API_OPERATIONS {
        if !operations.iter().any(|known| known == operation) {
            operations.push((*operation).to_string());
        }
    }
    operations.sort();
    if !operations.contains(&request.operation) {
        return Err(ApiError {
            code: "invalid_request",
            message: format!(
                "Unknown operation '{}'. Known operations: {}",
                request.operation,
                operations.join(", ")
            ),
            retryable: false,
            details: json!({"operations": operations}),
            hint: None,
        });
    }
    let project_id = ProjectId::new(request.project_id.clone()).map_err(|e| ApiError {
        code: "invalid_request",
        message: e.to_string(),
        retryable: false,
        details: json!({}),
        hint: None,
    })?;
    // The request actor_id is an untrusted client label. Audit attribution and
    // authorization use the OS principal established by the local execution boundary.
    let actor_id = ActorId::new(crate::identity::actor_key("api").map_err(|message| ApiError { hint: None,
        code: "actor_identity_unavailable",
        message,
        retryable: false,
        details: json!({}),
    })?).map_err(|error| ApiError {
        code: "actor_identity_unavailable",
        message: error.to_string(),
        retryable: false,
        details: json!({}),
        hint: None,
    })?;
    let canonical_request = serde_json::to_vec(&json!({
        "api_version": request.api_version,
        "project_id": request.project_id,
        "client_type": "api",
        "operation": request.operation,
        "args": request.args,
        "lock_token": request.lock_token
    }))
    .map_err(|error| ApiError { hint: None,
        code: "internal_error",
        message: format!("Cannot canonicalize API request: {error}"),
        retryable: false,
        details: json!({}),
    })?;
    let request_hash = hex::encode(Sha256::digest(&canonical_request));
    let request_started_at = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
    let idempotency_context = if API_IDEMPOTENT_WRITE_OPERATIONS
        .contains(&request.operation.as_str())
    {
        Some(ApiIdempotencyContext {
            project_id: request.project_id.clone(),
            actor_id: actor_id.as_str().to_owned(),
            operation: request.operation.clone(),
            request_id: request.request_id.clone().ok_or_else(|| invalid(
                "Mutating API operations require a UUIDv4 or UUIDv7 request_id".into()
            ))?,
            request_hash: request_hash.clone(),
            started_at: request_started_at.clone(),
        })
    } else {
        None
    };
    let actor = ActorContext::new(actor_id);
    if request.operation == "store.init" {
        if request.lock_token.is_some() {
            return Err(invalid("lock_token is not accepted by store.init".into()));
        }
        let args: InitArgs = parse_args(request.args.clone()).map_err(invalid)?;
        let report = crate::initialization::initialize_with_region(
            root,
            Some(project_id.clone()),
            args.timezone_id.as_deref(),
            args.country_code.as_deref(),
            args.subdivision_code.as_deref(),
        )
        .map_err(initialization_error)?;
        return Ok(json!({
            "project_id": report.project_id,
            "schema_version": report.schema_version,
            "api_version": 1,
            "timezone_id": report.timezone_id,
            "region_detection": report.region_detection,
            "project_country_code": report.project_country_code,
            "project_subdivision_code": report.project_subdivision_code
        }));
    }
    if request.operation == "store.migrate" {
        if request.lock_token.is_some() {
            return Err(invalid(
                "lock_token is not accepted by store.migrate".into(),
            ));
        }
        let args: MigrateArgs = parse_args(request.args.clone()).map_err(invalid)?;
        let report = crate::migration::migrate(root, &project_id, actor.actor_id(), args.dry_run)
            .map_err(migration_error)?;
        return serde_json::to_value(report).map_err(|error| ApiError {
            code: "internal_error",
            message: format!("Cannot serialize migration report: {error}"),
            retryable: false,
            details: json!({}),
            hint: None,
        });
    }
    let config_path = root.join(".todoing").join("config.toml");
    let config_text = fs::read_to_string(&config_path).map_err(|error| ApiError {
        code: "config_invalid",
        message: format!("Cannot read {}: {error}", config_path.display()),
        retryable: false,
        details: json!({}),
        hint: None,
    })?;
    let config = ProjectConfig::from_toml(&config_text).map_err(|error| ApiError {
        code: "config_invalid",
        message: error.to_string(),
        retryable: false,
        details: json!({}),
        hint: None,
    })?;
    let store = Store::open(root, Some(&project_id)).map_err(store_error)?;
    let timezone_status = crate::timezone::project_timezone_status(root).map_err(|error| ApiError { hint: None,
        code: "config_invalid",
        message: error.to_string(),
        retryable: false,
        details: json!({}),
    })?;
    if let Some(warning) = timezone_status.as_ref().and_then(|status| status.warning.as_deref()) {
        eprintln!("warning: {warning}");
    }
    let region_status = crate::region::project_region_status(root).map_err(|error| ApiError { hint: None,
        code: "config_invalid",
        message: error,
        retryable: false,
        details: json!({}),
    })?;
    if let Some(warning) = region_status.as_ref().and_then(|status| status.warning.as_deref()) {
        eprintln!("warning: {warning}");
    }
    let mut repository = TaskRepository::new(store.clone(), config.clone())
        .map_err(store_error)?
        .with_local_owner_id(owner_id_for_root(root));
    if let Some(context) = idempotency_context.clone() {
        repository = repository.with_api_idempotency(context);
    }
    let lock_service = repository.lock_service().map_err(store_error)?;
    // The explicit envelope field wins; the fallback is the environment
    // credential read by the CLI transport only.
    let credential = request.lock_token.as_deref().or(fallback);
    // Acquisition and recovery must work even when the environment carries a
    // token, so they only honour the explicit envelope field here.
    let grant_credential = match request.operation.as_str() {
        "task.lock.acquire" | "task.lock.recover" => request.lock_token.as_deref(),
        // Group operations are never gated by task locks (accepted in review Q8).
        operation if operation.starts_with("group.") => None,
        _ => credential,
    };
    if let Some(token) = grant_credential {
        let raw_task_id = request
            .args
            .get("task_id")
            .and_then(Value::as_i64)
            .ok_or_else(|| invalid("lock_token requires task_id in args".into()))?;
        let grant = lock_service
            .grant_from_token(
                id(raw_task_id).map_err(|error| invalid(error.to_string()))?,
                token,
            )
            .map_err(store_error)?;
        repository = repository.with_lock_grant(&grant);
    }

    match request.operation.as_str() {
        "api.capabilities" => {
            parse_args::<EmptyArgs>(request.args).map_err(invalid)?;
            let schema_version = store.verify().map_err(store_error)?.schema_version;
            let holiday_coverage = crate::holiday::list_project_calendars(root).map_err(|error| ApiError { hint: None,
                code: error.code(),
                message: error.to_string(),
                retryable: false,
                details: json!({}),
            })?;
            Ok(json!({
                "api_version": 1,
                "schema_version": schema_version,
                "schema_versions": {"request": 1, "response": 1, "operations": 1},
                "operation_schemas": {
                    "version": 1,
                    "index": "docs/api/v1/operations.schema.json"
                },
                "response_schemas": {
                    "version": 1,
                    "index": "docs/api/v1/operation-responses.schema.json"
                },
                "operations": API_OPERATIONS,
                "limits": {
                    "request_id_max_length": 128,
                    "actor_id_max_length": 128
                },
                "recurrence_grammar_version": "1",
                "project_timezone": timezone_status,
                "holiday_coverage": holiday_coverage,
                "sink_contract": {"version": 1, "status": "implemented"},
                "platform_security": {
                    "idempotency_actor_identity": "os_process_identity",
                    "audit_actor_identity": "os_process_identity"
                },
                "features": {
                    "request_idempotency": true,
                    "idempotency_scope": "project_client_type_os_actor_operation_request_id",
                    "delivery_history": true,
                    "manual_delivery_retry": true,
                    "structured_needs_input": true,
                    "response_replay": true
                }
            }))
        }
        "store.info" => {
            parse_args::<EmptyArgs>(request.args).map_err(|error| invalid(error.to_string()))?;
            let connection = store.connection().map_err(store_error)?;
            let task_count: i64 = connection
                .query_row("SELECT COUNT(*) FROM tasks", [], |row| row.get(0))
                .map_err(|error| store_error(StoreError::from(error)))?;
            let schema_version = store.verify().map_err(store_error)?.schema_version;
            // Reuse the CLI's shared serialization of the project config so
            // `todoing config --json` and `store.info` cannot drift apart
            // (both carry the D6 `status_hint`).
            let config_json = config.to_json();
            let holiday_datasets = crate::holiday::list_project_calendars(root).map_err(|error| ApiError { hint: None,
                code: error.code(),
                message: error.to_string(),
                retryable: false,
                details: json!({}),
            })?;
            Ok(
                json!({"project_id": store.project_id(), "schema_version": schema_version, "api_version": 1, "task_count": task_count, "todoing_version": crate::VERSION, "config": config_json, "timezone": timezone_status, "region": region_status, "holiday_datasets": holiday_datasets}),
            )
        }
        "store.verify" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                #[serde(default = "default_true")]
                deep: bool,
            }
            fn default_true() -> bool {
                true
            }
            let args: Args =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let report = store.verify().map_err(store_error)?;
            Ok(
                json!({"integrity_check": report.integrity_check, "foreign_key_violations": report.foreign_key_violations, "schema_version": report.schema_version, "deep": args.deep}),
            )
        }

        "task.temporal.set" => {
            let args: TaskTemporalArgs = parse_args(request.args).map_err(invalid)?;
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            repository.get(task_id).map_err(store_error)?;
            let has_instant = args.start_at.is_some() || args.due_at.is_some();
            let has_date = args.start_date.is_some() || args.due_date.is_some();
            if has_instant == has_date || args.timezone_id.as_deref().is_none_or(str::is_empty)
                || (args.all_day != has_date)
                || args.duration_seconds.is_some_and(|v| v <= 0)
                || (args.all_day && args.duration_seconds.is_some())
                || (args.start_at.is_some() != args.due_at.is_some())
                || (args.start_date.is_some() != args.due_date.is_some())
            {
                return Err(invalid("Temporal fields must be either a complete timed range or an all-day date range, with timezone_id; duration_seconds must be positive for timed ranges and absent for all-day ranges".into()));
            }
            if let (Some(start), Some(end)) = (&args.start_at, &args.due_at) {
                let start = chrono::DateTime::parse_from_rfc3339(start)
                    .map_err(|_| invalid("start_at must be RFC3339".into()))?;
                let end = chrono::DateTime::parse_from_rfc3339(end)
                    .map_err(|_| invalid("due_at must be RFC3339".into()))?;
                if start >= end {
                    return Err(invalid("due_at must be later than start_at".into()));
                }
            }
            if let (Some(start), Some(end)) = (&args.start_date, &args.due_date)
                && (chrono::NaiveDate::parse_from_str(start, "%Y-%m-%d").is_err()
                    || chrono::NaiveDate::parse_from_str(end, "%Y-%m-%d").is_err()
                    || start >= end)
            {
                return Err(invalid("start_date and due_date must be ordered ISO dates".into()));
            }
            let mut connection = store.connection().map_err(store_error)?;
            let tx = connection.transaction().map_err(|e| store_error(e.into()))?;
            let current_time_blocking: bool = tx.query_row("SELECT time_blocking FROM tasks WHERE task_id=?1", [task_id.get()], |row| row.get::<_, i64>(0).map(|v| v != 0)).map_err(|e| store_error(e.into()))?;
            let time_blocking = args.time_blocking.unwrap_or(current_time_blocking);
            let proposed = schedule_queries::parse_proposed_interval(args.start_at.as_deref(), args.due_at.as_deref(), args.start_date.as_deref(), args.due_date.as_deref(), args.timezone_id.as_deref().unwrap_or("")).map_err(|e| invalid(e.to_string()))?;
            let conflicts = if time_blocking {
                schedule_queries::overlaps(&tx, &proposed, &Exclusion { task_id: Some(task_id.get()), event_id: None, occurrence_id: None }).map_err(|e| invalid(e.to_string()))?
            } else { Vec::new() };
            tx.execute("UPDATE tasks SET start_at=?1,due_at=?2,timezone_id=?3,all_day=?4,start_date=?5,due_date=?6,duration_seconds=?7,time_blocking=?8,updated_at=?9 WHERE task_id=?10",
                rusqlite::params![args.start_at,args.due_at,args.timezone_id,args.all_day as i64,args.start_date,args.due_date,args.duration_seconds,time_blocking as i64,chrono::Utc::now().to_rfc3339(),task_id.get()])
                .map_err(|e| store_error(e.into()))?;
            let temporal = json!({"start_at":args.start_at,"due_at":args.due_at,"timezone_id":args.timezone_id,"all_day":args.all_day,"start_date":args.start_date,"due_date":args.due_date,"duration_seconds":args.duration_seconds,"time_blocking":time_blocking});
            tx.execute("INSERT INTO operation_history(task_id,actor_id,occurred_at,operation,requested_json,outcome) VALUES (?1,?2,?3,'task.temporal.set',?4,'succeeded')",
                rusqlite::params![task_id.get(),actor.actor_id().as_str(),chrono::Utc::now().to_rfc3339(),temporal.to_string()])
                .map_err(|e| store_error(e.into()))?;
            let response = json!({"task_id":task_id,"temporal":temporal,"warning":if conflicts.is_empty(){Value::Null}else{json!("schedule_overlap")},"conflicts":conflicts.iter().map(|item|item.to_value()).collect::<Vec<_>>()});
            persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
            tx.commit().map_err(|e| store_error(e.into()))?;
            Ok(response)
        }
        "alarm.create" | "alarm.update" => {
            let args: AlarmWriteArgs = parse_args(request.args).map_err(invalid)?;
            if args.alarm_id.trim().is_empty() || args.alarm_id.len() > 128 {
                return Err(invalid("alarm_id must contain 1 to 128 characters".into()));
            }
            let source_count = args.task_id.is_some() as u8
                + args.event_id.is_some() as u8
                + args.occurrence_id.is_some() as u8;
            if source_count != 1 {
                return Err(invalid("Exactly one of task_id, event_id or occurrence_id is required".into()));
            }
            if !matches!(args.trigger_type.as_str(), "absolute" | "before_start" | "before_end")
                || !matches!(args.busy_policy.as_str(), "deliver_anyway" | "skip" | "defer_until_free")
                || (args.trigger_type == "absolute" && (args.trigger_at.is_none() || args.offset_seconds.is_some()))
                || (args.trigger_type != "absolute" && (args.trigger_at.is_some() || args.offset_seconds.is_none_or(|value| value < 0)))
            {
                return Err(invalid("Invalid alarm trigger or busy policy".into()));
            }
            let stored_busy_policy = match args.busy_policy.as_str() {
                "deliver_anyway" => "deliver",
                "skip" => "skip",
                "defer_until_free" => "defer",
                _ => return Err(invalid("Invalid busy policy".into())),
            };
            if let Some(trigger_at) = args.trigger_at.as_deref() {
                chrono::DateTime::parse_from_rfc3339(trigger_at)
                    .map_err(|_| invalid("trigger_at must be RFC3339".into()))?;
            }
            if args.recipients.is_empty() || args.recipients.iter().any(|recipient|
                recipient.recipient_key.trim().is_empty()
                    || recipient.recipient_key.len() > 256
                    || !recipient.recipient_snapshot.is_object()
                    || !valid_fallback_snapshot(&recipient.recipient_snapshot)
                    || recipient.recipient_snapshot.to_string().len() > 16 * 1024
            ) {
                return Err(invalid("At least one recipient with a JSON object snapshot (maximum 16 KiB) is required".into()));
            }
            let mut recipient_keys = HashSet::new();
            if args.recipients.iter().any(|recipient| !recipient_keys.insert(recipient.recipient_key.as_str())) {
                return Err(invalid("Recipient keys must be unique within an alarm".into()));
            }
            let mut connection = store.connection().map_err(store_error)?;
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| store_error(error.into()))?;
            let source_exists: bool = if let Some(task_id) = args.task_id {
                tx.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE task_id=?1 AND outcome IS NULL AND archived_at IS NULL)", [task_id], |row| row.get(0))
            } else if let Some(event_id) = args.event_id.as_deref() {
                tx.query_row("SELECT EXISTS(SELECT 1 FROM calendar_events WHERE event_id=?1 AND status='active')", [event_id], |row| row.get(0))
            } else {
                tx.query_row("SELECT EXISTS(SELECT 1 FROM occurrences WHERE occurrence_id=?1 AND status NOT IN ('cancelled','skipped','completed'))", [args.occurrence_id.as_deref().unwrap()], |row| row.get(0))
            }.map_err(|error| store_error(error.into()))?;
            if !source_exists {
                return Err(invalid("Alarm source entity does not exist or is inactive".into()));
            }
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM alarms WHERE alarm_id=?1)",
                [&args.alarm_id], |row| row.get(0)
            ).map_err(|error| store_error(error.into()))?;
            let creating = request.operation == "alarm.create";
            if creating && exists {
                return Err(ApiError { hint: None, code: "alarm_already_exists", message: "Alarm already exists".into(), retryable: false, details: json!({}) });
            }
            if !creating && !exists {
                return Err(ApiError { hint: None, code: "alarm_not_found", message: "Alarm not found".into(), retryable: false, details: json!({}) });
            }
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            if creating {
                tx.execute(
                    "INSERT INTO alarms(alarm_id,task_id,event_id,occurrence_id,trigger_type,trigger_at,offset_seconds,enabled,busy_policy,created_at,updated_at)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10)",
                    rusqlite::params![args.alarm_id,args.task_id,args.event_id,args.occurrence_id,args.trigger_type,args.trigger_at,args.offset_seconds,args.enabled as i64,stored_busy_policy,now],
                ).map_err(|error| store_error(error.into()))?;
            } else {
                tx.execute(
                    "UPDATE alarms SET task_id=?1,event_id=?2,occurrence_id=?3,trigger_type=?4,trigger_at=?5,offset_seconds=?6,enabled=?7,busy_policy=?8,updated_at=?9 WHERE alarm_id=?10",
                    rusqlite::params![args.task_id,args.event_id,args.occurrence_id,args.trigger_type,args.trigger_at,args.offset_seconds,args.enabled as i64,stored_busy_policy,now,args.alarm_id],
                ).map_err(|error| store_error(error.into()))?;
                // Existing deliveries retain their persisted recipient snapshot.
                tx.execute("DELETE FROM alarm_recipients WHERE alarm_id=?1", [&args.alarm_id])
                    .map_err(|error| store_error(error.into()))?;
            }
            if !args.enabled {
                tx.execute(
                    "UPDATE deliveries
                     SET status='cancelled', failure_reason='alarm_disabled', updated_at=?1
                     WHERE alarm_id=?2 AND status='pending' AND delivery_kind='reminder'",
                    rusqlite::params![now, args.alarm_id],
                ).map_err(|error| store_error(error.into()))?;
            }
            for recipient in &args.recipients {
                tx.execute(
                    "INSERT INTO alarm_recipients(alarm_id,recipient_key,recipient_snapshot_json,created_at)
                     VALUES (?1,?2,?3,?4)",
                    rusqlite::params![args.alarm_id,recipient.recipient_key,recipient.recipient_snapshot.to_string(),now],
                ).map_err(|error| store_error(error.into()))?;
            }
            let recipients: Vec<Value> = args.recipients.iter()
                .map(|recipient| json!({"recipient_key":recipient.recipient_key,"recipient_snapshot":recipient.recipient_snapshot}))
                .collect();
            let response = json!({
                "alarm_id":args.alarm_id,
                "task_id":args.task_id,
                "event_id":args.event_id,
                "occurrence_id":args.occurrence_id,
                "trigger_type":args.trigger_type,
                "trigger_at":args.trigger_at,
                "offset_seconds":args.offset_seconds,
                "enabled":args.enabled,
                "busy_policy":args.busy_policy,
                "recipients":recipients
            });
            persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
            tx.commit().map_err(|error| store_error(error.into()))?;
            Ok(response)
        }
        "alarm.get" | "alarm.list" => {
            let args: AlarmQueryArgs = parse_args(request.args).map_err(invalid)?;
            if request.operation == "alarm.get" && args.alarm_id.is_none() {
                return Err(invalid("alarm.get requires alarm_id".into()));
            }
            let connection = store.connection().map_err(store_error)?;
            let mut statement = connection.prepare(
                "SELECT alarm_id,task_id,event_id,occurrence_id,trigger_type,trigger_at,offset_seconds,enabled,busy_policy
                 FROM alarms WHERE (?1 IS NULL OR alarm_id=?1)
                   AND (?2 IS NULL OR task_id=?2)
                   AND (?3 IS NULL OR event_id=?3)
                   AND (?4 IS NULL OR occurrence_id=?4)
                 ORDER BY created_at,alarm_id"
            ).map_err(|error| store_error(error.into()))?;
            let rows = statement.query_map(
                rusqlite::params![args.alarm_id,args.task_id,args.event_id,args.occurrence_id],
                |row| Ok((
                    row.get::<_,String>(0)?,row.get::<_,Option<i64>>(1)?,row.get::<_,Option<String>>(2)?,
                    row.get::<_,Option<String>>(3)?,row.get::<_,String>(4)?,row.get::<_,Option<String>>(5)?,
                    row.get::<_,Option<i64>>(6)?,row.get::<_,bool>(7)?,row.get::<_,String>(8)?
                ))
            ).map_err(|error| store_error(error.into()))?;
            let mut alarms = Vec::new();
            for row in rows {
                let row = row.map_err(|error| store_error(error.into()))?;
                let recipients: Vec<Value> = {
                    let mut recipient_statement = connection.prepare(
                        "SELECT recipient_key,recipient_snapshot_json FROM alarm_recipients WHERE alarm_id=?1 ORDER BY recipient_key"
                    ).map_err(|error| store_error(error.into()))?;
                    let recipient_rows = recipient_statement.query_map([&row.0], |recipient| {
                        Ok((recipient.get::<_,String>(0)?,recipient.get::<_,String>(1)?))
                    }).map_err(|error| store_error(error.into()))?;
                    recipient_rows.map(|recipient| {
                        let (key,snapshot) = recipient.map_err(|error| store_error(error.into()))?;
                        let snapshot: Value = serde_json::from_str(&snapshot).map_err(|error| invalid(format!("Stored recipient snapshot is invalid JSON: {error}")))?;
                        Ok(json!({"recipient_key":key,"recipient_snapshot":snapshot}))
                    }).collect::<Result<Vec<_>,ApiError>>()?
                };
                alarms.push(json!({
                    "alarm_id":row.0,"task_id":row.1,"event_id":row.2,"occurrence_id":row.3,
                    "trigger_type":row.4,"trigger_at":row.5,"offset_seconds":row.6,
                    "enabled":row.7,"busy_policy":public_busy_policy(&row.8),"recipients":recipients
                }));
            }
            if request.operation == "alarm.get" && alarms.is_empty() {
                return Err(ApiError { hint: None, code: "alarm_not_found", message: "Alarm not found".into(), retryable: false, details: json!({}) });
            }
            if request.operation == "alarm.get" { Ok(alarms.remove(0)) } else { Ok(json!({"alarms":alarms})) }
        }
        "delivery.history.list" => {
            let args: DeliveryHistoryArgs = parse_args(request.args).map_err(invalid)?;
            if args.delivery_id.trim().is_empty() || args.delivery_id.len() > 128 {
                return Err(invalid("delivery_id must contain 1 to 128 characters".into()));
            }
            let limit = args.limit.unwrap_or(100).clamp(1, 500);
            if let Some(value) = args.before_started_at.as_deref() {
                chrono::DateTime::parse_from_rfc3339(value)
                    .map_err(|_| invalid("before_started_at must be RFC3339".into()))?;
            }
            let connection = store.connection().map_err(store_error)?;
            let exists: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM deliveries WHERE delivery_id=?1)",
                [&args.delivery_id],
                |row| row.get(0),
            ).map_err(|error| store_error(error.into()))?;
            if !exists {
                return Err(ApiError { hint: None, code: "delivery_not_found", message: "Delivery not found".into(), retryable: false, details: json!({}) });
            }
            let mut statement = connection.prepare(
                "SELECT cycle_id,attempt_number,started_at,completed_at,outcome,error_code
                 FROM delivery_attempts
                 WHERE delivery_id=?1 AND (?2 IS NULL OR julianday(started_at)<julianday(?2))
                 ORDER BY julianday(started_at) DESC,attempt_number DESC LIMIT ?3"
            ).map_err(|error| store_error(error.into()))?;
            let rows = statement.query_map(
                rusqlite::params![args.delivery_id,args.before_started_at,i64::try_from(limit).unwrap_or(500)],
                |row| Ok(json!({
                    "cycle_id":row.get::<_,String>(0)?,
                    "attempt_number":row.get::<_,i64>(1)?,
                    "started_at":row.get::<_,String>(2)?,
                    "completed_at":row.get::<_,Option<String>>(3)?,
                    "outcome":row.get::<_,String>(4)?,
                    "error_code":row.get::<_,Option<String>>(5)?
                }))
            ).map_err(|error| store_error(error.into()))?;
            let attempts = rows.collect::<Result<Vec<_>,_>>().map_err(|error| store_error(error.into()))?;
            let delivery = connection.query_row(
                "SELECT status,delivery_kind,scheduled_at,next_attempt_at,attempt_count,
                        error_classification,failure_reason,parent_delivery_id,skipped_at
                 FROM deliveries WHERE delivery_id=?1",
                [&args.delivery_id],
                |row| Ok(json!({
                    "status":row.get::<_,String>(0)?,
                    "delivery_kind":row.get::<_,String>(1)?,
                    "scheduled_at":row.get::<_,String>(2)?,
                    "next_attempt_at":row.get::<_,Option<String>>(3)?,
                    "attempt_count":row.get::<_,i64>(4)?,
                    "error_classification":row.get::<_,Option<String>>(5)?,
                    "failure_reason":row.get::<_,Option<String>>(6)?,
                    "parent_delivery_id":row.get::<_,Option<String>>(7)?,
                    "skipped_at":row.get::<_,Option<String>>(8)?
                }))
            ).map_err(|error| store_error(error.into()))?;
            let delivery = if delivery["skipped_at"].is_string() {
                let mut value = delivery;
                // Historical busy-skip rows were persisted as 'cancelled';
                // they are displayed as the single lifecycle term 'skipped'
                // while the stored value stays unchanged.
                if value["status"] == json!("cancelled") {
                    value["original_status"] = json!("cancelled");
                    value["status"] = json!("skipped");
                }
                value
            } else { delivery };
            Ok(json!({"delivery_id":args.delivery_id,"delivery":delivery,"attempts":attempts}))
        }
        "delivery.retry" => {
            let args: DeliveryRetryArgs = parse_args(request.args).map_err(invalid)?;
            if args.delivery_id.trim().is_empty() || args.delivery_id.len() > 128 {
                return Err(invalid("delivery_id must contain 1 to 128 characters".into()));
            }
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            let mut connection = store.connection().map_err(store_error)?;
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| store_error(error.into()))?;
            let current: Option<(String,String)> = tx.query_row(
                "SELECT status,cycle_id FROM deliveries WHERE delivery_id=?1",
                [&args.delivery_id],
                |row| Ok((row.get(0)?,row.get(1)?))
            ).optional().map_err(|error| store_error(error.into()))?;
            let Some((status,old_cycle)) = current else {
                return Err(ApiError { hint: None, code: "delivery_not_found", message: "Delivery not found".into(), retryable: false, details: json!({}) });
            };
            if !matches!(status.as_str(), "failed" | "dead_letter") {
                return Err(ApiError { hint: None, code: "delivery_not_retryable", message: "Only failed or dead-letter deliveries can be retried".into(), retryable: false, details: json!({"status":status}) });
            }
            let digest = hex::encode(Sha256::digest(format!("{}|{}|{}",args.delivery_id,old_cycle,now).as_bytes()));
            let new_cycle = format!("manual-{}", &digest[..32]);
            let changed = tx.execute(
                "UPDATE deliveries
                 SET status='pending',cycle_id=?1,attempt_count=0,
                     next_attempt_at=?2,completed_at=NULL,error_classification=NULL,
                     failure_reason=NULL,claim_token=NULL,claim_expires_at=NULL,updated_at=?2
                 WHERE delivery_id=?3 AND status IN ('failed','dead_letter')",
                rusqlite::params![new_cycle,now,args.delivery_id]
            ).map_err(|error| store_error(error.into()))?;
            if changed != 1 {
                return Err(ApiError { hint: None, code: "delivery_not_retryable", message: "Delivery state changed before retry".into(), retryable: true, details: json!({}) });
            }
            tx.execute(
                "UPDATE deliveries SET status='cancelled',failure_reason='parent_manual_retry',updated_at=?1
                 WHERE parent_delivery_id=?2 AND delivery_kind='fallback_notice' AND status='pending'",
                rusqlite::params![now,args.delivery_id]
            ).map_err(|error| store_error(error.into()))?;
            let response = json!({"delivery_id":args.delivery_id,"status":"pending","cycle_id":new_cycle,"previous_cycle_id":old_cycle,"next_attempt_at":now});
            persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
            tx.commit().map_err(|error| store_error(error.into()))?;
            Ok(response)
        }
        "delivery.acknowledge" | "delivery.complete" => {
            let args: DeliveryActionArgs = parse_args(request.args).map_err(invalid)?;
            if args.delivery_id.trim().is_empty() || args.delivery_id.len() > 128 {
                return Err(invalid("delivery_id must contain 1 to 128 characters".into()));
            }
            let reason = validate_delivery_action_reason(args.reason)?;
            let acknowledging = request.operation == "delivery.acknowledge";
            // Acknowledgement marks that the recipient saw the reminder; it
            // never completes anything. Completion is only allowed for a
            // delivered reminder and is recorded on the delivery alone: no
            // task or event state is inferred from it.
            let (stamp_column, allowed, message) = if acknowledging {
                (
                    "acknowledged_at",
                    &["pending", "sending", "delivered"][..],
                    "Only pending, sending or delivered deliveries can be acknowledged",
                )
            } else {
                (
                    "completed_at",
                    &["delivered"][..],
                    "Only delivered deliveries can be completed",
                )
            };
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            let mut connection = store.connection().map_err(store_error)?;
            let tx = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| store_error(error.into()))?;
            let current: Option<(String, Option<String>)> = tx
                .query_row(
                    &format!("SELECT status,{stamp_column} FROM deliveries WHERE delivery_id=?1"),
                    [&args.delivery_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|error| store_error(error.into()))?;
            let Some((status, existing)) = current else {
                return Err(ApiError {
                    hint: None,
                    code: "delivery_not_found",
                    message: "Delivery not found".into(),
                    retryable: false,
                    details: json!({}),
                });
            };
            if existing.is_some() {
                // Repeat of an effective action: no state change, no new audit row.
                let response =
                    json!({"delivery_id":args.delivery_id,"status":status,stamp_column:existing,"changed":false});
                persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
                tx.commit().map_err(|error| store_error(error.into()))?;
                return Ok(response);
            }
            if !allowed.contains(&status.as_str()) {
                return Err(ApiError {
                    hint: None,
                    code: "delivery_not_actionable",
                    message: message.into(),
                    retryable: false,
                    details: json!({"status":status}),
                });
            }
            let changed = tx
                .execute(
                    &format!(
                        "UPDATE deliveries SET {stamp_column}=?1,updated_at=?1
                         WHERE delivery_id=?2 AND {stamp_column} IS NULL"
                    ),
                    rusqlite::params![now, args.delivery_id],
                )
                .map_err(|error| store_error(error.into()))?;
            if changed != 1 {
                return Err(ApiError {
                    hint: None,
                    code: "delivery_not_actionable",
                    message: "Delivery state changed before the action".into(),
                    retryable: true,
                    details: json!({}),
                });
            }
            record_delivery_action(
                &tx,
                &args.delivery_id,
                if acknowledging { "acknowledge" } else { "complete" },
                actor.actor_id().as_str(),
                reason.as_deref(),
                None,
                &now,
            )?;
            let response =
                json!({"delivery_id":args.delivery_id,"status":status,stamp_column:now,"changed":true});
            persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
            tx.commit().map_err(|error| store_error(error.into()))?;
            Ok(response)
        }
        "delivery.skip" => {
            let args: DeliveryActionArgs = parse_args(request.args).map_err(invalid)?;
            if args.delivery_id.trim().is_empty() || args.delivery_id.len() > 128 {
                return Err(invalid("delivery_id must contain 1 to 128 characters".into()));
            }
            let reason = validate_delivery_action_reason(args.reason)?;
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            let mut connection = store.connection().map_err(store_error)?;
            let tx = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| store_error(error.into()))?;
            let current: Option<(String, Option<String>)> = tx
                .query_row(
                    "SELECT status,skipped_at FROM deliveries WHERE delivery_id=?1",
                    [&args.delivery_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|error| store_error(error.into()))?;
            let Some((status, existing)) = current else {
                return Err(ApiError {
                    hint: None,
                    code: "delivery_not_found",
                    message: "Delivery not found".into(),
                    retryable: false,
                    details: json!({}),
                });
            };
            if status == "skipped" {
                // Repeat of an effective action: no state change, no new audit row.
                let response =
                    json!({"delivery_id":args.delivery_id,"status":"skipped","skipped_at":existing,"changed":false});
                persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
                tx.commit().map_err(|error| store_error(error.into()))?;
                return Ok(response);
            }
            if !matches!(status.as_str(), "pending" | "sending") {
                return Err(ApiError {
                    hint: None,
                    code: "delivery_not_actionable",
                    message: "Only pending or sending deliveries can be skipped".into(),
                    retryable: false,
                    details: json!({"status":status}),
                });
            }
            let skip_reason = reason.as_deref().unwrap_or("user_skip").to_string();
            let changed = tx
                .execute(
                    "UPDATE deliveries
                     SET status='skipped',skipped_at=?1,updated_at=?1,failure_reason=?2
                     WHERE delivery_id=?3 AND status IN ('pending','sending')",
                    rusqlite::params![now, skip_reason, args.delivery_id],
                )
                .map_err(|error| store_error(error.into()))?;
            if changed != 1 {
                return Err(ApiError {
                    hint: None,
                    code: "delivery_not_actionable",
                    message: "Delivery state changed before the action".into(),
                    retryable: true,
                    details: json!({}),
                });
            }
            record_delivery_action(
                &tx,
                &args.delivery_id,
                "skip",
                actor.actor_id().as_str(),
                reason.as_deref(),
                None,
                &now,
            )?;
            let response = json!({"delivery_id":args.delivery_id,"status":"skipped","skipped_at":now,"changed":true});
            persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
            tx.commit().map_err(|error| store_error(error.into()))?;
            Ok(response)
        }
        "delivery.snooze" => {
            let args: DeliverySnoozeArgs = parse_args(request.args).map_err(invalid)?;
            if args.delivery_id.trim().is_empty() || args.delivery_id.len() > 128 {
                return Err(invalid("delivery_id must contain 1 to 128 characters".into()));
            }
            let reason = validate_delivery_action_reason(args.reason)?;
            let snooze_until = chrono::DateTime::parse_from_rfc3339(args.snooze_until.trim())
                .map_err(|_| invalid("snooze_until must be RFC3339".into()))?
                .with_timezone(&Utc);
            if snooze_until <= Utc::now() {
                return Err(invalid("snooze_until must be in the future".into()));
            }
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            let snooze_at = snooze_until.to_rfc3339_opts(SecondsFormat::Micros, true);
            let mut connection = store.connection().map_err(store_error)?;
            let tx = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| store_error(error.into()))?;
            let current: Option<(String, String, String, Option<String>, String, String)> = tx
                .query_row(
                    "SELECT status,delivery_kind,alarm_id,occurrence_id,recipient_key,recipient_snapshot_json
                     FROM deliveries WHERE delivery_id=?1",
                    [&args.delivery_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    },
                )
                .optional()
                .map_err(|error| store_error(error.into()))?;
            let Some((status, kind, alarm_id, occurrence_id, recipient_key, snapshot)) = current
            else {
                return Err(ApiError {
                    hint: None,
                    code: "delivery_not_found",
                    message: "Delivery not found".into(),
                    retryable: false,
                    details: json!({}),
                });
            };
            // Snooze applies to a not-yet-delivered reminder occurrence; it
            // never touches the recurrence rule, the alarm trigger or the
            // occurrence set.
            if kind != "reminder" || !matches!(status.as_str(), "pending" | "sending") {
                return Err(ApiError {
                    hint: None,
                    code: "delivery_not_actionable",
                    message: "Only pending or sending reminders can be snoozed".into(),
                    retryable: false,
                    details: json!({"status":status}),
                });
            }
            let existing_child: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM deliveries
                     WHERE alarm_id=?1 AND recipient_key=?2 AND delivery_kind='snooze'
                       AND (?3 IS NULL OR occurrence_id=?3)",
                    rusqlite::params![alarm_id, recipient_key, occurrence_id],
                    |row| row.get(0),
                )
                .map_err(|error| store_error(error.into()))?;
            if existing_child > 0 {
                return Err(ApiError {
                    hint: None,
                    code: "delivery_not_actionable",
                    message: "This reminder already has a pending snooze delivery".into(),
                    retryable: false,
                    details: json!({}),
                });
            }
            let digest = hex::encode(Sha256::digest(format!("{}|{}", args.delivery_id, snooze_at).as_bytes()));
            let child_id = format!("snooze-{}", &digest[..32]);
            tx.execute(
                "INSERT INTO deliveries(delivery_id,alarm_id,occurrence_id,recipient_key,recipient_snapshot_json,
                     idempotency_key,status,scheduled_at,next_attempt_at,cycle_id,attempt_count,created_at,updated_at,
                     delivery_kind,parent_delivery_id)
                 VALUES (?1,?2,?3,?4,?5,?6,'pending',?7,?7,?8,0,?9,?9,'snooze',?10)",
                rusqlite::params![
                    child_id,
                    alarm_id,
                    occurrence_id,
                    recipient_key,
                    snapshot,
                    format!("snooze-key-{digest}"),
                    snooze_at,
                    format!("snooze-cycle-{}", &digest[..32]),
                    now,
                    args.delivery_id
                ],
            )
            .map_err(|error| store_error(error.into()))?;
            record_delivery_action(
                &tx,
                &args.delivery_id,
                "snooze",
                actor.actor_id().as_str(),
                reason.as_deref(),
                Some(&json!({"snooze_delivery_id": child_id})),
                &now,
            )?;
            let response = json!({"delivery_id":args.delivery_id,"snooze_delivery_id":child_id,"status":"pending","scheduled_at":snooze_at});
            persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
            tx.commit().map_err(|error| store_error(error.into()))?;
            Ok(response)
        }
        "calendar.event.create" | "calendar.event.update" => {
            let args: EventWriteArgs = parse_args(request.args).map_err(invalid)?;
            if args.event_id.trim().is_empty() || args.event_id.len()>128 || args.title.trim().is_empty()
                || args.title.len()>512 || args.timezone_id.trim().is_empty() || args.timezone_id.len()>128
                || args.participants.iter().any(|p| p.participant_id.trim().is_empty() || p.participant_id.len()>128 || p.display_label.trim().is_empty() || p.display_label.len()>256)
            { return Err(invalid("Invalid event identity, title, timezone or participant".into())); }
            let timed=args.start_at.is_some() && args.end_at.is_some() && args.start_date.is_none() && args.end_date.is_none();
            let dated=args.start_date.is_some() && args.end_date.is_some() && args.start_at.is_none() && args.end_at.is_none();
            if !timed && !dated { return Err(invalid("Event must have either start_at/end_at or start_date/end_date".into())); }
            if timed {
                let start=chrono::DateTime::parse_from_rfc3339(args.start_at.as_deref().unwrap()).map_err(|_| invalid("start_at must be RFC3339".into()))?;
                let end=chrono::DateTime::parse_from_rfc3339(args.end_at.as_deref().unwrap()).map_err(|_| invalid("end_at must be RFC3339".into()))?;
                if start>=end { return Err(invalid("Event end must be after start".into())); }
            } else {
                let start=chrono::NaiveDate::parse_from_str(args.start_date.as_deref().unwrap(),"%Y-%m-%d").map_err(|_| invalid("start_date must be ISO date".into()))?;
                let end=chrono::NaiveDate::parse_from_str(args.end_date.as_deref().unwrap(),"%Y-%m-%d").map_err(|_| invalid("end_date must be ISO date".into()))?;
                if start>=end { return Err(invalid("Event end date must be after start date".into())); }
            }
            let mut connection=store.connection().map_err(store_error)?;
            let tx=connection.transaction().map_err(|e| store_error(e.into()))?;
            let proposed = schedule_queries::parse_proposed_interval(args.start_at.as_deref(), args.end_at.as_deref(), args.start_date.as_deref(), args.end_date.as_deref(), &args.timezone_id).map_err(|e| invalid(e.to_string()))?;
            let conflicts = schedule_queries::overlaps(&tx, &proposed, &Exclusion { task_id: None, event_id: Some(args.event_id.clone()), occurrence_id: None }).map_err(|e| invalid(e.to_string()))?;
            let before: Option<String>=tx.query_row("SELECT json_object('event_id',event_id,'title',title,'description',description,'start_at',start_at,'end_at',end_at,'start_date',start_date,'end_date',end_date,'timezone_id',timezone_id,'status',status) FROM calendar_events WHERE event_id=?1",[&args.event_id],|row|row.get(0)).optional().map_err(|e|store_error(e.into()))?;
            let operation=if request.operation=="calendar.event.create" {"created"} else {"updated"};
            if operation=="created" && before.is_some() { return Err(ApiError{ hint: None,code:"event_already_exists",message:"Calendar event already exists".into(),retryable:false,details:json!({})}); }
            if operation=="updated" && before.is_none() { return Err(ApiError{ hint: None,code:"event_not_found",message:"Calendar event not found".into(),retryable:false,details:json!({})}); }
            tx.execute("INSERT INTO calendar_events(event_id,title,description,start_at,end_at,start_date,end_date,timezone_id,status,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'active',?9,?9) ON CONFLICT(event_id) DO UPDATE SET title=excluded.title,description=excluded.description,start_at=excluded.start_at,end_at=excluded.end_at,start_date=excluded.start_date,end_date=excluded.end_date,timezone_id=excluded.timezone_id,updated_at=excluded.updated_at",
                rusqlite::params![args.event_id,args.title,args.description,args.start_at,args.end_at,args.start_date,args.end_date,args.timezone_id,chrono::Utc::now().to_rfc3339()])
                .map_err(|e|store_error(e.into()))?;
            if operation=="updated" { tx.execute("DELETE FROM calendar_event_participants WHERE event_id=?1",[&args.event_id]).map_err(|e|store_error(e.into()))?; }
            for (position,p) in args.participants.iter().enumerate() {
                tx.execute("INSERT INTO calendar_event_participants(participant_id,event_id,display_label,routing_key,position,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?6)",
                    rusqlite::params![p.participant_id,args.event_id,p.display_label,p.routing_key,position as i64,chrono::Utc::now().to_rfc3339()])
                    .map_err(|e|store_error(e.into()))?;
            }
            let after=json!({"event_id":args.event_id,"title":args.title,"description":args.description,"start_at":args.start_at,"end_at":args.end_at,"start_date":args.start_date,"end_date":args.end_date,"timezone_id":args.timezone_id,"participants":args.participants.iter().map(|p|json!({"participant_id":p.participant_id,"display_label":p.display_label,"routing_key":p.routing_key})).collect::<Vec<_>>()});
            tx.execute("INSERT INTO calendar_event_history(event_id,actor_id,operation,occurred_at,before_json,after_json) VALUES (?1,?2,?3,?4,?5,?6)",
                rusqlite::params![args.event_id,actor.actor_id().as_str(),operation,chrono::Utc::now().to_rfc3339(),before,after.to_string()])
                .map_err(|e|store_error(e.into()))?;
            let response = json!({"event":after,"warning":if conflicts.is_empty(){Value::Null}else{json!("schedule_overlap")},"conflicts":conflicts.iter().map(|item|item.to_value()).collect::<Vec<_>>()});
            persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
            tx.commit().map_err(|e|store_error(e.into()))?;
            Ok(response)
        }
        "calendar.event.get" | "calendar.event.cancel" => {
            let args: EventIdArgs=parse_args(request.args).map_err(invalid)?;
            let mut connection=store.connection().map_err(store_error)?;
            let tx=connection.transaction().map_err(|e|store_error(e.into()))?;
            let event: Option<String>=tx.query_row("SELECT json_object('event_id',event_id,'title',title,'description',description,'start_at',start_at,'end_at',end_at,'start_date',start_date,'end_date',end_date,'timezone_id',timezone_id,'status',status,'created_at',created_at,'updated_at',updated_at) FROM calendar_events WHERE event_id=?1",[&args.event_id],|row|row.get(0)).optional().map_err(|e|store_error(e.into()))?;
            let Some(event)=event else { return Err(ApiError{ hint: None,code:"event_not_found",message:"Calendar event not found".into(),retryable:false,details:json!({})}); };
            if request.operation=="calendar.event.cancel" {
                tx.execute("UPDATE calendar_events SET status='cancelled',updated_at=?1 WHERE event_id=?2",rusqlite::params![chrono::Utc::now().to_rfc3339(),args.event_id]).map_err(|e|store_error(e.into()))?;
                let after: String=tx.query_row("SELECT json_object('event_id',event_id,'status',status) FROM calendar_events WHERE event_id=?1",[&args.event_id],|row|row.get(0)).map_err(|e|store_error(e.into()))?;
                tx.execute("INSERT INTO calendar_event_history(event_id,actor_id,operation,occurred_at,before_json,after_json) VALUES (?1,?2,'cancelled',?3,?4,?5)",rusqlite::params![args.event_id,actor.actor_id().as_str(),chrono::Utc::now().to_rfc3339(),event,after]).map_err(|e|store_error(e.into()))?;
                let response = json!({"event":serde_json::from_str::<Value>(&after).unwrap_or(Value::Null)});
                persist_api_response_in_transaction(&tx, idempotency_context.as_ref(), &response)?;
                tx.commit().map_err(|e|store_error(e.into()))?;
                Ok(response)
            } else {
                let participants: Vec<Value> = {
                    let mut stmt=tx.prepare("SELECT participant_id,display_label,routing_key,position FROM calendar_event_participants WHERE event_id=?1 ORDER BY position").map_err(|e|store_error(e.into()))?;
                    let rows = stmt
                        .query_map([&args.event_id], |row| {
                            Ok(json!({
                                "participant_id": row.get::<_, String>(0)?,
                                "display_label": row.get::<_, String>(1)?,
                                "routing_key": row.get::<_, Option<String>>(2)?,
                                "position": row.get::<_, i64>(3)?
                            }))
                        })
                        .map_err(|e| store_error(e.into()))?;
                    rows.collect::<Result<Vec<_>, _>>()
                        .map_err(|e| store_error(e.into()))?
                };
                tx.commit().map_err(|e|store_error(e.into()))?;
                Ok(json!({"event":serde_json::from_str::<Value>(&event).unwrap_or(Value::Null),"participants":participants}))
            }
        }
        "calendar.event.list" => {
            let args: EventListArgs=parse_args(request.args).map_err(invalid)?;
            if args.limit==Some(0) { return Err(invalid("limit must be positive".into())); }
            let connection=store.connection().map_err(store_error)?;
            let sql=if args.include_cancelled {"SELECT event_id,title,description,start_at,end_at,start_date,end_date,timezone_id,status,created_at,updated_at FROM calendar_events ORDER BY COALESCE(start_at,start_date),event_id"} else {"SELECT event_id,title,description,start_at,end_at,start_date,end_date,timezone_id,status,created_at,updated_at FROM calendar_events WHERE status='active' ORDER BY COALESCE(start_at,start_date),event_id"};
            let mut stmt=connection.prepare(sql).map_err(|e|store_error(e.into()))?;
            let rows=stmt.query_map([],|row|Ok(json!({"event_id":row.get::<_,String>(0)?,"title":row.get::<_,String>(1)?,"description":row.get::<_,String>(2)?,"start_at":row.get::<_,Option<String>>(3)?,"end_at":row.get::<_,Option<String>>(4)?,"start_date":row.get::<_,Option<String>>(5)?,"end_date":row.get::<_,Option<String>>(6)?,"timezone_id":row.get::<_,String>(7)?,"status":row.get::<_,String>(8)?,"created_at":row.get::<_,String>(9)?,"updated_at":row.get::<_,String>(10)?}))).map_err(|e|store_error(e.into()))?;
            let mut events=rows.collect::<Result<Vec<_>,_>>().map_err(|e|store_error(e.into()))?;
            if let Some(limit)=args.limit { events.truncate(limit); }
            Ok(json!({"events":events}))
        }
        "recurrence.series.create" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                series_id: String,
                #[serde(default)] task_id: Option<i64>,
                #[serde(default)] event_id: Option<String>,
                recurrence_rule: String,
                timezone_id: String,
                dtstart: String,
                #[serde(default)] all_day: bool,
                #[serde(default)] duration_seconds: Option<i64>,
                #[serde(default)] duration_days: Option<u32>,
                range_start: String,
                range_end: String,
                #[serde(default = "default_monthly_policy")] monthly_missing_day_policy: String,
                #[serde(default = "default_leap_policy")] leap_day_policy: String,
                #[serde(default = "default_max_occurrences")] max_results: usize,
            }
            fn default_monthly_policy() -> String { "skip".into() }
            fn default_leap_policy() -> String { "february_28".into() }
            fn default_max_occurrences() -> usize { 500 }
            let args: Args = parse_args(request.args).map_err(invalid)?;
            if args.series_id.trim().is_empty() || args.series_id.len() > 128
                || args.task_id.is_some() == args.event_id.is_some()
                || args.max_results == 0 || args.max_results > 5000
                || (args.all_day && (args.duration_days.is_none_or(|days| days == 0) || args.duration_seconds.is_some()))
                || (!args.all_day && (args.duration_seconds.is_none_or(|seconds| seconds <= 0) || args.duration_days.is_some())) {
                return Err(invalid("series_id, exactly one task_id/event_id, positive duration and max_results 1..5000 are required".into()));
            }
            let rule = RecurrenceRule::parse(&args.recurrence_rule).map_err(|error| invalid(error.to_string()))?;
            let monthly_policy = match args.monthly_missing_day_policy.as_str() {
                "ask" => MonthlyMissingDayPolicy::Ask, "last_day" => MonthlyMissingDayPolicy::LastDay,
                "skip" => MonthlyMissingDayPolicy::Skip,
                _ => return Err(invalid("monthly_missing_day_policy must be ask, last_day or skip".into())),
            };
            let leap_policy = match args.leap_day_policy.as_str() {
                "ask" => LeapDayPolicy::Ask, "skip" => LeapDayPolicy::Skip,
                "february_28" => LeapDayPolicy::February28, "march_1" => LeapDayPolicy::March1,
                _ => return Err(invalid("leap_day_policy must be ask, skip, february_28 or march_1".into())),
            };
            if args.all_day {
                let dtstart = chrono::NaiveDate::parse_from_str(&args.dtstart, "%Y-%m-%d")
                    .map_err(|error| invalid(format!("all-day dtstart must be YYYY-MM-DD: {error}")))?;
                let range_start = chrono::NaiveDate::parse_from_str(&args.range_start, "%Y-%m-%d")
                    .map_err(|error| invalid(format!("all-day range_start must be YYYY-MM-DD: {error}")))?;
                let range_end = chrono::NaiveDate::parse_from_str(&args.range_end, "%Y-%m-%d")
                    .map_err(|error| invalid(format!("all-day range_end must be YYYY-MM-DD: {error}")))?;
                let exdates = HashSet::new();
                let inclusive_range_end = range_end.pred_opt()
                    .ok_or_else(|| invalid("all-day range_end is out of range".into()))?;
                let holidays = match unpack_holiday_expansion(load_recurrence_holidays(
                    root, &rule, dtstart, range_start, inclusive_range_end
                )?) {
                    Ok(value) => value,
                    Err(response) => return Ok(response),
                };
                let (expanded, holiday_dataset_version) = recurrence::expand_all_day(
                    &rule, dtstart, args.duration_days.expect("validated duration_days"),
                    recurrence::ExpansionOptions {
                        range_start, range_end, exdates: &exdates,
                        monthly_missing_day_policy: monthly_policy, leap_day_policy: leap_policy,
                        holidays: holidays.as_ref(), max_results: args.max_results,
                    },
                ).map_err(|error| invalid(error.to_string()))?;
                let until_at = match &rule.until {
                    Some(UntilBoundary::Date(date)) => Some(date.to_string()),
                    Some(UntilBoundary::Instant(_)) => return Err(invalid("all-day recurrence UNTIL must be a local date".into())),
                    None => None,
                };
                let occurrence_count = rule.count.map(i64::from);
                let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
                let mut connection = store.connection().map_err(store_error)?;
                let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|e| store_error(StoreError::from(e)))?;
                if let Some(task_id) = args.task_id {
                    let exists: bool = transaction.query_row(
                        "SELECT EXISTS(SELECT 1 FROM tasks WHERE task_id = ?1 AND archived_at IS NULL)",
                        [task_id], |row| row.get(0)
                    ).map_err(|e| store_error(StoreError::from(e)))?;
                    if !exists { return Err(invalid(format!("task #{task_id} does not exist or is archived"))); }
                }
                if let Some(event_id) = args.event_id.as_deref() {
                    let exists: bool = transaction.query_row(
                        "SELECT EXISTS(SELECT 1 FROM calendar_events WHERE event_id = ?1 AND status = 'active')",
                        [event_id], |row| row.get(0)
                    ).map_err(|e| store_error(StoreError::from(e)))?;
                    if !exists { return Err(invalid(format!("active calendar event {event_id} was not found"))); }
                }
                transaction.execute(
                    "INSERT INTO recurrence_series(series_id, task_id, event_id, recurrence_rule, timezone_id, dtstart, occurrence_count, until_at, created_at, updated_at, all_day, duration_seconds, duration_days, monthly_missing_day_policy, leap_day_policy) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, 1, NULL, ?10, ?11, ?12)",
                    rusqlite::params![args.series_id, args.task_id, args.event_id, args.recurrence_rule,
                        args.timezone_id, args.dtstart, occurrence_count, until_at, now,
                        args.duration_days, args.monthly_missing_day_policy, args.leap_day_policy],
                ).map_err(|e| invalid(format!("cannot create all-day recurrence series: {e}")))?;
                let mut inserted = Vec::new();
                for occurrence in expanded {
                    let occurrence_id = recurrence::stable_occurrence_id(&args.series_id, &occurrence.recurrence_id)
                        .map_err(|e| invalid(e.to_string()))?;
                    let start_date = occurrence.start_date.format("%Y-%m-%d").to_string();
                    let end_date = occurrence.end_date.format("%Y-%m-%d").to_string();
                    transaction.execute(
                        "INSERT INTO occurrences(occurrence_id, series_id, recurrence_id, task_id, event_id, start_date, end_date, status, created_at, updated_at, holiday_dataset_version) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', ?8, ?8, ?9)",
                        rusqlite::params![occurrence_id, args.series_id, occurrence.recurrence_id,
                            args.task_id, args.event_id, start_date, end_date, now, holiday_dataset_version],
                    ).map_err(|e| invalid(format!("cannot materialize all-day occurrence: {e}")))?;
                    let after = json!({"occurrence_id": occurrence_id, "series_id": args.series_id,
                        "recurrence_id": occurrence.recurrence_id, "start_date": start_date, "end_date": end_date});
                    transaction.execute(
                        "INSERT INTO occurrence_history(occurrence_id, actor_id, operation, occurred_at, before_json, after_json) VALUES (?1, ?2, 'created', ?3, NULL, ?4)",
                        rusqlite::params![occurrence_id, actor.actor_id().as_str(), now, after.to_string()],
                    ).map_err(|e| store_error(StoreError::from(e)))?;
                    inserted.push(json!({"occurrence_id": occurrence_id, "recurrence_id": occurrence.recurrence_id,
                        "start_date": start_date, "end_date": end_date}));
                }
                let response = json!({"series_id": args.series_id, "all_day": true,
                    "materialized_count": inserted.len(), "occurrences": inserted,
                    "holiday_dataset_version": holiday_dataset_version});
                persist_api_response_in_transaction(&transaction, idempotency_context.as_ref(), &response)?;
                transaction.commit().map_err(|e| store_error(StoreError::from(e)))?;
                return Ok(response);
            }
            let duration_seconds = args.duration_seconds.expect("validated timed duration");
            let dtstart = NaiveDateTime::parse_from_str(&args.dtstart, "%Y-%m-%dT%H:%M:%S%.f")
                .or_else(|_| NaiveDateTime::parse_from_str(&args.dtstart, "%Y-%m-%dT%H:%M:%S"))
                .map_err(|error| invalid(format!("dtstart must be a local ISO date-time: {error}")))?;
            let range_start = DateTime::parse_from_rfc3339(&args.range_start).map_err(|e| invalid(format!("range_start must be RFC3339: {e}")))?.with_timezone(&Utc);
            let range_end = DateTime::parse_from_rfc3339(&args.range_end).map_err(|e| invalid(format!("range_end must be RFC3339: {e}")))?.with_timezone(&Utc);
            let exdates = HashSet::new();
            let timezone = crate::timezone::parse_timezone(&args.timezone_id)
                .map_err(|error| invalid(format!("invalid recurrence timezone: {error}")))?;
            let holidays = match unpack_holiday_expansion(load_recurrence_holidays(
                root, &rule, dtstart.date(), range_start.with_timezone(&timezone).date_naive(),
                range_end.with_timezone(&timezone).date_naive()
            )?) {
                Ok(value) => value,
                Err(response) => return Ok(response),
            };
            let expanded = recurrence::expand_timed(&rule, dtstart, &args.timezone_id, TimedExpansionOptions {
                range_start, range_end, exdates: &exdates, monthly_missing_day_policy: monthly_policy,
                leap_day_policy: leap_policy, holidays: holidays.as_ref(), max_results: args.max_results,
            }).map_err(|error| invalid(error.to_string()))?;
            let until_at = match &rule.until {
                Some(UntilBoundary::Date(date)) => Some(date.to_string()),
                Some(UntilBoundary::Instant(value)) => Some(value.to_rfc3339()),
                None => None,
            };
            let occurrence_count = rule.count.map(i64::from);
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            let mut connection = store.connection().map_err(store_error)?;
            let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| store_error(StoreError::from(e)))?;
            if let Some(task_id) = args.task_id {
                let exists: bool = transaction.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE task_id = ?1 AND archived_at IS NULL)", [task_id], |row| row.get(0)).map_err(|e| store_error(StoreError::from(e)))?;
                if !exists { return Err(invalid(format!("task #{task_id} does not exist or is archived"))); }
            }
            if let Some(event_id) = args.event_id.as_deref() {
                let exists: bool = transaction.query_row("SELECT EXISTS(SELECT 1 FROM calendar_events WHERE event_id = ?1 AND status = 'active')", [event_id], |row| row.get(0)).map_err(|e| store_error(StoreError::from(e)))?;
                if !exists { return Err(invalid(format!("active calendar event {event_id} was not found"))); }
            }
            transaction.execute(
                "INSERT INTO recurrence_series(series_id, task_id, event_id, recurrence_rule, timezone_id, dtstart, occurrence_count, until_at, created_at, updated_at, all_day, duration_seconds, monthly_missing_day_policy, leap_day_policy) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, 0, ?10, ?11, ?12)",
                rusqlite::params![args.series_id, args.task_id, args.event_id, args.recurrence_rule, args.timezone_id, args.dtstart, occurrence_count, until_at, now, duration_seconds, args.monthly_missing_day_policy, args.leap_day_policy],
            ).map_err(|e| invalid(format!("cannot create recurrence series: {e}")))?;
            let mut inserted = Vec::new();
            for occurrence in expanded.occurrences {
                let occurrence_id = recurrence::stable_occurrence_id(&args.series_id, &occurrence.recurrence_id).map_err(|e| invalid(e.to_string()))?;
                let end_at = occurrence.start_at + chrono::Duration::seconds(duration_seconds);
                let start_text = occurrence.start_at.to_rfc3339_opts(SecondsFormat::Micros, true);
                let end_text = end_at.to_rfc3339_opts(SecondsFormat::Micros, true);
                transaction.execute(
                    "INSERT INTO occurrences(occurrence_id, series_id, recurrence_id, task_id, event_id, start_at, end_at, due_at, status, created_at, updated_at, holiday_dataset_version) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 'pending', ?8, ?8, ?9)",
                    rusqlite::params![occurrence_id, args.series_id, occurrence.recurrence_id, args.task_id, args.event_id, start_text, end_text, now, expanded.holiday_dataset_version],
                ).map_err(|e| invalid(format!("cannot materialize occurrence: {e}")))?;
                let after = json!({"occurrence_id": occurrence_id, "series_id": args.series_id, "recurrence_id": occurrence.recurrence_id, "start_at": start_text, "end_at": end_text, "resolution": occurrence.resolution});
                transaction.execute(
                    "INSERT INTO occurrence_history(occurrence_id, actor_id, operation, occurred_at, before_json, after_json) VALUES (?1, ?2, 'created', ?3, NULL, ?4)",
                    rusqlite::params![occurrence_id, actor.actor_id().as_str(), now, after.to_string()],
                ).map_err(|e| store_error(StoreError::from(e)))?;
                inserted.push(json!({"occurrence_id": occurrence_id, "recurrence_id": occurrence.recurrence_id, "start_at": start_text, "end_at": end_text, "resolution": occurrence.resolution}));
            }
            let response = json!({"series_id": args.series_id, "materialized_count": inserted.len(), "occurrences": inserted, "holiday_dataset_version": expanded.holiday_dataset_version});
            persist_api_response_in_transaction(&transaction, idempotency_context.as_ref(), &response)?;
            transaction.commit().map_err(|e| store_error(StoreError::from(e)))?;
            Ok(response)
        }
        "recurrence.series.edit.preview" => {
            let args: RecurrenceSeriesEditArgs = parse_args(request.args).map_err(invalid)?;
            let mut connection = store.connection().map_err(store_error)?;
            let transaction = connection.transaction_with_behavior(TransactionBehavior::Deferred)
                .map_err(|error| store_error(StoreError::from(error)))?;
            let preview = recurrence_series_edit_preview(&transaction, root, &args)?;
            transaction.commit().map_err(|error| store_error(StoreError::from(error)))?;
            Ok(preview)
        }
        "recurrence.series.edit.commit" => {
            let args: RecurrenceSeriesEditArgs = parse_args(request.args).map_err(invalid)?;
            let mut connection = store.connection().map_err(store_error)?;
            let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| store_error(StoreError::from(error)))?;
            let supplied_preview_id = args.preview_id.as_deref().unwrap_or_default();
            if !supplied_preview_id.is_empty() {
                let prior: Option<(String, String)> = transaction.query_row(
                    "SELECT requested_json, json_extract(details_json, '$.response') FROM operation_history
                     WHERE operation = 'recurrence.series.edit.commit'
                       AND json_extract(details_json, '$.preview_id') = ?1
                     ORDER BY event_id DESC LIMIT 1",
                    [supplied_preview_id], |row| Ok((row.get(0)?, row.get(1)?))
                ).optional().map_err(|error| store_error(StoreError::from(error)))?;
                if let Some((prior_request, response)) = prior {
                    let current_request = serde_json::to_string(&args)
                        .map_err(|error| invalid(format!("cannot serialize recurrence edit request: {error}")))?;
                    if prior_request != current_request {
                        return Err(ApiError { hint: None,
                            code: "recurrence.preview_stale",
                            message: "The preview ID was already committed with different canonical inputs.".into(),
                            retryable: false,
                            details: json!({"mutation_applied": false}),
                        });
                    }
                    let replay: Value = serde_json::from_str(&response)
                        .map_err(|error| invalid(format!("stored recurrence edit response is invalid: {error}")))?;
                    persist_api_response_in_transaction(
                        &transaction,
                        idempotency_context.as_ref(),
                        &replay,
                    )?;
                    transaction
                        .commit()
                        .map_err(|error| store_error(StoreError::from(error)))?;
                    return Ok(replay);
                }
            }
            let preview = recurrence_series_edit_preview(&transaction, root, &args)?;
            if preview["status"] == "needs_input" {
                return Ok(preview);
            }
            let preview_id = preview["preview_id"].as_str().unwrap_or_default();
            if preview_id.is_empty() {
                return Err(invalid("series edit preview did not produce a preview_id".into()));
            }
            if supplied_preview_id != preview_id {
                return Err(ApiError { hint: None,
                    code: "recurrence.preview_stale",
                    message: "The recurrence preview ID does not match the current series state and proposal.".into(),
                    retryable: false,
                    details: json!({"mutation_applied": false, "expected_preview_id": preview_id}),
                });
            }
            let response = apply_recurrence_series_edit(
                &transaction, &args, &preview, actor.actor_id().as_str()
            )?;
            persist_api_response_in_transaction(&transaction, idempotency_context.as_ref(), &response)?;
            transaction.commit().map_err(|error| store_error(StoreError::from(error)))?;
            Ok(response)
        }
        "recurrence.series.get" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args { series_id: String }
            let args: Args = parse_args(request.args).map_err(invalid)?;
            let connection = store.connection().map_err(store_error)?;
            let series_json: String = connection.query_row(
                "SELECT json_object('series_id', series_id, 'task_id', task_id, 'event_id', event_id, 'recurrence_rule', recurrence_rule, 'timezone_id', timezone_id, 'dtstart', dtstart, 'occurrence_count', occurrence_count, 'until_at', until_at, 'all_day', all_day, 'duration_seconds', duration_seconds, 'duration_days', duration_days, 'monthly_missing_day_policy', monthly_missing_day_policy, 'leap_day_policy', leap_day_policy, 'parent_series_id', parent_series_id, 'segment_start_recurrence_id', segment_start_recurrence_id, 'segment_boundary_recurrence_id', segment_boundary_recurrence_id, 'segment_active', segment_active, 'created_at', created_at, 'updated_at', updated_at) FROM recurrence_series WHERE series_id = ?1",
                [&args.series_id], |row| row.get(0)
            ).optional().map_err(|e| store_error(StoreError::from(e)))?.ok_or_else(|| invalid(format!("recurrence series {} was not found", args.series_id)))?;
            let occurrences_json: String = connection.query_row(
                "SELECT COALESCE(json_group_array(json_object('occurrence_id', occurrence_id, 'recurrence_id', recurrence_id, 'start_at', start_at, 'end_at', end_at, 'due_at', due_at, 'start_date', start_date, 'end_date', end_date, 'status', status)), json('[]')) FROM occurrences WHERE series_id = ?1 ORDER BY start_at, recurrence_id",
                [&args.series_id], |row| row.get(0)
            ).map_err(|e| store_error(StoreError::from(e)))?;
            let segments_json: String = connection.query_row(
                "SELECT COALESCE(json_group_array(json_object(
                    'series_id', series_id, 'recurrence_rule', recurrence_rule, 'timezone_id', timezone_id,
                    'dtstart', dtstart, 'segment_start_recurrence_id', segment_start_recurrence_id,
                    'segment_boundary_recurrence_id', segment_boundary_recurrence_id,
                    'segment_active', segment_active, 'occurrence_count', occurrence_count, 'until_at', until_at
                )), json('[]')) FROM (
                    SELECT series_id, recurrence_rule, timezone_id, dtstart, segment_start_recurrence_id,
                           segment_boundary_recurrence_id, segment_active, occurrence_count, until_at
                    FROM recurrence_series WHERE parent_series_id=?1
                    ORDER BY segment_start_recurrence_id
                )",
                [&args.series_id], |row| row.get(0)
            ).map_err(|e| store_error(StoreError::from(e)))?;
            let series: Value = serde_json::from_str(&series_json).map_err(|e| invalid(format!("stored series JSON is invalid: {e}")))?;
            let occurrences: Value = serde_json::from_str(&occurrences_json).map_err(|e| invalid(format!("stored occurrence JSON is invalid: {e}")))?;
            let segments: Value = serde_json::from_str(&segments_json).map_err(|e| invalid(format!("stored series segments JSON is invalid: {e}")))?;
            Ok(json!({"series": series, "occurrences": occurrences, "segments": segments}))
        }
        "recurrence.series.expand" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                series_id: String,
                range_start: String,
                range_end: String,
                #[serde(default = "default_max_results")] max_results: usize,
            }
            fn default_max_results() -> usize { 500 }
            let args: Args = parse_args(request.args).map_err(invalid)?;
            if args.max_results == 0 || args.max_results > 5000 {
                return Err(invalid("max_results must be between 1 and 5000".into()));
            }
            {
                let mut connection = store.connection().map_err(store_error)?;
                let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|e| store_error(StoreError::from(e)))?;
                type AllDaySeriesRow = (
                    String,
                    String,
                    i64,
                    String,
                    String,
                    Option<i64>,
                    Option<String>,
                    i64,
                );
                let series: Option<AllDaySeriesRow> = transaction.query_row(
                    "SELECT recurrence_rule, dtstart, duration_days, monthly_missing_day_policy, leap_day_policy, task_id, event_id, segment_active FROM recurrence_series WHERE series_id=?1 AND all_day=1",
                    [&args.series_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?))
                ).optional().map_err(|e| store_error(StoreError::from(e)))?;
                if let Some(series) = series {
                    if series.7 == 0 {
                        return Ok(series_edit_needs_input(
                            "recurrence.segment_inactive",
                            "This recurrence segment was superseded by a whole-series edit; expand the root series instead.",
                            json!({
                "series_id": args.series_id,
                "range_start": args.range_start,
                "range_end": args.range_end,
                "max_results": args.max_results
                            }),
                        ));
                    }
                    let root_series_id: String = transaction.query_row(
                        "SELECT COALESCE(parent_series_id, series_id) FROM recurrence_series WHERE series_id=?1",
                        [&args.series_id], |row| row.get(0)
                    ).map_err(|error| store_error(StoreError::from(error)))?;
                    let range_start = chrono::NaiveDate::parse_from_str(&args.range_start, "%Y-%m-%d")
                        .map_err(|e| invalid(format!("all-day range_start must be YYYY-MM-DD: {e}")))?;
                    let range_end = chrono::NaiveDate::parse_from_str(&args.range_end, "%Y-%m-%d")
                        .map_err(|e| invalid(format!("all-day range_end must be YYYY-MM-DD: {e}")))?;
                    if range_start >= range_end {
                        return Err(invalid("range_start must be earlier than range_end".into()));
                    }
                    let rule = RecurrenceRule::parse(&series.0).map_err(|e| invalid(e.to_string()))?;
                    let dtstart = chrono::NaiveDate::parse_from_str(&series.1, "%Y-%m-%d")
                        .map_err(|e| invalid(format!("stored all-day DTSTART is invalid: {e}")))?;
                    let mut exdates = HashSet::new();
                    {
                        let mut statement = transaction.prepare(
                            "SELECT recurrence_id FROM recurrence_exdates
                             WHERE series_id IN (SELECT series_id FROM recurrence_series WHERE series_id=?1 OR series_id=?2 OR parent_series_id=?2)
                               AND NOT EXISTS (SELECT 1 FROM occurrence_overrides v JOIN occurrences o ON o.occurrence_id=v.occurrence_id
                                               WHERE o.series_id=recurrence_exdates.series_id AND o.recurrence_id=recurrence_exdates.recurrence_id)"
                        ).map_err(|e| store_error(StoreError::from(e)))?;
                        let rows = statement.query_map(rusqlite::params![args.series_id, root_series_id], |row| row.get::<_, String>(0))
                            .map_err(|e| store_error(StoreError::from(e)))?;
                        for row in rows {
                            let value = row.map_err(|e| store_error(StoreError::from(e)))?;
                            exdates.insert(chrono::NaiveDate::parse_from_str(&value, "%Y-%m-%d")
                                .map_err(|e| invalid(format!("stored all-day EXDATE is invalid: {e}")))?);
                        }
                    }
                    let monthly_policy = match series.3.as_str() {
                        "ask" => MonthlyMissingDayPolicy::Ask, "last_day" => MonthlyMissingDayPolicy::LastDay,
                        "skip" => MonthlyMissingDayPolicy::Skip, _ => return Err(invalid("stored monthly policy is invalid".into())),
                    };
                    let leap_policy = match series.4.as_str() {
                        "ask" => LeapDayPolicy::Ask, "skip" => LeapDayPolicy::Skip,
                        "february_28" => LeapDayPolicy::February28, "march_1" => LeapDayPolicy::March1,
                        _ => return Err(invalid("stored leap-day policy is invalid".into())),
                    };
                    let inclusive_range_end = range_end.pred_opt()
                        .ok_or_else(|| invalid("all-day range_end is out of range".into()))?;
                    let holidays = match unpack_holiday_expansion(load_recurrence_holidays(
                        root, &rule, dtstart, range_start, inclusive_range_end
                    )?) {
                        Ok(value) => value,
                        Err(response) => return Ok(response),
                    };
                    let (expanded, holiday_dataset_version) = recurrence::expand_all_day(
                        &rule, dtstart, u32::try_from(series.2).map_err(|_| invalid("stored all-day duration is invalid".into()))?,
                        recurrence::ExpansionOptions {
                            range_start, range_end, exdates: &exdates,
                            monthly_missing_day_policy: monthly_policy, leap_day_policy: leap_policy,
                            holidays: holidays.as_ref(), max_results: args.max_results,
                        },
                    ).map_err(|e| invalid(e.to_string()))?;
                    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
                    let mut inserted = Vec::new();
                    let mut preserved = 0usize;
                    for occurrence in expanded {
                        let occurrence_id = recurrence::stable_occurrence_id(&args.series_id, &occurrence.recurrence_id)
                            .map_err(|e| invalid(e.to_string()))?;
                        let start_date = occurrence.start_date.format("%Y-%m-%d").to_string();
                        let end_date = occurrence.end_date.format("%Y-%m-%d").to_string();
                        let already_materialized: bool = transaction.query_row(
                            "SELECT EXISTS(SELECT 1 FROM occurrences o JOIN recurrence_series s ON s.series_id=o.series_id
                             WHERE o.recurrence_id=?1 AND (s.series_id=?2 OR s.series_id=?3 OR s.parent_series_id=?3))",
                            rusqlite::params![occurrence.recurrence_id, args.series_id, root_series_id],
                            |row| row.get(0)
                        ).map_err(|e| store_error(StoreError::from(e)))?;
                        if already_materialized { preserved += 1; continue; }
                        let changed = transaction.execute(
                            "INSERT INTO occurrences(occurrence_id, series_id, recurrence_id, task_id, event_id, start_date, end_date, status, created_at, updated_at, holiday_dataset_version) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', ?8, ?8, ?9) ON CONFLICT(series_id, recurrence_id) DO NOTHING",
                            rusqlite::params![occurrence_id, args.series_id, occurrence.recurrence_id, series.5, series.6, start_date, end_date, now, holiday_dataset_version],
                        ).map_err(|e| invalid(format!("cannot materialize all-day occurrence: {e}")))?;
                        if changed == 0 { preserved += 1; continue; }
                        let after = json!({"occurrence_id": occurrence_id, "series_id": args.series_id,
                            "recurrence_id": occurrence.recurrence_id, "start_date": start_date, "end_date": end_date});
                        transaction.execute(
                            "INSERT INTO occurrence_history(occurrence_id, actor_id, operation, occurred_at, before_json, after_json) VALUES (?1, ?2, 'created', ?3, NULL, ?4)",
                            rusqlite::params![occurrence_id, actor.actor_id().as_str(), now, after.to_string()],
                        ).map_err(|e| store_error(StoreError::from(e)))?;
                        inserted.push(json!({"occurrence_id": occurrence_id, "recurrence_id": occurrence.recurrence_id,
                            "start_date": start_date, "end_date": end_date}));
                    }
                    let response = json!({"series_id": args.series_id, "all_day": true,
                        "materialized_count": inserted.len(), "preserved_count": preserved,
                        "occurrences": inserted, "holiday_dataset_version": holiday_dataset_version});
                    persist_api_response_in_transaction(&transaction, idempotency_context.as_ref(), &response)?;
                    transaction.commit().map_err(|e| store_error(StoreError::from(e)))?;
                    return Ok(response);
                }
            }
            let range_start = DateTime::parse_from_rfc3339(&args.range_start)
                .map_err(|e| invalid(format!("range_start must be RFC3339: {e}")))?.with_timezone(&Utc);
            let range_end = DateTime::parse_from_rfc3339(&args.range_end)
                .map_err(|e| invalid(format!("range_end must be RFC3339: {e}")))?.with_timezone(&Utc);
            if range_start >= range_end {
                return Err(invalid("range_start must be earlier than range_end".into()));
            }
            let mut connection = store.connection().map_err(store_error)?;
            let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| store_error(StoreError::from(e)))?;
            let series: (String,String,String,i64,String,String,Option<i64>,Option<String>,i64) = transaction.query_row(
                "SELECT recurrence_rule,timezone_id,dtstart,duration_seconds,monthly_missing_day_policy,leap_day_policy,task_id,event_id,segment_active FROM recurrence_series WHERE series_id=?1 AND all_day=0",
                [&args.series_id],
                |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?,row.get(7)?,row.get(8)?))
            ).optional().map_err(|e| store_error(StoreError::from(e)))?
                .ok_or_else(|| invalid(format!("timed recurrence series {} was not found",args.series_id)))?;
            if series.8 == 0 {
                return Ok(series_edit_needs_input(
                    "recurrence.segment_inactive",
                    "This recurrence segment was superseded by a whole-series edit; expand the root series instead.",
                            json!({
                "series_id": args.series_id,
                "range_start": args.range_start,
                "range_end": args.range_end,
                "max_results": args.max_results
                            }),
                        ));
            }
            let root_series_id: String = transaction.query_row(
                "SELECT COALESCE(parent_series_id, series_id) FROM recurrence_series WHERE series_id=?1",
                [&args.series_id], |row| row.get(0)
            ).map_err(|error| store_error(StoreError::from(error)))?;
            let rule = RecurrenceRule::parse(&series.0).map_err(|e| invalid(e.to_string()))?;
            let dtstart = NaiveDateTime::parse_from_str(&series.2,"%Y-%m-%dT%H:%M:%S%.f")
                .or_else(|_| NaiveDateTime::parse_from_str(&series.2,"%Y-%m-%dT%H:%M:%S"))
                .map_err(|e| invalid(format!("stored DTSTART is invalid: {e}")))?;
            let mut exdates = HashSet::new();
            {
                let mut statement = transaction.prepare(
                    "SELECT x.recurrence_id FROM recurrence_exdates x
                     WHERE x.series_id IN (SELECT series_id FROM recurrence_series WHERE series_id=?1 OR series_id=?2 OR parent_series_id=?2)
                       AND NOT EXISTS (SELECT 1 FROM occurrences o JOIN occurrence_overrides v ON v.occurrence_id=o.occurrence_id
                                       WHERE o.series_id=x.series_id AND o.recurrence_id=x.recurrence_id)"
                ).map_err(|e| store_error(StoreError::from(e)))?;
                let rows = statement.query_map(rusqlite::params![args.series_id, root_series_id],|row| row.get::<_,String>(0))
                    .map_err(|e| store_error(StoreError::from(e)))?;
                for row in rows { exdates.insert(row.map_err(|e| store_error(StoreError::from(e)))?); }
            }
            let monthly_policy = match series.4.as_str() {
                "ask" => MonthlyMissingDayPolicy::Ask,"last_day" => MonthlyMissingDayPolicy::LastDay,
                "skip" => MonthlyMissingDayPolicy::Skip,_ => return Err(invalid("stored monthly policy is invalid".into())),
            };
            let leap_policy = match series.5.as_str() {
                "ask" => LeapDayPolicy::Ask,"skip" => LeapDayPolicy::Skip,
                "february_28" => LeapDayPolicy::February28,"march_1" => LeapDayPolicy::March1,
                _ => return Err(invalid("stored leap-day policy is invalid".into())),
            };
            let timezone = crate::timezone::parse_timezone(&series.1)
                .map_err(|error| invalid(format!("invalid recurrence timezone: {error}")))?;
            let holidays = match unpack_holiday_expansion(load_recurrence_holidays(
                root, &rule, dtstart.date(), range_start.with_timezone(&timezone).date_naive(),
                range_end.with_timezone(&timezone).date_naive()
            )?) {
                Ok(value) => value,
                Err(response) => return Ok(response),
            };
            let expanded = recurrence::expand_timed(&rule,dtstart,&series.1,TimedExpansionOptions {
                range_start,range_end,exdates:&exdates,monthly_missing_day_policy:monthly_policy,
                leap_day_policy:leap_policy,holidays:holidays.as_ref(),max_results:args.max_results,
            }).map_err(|e| invalid(e.to_string()))?;
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros,true);
            let mut inserted = Vec::new();
            let mut preserved = 0usize;
            for occurrence in expanded.occurrences {
                let occurrence_id = recurrence::stable_occurrence_id(&args.series_id,&occurrence.recurrence_id)
                    .map_err(|e| invalid(e.to_string()))?;
                let end_at = occurrence.start_at + chrono::Duration::seconds(series.3);
                let start_text = occurrence.start_at.to_rfc3339_opts(SecondsFormat::Micros,true);
                let end_text = end_at.to_rfc3339_opts(SecondsFormat::Micros,true);
                let already_materialized: bool = transaction.query_row(
                    "SELECT EXISTS(SELECT 1 FROM occurrences o JOIN recurrence_series s ON s.series_id=o.series_id
                     WHERE o.recurrence_id=?1 AND (s.series_id=?2 OR s.series_id=?3 OR s.parent_series_id=?3))",
                    rusqlite::params![occurrence.recurrence_id, args.series_id, root_series_id],
                    |row| row.get(0)
                ).map_err(|e| store_error(StoreError::from(e)))?;
                if already_materialized { preserved += 1; continue; }
                let changed = transaction.execute(
                    "INSERT INTO occurrences(occurrence_id,series_id,recurrence_id,task_id,event_id,start_at,end_at,due_at,status,created_at,updated_at,holiday_dataset_version) VALUES (?1,?2,?3,?4,?5,?6,?7,NULL,'pending',?8,?8,NULL) ON CONFLICT(series_id,recurrence_id) DO NOTHING",
                    rusqlite::params![occurrence_id,args.series_id,occurrence.recurrence_id,series.6,series.7,start_text,end_text,now]
                ).map_err(|e| invalid(format!("cannot materialize occurrence: {e}")))?;
                if changed == 0 { preserved += 1; continue; }
                let after = json!({"occurrence_id":occurrence_id,"series_id":args.series_id,"recurrence_id":occurrence.recurrence_id,"start_at":start_text,"end_at":end_text,"resolution":occurrence.resolution});
                transaction.execute(
                    "INSERT INTO occurrence_history(occurrence_id,actor_id,operation,occurred_at,before_json,after_json) VALUES (?1,?2,'created',?3,NULL,?4)",
                    rusqlite::params![occurrence_id,actor.actor_id().as_str(),now,after.to_string()]
                ).map_err(|e| store_error(StoreError::from(e)))?;
                inserted.push(json!({"occurrence_id":occurrence_id,"recurrence_id":occurrence.recurrence_id,"start_at":start_text,"end_at":end_text}));
            }
            let response = json!({"series_id":args.series_id,"materialized_count":inserted.len(),"preserved_count":preserved,"occurrences":inserted,"holiday_dataset_version":expanded.holiday_dataset_version});
            persist_api_response_in_transaction(&transaction, idempotency_context.as_ref(), &response)?;
            transaction.commit().map_err(|e| store_error(StoreError::from(e)))?;
            Ok(response)
        }
        "recurrence.occurrence.exclude" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args { occurrence_id: String }
            let args: Args = parse_args(request.args).map_err(invalid)?;
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            let mut connection = store.connection().map_err(store_error)?;
            let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| store_error(StoreError::from(e)))?;
            let before: String = transaction.query_row(
                "SELECT json_object('occurrence_id', occurrence_id, 'series_id', series_id, 'recurrence_id', recurrence_id, 'status', status, 'start_at', start_at, 'end_at', end_at, 'start_date', start_date, 'end_date', end_date) FROM occurrences WHERE occurrence_id = ?1",
                [&args.occurrence_id], |row| row.get(0)
            ).optional().map_err(|e| store_error(StoreError::from(e)))?
                .ok_or_else(|| invalid(format!("occurrence {} was not found", args.occurrence_id)))?;
            let state: String = transaction.query_row(
                "SELECT status FROM occurrences WHERE occurrence_id = ?1",
                [&args.occurrence_id], |row| row.get(0)
            ).map_err(|e| store_error(StoreError::from(e)))?;
            if !matches!(state.as_str(), "pending" | "in_progress") {
                return Err(invalid(format!("occurrence in state {state} cannot be excluded")));
            }
            let (series_id, recurrence_id): (String, String) = transaction.query_row(
                "SELECT series_id, recurrence_id FROM occurrences WHERE occurrence_id = ?1",
                [&args.occurrence_id], |row| Ok((row.get(0)?, row.get(1)?))
            ).map_err(|e| store_error(StoreError::from(e)))?;
            transaction.execute(
                "INSERT INTO recurrence_exdates(series_id, recurrence_id, created_at) VALUES (?1, ?2, ?3) ON CONFLICT(series_id, recurrence_id) DO NOTHING",
                rusqlite::params![series_id, recurrence_id, now],
            ).map_err(|e| store_error(StoreError::from(e)))?;
            transaction.execute(
                "UPDATE occurrences SET status = 'cancelled', updated_at = ?2 WHERE occurrence_id = ?1",
                rusqlite::params![args.occurrence_id, now],
            ).map_err(|e| store_error(StoreError::from(e)))?;
            let after = json!({"occurrence_id":args.occurrence_id,"series_id":series_id,"recurrence_id":recurrence_id,"status":"cancelled","excluded":true});
            transaction.execute(
                "INSERT INTO occurrence_history(occurrence_id,actor_id,operation,occurred_at,before_json,after_json) VALUES (?1,?2,'excluded',?3,?4,?5)",
                rusqlite::params![args.occurrence_id,actor.actor_id().as_str(),now,before,after.to_string()],
            ).map_err(|e| store_error(StoreError::from(e)))?;
            persist_api_response_in_transaction(&transaction, idempotency_context.as_ref(), &after)?;
            transaction.commit().map_err(|e| store_error(StoreError::from(e)))?;
            Ok(after)
        }
        "recurrence.occurrence.override" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                occurrence_id: String,
                #[serde(default)] start_at: Option<String>,
                #[serde(default)] end_at: Option<String>,
                #[serde(default)] start_date: Option<String>,
                #[serde(default)] end_date: Option<String>,
                #[serde(default)] due_at: Option<String>,
                #[serde(default)] title: Option<String>,
                #[serde(default)] description: Option<String>,
            }
            let args: Args = parse_args(request.args).map_err(invalid)?;
            if args.start_at.is_some() != args.end_at.is_some()
                || args.start_date.is_some() != args.end_date.is_some()
                || (args.start_at.is_some() && args.start_date.is_some())
                || (args.start_at.is_none() && args.start_date.is_none() && args.due_at.is_none() && args.title.is_none() && args.description.is_none())
                || args.title.as_ref().is_some_and(|value| value.trim().is_empty() || value.len() > 512)
            {
                return Err(invalid("override requires at least one field; start_at and end_at must be supplied together".into()));
            }
            if let (Some(start), Some(end)) = (&args.start_date, &args.end_date) {
                let start = chrono::NaiveDate::parse_from_str(start, "%Y-%m-%d")
                    .map_err(|e| invalid(format!("start_date must be YYYY-MM-DD: {e}")))?;
                let end = chrono::NaiveDate::parse_from_str(end, "%Y-%m-%d")
                    .map_err(|e| invalid(format!("end_date must be YYYY-MM-DD: {e}")))?;
                if start >= end { return Err(invalid("override end_date must be later than start_date".into())); }
            }
            if let (Some(start), Some(end)) = (&args.start_at, &args.end_at) {
                let start = DateTime::parse_from_rfc3339(start).map_err(|e| invalid(format!("start_at must be RFC3339: {e}")))?;
                let end = DateTime::parse_from_rfc3339(end).map_err(|e| invalid(format!("end_at must be RFC3339: {e}")))?;
                if start >= end { return Err(invalid("override start_at must be earlier than end_at".into())); }
            }
            if let Some(due_at) = &args.due_at {
                DateTime::parse_from_rfc3339(due_at).map_err(|e| invalid(format!("due_at must be RFC3339: {e}")))?;
            }
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            let mut connection = store.connection().map_err(store_error)?;
            let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| store_error(StoreError::from(e)))?;
            let before: String = transaction.query_row(
                "SELECT json_object('occurrence_id',o.occurrence_id,'series_id',o.series_id,'recurrence_id',o.recurrence_id,'status',o.status,'start_at',o.start_at,'end_at',o.end_at,'start_date',o.start_date,'end_date',o.end_date,'override',json_object('start_at',oo.start_at,'end_at',oo.end_at,'start_date',oo.start_date,'end_date',oo.end_date,'due_at',oo.due_at,'title',oo.title,'description',oo.description)) FROM occurrences o LEFT JOIN occurrence_overrides oo ON oo.occurrence_id=o.occurrence_id WHERE o.occurrence_id=?1",
                [&args.occurrence_id], |row| row.get(0)
            ).optional().map_err(|e| store_error(StoreError::from(e)))?
                .ok_or_else(|| invalid(format!("occurrence {} was not found", args.occurrence_id)))?;
            let state: String = transaction.query_row("SELECT status FROM occurrences WHERE occurrence_id=?1", [&args.occurrence_id], |row| row.get(0))
                .map_err(|e| store_error(StoreError::from(e)))?;
            if matches!(state.as_str(), "completed" | "skipped" | "in_progress") {
                return Err(invalid(format!("occurrence in state {state} cannot be overridden")));
            }
            transaction.execute(
                "INSERT INTO occurrence_overrides(occurrence_id,start_at,end_at,start_date,end_date,due_at,title,description,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(occurrence_id) DO UPDATE SET start_at=COALESCE(excluded.start_at,occurrence_overrides.start_at),end_at=COALESCE(excluded.end_at,occurrence_overrides.end_at),start_date=COALESCE(excluded.start_date,occurrence_overrides.start_date),end_date=COALESCE(excluded.end_date,occurrence_overrides.end_date),due_at=COALESCE(excluded.due_at,occurrence_overrides.due_at),title=COALESCE(excluded.title,occurrence_overrides.title),description=COALESCE(excluded.description,occurrence_overrides.description),updated_at=excluded.updated_at",
                rusqlite::params![args.occurrence_id,args.start_at,args.end_at,args.start_date,args.end_date,args.due_at,args.title,args.description,now],
            ).map_err(|e| invalid(format!("cannot save occurrence override: {e}")))?;
            transaction.execute(
                "UPDATE occurrences SET status='pending',updated_at=?2 WHERE occurrence_id=?1 AND status='cancelled' AND EXISTS (SELECT 1 FROM recurrence_exdates x WHERE x.series_id=occurrences.series_id AND x.recurrence_id=occurrences.recurrence_id)",
                rusqlite::params![args.occurrence_id,now],
            ).map_err(|e| store_error(StoreError::from(e)))?;
            let after: String = transaction.query_row(
                "SELECT json_object('occurrence_id',o.occurrence_id,'series_id',o.series_id,'recurrence_id',o.recurrence_id,'status',o.status,'start_at',COALESCE(oo.start_at,o.start_at),'end_at',COALESCE(oo.end_at,o.end_at),'due_at',COALESCE(oo.due_at,o.due_at),'start_date',COALESCE(oo.start_date,o.start_date),'end_date',COALESCE(oo.end_date,o.end_date),'title',oo.title,'description',oo.description,'excluded',CASE WHEN EXISTS(SELECT 1 FROM recurrence_exdates x WHERE x.series_id=o.series_id AND x.recurrence_id=o.recurrence_id) THEN json('true') ELSE json('false') END) FROM occurrences o LEFT JOIN occurrence_overrides oo ON oo.occurrence_id=o.occurrence_id WHERE o.occurrence_id=?1",
                [&args.occurrence_id], |row| row.get(0)
            ).map_err(|e| store_error(StoreError::from(e)))?;
            transaction.execute(
                "INSERT INTO occurrence_history(occurrence_id,actor_id,operation,occurred_at,before_json,after_json) VALUES (?1,?2,'overridden',?3,?4,?5)",
                rusqlite::params![args.occurrence_id,actor.actor_id().as_str(),now,before,after],
            ).map_err(|e| store_error(StoreError::from(e)))?;
            let response: Value = serde_json::from_str(&after).map_err(|e| invalid(format!("stored override JSON is invalid: {e}")))?;
            persist_api_response_in_transaction(&transaction, idempotency_context.as_ref(), &response)?;
            transaction.commit().map_err(|e| store_error(StoreError::from(e)))?;
            Ok(response)
        }
        "recurrence.occurrence.status.set" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                occurrence_id: String,
                status: String,
            }
            let args: Args = parse_args(request.args).map_err(invalid)?;
            if !matches!(args.status.as_str(), "in_progress" | "completed" | "skipped" | "cancelled") {
                return Err(invalid("status must be in_progress, completed, skipped or cancelled".into()));
            }
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            let mut connection = store.connection().map_err(store_error)?;
            let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| store_error(StoreError::from(e)))?;
            let before: String = transaction.query_row(
                "SELECT json_object('occurrence_id',occurrence_id,'series_id',series_id,'recurrence_id',recurrence_id,'status',status,'start_at',start_at,'end_at',end_at,'start_date',start_date,'end_date',end_date) FROM occurrences WHERE occurrence_id=?1",
                [&args.occurrence_id], |row| row.get(0)
            ).optional().map_err(|e| store_error(StoreError::from(e)))?
                .ok_or_else(|| invalid(format!("occurrence {} was not found",args.occurrence_id)))?;
            let current: String = transaction.query_row(
                "SELECT status FROM occurrences WHERE occurrence_id=?1",
                [&args.occurrence_id], |row| row.get(0)
            ).map_err(|e| store_error(StoreError::from(e)))?;
            let allowed = match current.as_str() {
                "pending" => matches!(args.status.as_str(), "in_progress" | "completed" | "skipped" | "cancelled"),
                "in_progress" => matches!(args.status.as_str(), "completed" | "skipped" | "cancelled"),
                "skipped" => args.status == "in_progress",
                "completed" | "cancelled" => false,
                _ => false,
            };
            if !allowed {
                return Err(invalid(format!("occurrence status transition {current} -> {} is not allowed",args.status)));
            }
            if current == args.status {
                return Err(invalid(format!("occurrence is already {current}")));
            }
            transaction.execute(
                "UPDATE occurrences SET status=?2,updated_at=?3 WHERE occurrence_id=?1",
                rusqlite::params![args.occurrence_id,args.status,now],
            ).map_err(|e| store_error(StoreError::from(e)))?;
            let after = json!({"occurrence_id":args.occurrence_id,"status":args.status});
            transaction.execute(
                "INSERT INTO occurrence_history(occurrence_id,actor_id,operation,occurred_at,before_json,after_json) VALUES (?1,?2,'status_changed',?3,?4,?5)",
                rusqlite::params![args.occurrence_id,actor.actor_id().as_str(),now,before,after.to_string()],
            ).map_err(|e| store_error(StoreError::from(e)))?;
            persist_api_response_in_transaction(&transaction, idempotency_context.as_ref(), &after)?;
            transaction.commit().map_err(|e| store_error(StoreError::from(e)))?;
            Ok(after)
        }
        "schedule.agenda" | "schedule.busy" => {
            let args: ScheduleRangeArgs = parse_args(request.args).map_err(invalid)?;
            let range = schedule_queries::parse_range(&args.start_at, &args.end_at).map_err(|e| invalid(e.to_string()))?;
            let connection = store.connection().map_err(store_error)?;
            let items = if request.operation == "schedule.agenda" { schedule_queries::agenda(&connection, &range) } else { schedule_queries::busy(&connection, &range) }.map_err(|e| invalid(e.to_string()))?;
            Ok(json!({"items":items.iter().map(|item|item.to_value()).collect::<Vec<_>>()}))
        }
        "schedule.overlaps" => {
            let args: ScheduleOverlapArgs = parse_args(request.args).map_err(invalid)?;
            let proposed = schedule_queries::parse_proposed_interval(args.start_at.as_deref(), args.end_at.as_deref(), args.start_date.as_deref(), args.end_date.as_deref(), args.timezone_id.as_deref().unwrap_or("")).map_err(|e| invalid(e.to_string()))?;
            let connection = store.connection().map_err(store_error)?;
            let conflicts = schedule_queries::overlaps(&connection, &proposed, &Exclusion { task_id: args.task_id, event_id: args.event_id, occurrence_id: args.occurrence_id }).map_err(|e| invalid(e.to_string()))?;
            Ok(json!({"conflicts":conflicts.iter().map(|item|item.to_value()).collect::<Vec<_>>()}))
        }
        "task.create" => {
            let args: CreateArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let status = match args.status_id {
                Some(value) => StatusId::new(value).map_err(|error| invalid(error.to_string()))?,
                None => StatusId::new(
                    config
                        .first_enabled_status()
                        .ok_or_else(|| invalid("No enabled statuses".into()))?
                        .id
                        .clone(),
                )
                .map_err(|error| invalid(error.to_string()))?,
            };
            let task = repository
                .create(
                    NewTask {
                        title: args.title,
                        status_id: status,
                        outcome: None,
                        body: args.body,
                        labels: args.labels,
                        commit_refs: vec![],
                        cancel_reason: args.reason,
                    },
                    &actor,
                )
                .map_err(store_error)?;
            let event_id = repository
                .get_history(task.id)
                .map_err(store_error)?
                .last()
                .map(|event| event.event_id);
            Ok(
                json!({"task": task_value(&repository, &task)?, "version_no": 1, "event_id": event_id}),
            )
        }
        "task.list" => {
            let args: ListArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            // task.list and task.get report the lock state; every other
            // operation keeps the plain task shape.
            if args.limit == Some(0) {
                return Err(invalid("limit must be a positive integer".into()));
            }
            // Accepted in review Q5: filters select which groups appear; they
            // never trim a selected group. With no filters every group is
            // reported, including empty ones, so the unfiltered listing does
            // not hide a goal that has no members yet.
            let filters_applied = args.status_id.is_some()
                || args.outcome.is_some()
                || !args.labels.is_empty()
                || args.query.is_some()
                || args.archive_state.as_deref() == Some("archived");
            let mut tasks = match args.archive_state.as_deref().unwrap_or("active") {
                "active" => repository.list(),
                "archived" => repository.list_archived(),
                "all" => repository.list_all(),
                _ => {
                    return Err(invalid(
                        "archive_state must be active, archived, or all".into(),
                    ));
                }
            }
            .map_err(store_error)?;
            if let Some(status) = args.status_id {
                tasks.retain(|task| task.status_id.as_str() == status);
            }
            if let Some(outcome) = args.outcome {
                if !matches!(outcome.as_str(), "active" | "completed" | "cancelled") {
                    return Err(invalid(
                        "outcome must be active, completed, or cancelled".into(),
                    ));
                }
                tasks.retain(|task| match outcome.as_str() {
                    "active" => task.outcome.is_none(),
                    "completed" => task
                        .outcome
                        .is_some_and(|value| value == crate::domain::TaskOutcome::Completed),
                    "cancelled" => task
                        .outcome
                        .is_some_and(|value| value == crate::domain::TaskOutcome::Cancelled),
                    _ => unreachable!(),
                });
            }
            for label in args.labels {
                tasks.retain(|task| {
                    task.labels
                        .iter()
                        .any(|item| item.eq_ignore_ascii_case(&label))
                });
            }
            if let Some(query) = args.query {
                let query = query.to_lowercase();
                tasks.retain(|task| {
                    task.title.to_lowercase().contains(&query)
                        || task.body.to_lowercase().contains(&query)
                        || task
                            .labels
                            .iter()
                            .any(|label| label.to_lowercase().contains(&query))
                        || task.status_id.as_str() == query
                });
            }
            // Accepted in review Q5: the filter predicate selects which groups
            // appear (at least one member must match); a selected group keeps
            // its complete member list, and limit/reverse touch only `tasks`.
            let all_groups = open_group_repository(&store, &config)?
                .list()
                .map_err(store_error)?;
            let selected_groups: Vec<&Group> = if filters_applied {
                let selected_ids: std::collections::HashSet<i64> =
                    tasks.iter().map(|task| task.id.get()).collect();
                all_groups
                    .iter()
                    .filter(|group| {
                        group
                            .members
                            .iter()
                            .any(|member| selected_ids.contains(&member.task_id))
                    })
                    .collect()
            } else {
                all_groups.iter().collect()
            };
            tasks.sort_by_key(|task| task.id);
            if !args.reverse {
                tasks.reverse();
            }
            if let Some(limit) = args.limit {
                tasks.truncate(limit);
            }
            let task_values = tasks
                .iter()
                .map(|task| task_value_with_lock(&repository, task))
                .collect::<Result<Vec<_>, _>>()?;
            let mut data = json!({"tasks": task_values});
            if !selected_groups.is_empty() {
                let selected: Vec<Group> = selected_groups.into_iter().cloned().collect();
                data["groups"] = groups_json(&selected)?;
            }
            Ok(data)
        }
        "task.archive" => {
            let args: TaskIdArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let result = repository
                .archive(
                    id(args.task_id).map_err(|error| invalid(error.to_string()))?,
                    &actor,
                )
                .map_err(store_error)?;
            Ok(json!({"task": task_value(&repository, &result.task)?, "no_op": result.no_op}))
        }
        "task.restore" => {
            let args: TaskIdArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let result = repository
                .restore(
                    id(args.task_id).map_err(|error| invalid(error.to_string()))?,
                    &actor,
                )
                .map_err(store_error)?;
            Ok(json!({"task": task_value(&repository, &result.task)?, "no_op": result.no_op}))
        }
        "task.get" => {
            let args: TaskIdArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let task = repository
                .get(id(args.task_id).map_err(|error| invalid(error.to_string()))?)
                .map_err(store_error)?;
            let version_no = repository
                .list_versions(task.id)
                .map_err(store_error)?
                .last()
                .map(|version| version.version_no)
                .unwrap_or(0);
            let baseline = repository.get_baseline(task.id).map_err(store_error)?;
            let task = task_value_with_lock(&repository, &task)?;
            let temporal = {
                let connection = store.connection().map_err(store_error)?;
                connection.query_row(
                    "SELECT start_at,due_at,timezone_id,all_day,start_date,due_date,duration_seconds,time_blocking FROM tasks WHERE task_id=?1",
                    [args.task_id],
                    |row| Ok(json!({
                        "start_at":row.get::<_,Option<String>>(0)?,
                        "due_at":row.get::<_,Option<String>>(1)?,
                        "timezone_id":row.get::<_,Option<String>>(2)?,
                        "all_day":row.get::<_,i64>(3)? != 0,
                        "start_date":row.get::<_,Option<String>>(4)?,
                        "due_date":row.get::<_,Option<String>>(5)?,
                        "duration_seconds":row.get::<_,Option<i64>>(6)?,
                        "time_blocking":row.get::<_,i64>(7)? != 0
                    }))
                ).map_err(|e|store_error(e.into()))?
            };
            Ok(json!({"task": task, "temporal": temporal, "version_no": version_no, "baseline_version_no": baseline.map(|value| value.version_no)}))
        }
        "task.update" => {
            let args: UpdateArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            if args.patch.title.is_none() && args.patch.body.is_none() {
                return Err(invalid("patch must contain title and/or body".into()));
            }
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let mut task = repository.get(task_id).map_err(store_error)?;
            if let Some(title) = args.patch.title {
                task.title = title;
            }
            if let Some(body) = args.patch.body {
                task.body = body;
            }
            let updated = repository.update_with_api_response(
                &task,
                &actor,
                idempotency_context.as_ref(),
                |transaction, updated| {
                    repository
                        .task_value_in_transaction(transaction, updated)
                        .map(|task| json!({"task": task}))
                        .map_err(|error| error.to_string())
                },
            ).map_err(store_error)?;
            Ok(json!({"task": task_value(&repository, &updated)?}))
        }
        "task.status.set" => {
            let args: StatusArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let status =
                StatusId::new(args.status_id).map_err(|error| invalid(error.to_string()))?;
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let task = repository
                .set_status(task_id, status, args.reason.as_deref(), &actor)
                .map_err(|error| store_error_for_task(error, task_id.get()))?;
            Ok(json!({"task": task_value(&repository, &task)?}))
        }
        "task.complete" => {
            let args: TaskIdArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let task = repository
                .complete(task_id, &actor)
                .map_err(|error| store_error_for_task(error, task_id.get()))?;
            Ok(json!({"task": task_value(&repository, &task)?}))
        }
        "task.cancel" => {
            let args: CancelArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let task = repository
                .cancel(
                    task_id,
                    args.reason.as_deref().filter(|reason| !reason.is_empty()),
                    &actor,
                )
                .map_err(|error| store_error_for_task(error, task_id.get()))?;
            Ok(json!({"task": task_value(&repository, &task)?}))
        }
        "task.reopen" => {
            let args: ReopenArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let target = args
                .target_status_id
                .map(StatusId::new)
                .transpose()
                .map_err(|error| invalid(error.to_string()))?;
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let task = repository
                .reopen(task_id, target, args.reason.as_deref(), &actor)
                .map_err(|error| store_error_for_task(error, task_id.get()))?;
            Ok(json!({"task": task_value(&repository, &task)?}))
        }
        "task.dependency.add" => {
            let args: DependencyArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            repository
                .add_dependency(
                    task_id,
                    id(args.depends_on_task_id).map_err(|error| invalid(error.to_string()))?,
                    &actor,
                )
                .map_err(store_error)?;
            let task = repository.get(task_id).map_err(store_error)?;
            Ok(json!({"task": task_value(&repository, &task)?}))
        }
        "task.dependency.remove" => {
            let args: DependencyArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            repository
                .remove_dependency(
                    task_id,
                    id(args.depends_on_task_id).map_err(|error| invalid(error.to_string()))?,
                    &actor,
                )
                .map_err(store_error)?;
            let task = repository.get(task_id).map_err(store_error)?;
            Ok(json!({"task": task_value(&repository, &task)?}))
        }
        "task.dependency.list" => {
            let args: TaskIdArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            Ok(json!({
                "dependencies": repository.list_dependencies(task_id).map_err(store_error)?,
                "states": repository.list_dependency_states(task_id).map_err(store_error)?
            }))
        }
        "task.history.list" => {
            let args: HistoryArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            if args.limit == Some(0) {
                return Err(invalid("limit must be a positive integer".into()));
            }
            let mut events = repository
                .get_history(id(args.task_id).map_err(|error| invalid(error.to_string()))?)
                .map_err(store_error)?;
            events.reverse();
            if let Some(cursor) = args.before_event_id {
                events.retain(|event| event.event_id < cursor);
            }
            events.truncate(args.limit.unwrap_or(100));
            Ok(json!({"events": events}))
        }
        "task.version.list" => {
            let args: VersionListArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            if args.limit == Some(0) {
                return Err(invalid("limit must be a positive integer".into()));
            }
            let mut versions = repository
                .list_versions(id(args.task_id).map_err(|error| invalid(error.to_string()))?)
                .map_err(store_error)?;
            versions.reverse();
            if let Some(cursor) = args.before_version_no {
                versions.retain(|version| version.version_no < cursor);
            }
            versions.truncate(args.limit.unwrap_or(100));
            Ok(json!({"versions": versions}))
        }
        "task.version.get" => {
            let args: VersionArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            Ok(
                json!({"version": repository.get_version(id(args.task_id).map_err(|error| invalid(error.to_string()))?, args.version_no).map_err(store_error)?}),
            )
        }
        "task.version.compare" => {
            let args: CompareArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let comparison = repository
                .compare_versions(
                    id(args.task_id).map_err(|error| invalid(error.to_string()))?,
                    args.from_version_no,
                    args.to_version_no,
                )
                .map_err(store_error)?;
            serde_json::to_value(comparison).map_err(|error| ApiError {
                code: "internal_error",
                message: format!("Cannot serialize version comparison: {error}"),
                retryable: false,
                details: json!({}),
                hint: None,
            })
        }
        "task.version.approve" => {
            let args: VersionArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            Ok(
                json!({"baseline": repository.approve_baseline(id(args.task_id).map_err(|error| invalid(error.to_string()))?, args.version_no, &actor).map_err(store_error)?}),
            )
        }
        "task.label.add" | "task.label.remove" => {
            let args: LabelArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            if args.label.trim().is_empty() {
                return Err(invalid("label must not be empty".into()));
            }
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let mut task = repository.get(task_id).map_err(store_error)?;
            let before = task.labels.clone();
            if request.operation == "task.label.add" {
                if !task
                    .labels
                    .iter()
                    .any(|label| label.eq_ignore_ascii_case(&args.label))
                {
                    task.labels.push(args.label);
                }
            } else {
                task.labels
                    .retain(|label| !label.eq_ignore_ascii_case(&args.label));
            }
            let changed = before != task.labels;
            let updated = repository.update_with_api_response(
                &task,
                &actor,
                idempotency_context.as_ref(),
                |transaction, updated| {
                    repository
                        .task_value_in_transaction(transaction, updated)
                        .map(|task| json!({"task": task, "no_op": !changed}))
                        .map_err(|error| error.to_string())
                },
            ).map_err(store_error)?;
            Ok(json!({"task": task_value(&repository, &updated)?, "no_op": !changed}))
        }
        "task.commit.add" => {
            let args: CommitArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            if args.revision.trim().is_empty() {
                return Err(invalid("revision must not be empty".into()));
            }
            let output = Command::new("git")
                .current_dir(root)
                .args(["rev-parse", "--verify", "--end-of-options"])
                .arg(format!("{}^{{commit}}", args.revision))
                .output()
                .map_err(|error| ApiError {
                    code: "io_error",
                    message: format!("Cannot run git: {error}"),
                    retryable: false,
                    details: json!({}),
                    hint: None,
                })?;
            if !output.status.success() {
                return Err(invalid(format!(
                    "Git revision '{}' does not resolve to a commit",
                    args.revision
                )));
            }
            let sha = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if !((sha.len() == 40 || sha.len() == 64)
                && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
            {
                return Err(invalid("Git returned an invalid commit object ID".into()));
            }
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let mut task = repository.get(task_id).map_err(store_error)?;
            let before = task.commit_refs.clone();
            if !task
                .commit_refs
                .iter()
                .any(|reference| reference.eq_ignore_ascii_case(&sha))
            {
                task.commit_refs.push(sha.clone());
            }
            let changed = before != task.commit_refs;
            let updated = repository.update_with_api_response(
                &task,
                &actor,
                idempotency_context.as_ref(),
                |transaction, updated| {
                    repository
                        .task_value_in_transaction(transaction, updated)
                        .map(|task| json!({"task": task, "commit_sha": sha, "no_op": !changed}))
                        .map_err(|error| error.to_string())
                },
            ).map_err(store_error)?;
            Ok(
                json!({"task": task_value(&repository, &updated)?, "commit_sha": sha, "no_op": !changed}),
            )
        }
        "task.external-ref.add" => {
            let args: ExternalReferenceAddArgs = parse_args(request.args).map_err(invalid)?;
            repository
                .external_reference_add(
                    id(args.task_id).map_err(invalid)?,
                    &args.namespace,
                    &args.value,
                    &args.relation,
                    &args.scope,
                    &actor,
                )
                .map_err(store_error)
        }
        "task.external-ref.list" => {
            let args: ExternalReferenceListArgs = parse_args(request.args).map_err(invalid)?;
            repository
                .external_reference_list(id(args.task_id).map_err(invalid)?, args.include_removed)
                .map_err(store_error)
        }
        "task.external-ref.remove" => {
            let args: ExternalReferenceRemoveArgs = parse_args(request.args).map_err(invalid)?;
            repository
                .external_reference_remove(
                    id(args.task_id).map_err(invalid)?,
                    &args.reference_id,
                    &actor,
                )
                .map_err(store_error)
        }
        "task.review.add" => {
            let args: ReviewAddArgs = parse_args(request.args).map_err(invalid)?;
            repository
                .review_add(
                    id(args.task_id).map_err(invalid)?,
                    &args.review_id,
                    args.version_no,
                    &args.reviewer,
                    &args.outcome,
                    &args.comments,
                    &actor,
                )
                .map_err(store_error)
        }
        "task.review.list" => {
            let args: ReviewListArgs = parse_args(request.args).map_err(invalid)?;
            repository
                .review_list(
                    id(args.task_id).map_err(invalid)?,
                    args.before_record_id,
                    args.limit,
                )
                .map_err(store_error)
        }
        "task.commit.finalize" => {
            let args: FinalCommitArgs = parse_args(request.args).map_err(invalid)?;
            if args.revision.trim().is_empty() {
                return Err(invalid("revision must not be empty".into()));
            }
            let output = Command::new("git")
                .current_dir(root)
                .args(["rev-parse", "--verify", "--end-of-options"])
                .arg(format!("{}^{{commit}}", args.revision))
                .output()
                .map_err(|e| ApiError {
                    code: "io_error",
                    message: format!("Cannot run git: {e}"),
                    retryable: false,
                    details: json!({}),
                    hint: None,
                })?;
            if !output.status.success() {
                return Err(invalid(format!(
                    "Git revision '{}' does not resolve to a commit",
                    args.revision
                )));
            }
            let sha = String::from_utf8_lossy(&output.stdout)
                .trim()
                .to_ascii_lowercase();
            repository
                .set_final_commit(id(args.task_id).map_err(invalid)?, &sha, &actor)
                .map_err(store_error)
        }
        "task.lock.acquire" => {
            let args: LockArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            if request.lock_token.is_some() {
                return Err(invalid(
                    "lock_token is not accepted by task.lock.acquire".into(),
                ));
            }
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let owner_id = new_owner_id(root);
            let grant = lock_service
                .acquire(task_id, &owner_id, &actor)
                .map_err(|error| {
                    // D6: a live-lock refusal names the recovery operation and the
                    // wait window (lease + recovery grace) from the config.
                    let live_lock = matches!(error, StoreError::TaskLocked);
                    let mut api_error = store_error(error);
                    if live_lock {
                        api_error.hint = Some(task_locked_refusal_hint(
                            HintSurface::Api,
                            Some(task_id.get()),
                            config.locking.lease_seconds,
                            config.locking.recovery_grace_seconds,
                        ));
                    }
                    api_error
                })?;
            Ok(lock_grant_json(&grant))
        }
        "task.lock.recover" => {
            let args: LockArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            if request.lock_token.is_some() {
                return Err(invalid(
                    "lock_token is not accepted by task.lock.recover".into(),
                ));
            }
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let owner_id = new_owner_id(root);
            let grant = lock_service
                .recover(task_id, &owner_id, &actor)
                .map_err(store_error)?;
            Ok(lock_grant_json(&grant))
        }
        "task.lock.heartbeat" | "task.lock.release" => {
            let args: LockOwnerArgs =
                parse_args(request.args).map_err(|error| invalid(error.to_string()))?;
            let token = credential.ok_or_else(|| {
                invalid("lock_token is required for heartbeat and release".into())
            })?;
            let task_id = id(args.task_id).map_err(|error| invalid(error.to_string()))?;
            let grant = lock_service
                .grant_from_token(task_id, token)
                .map_err(store_error)?;
            if grant.owner_id != args.owner_id
                || grant.fencing_generation != args.fencing_generation
            {
                return Err(store_error(StoreError::StaleLock));
            }
            if request.operation == "task.lock.heartbeat" {
                let renewed = lock_service
                    .heartbeat(&grant, &actor)
                    .map_err(store_error)?;
                Ok(json!({"heartbeat_at": renewed.heartbeat_at, "expires_at": renewed.expires_at}))
            } else {
                lock_service.release(&grant, &actor).map_err(store_error)?;
                Ok(json!({"released": true, "fencing_generation": grant.fencing_generation}))
            }
        }
        "store.snapshot" => {
            let args: SnapshotArgs = parse_args(request.args).map_err(invalid)?;
            if args.output_path.trim().is_empty() {
                return Err(invalid("output_path must not be empty".into()));
            }
            let report = match idempotency_context.as_ref() {
                Some(context) => store.snapshot_with_api_idempotency(
                    args.output_path,
                    args.overwrite,
                    context,
                ),
                None => store.snapshot(args.output_path, args.overwrite),
            }
            .map_err(store_error)?;
            Ok(
                json!({"snapshot_path": report.path, "size_bytes": report.size_bytes, "sha256": report.sha256}),
            )
        }
        "store.snapshot.verify" => {
            let args: SnapshotPathArgs = parse_args(request.args).map_err(invalid)?;
            if args.snapshot_path.trim().is_empty() {
                return Err(invalid("snapshot_path must not be empty".into()));
            }
            let report = store
                .verify_snapshot(args.snapshot_path)
                .map_err(store_error)?;
            if let Some(expected) = args.expected_sha256
                && (!expected.eq_ignore_ascii_case(&report.sha256)
                    || expected.len() != 64
                    || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()))
            {
                return Err(store_error(StoreError::InvalidTask(
                    "snapshot_checksum_mismatch".into(),
                )));
            }
            Ok(json!({
                "snapshot_path": report.path,
                "size_bytes": report.size_bytes,
                "sha256": report.sha256,
                "integrity": report.integrity
            }))
        }
        "store.snapshot.restore" => {
            let args: SnapshotPathArgs = parse_args(request.args).map_err(invalid)?;
            if args.snapshot_path.trim().is_empty() {
                return Err(invalid("snapshot_path must not be empty".into()));
            }
            let report = match idempotency_context.as_ref() {
                Some(context) => store.restore_snapshot_with_api_idempotency(
                    args.snapshot_path,
                    args.expected_sha256.as_deref(),
                    context,
                ),
                None => store.restore_snapshot(args.snapshot_path, args.expected_sha256.as_deref()),
            }
            .map_err(store_error)?;
            Ok(json!({
                "restored": report.restored,
                "safety_snapshot": {
                    "snapshot_path": report.safety_snapshot.path,
                    "size_bytes": report.safety_snapshot.size_bytes,
                    "sha256": report.safety_snapshot.sha256
                }
            }))
        }
        "group.create" => {
            let args: GroupCreateArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let group = groups
                .create(
                    &GroupInput {
                        id: args.group_id,
                        title: args.title,
                        goal: args.goal,
                        done_when: args.done_when,
                    },
                    &actor,
                )
                .map_err(store_error)?;
            Ok(json!({"group": group}))
        }
        "group.update" => {
            let args: GroupUpdateArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let group = groups
                .update(
                    &args.group_id,
                    &GroupUpdate {
                        title: args.title,
                        goal: args.goal,
                        done_when: args.done_when,
                        reason: args.reason,
                    },
                    &actor,
                )
                .map_err(|error| {
                    group_store_error(error, |error| match error {
                        StoreError::GroupReasonRequired => Some(
                            "Pass a non-empty \"reason\" field with the group.update request."
                                .to_owned(),
                        ),
                        _ => None,
                    })
                })?;
            Ok(json!({"group": group}))
        }
        "group.list" => {
            parse_args::<EmptyArgs>(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let listed = groups.list().map_err(store_error)?;
            Ok(json!({"groups": groups_json(&listed)?}))
        }
        "group.get" => {
            let args: GroupIdArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let group = groups.get(&args.group_id).map_err(store_error)?;
            Ok(json!({"group": group}))
        }
        "group.member.add" => {
            let args: GroupMemberArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let (group, no_op) = groups
                .member_add(
                    &args.group_id,
                    args.task_id,
                    args.position,
                    &args.reason,
                    &actor,
                )
                .map_err(|error| {
                    group_store_error(error, |error| match error {
                        StoreError::GroupReasonRequired => Some(
                            "Pass a non-empty \"reason\" field with the group.member.add request."
                                .to_owned(),
                        ),
                        StoreError::GroupMemberConflict {
                            task_id,
                            group_id: current,
                        } => Some(format!(
                            "Call group.member.remove with group_id '{current}' and task_id {task_id} to remove the task from its current group, or move it to group '{}' with group.member.move.",
                            args.group_id
                        )),
                        _ => None,
                    })
                })?;
            Ok(json!({"group": group, "no_op": no_op}))
        }
        "group.member.move" => {
            let args: GroupMemberMoveArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            // G, #44: an optional target_group_id transfers the task to another
            // group in one transaction; without it (or naming the current
            // group) the operation is the existing position move.
            let target = args
                .target_group_id
                .as_deref()
                .filter(|target| *target != args.group_id);
            if let Some(target) = target {
                let (group, source) = groups
                    .member_transfer(
                        &args.group_id,
                        args.task_id,
                        args.position,
                        target,
                        &args.reason,
                        &actor,
                    )
                    .map_err(|error| {
                        group_store_error(error, |error| match error {
                            StoreError::GroupReasonRequired => Some(
                                "Pass a non-empty \"reason\" field with the group.member.move request."
                                    .to_owned(),
                            ),
                            _ => None,
                        })
                    })?;
                return Ok(json!({"group": group, "source_group": source}));
            }
            let Some(position) = args.position else {
                return Err(invalid(
                    "Invalid operation arguments: missing field `position`".to_string(),
                ));
            };
            let group = groups
                .member_move(
                    &args.group_id,
                    args.task_id,
                    position,
                    &args.reason,
                    &actor,
                )
                .map_err(|error| {
                    group_store_error(error, |error| match error {
                        StoreError::GroupReasonRequired => Some(
                            "Pass a non-empty \"reason\" field with the group.member.move request."
                                .to_owned(),
                        ),
                        _ => None,
                    })
                })?;
            Ok(json!({"group": group}))
        }
        "group.member.remove" => {
            let args: GroupMemberRemoveArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let group = groups
                .member_remove(&args.group_id, args.task_id, &args.reason, &actor)
                .map_err(|error| {
                    group_store_error(error, |error| match error {
                        StoreError::GroupReasonRequired => Some(
                            "Pass a non-empty \"reason\" field with the group.member.remove request."
                                .to_owned(),
                        ),
                        _ => None,
                    })
                })?;
            Ok(json!({"group": group}))
        }
        "group.link.add" => {
            let args: GroupLinkAddArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let group = groups
                .link_add(
                    &args.group_id,
                    args.link_id.as_deref(),
                    &args.kind,
                    &args.path,
                    args.anchor.as_deref(),
                    &args.answers,
                    &args.open_when,
                    args.required,
                    args.position,
                    &args.reason,
                    &actor,
                )
                .map_err(|error| {
                    group_store_error(error, |error| match error {
                        StoreError::GroupReasonRequired => Some(
                            "Pass a non-empty \"reason\" field with the group.link.add request."
                                .to_owned(),
                        ),
                        StoreError::GroupRequiredLinkLimit => Some(format!(
                            "A group carries at most two required links. Call group.get with group_id '{}' to see its links.",
                            args.group_id
                        )),
                        _ => None,
                    })
                })?;
            Ok(json!({"group": group}))
        }
        "group.link.remove" => {
            let args: GroupLinkRemoveArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let group = groups
                .link_remove(&args.group_id, &args.link_id, &args.reason, &actor)
                .map_err(|error| {
                    group_store_error(error, |error| match error {
                        StoreError::GroupReasonRequired => Some(
                            "Pass a non-empty \"reason\" field with the group.link.remove request."
                                .to_owned(),
                        ),
                        _ => None,
                    })
                })?;
            Ok(json!({"group": group}))
        }
        other => Err(invalid(format!(
            "Operation '{other}' is not implemented yet"
        ))),
    }
}

fn new_owner_id(root: &Path) -> String {
    owner_id_for_root(root)
}

fn open_group_repository(
    store: &Store,
    config: &ProjectConfig,
) -> Result<GroupRepository, ApiError> {
    GroupRepository::new(store.clone(), config.clone()).map_err(store_error)
}

fn groups_json(groups: &[Group]) -> Result<Value, ApiError> {
    serde_json::to_value(groups).map_err(|error| ApiError {
        code: "internal_error",
        message: format!("Cannot serialize groups: {error}"),
        retryable: false,
        details: json!({}),
        hint: None,
    })
}

fn lock_grant_json(grant: &LockGrant) -> Value {
    json!({
        "owner_id": grant.owner_id,
        "lock_token": grant.token,
        "fencing_generation": grant.fencing_generation,
        "acquired_at": grant.acquired_at,
        "heartbeat_at": grant.heartbeat_at,
        "expires_at": grant.expires_at
    })
}

fn task_value(repository: &TaskRepository, task: &Task) -> Result<Value, ApiError> {
    let metadata = repository
        .extension_metadata(task.id)
        .map_err(store_error)?;
    let mut value = serde_json::to_value(task).map_err(|error| ApiError {
        code: "internal_error",
        message: format!("Cannot serialize task: {error}"),
        retryable: false,
        details: json!({}),
        hint: None,
    })?;
    let object = value.as_object_mut().expect("task serializes as an object");
    object.insert("revision_count".into(), metadata["revision_count"].clone());
    object.insert(
        "returns".into(),
        serde_json::json!(repository.returns_count(task.id).map_err(store_error)?),
    );
    object.insert(
        "final_commit_sha".into(),
        metadata["final_commit_sha"].clone(),
    );
    object.insert(
        "external_references".into(),
        metadata["external_references"].clone(),
    );
    Ok(value)
}

/// Task object for the read-only operations (`task.get`, `task.list`): the
/// shared task fields plus a `lock` snapshot. Other operations keep the
/// plain `task_value` shape without the lock field.
fn task_value_with_lock(repository: &TaskRepository, task: &Task) -> Result<Value, ApiError> {
    let mut value = task_value(repository, task)?;
    let lock = repository.lock_status(task.id).map_err(store_error)?;
    let object = value.as_object_mut().expect("task serializes as an object");
    object.insert(
        "lock".into(),
        match lock {
            Some(status) => serde_json::to_value(&status).map_err(|error| ApiError {
                code: "internal_error",
                message: format!("Cannot serialize lock status: {error}"),
                retryable: false,
                details: json!({}),
                hint: None,
            })?,
            None => Value::Null,
        },
    );
    Ok(value)
}

#[derive(Debug)]
enum HolidayExpansion {
    NotRequired,
    Ready(HolidayCalendar),
    NeedsInput(Value),
}

/// Loads only immutable local holiday datasets. The range end is inclusive.
/// COUNT consumes candidates before the query window, so coverage begins at DTSTART.
fn load_recurrence_holidays(
    root: &Path,
    rule: &RecurrenceRule,
    dtstart: chrono::NaiveDate,
    range_start: chrono::NaiveDate,
    range_end: chrono::NaiveDate,
) -> Result<HolidayExpansion, ApiError> {
    if !matches!(&rule.frequency, Frequency::Weekdays) {
        return Ok(HolidayExpansion::NotRequired);
    }
    if range_start > range_end {
        return Err(invalid("holiday coverage window is invalid".into()));
    }
    let required_start = if rule.count.is_some() {
        dtstart
    } else {
        dtstart.max(range_start)
    };
    if required_start > range_end {
        return Ok(HolidayExpansion::NotRequired);
    }
    match crate::holiday::read_project_calendar_range(root, required_start, range_end) {
        Ok(calendar) => Ok(HolidayExpansion::Ready(calendar)),
        Err(error)
            if matches!(
                &error,
                &crate::holiday::HolidayError::RegionRequired
                    | &crate::holiday::HolidayError::CoverageMissing
            ) =>
        {
            let required_years = (required_start.year()..=range_end.year()).collect::<Vec<_>>();
            Ok(HolidayExpansion::NeedsInput(json!({
                "status": "needs_input",
                "code": error.code(),
                "message": error.to_string(),
                "options": [
                    {"id": "set_project_region", "label": "Set or confirm the project country and subdivision"},
                    {"id": "refresh_holiday_datasets", "label": "Install the missing local holiday datasets"}
                ],
                "context": {
                    "required_from": required_start.to_string(),
                    "required_through": range_end.to_string(),
                    "required_years": required_years
                },
                "mutation_applied": false
            })))
        }
        Err(error) => Err(ApiError {
            hint: None,
            code: error.code(),
            message: error.to_string(),
            retryable: false,
            details: json!({
                "required_from": required_start.to_string(),
                "required_through": range_end.to_string()
            }),
        }),
    }
}

fn unpack_holiday_expansion(expansion: HolidayExpansion) -> Result<Option<HolidayCalendar>, Value> {
    match expansion {
        HolidayExpansion::NotRequired => Ok(None),
        HolidayExpansion::Ready(calendar) => Ok(Some(calendar)),
        HolidayExpansion::NeedsInput(response) => Err(response),
    }
}

fn recurrence_needs_input_options(code: &str) -> Vec<Value> {
    let (choice_id, choice_label) = match code {
        "recurrence.segment_inactive" => (
            "expand_root_series",
            "Expand the active root series instead",
        ),
        "recurrence.boundary_mismatch" => (
            "select_matching_boundary",
            "Select a boundary with the original local time",
        ),
        "recurrence.boundary_invalid" | "recurrence.boundary_not_candidate" => (
            "select_valid_boundary",
            "Select a valid occurrence as the series boundary",
        ),
        "recurrence.dtstart_derived" => {
            ("derive_dtstart", "Remove DTSTART and let Todoing derive it")
        }
        "recurrence.segment_scope" => (
            "target_root_series",
            "Target the root series for a whole-series edit",
        ),
        "recurrence.segment_has_children" | "recurrence.segment_not_latest" => (
            "target_latest_segment",
            "Target the latest active recurrence segment",
        ),
        "recurrence.result_limit_exceeded" => (
            "narrow_evaluation_window",
            "Narrow the evaluation window or adjust max_results",
        ),
        "recurrence.identity_collision" => (
            "revise_recurrence_rule",
            "Revise the recurrence rule to avoid identity collisions",
        ),
        "recurrence.no_future_candidate" => (
            "revise_rule_or_window",
            "Revise the rule or widen the evaluation window",
        ),
        "timezone.local_time_unresolvable" => (
            "choose_resolvable_local_time",
            "Choose a local time that exists in the project timezone",
        ),
        _ => (
            "revise_recurrence_parameters",
            "Revise recurrence parameters and submit a new request",
        ),
    };
    vec![
        json!({"id": choice_id, "label": choice_label}),
        json!({"id": "cancel_edit", "label": "Cancel this edit"}),
    ]
}

fn recurrence_edit_context(args: &RecurrenceSeriesEditArgs) -> Value {
    json!({
        "series_id": args.series_id,
        "scope": args.scope,
        "boundary_recurrence_id": args.boundary_recurrence_id,
        "recurrence_rule": args.recurrence_rule,
        "range_start": args.range_start,
        "range_end": args.range_end,
        "max_results": args.max_results
    })
}

fn series_edit_needs_input(code: &str, message: impl Into<String>, context: Value) -> Value {
    json!({
        "status": "needs_input",
        "code": code,
        "message": message.into(),
        "context": context,
        "options": recurrence_needs_input_options(code),
        "mutation_applied": false
    })
}

fn recurrence_series_edit_preview(
    connection: &rusqlite::Connection,
    root: &Path,
    args: &RecurrenceSeriesEditArgs,
) -> Result<Value, ApiError> {
    if args.series_id.trim().is_empty()
        || args.series_id.len() > 128
        || !matches!(args.scope.as_str(), "series" | "this_and_following")
        || args.max_results == 0
        || args.max_results > 5000
    {
        return Err(invalid(
            "series_id, a supported scope and max_results 1..5000 are required".into(),
        ));
    }
    if args.scope == "this_and_following" && args.boundary_recurrence_id.is_none() {
        return Err(invalid(
            "boundary_recurrence_id is required for this_and_following".into(),
        ));
    }
    if args.scope == "series" && args.boundary_recurrence_id.is_some() {
        return Err(invalid(
            "boundary_recurrence_id is only valid for this_and_following".into(),
        ));
    }

    type SeriesRow = (
        String,
        String,
        String,
        i64,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<String>,
        String,
        String,
        Option<String>,
        i64,
    );
    let series: Option<SeriesRow> = connection.query_row(
        "SELECT recurrence_rule, timezone_id, dtstart, all_day, duration_seconds, duration_days,
                task_id, event_id, monthly_missing_day_policy, leap_day_policy, parent_series_id,
                segment_active
         FROM recurrence_series WHERE series_id=?1",
        [&args.series_id],
        |row| Ok((
            row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?,
            row.get(6)?, row.get(7)?, row.get(8)?, row.get(9)?, row.get(10)?, row.get(11)?
        ))
    ).optional().map_err(|error| invalid(format!("cannot load recurrence series: {error}")))?;
    let Some(series) = series else {
        return Err(invalid(format!(
            "recurrence series {} was not found",
            args.series_id
        )));
    };
    if series.11 == 0 {
        return Ok(series_edit_needs_input(
            "recurrence.segment_inactive",
            "The selected recurrence segment has been superseded by a whole-series edit.",
            recurrence_edit_context(args),
        ));
    }
    let root_series_id = series.10.clone().unwrap_or_else(|| args.series_id.clone());
    let all_day = series.3 == 1;
    let timezone_id = args.timezone_id.as_deref().unwrap_or(&series.1);
    let timezone = crate::timezone::parse_timezone(timezone_id)
        .map_err(|error| invalid(format!("invalid recurrence timezone: {error}")))?;
    let old_rule = RecurrenceRule::parse(&series.0)
        .map_err(|error| invalid(format!("stored recurrence rule is invalid: {error}")))?;
    let new_rule = RecurrenceRule::parse(&args.recurrence_rule)
        .map_err(|error| invalid(format!("proposed recurrence rule is invalid: {error}")))?;

    let monthly_policy_name = args
        .monthly_missing_day_policy
        .as_deref()
        .unwrap_or(&series.8);
    let monthly_policy = match monthly_policy_name {
        "ask" => MonthlyMissingDayPolicy::Ask,
        "last_day" => MonthlyMissingDayPolicy::LastDay,
        "skip" => MonthlyMissingDayPolicy::Skip,
        _ => {
            return Err(invalid(
                "monthly_missing_day_policy must be ask, last_day or skip".into(),
            ));
        }
    };
    let leap_policy_name = args.leap_day_policy.as_deref().unwrap_or(&series.9);
    let leap_policy = match leap_policy_name {
        "ask" => LeapDayPolicy::Ask,
        "skip" => LeapDayPolicy::Skip,
        "february_28" => LeapDayPolicy::February28,
        "march_1" => LeapDayPolicy::March1,
        _ => {
            return Err(invalid(
                "leap_day_policy must be ask, skip, february_28 or march_1".into(),
            ));
        }
    };

    let duration_seconds = args.duration_seconds.or(series.4);
    let stored_duration_days = series
        .5
        .map(|value| {
            u32::try_from(value).map_err(|_| invalid("stored all-day duration is invalid".into()))
        })
        .transpose()?;
    let duration_days = args.duration_days.or(stored_duration_days);
    if (all_day && (duration_days.is_none_or(|value| value == 0) || duration_seconds.is_some()))
        || (!all_day
            && (duration_seconds.is_none_or(|value| value <= 0) || duration_days.is_some()))
    {
        return Err(invalid(
            "proposed duration does not match the series date/time shape".into(),
        ));
    }

    let (original_start_date, original_time) = if all_day {
        let date = chrono::NaiveDate::parse_from_str(&series.2, "%Y-%m-%d")
            .map_err(|error| invalid(format!("stored all-day DTSTART is invalid: {error}")))?;
        (date, None)
    } else {
        let local = chrono::NaiveDateTime::parse_from_str(&series.2, "%Y-%m-%dT%H:%M:%S")
            .map_err(|error| invalid(format!("stored timed DTSTART is invalid: {error}")))?;
        (local.date(), Some(local.time()))
    };

    let (range_start_date, range_end_date) = if all_day {
        let start = chrono::NaiveDate::parse_from_str(&args.range_start, "%Y-%m-%d")
            .map_err(|error| invalid(format!("all-day range_start must be YYYY-MM-DD: {error}")))?;
        let end_exclusive = chrono::NaiveDate::parse_from_str(&args.range_end, "%Y-%m-%d")
            .map_err(|error| invalid(format!("all-day range_end must be YYYY-MM-DD: {error}")))?;
        if start >= end_exclusive {
            return Err(invalid("range_start must be earlier than range_end".into()));
        }
        let end = end_exclusive
            .pred_opt()
            .ok_or_else(|| invalid("range_end is out of range".into()))?;
        (start, end)
    } else {
        let start = DateTime::parse_from_rfc3339(&args.range_start)
            .map_err(|error| invalid(format!("timed range_start must be RFC3339: {error}")))?
            .with_timezone(&timezone);
        let end = DateTime::parse_from_rfc3339(&args.range_end)
            .map_err(|error| invalid(format!("timed range_end must be RFC3339: {error}")))?
            .with_timezone(&timezone);
        if start >= end {
            return Err(invalid("range_start must be earlier than range_end".into()));
        }
        let mut end_date = end.date_naive();
        if end.time() == chrono::NaiveTime::MIN {
            end_date = end_date
                .pred_opt()
                .ok_or_else(|| invalid("range_end is out of range".into()))?;
        }
        (start.date_naive(), end_date)
    };
    if range_start_date > range_end_date {
        return Err(invalid("evaluation window contains no local dates".into()));
    }

    let mut effective_start_date = original_start_date;
    let mut boundary_date = None;
    let mut old_count_through_boundary = None;
    if args.scope == "this_and_following" {
        let boundary = args.boundary_recurrence_id.as_deref().unwrap_or_default();
        let parsed_boundary_date = if all_day {
            chrono::NaiveDate::parse_from_str(boundary, "%Y-%m-%d").map_err(|error| {
                invalid(format!(
                    "all-day boundary_recurrence_id must be YYYY-MM-DD: {error}"
                ))
            })?
        } else {
            let local = chrono::NaiveDateTime::parse_from_str(boundary, "%Y-%m-%dT%H:%M:%S")
                .map_err(|error| {
                    invalid(format!(
                        "timed boundary_recurrence_id must be local YYYY-MM-DDTHH:MM:SS: {error}"
                    ))
                })?;
            if Some(local.time()) != original_time {
                return Ok(series_edit_needs_input(
                    "recurrence.boundary_mismatch",
                    "The boundary must retain the original series wall-clock time.",
                    recurrence_edit_context(args),
                ));
            }
            local.date()
        };
        if parsed_boundary_date < original_start_date {
            return Ok(series_edit_needs_input(
                "recurrence.boundary_invalid",
                "The selected boundary precedes the original series DTSTART.",
                recurrence_edit_context(args),
            ));
        }
        let boundary_end = parsed_boundary_date
            .succ_opt()
            .ok_or_else(|| invalid("boundary date is out of range".into()))?;
        let old_holidays = match unpack_holiday_expansion(load_recurrence_holidays(
            root,
            &old_rule,
            original_start_date,
            original_start_date,
            parsed_boundary_date,
        )?) {
            Ok(value) => value,
            Err(response) => return Ok(response),
        };
        let empty_exdates = HashSet::new();
        let old_candidates = recurrence::expand_dates(
            &old_rule,
            original_start_date,
            recurrence::ExpansionOptions {
                range_start: original_start_date,
                range_end: parsed_boundary_date,
                exdates: &empty_exdates,
                monthly_missing_day_policy: monthly_policy,
                leap_day_policy: leap_policy,
                holidays: old_holidays.as_ref(),
                max_results: 5000,
            },
        );
        let old_candidates = match old_candidates {
            Ok(value) => value.dates,
            Err(error) => {
                return Ok(series_edit_needs_input(
                    error.code(),
                    error.to_string(),
                    recurrence_edit_context(args),
                ));
            }
        };
        if old_candidates.last().copied() != Some(parsed_boundary_date) {
            return Ok(series_edit_needs_input(
                "recurrence.boundary_not_candidate",
                "The selected boundary is not a candidate under the original recurrence rule.",
                recurrence_edit_context(args),
            ));
        }
        old_count_through_boundary = old_rule.count.map(|_| old_candidates.len() as u32);
        boundary_date = Some(parsed_boundary_date);
        effective_start_date = boundary_end;
    }

    if all_day && args.dtstart.is_some() {
        return Ok(series_edit_needs_input(
            "recurrence.dtstart_derived",
            "All-day DTSTART is derived from the series boundary and cannot be supplied separately.",
            recurrence_edit_context(args),
        ));
    }
    let proposed_local_start = if !all_day {
        args.dtstart
            .as_deref()
            .map(|value| {
                chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").map_err(|error| {
                    invalid(format!(
                        "timed dtstart must be local YYYY-MM-DDTHH:MM:SS: {error}"
                    ))
                })
            })
            .transpose()?
    } else {
        None
    };

    if args.scope == "series"
        && proposed_local_start
            .is_some_and(|value| value.format("%Y-%m-%dT%H:%M:%S").to_string() != series.2)
    {
        return Ok(series_edit_needs_input(
            "recurrence.dtstart_derived",
            "Whole-series edits retain the original DTSTART.",
            recurrence_edit_context(args),
        ));
    }
    let time_of_day = proposed_local_start
        .map(|value| value.time())
        .or(original_time);
    let series_start_date = original_start_date;

    let expansion_start = if args.scope == "series" {
        series_start_date
    } else {
        effective_start_date
    };
    let candidate_range_start = if args.scope == "series" {
        range_start_date
    } else {
        expansion_start
    };
    let new_holidays = match unpack_holiday_expansion(load_recurrence_holidays(
        root,
        &new_rule,
        expansion_start,
        candidate_range_start,
        range_end_date,
    )?) {
        Ok(value) => value,
        Err(response) => return Ok(response),
    };
    let empty_exdates = HashSet::new();
    let expanded = recurrence::expand_dates(
        &new_rule,
        expansion_start,
        recurrence::ExpansionOptions {
            range_start: candidate_range_start,
            range_end: range_end_date,
            exdates: &empty_exdates,
            monthly_missing_day_policy: monthly_policy,
            leap_day_policy: leap_policy,
            holidays: new_holidays.as_ref(),
            max_results: args.max_results,
        },
    );
    let expanded = match expanded {
        Ok(value) => value.dates,
        Err(error) => {
            return Ok(series_edit_needs_input(
                error.code(),
                error.to_string(),
                recurrence_edit_context(args),
            ));
        }
    };
    if args.scope == "this_and_following" && expanded.is_empty() {
        return Ok(series_edit_needs_input(
            "recurrence.no_future_candidate",
            "The proposed rule has no valid candidate after the selected boundary inside the evaluation window.",
            recurrence_edit_context(args),
        ));
    }
    if args.scope == "this_and_following" {
        if proposed_local_start.is_some_and(|value| value.date() != expanded[0]) {
            return Ok(series_edit_needs_input(
                "recurrence.dtstart_derived",
                "The proposed timed DTSTART must be the first valid candidate after the selected boundary.",
                recurrence_edit_context(args),
            ));
        }
        effective_start_date = expanded[0];
    } else {
        effective_start_date = series_start_date;
    }

    let effective_dtstart = if all_day {
        effective_start_date.format("%Y-%m-%d").to_string()
    } else {
        let time = time_of_day.ok_or_else(|| invalid("timed DTSTART has no local time".into()))?;
        chrono::NaiveDateTime::new(effective_start_date, time)
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string()
    };

    let child_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM recurrence_series WHERE parent_series_id=?1 AND segment_active=1",
            [&args.series_id],
            |row| row.get(0),
        )
        .map_err(|error| invalid(format!("cannot inspect recurrence segments: {error}")))?;
    if args.scope == "series" && series.10.is_some() {
        return Ok(series_edit_needs_input(
            "recurrence.segment_scope",
            "Whole-series edits must target the root series ID.",
            recurrence_edit_context(args),
        ));
    }
    if args.scope == "this_and_following" && child_count > 0 {
        return Ok(series_edit_needs_input(
            "recurrence.segment_has_children",
            "A segment with an active following segment cannot be split again.",
            recurrence_edit_context(args),
        ));
    }
    if args.scope == "this_and_following" && series.10.is_some() {
        let current_start: Option<String> = connection
            .query_row(
                "SELECT segment_start_recurrence_id FROM recurrence_series WHERE series_id=?1",
                [&args.series_id],
                |row| row.get(0),
            )
            .map_err(|error| {
                invalid(format!("cannot inspect current segment boundary: {error}"))
            })?;
        let latest_start: Option<String> = connection
            .query_row(
                "SELECT MAX(segment_start_recurrence_id) FROM recurrence_series
             WHERE parent_series_id=?1 AND segment_active=1",
                [&root_series_id],
                |row| row.get(0),
            )
            .map_err(|error| invalid(format!("cannot inspect latest active segment: {error}")))?;
        if current_start != latest_start {
            return Ok(series_edit_needs_input(
                "recurrence.segment_not_latest",
                "Only the latest active segment can be edited with this_and_following.",
                recurrence_edit_context(args),
            ));
        }
    }

    let state_json: String = connection.query_row(
        "SELECT json_object(
            'series', (SELECT COALESCE(json_group_array(json_object(
                'series_id', series_id, 'recurrence_rule', recurrence_rule, 'timezone_id', timezone_id,
                'dtstart', dtstart, 'all_day', all_day, 'duration_seconds', duration_seconds,
                'duration_days', duration_days, 'monthly_missing_day_policy', monthly_missing_day_policy,
                'leap_day_policy', leap_day_policy, 'parent_series_id', parent_series_id,
                'segment_start_recurrence_id', segment_start_recurrence_id,
                'segment_boundary_recurrence_id', segment_boundary_recurrence_id,
                'segment_active', segment_active
            )), json('[]')) FROM recurrence_series WHERE series_id=?1 OR parent_series_id=?1),
            'occurrences', (SELECT COALESCE(json_group_array(json_object(
                'occurrence_id', o.occurrence_id, 'series_id', o.series_id, 'recurrence_id', o.recurrence_id,
                'start_at', o.start_at, 'end_at', o.end_at, 'start_date', o.start_date,
                'end_date', o.end_date, 'status', o.status,
                'override', json_object('start_at', v.start_at, 'end_at', v.end_at,
                    'start_date', v.start_date, 'end_date', v.end_date, 'due_at', v.due_at,
                    'title', v.title, 'description', v.description),
                'excluded', EXISTS(SELECT 1 FROM recurrence_exdates x
                    WHERE x.series_id=o.series_id AND x.recurrence_id=o.recurrence_id)
            )), json('[]')) FROM occurrences o
               LEFT JOIN occurrence_overrides v ON v.occurrence_id=o.occurrence_id
               WHERE o.series_id IN (SELECT series_id FROM recurrence_series WHERE series_id=?1 OR parent_series_id=?1)),
            'exdates', (SELECT COALESCE(json_group_array(json_object('series_id', series_id, 'recurrence_id', recurrence_id)), json('[]'))
                FROM recurrence_exdates WHERE series_id IN (SELECT series_id FROM recurrence_series WHERE series_id=?1 OR parent_series_id=?1))
        )",
        [&root_series_id],
        |row| row.get(0)
    ).map_err(|error| invalid(format!("cannot fingerprint recurrence series: {error}")))?;

    let pinned_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM occurrences
             WHERE series_id IN (SELECT series_id FROM recurrence_series WHERE series_id=?1 OR parent_series_id=?1)",
            [&root_series_id],
            |row| row.get(0),
        )
        .map_err(|error| invalid(format!("cannot count pinned occurrences: {error}")))?;
    if pinned_count as usize > args.max_results {
        return Ok(series_edit_needs_input(
            "recurrence.result_limit_exceeded",
            "The pinned occurrence set exceeds max_results; widen the bounded evaluation strategy.",
            recurrence_edit_context(args),
        ));
    }
    let pinned_json: String = connection
        .query_row(
            "SELECT COALESCE(json_group_array(json_object(
                'occurrence_id', o.occurrence_id, 'series_id', o.series_id, 'recurrence_id', o.recurrence_id,
                'start_at', o.start_at, 'end_at', o.end_at, 'start_date', o.start_date,
                'end_date', o.end_date, 'status', o.status,
                'override', json_object('start_at', v.start_at, 'end_at', v.end_at,
                    'start_date', v.start_date, 'end_date', v.end_date, 'due_at', v.due_at,
                    'title', v.title, 'description', v.description)
            )), json('[]')) FROM occurrences o
               LEFT JOIN occurrence_overrides v ON v.occurrence_id=o.occurrence_id
               WHERE o.series_id IN (SELECT series_id FROM recurrence_series WHERE series_id=?1 OR parent_series_id=?1)",
            [&root_series_id],
            |row| row.get(0),
        )
        .map_err(|error| invalid(format!("cannot load pinned occurrences: {error}")))?;
    let pinned: Value = serde_json::from_str(&pinned_json)
        .map_err(|error| invalid(format!("pinned occurrence JSON is invalid: {error}")))?;
    let existing_ids: HashSet<String> = connection
        .prepare(
            "SELECT recurrence_id FROM occurrences
             WHERE series_id IN (SELECT series_id FROM recurrence_series WHERE series_id=?1 OR parent_series_id=?1)
             UNION SELECT recurrence_id FROM recurrence_exdates
             WHERE series_id IN (SELECT series_id FROM recurrence_series WHERE series_id=?1 OR parent_series_id=?1)",
        )
        .and_then(|mut statement| {
            let rows = statement.query_map([&root_series_id], |row| row.get(0))?;
            rows.collect::<Result<HashSet<String>, _>>()
        })
        .map_err(|error| {
            invalid(format!(
                "cannot load existing recurrence identities: {error}"
            ))
        })?;

    let existing_dates: HashSet<chrono::NaiveDate> = if all_day {
        HashSet::new()
    } else {
        existing_ids
            .iter()
            .filter_map(|value| {
                chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
                    .ok()
                    .map(|local| local.date())
            })
            .collect()
    };
    let timed_window = if all_day {
        None
    } else {
        let start = DateTime::parse_from_rfc3339(&args.range_start)
            .map_err(|error| invalid(format!("timed range_start must be RFC3339: {error}")))?
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339(&args.range_end)
            .map_err(|error| invalid(format!("timed range_end must be RFC3339: {error}")))?
            .with_timezone(&Utc);
        Some((start, end))
    };
    let mut new_candidates = Vec::new();
    for date in expanded {
        if date < range_start_date || date > range_end_date {
            continue;
        }
        let recurrence_id = if all_day {
            date.format("%Y-%m-%d").to_string()
        } else {
            let time =
                time_of_day.ok_or_else(|| invalid("timed DTSTART has no local time".into()))?;
            chrono::NaiveDateTime::new(date, time)
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string()
        };
        if existing_ids.contains(&recurrence_id) {
            continue;
        }
        if !all_day && existing_dates.contains(&date) {
            return Ok(series_edit_needs_input(
                "recurrence.identity_collision",
                "A new candidate falls on a date already represented by a pinned occurrence with a different recurrence identity.",
                recurrence_edit_context(args),
            ));
        }
        if all_day {
            new_candidates.push(json!({"recurrence_id": recurrence_id, "start_date": date}));
        } else {
            let time =
                time_of_day.ok_or_else(|| invalid("timed DTSTART has no local time".into()))?;
            let local = chrono::NaiveDateTime::new(date, time);
            let resolved = match crate::timezone::resolve_local_datetime(timezone_id, local) {
                Ok(value) => value,
                Err(error) => {
                    return Ok(series_edit_needs_input(
                        "timezone.local_time_unresolvable",
                        error.to_string(),
                        recurrence_edit_context(args),
                    ));
                }
            };
            let instant = DateTime::parse_from_rfc3339(&resolved.instant)
                .map_err(|error| {
                    invalid(format!("resolved recurrence instant is invalid: {error}"))
                })?
                .with_timezone(&Utc);
            let (window_start, window_end) =
                timed_window.as_ref().expect("timed window was parsed");
            if instant < *window_start || instant >= *window_end {
                continue;
            }
            new_candidates.push(json!({
                "recurrence_id": recurrence_id,
                "start_at": resolved.instant,
                "resolved_local": resolved.resolved_local,
                "resolution": format!("{:?}", resolved.resolution)
            }));
        }
    }

    let mut canonical = serde_json::to_value(args).map_err(|error| {
        invalid(format!(
            "cannot canonicalize recurrence edit proposal: {error}"
        ))
    })?;
    if let Some(object) = canonical.as_object_mut() {
        object.remove("preview_id");
    }
    let canonical_json = serde_json::to_string(&canonical).map_err(|error| {
        invalid(format!(
            "cannot serialize recurrence edit proposal: {error}"
        ))
    })?;
    let fingerprint = hex::encode(Sha256::digest(state_json.as_bytes()));
    let preview_id = hex::encode(Sha256::digest(
        format!("{}\0{}\0{}", args.series_id, fingerprint, canonical_json).as_bytes(),
    ));
    Ok(json!({
        "status": "preview",
        "preview_id": preview_id,
        "fingerprint": fingerprint,
        "series_id": args.series_id,
        "scope": args.scope,
        "boundary_recurrence_id": args.boundary_recurrence_id,
        "effective_boundary_recurrence_id": boundary_date.map(|date| {
            if all_day { date.format("%Y-%m-%d").to_string() }
            else { chrono::NaiveDateTime::new(date, time_of_day.unwrap()).format("%Y-%m-%dT%H:%M:%S").to_string() }
        }),
        "effective_dtstart": effective_dtstart,
        "canonical_proposal": canonical,
        "pinned_occurrences": pinned,
        "new_candidates": new_candidates,
        "old_count_through_boundary": old_count_through_boundary,
        "mutation_applied": false
    }))
}

fn truncate_recurrence_rule(
    source: &str,
    boundary_date: chrono::NaiveDate,
    count_through_boundary: Option<u32>,
) -> String {
    let base = source
        .split(';')
        .filter(|part| {
            let key = part
                .split_once('=')
                .map(|pair| pair.0.trim().to_ascii_uppercase());
            !matches!(key.as_deref(), Some("COUNT" | "UNTIL"))
        })
        .collect::<Vec<_>>()
        .join(";");
    if let Some(count) = count_through_boundary {
        format!("{base};COUNT={count}")
    } else {
        format!("{base};UNTIL={}", boundary_date.format("%Y-%m-%d"))
    }
}

fn recurrence_rule_metadata(rule: &RecurrenceRule) -> (Option<i64>, Option<String>) {
    let count = rule.count.map(i64::from);
    let until = match &rule.until {
        Some(UntilBoundary::Date(date)) => Some(date.to_string()),
        Some(UntilBoundary::Instant(value)) => Some(value.to_rfc3339()),
        None => None,
    };
    (count, until)
}

fn apply_recurrence_series_edit(
    transaction: &rusqlite::Transaction<'_>,
    args: &RecurrenceSeriesEditArgs,
    preview: &Value,
    actor_id: &str,
) -> Result<Value, ApiError> {
    let preview_id = preview["preview_id"].as_str().unwrap_or_default();
    let effective_dtstart = preview["effective_dtstart"]
        .as_str()
        .ok_or_else(|| invalid("preview is missing effective_dtstart".into()))?;
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
    type SeriesRow = (
        String,
        String,
        String,
        i64,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<String>,
        String,
        String,
        Option<String>,
    );
    let series: SeriesRow = transaction.query_row(
        "SELECT recurrence_rule, timezone_id, dtstart, all_day, duration_seconds, duration_days,
                task_id, event_id, monthly_missing_day_policy, leap_day_policy, parent_series_id
         FROM recurrence_series WHERE series_id=?1",
        [&args.series_id],
        |row| Ok((
            row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?,
            row.get(6)?, row.get(7)?, row.get(8)?, row.get(9)?, row.get(10)?
        ))
    ).map_err(|error| invalid(format!("cannot reload recurrence series: {error}")))?;
    let proposed_rule = RecurrenceRule::parse(&args.recurrence_rule)
        .map_err(|error| invalid(format!("proposed recurrence rule is invalid: {error}")))?;
    let (new_count, new_until) = recurrence_rule_metadata(&proposed_rule);
    let timezone_id = args.timezone_id.as_deref().unwrap_or(&series.1);
    let duration_seconds = args.duration_seconds.or(series.4);
    let stored_duration_days = series
        .5
        .map(|value| {
            u32::try_from(value).map_err(|_| invalid("stored all-day duration is invalid".into()))
        })
        .transpose()?;
    let duration_days = args.duration_days.or(stored_duration_days);
    let monthly_policy = args
        .monthly_missing_day_policy
        .as_deref()
        .unwrap_or(&series.8);
    let leap_policy = args.leap_day_policy.as_deref().unwrap_or(&series.9);

    let response = if args.scope == "series" {
        transaction
            .execute(
                "UPDATE recurrence_series SET recurrence_rule=?2, timezone_id=?3, dtstart=?4,
                occurrence_count=?5, until_at=?6, duration_seconds=?7, duration_days=?8,
                monthly_missing_day_policy=?9, leap_day_policy=?10, updated_at=?11
             WHERE series_id=?1",
                rusqlite::params![
                    args.series_id,
                    args.recurrence_rule,
                    timezone_id,
                    effective_dtstart,
                    new_count,
                    new_until,
                    duration_seconds,
                    duration_days,
                    monthly_policy,
                    leap_policy,
                    now
                ],
            )
            .map_err(|error| invalid(format!("cannot update recurrence series: {error}")))?;
        let superseded_segments = transaction
            .execute(
                "UPDATE recurrence_series SET segment_active=0, updated_at=?2
             WHERE parent_series_id=?1 AND segment_active=1",
                rusqlite::params![args.series_id, now],
            )
            .map_err(|error| {
                invalid(format!(
                    "cannot supersede previous recurrence segments: {error}"
                ))
            })?;
        json!({
            "status": "committed", "scope": "series", "series_id": args.series_id,
            "preview_id": preview_id, "superseded_segments": superseded_segments,
            "mutation_applied": true
        })
    } else {
        let boundary = args.boundary_recurrence_id.as_deref().unwrap_or_default();
        let boundary_date = if series.3 == 1 {
            chrono::NaiveDate::parse_from_str(boundary, "%Y-%m-%d")
        } else {
            chrono::NaiveDateTime::parse_from_str(boundary, "%Y-%m-%dT%H:%M:%S")
                .map(|value| value.date())
        }
        .map_err(|error| invalid(format!("boundary recurrence ID is invalid: {error}")))?;
        let old_count = preview["old_count_through_boundary"]
            .as_u64()
            .map(|value| value as u32);
        let old_rule = truncate_recurrence_rule(&series.0, boundary_date, old_count);
        let root_id = series.10.clone().unwrap_or_else(|| args.series_id.clone());
        transaction.execute(
            "UPDATE recurrence_series SET recurrence_rule=?2, occurrence_count=?3, until_at=?4, updated_at=?5
             WHERE series_id=?1",
            rusqlite::params![args.series_id, old_rule,
                old_count.map(i64::from),
                if old_count.is_some() { None::<String> } else { Some(boundary_date.to_string()) },
                now],
        ).map_err(|error| invalid(format!("cannot close old recurrence segment: {error}")))?;
        let new_series_id = format!("segment_{preview_id}");
        transaction.execute(
            "INSERT INTO recurrence_series(
                series_id, task_id, event_id, recurrence_rule, timezone_id, dtstart,
                occurrence_count, until_at, created_at, updated_at, all_day,
                duration_seconds, duration_days, monthly_missing_day_policy, leap_day_policy,
                parent_series_id, segment_start_recurrence_id, segment_boundary_recurrence_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            rusqlite::params![
                new_series_id, series.6, series.7, args.recurrence_rule, timezone_id, effective_dtstart,
                new_count, new_until, now, series.3, duration_seconds, duration_days,
                monthly_policy, leap_policy, root_id, effective_dtstart,
                boundary
            ],
        ).map_err(|error| invalid(format!("cannot create recurrence segment: {error}")))?;
        json!({
            "status": "committed", "scope": "this_and_following", "series_id": args.series_id,
            "new_series_id": new_series_id, "preview_id": preview_id,
            "boundary_recurrence_id": boundary, "effective_dtstart": effective_dtstart,
            "mutation_applied": true
        })
    };
    let requested = serde_json::to_string(args)
        .map_err(|error| invalid(format!("cannot serialize recurrence edit request: {error}")))?;
    let details =
        json!({"preview_id": preview_id, "event_id": series.7, "response": response}).to_string();
    transaction.execute(
        "INSERT INTO operation_history(task_id, actor_id, occurred_at, operation, requested_json, outcome, details_json)
         VALUES (?1, ?2, ?3, 'recurrence.series.edit.commit', ?4, 'succeeded', ?5)",
        rusqlite::params![series.6, actor_id, now, requested, details],
    ).map_err(|error| invalid(format!("cannot audit recurrence series edit: {error}")))?;
    Ok(response)
}

fn invalid(message: String) -> ApiError {
    ApiError {
        code: "invalid_request",
        message,
        retryable: false,
        details: json!({}),
        hint: None,
    }
}

/// A top-level `method` in place of `operation` is a JSON-RPC habit: the
/// request stays rejected, but the error gains a hint naming the envelope
/// field. Only fires when `operation` is absent; with both fields the plain
/// unknown-field error stands.
fn says_method_instead_of_operation(input: &str) -> bool {
    match serde_json::from_str::<Value>(input) {
        Ok(Value::Object(object)) => {
            object.contains_key("method") && !object.contains_key("operation")
        }
        _ => false,
    }
}

fn api_exit_code(code: &str) -> i32 {
    match code {
        "invalid_request"
        | "unsupported_api_version"
        | "project_id_mismatch"
        | "config_invalid"
        | "invalid_status"
        | "migration_required"
        | "reason_required"
        | "target_status_unavailable"
        | "group_reason_required"
        | "group_member_conflict" => 2,
        "task_not_found"
        | "version_not_found"
        | "dependency_not_found"
        | "external_ref_not_found"
        | "review_version_not_found"
        | "group_not_found"
        | "group_member_not_found"
        | "group_link_not_found"
        | "delivery_not_found" => 3,
        "task_terminal"
        | "task_archived"
        | "task_locked"
        | "lock_expired"
        | "stale_lock"
        | "invalid_status_transition"
        | "dependency_cycle"
        | "external_ref_conflict"
        | "review_id_conflict"
        | "group_already_exists"
        | "group_required_link_limit"
        | "delivery_not_retryable"
        | "delivery_not_actionable"
        | "idempotency_key_reused"
        | "idempotency_key_legacy_scope" => 4,
        "io_error"
        | "store_corrupt"
        | "store_busy"
        | "history_record_failed"
        | "snapshot_checksum_mismatch"
        | "request_in_progress"
        | "actor_identity_unavailable" => 5,
        "migration_conflict" | "store_already_initialized" => 6,
        _ => 70,
    }
}

pub fn run() {
    let mut input = String::new();
    let result = io::stdin()
        .read_to_string(&mut input)
        .map_err(|error| invalid(format!("Cannot read request: {error}")))
        .and_then(|_| {
            serde_json::from_str::<Request>(&input).map_err(|error| {
                let mut error = invalid(format!("Invalid JSON request: {error}"));
                if says_method_instead_of_operation(&input) {
                    error.hint = Some("Use 'operation' instead of 'method'.".to_string());
                }
                error
            })
        });
    let (request_id, response) = match result {
        Ok(request) => {
            let request_id = request
                .request_id
                .clone()
                .filter(|value| !value.is_empty() && value.chars().count() <= 128);
            // The CLI stdin transport may supply the lock credential through
            // the environment; the envelope field still takes precedence.
            let fallback = std::env::var("TODOING_LOCK_TOKEN").ok();
            let response = execute_with_lock_fallback(request, Path::new("."), fallback.as_deref());
            (request_id, response)
        }
        Err(error) => (None, Err(error)),
    };
    match response {
        Ok(data) if data.get("status").and_then(Value::as_str) == Some("needs_input") => {
            println!(
                "{}",
                serde_json::to_string(&data).expect("needs_input response serialization")
            );
        }
        Ok(data) => println!(
            "{}",
            serde_json::to_string(&Success {
                api_version: 1,
                request_id,
                ok: true,
                data
            })
            .expect("response serialization")
        ),
        Err(error) => {
            eprintln!("todoing api: {}", error.message);
            let exit_code = api_exit_code(error.code);
            println!(
                "{}",
                serde_json::to_string(&Failure {
                    api_version: 1,
                    request_id,
                    ok: false,
                    error
                })
                .expect("error serialization")
            );
            std::process::exit(exit_code);
        }
    }
}

/// Materialize one recurrence series from the trusted local scheduler.
///
/// This narrow entry point deliberately skips the external API authorization
/// preflight: the scheduler already owns the opened project store. The normal
/// API handler continues to enforce its full authorization path.
#[doc(hidden)]
pub fn expand_series_for_scheduler(
    root: &Path,
    project_id: &str,
    request_id: &str,
    series_id: &str,
    range_start: &str,
    range_end: &str,
) -> Result<Value, String> {
    let request = Request {
        api_version: 1,
        request_id: Some(request_id.to_owned()),
        project_id: project_id.to_owned(),
        actor_id: "scheduler".into(),
        operation: "recurrence.series.expand".into(),
        args: json!({
            "series_id": series_id,
            "range_start": range_start,
            "range_end": range_end,
            "max_results": 5000
        }),
        lock_token: None,
    };
    execute_internal(request, root, None)
        .map_err(|error| format!("{}: {}", error.code, error.message))
}

/// Execute a JSON API v1 request (the same format `todoing api` reads from
/// stdin) and return the HTTP status code plus the response body.
///
/// On success the body is the `data` field of the API response; a clarification
/// response is returned at the top level; on failure it is
/// `{"error": message, "code": code}`. This lets the embedded UI server reuse
/// the exact same business logic as the CLI without spawning a subprocess.
/// Client errors (bad request, missing resource, state conflict) map to 4xx;
/// store, IO, and internal failures stay 500.
pub fn handle(input: &str, root: &Path) -> (u16, Value) {
    let parsed: Result<Request, _> = serde_json::from_str(input);
    let (request_id, result) = match parsed {
        Ok(request) => (request.request_id.clone(), execute(request, root)),
        Err(error) => (None, Err(invalid(format!("Invalid JSON request: {error}")))),
    };
    match result {
        Ok(data) => (200, data),
        Err(error) => {
            let _ = request_id;
            let status = match error.code {
                "invalid_request"
                | "unsupported_api_version"
                | "project_id_mismatch"
                | "config_invalid"
                | "invalid_status"
                | "migration_required"
                | "reason_required"
                | "target_status_unavailable"
                | "group_reason_required" => 400,
                "task_not_found"
                | "version_not_found"
                | "dependency_not_found"
                | "external_ref_not_found"
                | "review_version_not_found"
                | "group_not_found"
                | "group_member_not_found"
                | "group_link_not_found"
                | "delivery_not_found" => 404,
                "task_terminal"
                | "task_archived"
                | "task_locked"
                | "lock_expired"
                | "stale_lock"
                | "invalid_status_transition"
                | "dependency_cycle"
                | "external_ref_conflict"
                | "review_id_conflict"
                | "group_already_exists"
                | "group_member_conflict"
                | "group_required_link_limit"
                | "delivery_not_retryable"
                | "delivery_not_actionable"
                | "idempotency_key_reused"
                | "request_in_progress" => 409,
                _ => 500,
            };
            (
                status,
                json!({ "error": error.message, "code": error.code }),
            )
        }
    }
}

#[cfg(test)]
fn mutation_request_id(operation: &str, fallback: String) -> String {
    if API_IDEMPOTENT_WRITE_OPERATIONS.contains(&operation) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        format!(
            "00000000-0000-4000-8000-{:012x}",
            COUNTER.fetch_add(1, Ordering::SeqCst) + 1
        )
    } else {
        fallback
    }
}

#[cfg(test)]
mod local_api_tests {
    use super::*;
    use std::fs;

    fn setup_project() -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("temporary project");
        let todoing_dir = root.path().join(".todoing");
        fs::create_dir_all(&todoing_dir).expect("create project metadata");
        let config = ProjectConfig::default();
        fs::write(
            todoing_dir.join("config.toml"),
            config.to_toml().expect("serialize config"),
        )
        .expect("write config");
        Store::initialize(root.path(), ProjectId::new("api-test-project").unwrap())
            .expect("initialize store");
        root
    }

    fn request(project_id: &str, operation: &str, args: Value) -> Request {
        Request {
            api_version: 1,
            request_id: Some(mutation_request_id(operation, "test-request".into())),
            project_id: project_id.into(),
            actor_id: "api-test-agent".into(),
            operation: operation.into(),
            args,
            lock_token: None,
        }
    }

    #[test]
    fn request_envelope_rejects_unknown_properties() {
        let parsed = serde_json::from_value::<Request>(json!({
            "api_version": 1,
            "project_id": "project",
            "actor_id": "agent",
            "operation": "task.list",
            "args": {},
            "unexpected": true
        }));
        assert!(parsed.is_err());
    }

    #[test]
    fn store_info_reports_binary_version_and_project_config() {
        let root = tempfile::tempdir().expect("temporary project");
        let todoing_dir = root.path().join(".todoing");
        fs::create_dir_all(&todoing_dir).expect("create project metadata");
        let config = ProjectConfig {
            format_version: 1,
            locking: crate::config::LockConfig {
                lease_seconds: 600,
                heartbeat_seconds: 90,
                recovery_grace_seconds: 30,
            },
            statuses: vec![
                crate::config::StatusDefinition::new("backlog", "Backlog"),
                crate::config::StatusDefinition::new("in_progress", "In Progress"),
                crate::config::StatusDefinition::with_outcome(
                    "completed",
                    "Completed",
                    crate::domain::TaskOutcome::Completed,
                ),
                crate::config::StatusDefinition::with_outcome(
                    "cancelled",
                    "Cancelled",
                    crate::domain::TaskOutcome::Cancelled,
                ),
            ],
            transitions: vec![
                crate::config::StatusTransition::new("backlog", "in_progress"),
                crate::config::StatusTransition::new("in_progress", "completed"),
                crate::config::StatusTransition::new("in_progress", "cancelled"),
                crate::config::StatusTransition::new("backlog", "cancelled"),
            ],
            policy: crate::config::PolicyConfig {
                require_cancel_reason: false,
                max_cancel_reason_len: 500,
            },
        };
        fs::write(
            todoing_dir.join("config.toml"),
            config.to_toml().expect("serialize config"),
        )
        .expect("write config");
        Store::initialize(
            root.path(),
            ProjectId::new("custom-config-project").unwrap(),
        )
        .expect("initialize store");

        let info = execute(
            request("custom-config-project", "store.info", json!({})),
            root.path(),
        )
        .expect("store.info");
        assert_eq!(info["todoing_version"], env!("CARGO_PKG_VERSION"));
        // The pre-existing fields keep working unchanged.
        assert_eq!(info["project_id"], "custom-config-project");
        assert_eq!(info["api_version"], 1);
        assert_eq!(info["task_count"], 0);
        assert!(info["schema_version"].is_number());

        let reported = &info["config"];
        assert_eq!(reported["format_version"], 1);
        let statuses = reported["statuses"].as_array().expect("statuses array");
        assert_eq!(statuses.len(), 4);
        assert_eq!(statuses[0]["id"], "backlog");
        assert_eq!(statuses[0]["label"], "Backlog");
        assert_eq!(statuses[0]["enabled"], true);
        assert!(statuses[0].get("outcome").is_none());
        assert_eq!(statuses[1]["id"], "in_progress");
        assert_eq!(statuses[1]["label"], "In Progress");
        assert_eq!(statuses[2]["id"], "completed");
        assert_eq!(statuses[2]["outcome"], "completed");
        assert_eq!(statuses[3]["id"], "cancelled");
        assert_eq!(statuses[3]["outcome"], "cancelled");
        let transitions = reported["transitions"]
            .as_array()
            .expect("transitions array");
        assert_eq!(transitions.len(), 4);
        assert_eq!(transitions[0]["from"], "backlog");
        assert_eq!(transitions[0]["to"], "in_progress");
        assert_eq!(transitions[1]["from"], "in_progress");
        assert_eq!(transitions[1]["to"], "completed");
        assert_eq!(transitions[2]["from"], "in_progress");
        assert_eq!(transitions[2]["to"], "cancelled");
        assert_eq!(transitions[3]["from"], "backlog");
        assert_eq!(transitions[3]["to"], "cancelled");
        assert_eq!(reported["policy"]["require_cancel_reason"], false);
        assert_eq!(reported["policy"]["max_cancel_reason_len"], 500);
        assert_eq!(reported["locking"]["lease_seconds"], 600);
        assert_eq!(reported["locking"]["heartbeat_seconds"], 90);
        assert_eq!(reported["locking"]["recovery_grace_seconds"], 30);
    }

    #[test]
    fn task_create_lock_and_owner_read_round_trip() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "API-created task",
                    "body": "created through JSON"
                }),
            ),
            root.path(),
        )
        .expect("create task");
        let task_id = created["task"]["id"].as_i64().expect("task ID");

        let locked = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({"task_id": task_id}),
            ),
            root.path(),
        )
        .expect("acquire lock");
        let token = locked["lock_token"]
            .as_str()
            .expect("lock token")
            .to_owned();
        let owner_id = locked["owner_id"].as_str().expect("owner ID");
        let generation = locked["fencing_generation"].as_i64().expect("generation");

        let mut owner_read = request("api-test-project", "task.get", json!({"task_id": task_id}));
        owner_read.lock_token = Some(token.clone());
        assert!(execute(owner_read, root.path()).is_ok());

        // Reads ignore the lock: a non-owner client can still fetch the task.
        let non_owner_read = execute(
            request("api-test-project", "task.get", json!({"task_id": task_id})),
            root.path(),
        )
        .expect("non-owner read succeeds while locked");
        assert_eq!(non_owner_read["task"]["id"].as_i64(), Some(task_id));

        // Writes still require the lock owner's credential.
        let non_owner_write = execute(
            request(
                "api-test-project",
                "task.status.set",
                json!({"task_id": task_id, "status_id": "in_progress"}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(non_owner_write.code, "task_locked");

        let mut release = request(
            "api-test-project",
            "task.lock.release",
            json!({
                "task_id": task_id,
                "owner_id": owner_id,
                "fencing_generation": generation
            }),
        );
        release.lock_token = Some(token);
        execute(release, root.path()).expect("release lock");

        assert!(
            execute(
                request("api-test-project", "task.get", json!({"task_id": task_id})),
                root.path(),
            )
            .is_ok()
        );
    }

    #[test]
    fn locked_task_read_operations_succeed_without_token() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title": "Read-only locked task"}),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();
        let dependency = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title": "Dependency task"}),
            ),
            root.path(),
        )
        .unwrap();
        let dependency_id = dependency["task"]["id"].as_i64().unwrap();

        let grant = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({"task_id": task_id}),
            ),
            root.path(),
        )
        .unwrap();
        let token = grant["lock_token"].as_str().unwrap().to_owned();

        // The owner seeds one dependency, one external reference and one review
        // so every read-only operation below has meaningful data.
        let mut owner_dependency = request(
            "api-test-project",
            "task.dependency.add",
            json!({"task_id": task_id, "depends_on_task_id": dependency_id}),
        );
        owner_dependency.lock_token = Some(token.clone());
        execute(owner_dependency, root.path()).unwrap();
        let mut owner_reference = request(
            "api-test-project",
            "task.external-ref.add",
            json!({"task_id": task_id, "namespace": "issue", "value": "locked-1",
                "relation": "tracks", "scope": "task"}),
        );
        owner_reference.lock_token = Some(token.clone());
        execute(owner_reference, root.path()).unwrap();
        let mut owner_review = request(
            "api-test-project",
            "task.review.add",
            json!({"task_id": task_id, "review_id": "locked-review", "version_no": 1,
                "reviewer": "reviewer", "outcome": "approved", "comments": []}),
        );
        owner_review.lock_token = Some(token.clone());
        execute(owner_review, root.path()).unwrap();

        // Every read-only operation succeeds without a token while the lock is held.
        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id": task_id})),
            root.path(),
        )
        .expect("task.get");
        assert_eq!(fetched["task"]["id"].as_i64(), Some(task_id));

        let listed = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .expect("task.list");
        assert!(
            listed["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|task| task["id"].as_i64() == Some(task_id))
        );

        let versions = execute(
            request(
                "api-test-project",
                "task.version.list",
                json!({"task_id": task_id}),
            ),
            root.path(),
        )
        .expect("task.version.list");
        assert!(!versions["versions"].as_array().unwrap().is_empty());

        let history = execute(
            request(
                "api-test-project",
                "task.history.list",
                json!({"task_id": task_id}),
            ),
            root.path(),
        )
        .expect("task.history.list");
        assert!(!history["events"].as_array().unwrap().is_empty());

        let reviews = execute(
            request(
                "api-test-project",
                "task.review.list",
                json!({"task_id": task_id}),
            ),
            root.path(),
        )
        .expect("task.review.list");
        assert_eq!(reviews["reviews"].as_array().unwrap().len(), 1);

        let dependencies = execute(
            request(
                "api-test-project",
                "task.dependency.list",
                json!({"task_id": task_id}),
            ),
            root.path(),
        )
        .expect("task.dependency.list");
        assert!(
            dependencies["dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .any(|value| value.as_i64() == Some(dependency_id))
        );
        assert_eq!(dependencies["states"].as_array().unwrap().len(), 1);
        assert_eq!(dependencies["states"][0]["locked"], false);

        let references = execute(
            request(
                "api-test-project",
                "task.external-ref.list",
                json!({"task_id": task_id}),
            ),
            root.path(),
        )
        .expect("task.external-ref.list");
        assert_eq!(references["references"].as_array().unwrap().len(), 1);

        // A write without the owner token is still rejected.
        let write = execute(
            request(
                "api-test-project",
                "task.status.set",
                json!({"task_id": task_id, "status_id": "in_progress"}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(write.code, "task_locked");
    }

    /// Acquires a lock directly through the storage layer under the given
    /// owner id, simulating another process that never passes the API.
    fn acquire_lock_as(root: &tempfile::TempDir, task_id: i64, owner_id: &str) -> String {
        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .expect("open store");
        let service = crate::storage::TaskLockService::new(store, ProjectConfig::default())
            .expect("lock service");
        let actor = ActorContext::new(ActorId::new("api-test-agent").unwrap());
        service
            .acquire(TaskId::new(task_id).unwrap(), owner_id, &actor)
            .expect("acquire lock")
            .token
    }

    #[test]
    fn task_reads_report_null_lock_when_unlocked_and_after_release() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title": "Unlocked task"}),
            ),
            root.path(),
        )
        .expect("create task");
        let task_id = created["task"]["id"].as_i64().expect("task ID");

        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id": task_id})),
            root.path(),
        )
        .expect("task.get");
        assert!(fetched["task"]["lock"].is_null());

        let listed = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .expect("task.list");
        assert!(listed["tasks"][0]["lock"].is_null());

        // A released lock row must also report no lock.
        let locked = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({"task_id": task_id}),
            ),
            root.path(),
        )
        .expect("acquire lock");
        let mut release = request(
            "api-test-project",
            "task.lock.release",
            json!({
                "task_id": task_id,
                "owner_id": locked["owner_id"],
                "fencing_generation": locked["fencing_generation"]
            }),
        );
        release.lock_token = Some(locked["lock_token"].as_str().expect("token").to_owned());
        execute(release, root.path()).expect("release lock");

        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id": task_id})),
            root.path(),
        )
        .expect("task.get");
        assert!(fetched["task"]["lock"].is_null());
    }

    #[test]
    fn task_reads_report_active_lock_held_by_the_local_owner() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title": "Locally locked task"}),
            ),
            root.path(),
        )
        .expect("create task");
        let task_id = created["task"]["id"].as_i64().expect("task ID");
        let locked = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({"task_id": task_id}),
            ),
            root.path(),
        )
        .expect("acquire lock");
        let token = locked["lock_token"].as_str().expect("token").to_owned();

        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id": task_id})),
            root.path(),
        )
        .expect("task.get");
        let lock = &fetched["task"]["lock"];
        assert_eq!(lock["state"], "active");
        assert_eq!(lock["is_me"], true);
        assert_eq!(lock["owner_id"], locked["owner_id"]);
        assert_eq!(lock["fencing_generation"], 1);
        assert!(lock["expires_at"].as_i64().expect("expiry").is_positive());
        // The lock field never leaks the token or hints at one.
        let serialized = serde_json::to_string(&fetched).expect("serialize");
        assert!(!serialized.contains(&token));
        assert!(!serialized.contains("token"));

        let listed = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .expect("task.list");
        let lock = &listed["tasks"][0]["lock"];
        assert_eq!(lock["state"], "active");
        assert_eq!(lock["is_me"], true);
    }

    #[test]
    fn task_reads_report_foreign_lock_and_still_succeed() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title": "Foreign-locked task"}),
            ),
            root.path(),
        )
        .expect("create task");
        let task_id = created["task"]["id"].as_i64().expect("task ID");
        acquire_lock_as(&root, task_id, "session-foreign-owner");

        // Reads stay lock-agnostic: the foreign lock changes nothing except
        // the reported state.
        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id": task_id})),
            root.path(),
        )
        .expect("task.get succeeds under a foreign lock");
        let lock = &fetched["task"]["lock"];
        assert_eq!(lock["state"], "active");
        assert_eq!(lock["is_me"], false);
        assert_eq!(lock["owner_id"], "session-foreign-owner");
        assert_eq!(lock["fencing_generation"], 1);
        assert!(lock["expires_at"].as_i64().expect("expiry").is_positive());

        let listed = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .expect("task.list succeeds under a foreign lock");
        let entry = listed["tasks"]
            .as_array()
            .expect("tasks array")
            .iter()
            .find(|task| task["id"].as_i64() == Some(task_id))
            .expect("locked task listed");
        assert_eq!(entry["lock"]["state"], "active");
        assert_eq!(entry["lock"]["is_me"], false);
    }

    #[test]
    fn task_reads_report_expired_lock_state() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title": "Expired-lock task"}),
            ),
            root.path(),
        )
        .expect("create task");
        let task_id = created["task"]["id"].as_i64().expect("task ID");
        acquire_lock_as(&root, task_id, "session-foreign-owner");
        // The API path always uses the system clock, so the lapsed lease is
        // simulated by moving the stored expiry into the past.
        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .expect("open store");
        store
            .connection()
            .expect("connection")
            .execute(
                "UPDATE task_locks SET expires_at = 1 WHERE task_id = ?1",
                rusqlite::params![task_id],
            )
            .expect("expire the lock");

        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id": task_id})),
            root.path(),
        )
        .expect("task.get");
        let lock = &fetched["task"]["lock"];
        assert_eq!(lock["state"], "expired");
        assert_eq!(lock["expires_at"], 1);
        assert_eq!(lock["is_me"], false);

        let listed = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .expect("task.list");
        assert_eq!(listed["tasks"][0]["lock"]["state"], "expired");
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;
    use std::fs;

    fn setup_project() -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("temporary project");
        let todoing_dir = root.path().join(".todoing");
        fs::create_dir_all(&todoing_dir).expect("create project metadata");
        let mut config = ProjectConfig::default();
        // Allow reopening a completed task so the lifecycle test can complete
        // and reopen the same task.
        config
            .transitions
            .push(crate::config::StatusTransition::new("done", "in_progress"));
        // The cancel synonym needs a cancelled-outcome status to land in (D4).
        config
            .statuses
            .push(crate::config::StatusDefinition::with_outcome(
                "cancelled",
                "Cancelled",
                crate::domain::TaskOutcome::Cancelled,
            ));
        fs::write(
            todoing_dir.join("config.toml"),
            config.to_toml().expect("serialize config"),
        )
        .expect("write config");
        Store::initialize(root.path(), ProjectId::new("api-test-project").unwrap())
            .expect("initialize store");
        root
    }

    fn request(project_id: &str, operation: &str, args: Value) -> Request {
        Request {
            api_version: 1,
            request_id: Some(mutation_request_id(operation, "contract-test".into())),
            project_id: project_id.into(),
            actor_id: "contract-test-agent".into(),
            operation: operation.into(),
            args,
            lock_token: None,
        }
    }

    #[test]
    fn snapshot_verify_and_restore_are_available_through_json_api() {
        let root = setup_project();
        let snapshot = execute(
            request(
                "api-test-project",
                "store.snapshot",
                json!({"output_path": "api-snapshot.db"}),
            ),
            root.path(),
        )
        .expect("create snapshot");
        let snapshot_path = snapshot["snapshot_path"]
            .as_str()
            .expect("snapshot path")
            .to_owned();
        let checksum = snapshot["sha256"]
            .as_str()
            .expect("snapshot checksum")
            .to_owned();

        let verified = execute(
            request(
                "api-test-project",
                "store.snapshot.verify",
                json!({
                    "snapshot_path": snapshot_path,
                    "expected_sha256": checksum
                }),
            ),
            root.path(),
        )
        .expect("verify snapshot");
        assert_eq!(verified["integrity"]["integrity_check"], "ok");

        let mismatch = execute(
            request(
                "api-test-project",
                "store.snapshot.verify",
                json!({
                    "snapshot_path": snapshot_path,
                    "expected_sha256": "0".repeat(64)
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(mismatch.code, "snapshot_checksum_mismatch");

        execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title": "Must be removed by restore"}),
            ),
            root.path(),
        )
        .expect("create post-snapshot task");
        let restored = execute(
            request(
                "api-test-project",
                "store.snapshot.restore",
                json!({
                    "snapshot_path": snapshot_path,
                    "expected_sha256": checksum
                }),
            ),
            root.path(),
        )
        .expect("restore snapshot");
        assert_eq!(restored["restored"]["integrity_check"], "ok");
        assert!(
            Path::new(
                restored["safety_snapshot"]["snapshot_path"]
                    .as_str()
                    .expect("safety snapshot path")
            )
            .is_file()
        );
        let info = execute(
            request("api-test-project", "store.info", json!({})),
            root.path(),
        )
        .expect("read restored store");
        assert_eq!(info["task_count"], 0);
    }

    #[test]
    fn api_operations_cover_task_lifecycle_dependencies_versions_and_git_refs() {
        let root = setup_project();
        let info = execute(
            request("api-test-project", "store.info", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(info["task_count"], 0);
        let verified = execute(
            request("api-test-project", "store.verify", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(verified["integrity_check"], "ok");

        let first = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "First API task", "body": "initial body", "labels": ["backend"]
                }),
            ),
            root.path(),
        )
        .unwrap();
        let first_id = first["task"]["id"].as_i64().unwrap();
        assert_eq!(first["version_no"], 1);
        let second = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Second API task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let second_id = second["task"]["id"].as_i64().unwrap();

        let listed = execute(
            request(
                "api-test-project",
                "task.list",
                json!({
                    "labels": ["BACKEND"], "limit": 10
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(listed["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(listed["tasks"][0]["id"], first_id);

        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id": first_id})),
            root.path(),
        )
        .unwrap();
        assert_eq!(fetched["task"]["title"], "First API task");
        let updated = execute(request("api-test-project", "task.update", json!({
            "task_id": first_id, "patch": {"title": "Updated API task", "body": "updated body"}
        })), root.path()).unwrap();
        assert_eq!(updated["task"]["body"], "updated body");
        let status = execute(
            request(
                "api-test-project",
                "task.status.set",
                json!({
                    "task_id": first_id, "status_id": "in_progress"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(status["task"]["status_id"], "in_progress");

        let label = execute(
            request(
                "api-test-project",
                "task.label.add",
                json!({
                    "task_id": first_id, "label": "urgent"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(label["no_op"], false);
        let duplicate = execute(
            request(
                "api-test-project",
                "task.label.add",
                json!({
                    "task_id": first_id, "label": "URGENT"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(duplicate["no_op"], true);
        execute(
            request(
                "api-test-project",
                "task.label.remove",
                json!({
                    "task_id": first_id, "label": "urgent"
                }),
            ),
            root.path(),
        )
        .unwrap();

        execute(
            request(
                "api-test-project",
                "task.dependency.add",
                json!({
                    "task_id": second_id, "depends_on_task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        let dependencies = execute(
            request(
                "api-test-project",
                "task.dependency.list",
                json!({
                    "task_id": second_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(dependencies["dependencies"].as_array().unwrap().len(), 1);
        let cycle = execute(
            request(
                "api-test-project",
                "task.dependency.add",
                json!({
                    "task_id": first_id, "depends_on_task_id": second_id
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(cycle.code, "dependency_cycle");
        execute(
            request(
                "api-test-project",
                "task.dependency.remove",
                json!({
                    "task_id": second_id, "depends_on_task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();

        let version_list = execute(
            request(
                "api-test-project",
                "task.version.list",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        let versions = version_list["versions"].as_array().unwrap();
        assert!(versions.len() >= 4);
        let latest_version = versions[0]["version_no"].as_i64().unwrap();
        let version = execute(
            request(
                "api-test-project",
                "task.version.get",
                json!({
                    "task_id": first_id, "version_no": 1
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(version["version"]["version_no"], 1);
        let comparison = execute(
            request(
                "api-test-project",
                "task.version.compare",
                json!({
                    "task_id": first_id, "from_version_no": 1, "to_version_no": latest_version
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(comparison.is_object());
        let baseline = execute(
            request(
                "api-test-project",
                "task.version.approve",
                json!({
                    "task_id": first_id, "version_no": latest_version
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(baseline["baseline"]["version_no"], latest_version);

        let history = execute(
            request(
                "api-test-project",
                "task.history.list",
                json!({
                    "task_id": first_id, "limit": 100
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(history["events"].as_array().unwrap().len() >= 5);

        std::process::Command::new("git")
            .current_dir(root.path())
            .args(["init", "-q"])
            .status()
            .unwrap();
        std::process::Command::new("git")
            .current_dir(root.path())
            .args(["config", "user.email", "todoing-test@example.invalid"])
            .status()
            .unwrap();
        std::process::Command::new("git")
            .current_dir(root.path())
            .args(["config", "user.name", "Todoing Test"])
            .status()
            .unwrap();
        fs::write(root.path().join("api-commit.txt"), "test commit").unwrap();
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["add", "api-commit.txt"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["commit", "-m", "API contract test"])
                .status()
                .unwrap()
                .success()
        );
        let commit = execute(
            request(
                "api-test-project",
                "task.commit.add",
                json!({
                    "task_id": first_id, "revision": "HEAD"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(commit["commit_sha"].as_str().unwrap().len(), 40);

        let completed = execute(
            request(
                "api-test-project",
                "task.complete",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(completed["task"]["outcome"], "completed");
        // The configured done status carries the completed outcome, so the
        // terminal operation also moves the task into that column.
        assert_eq!(completed["task"]["status_id"], "done");
        let reopened = execute(
            request(
                "api-test-project",
                "task.reopen",
                json!({
                    "task_id": first_id, "target_status_id": "in_progress",
                    "reason": "rework needed"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(reopened["task"]["outcome"].is_null());
        assert_eq!(reopened["task"]["status_id"], "in_progress");

        let cancelled = execute(
            request(
                "api-test-project",
                "task.cancel",
                json!({
                    "task_id": second_id, "reason": "obsolete"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(cancelled["task"]["outcome"], "cancelled");
        let reopened = execute(
            request(
                "api-test-project",
                "task.reopen",
                json!({
                    "task_id": second_id,
                    "reason": "back in play"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(reopened["task"]["outcome"].is_null());

        let mismatch = execute(
            request("wrong-project-id", "task.list", json!({})),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(mismatch.code, "project_id_mismatch");
        let missing = execute(
            request("api-test-project", "task.get", json!({"task_id": 9999})),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(missing.code, "task_not_found");
        let bad_args = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": first_id, "unexpected": true
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(bad_args.code, "invalid_request");
    }

    #[test]
    fn api_lock_heartbeat_and_owner_write_enforcement_are_consistent() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Locked task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();
        let locked = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        let token = locked["lock_token"].as_str().unwrap().to_owned();
        let owner_id = locked["owner_id"].as_str().unwrap().to_owned();
        let generation = locked["fencing_generation"].as_i64().unwrap();

        let denied = execute(
            request(
                "api-test-project",
                "task.update",
                json!({
                    "task_id": task_id, "patch": {"title": "Unauthorized"}
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(denied.code, "task_locked");

        let mut heartbeat = request(
            "api-test-project",
            "task.lock.heartbeat",
            json!({
                "task_id": task_id, "owner_id": owner_id, "fencing_generation": generation
            }),
        );
        heartbeat.lock_token = Some(token.clone());
        let renewed = execute(heartbeat, root.path()).unwrap();
        assert!(
            renewed["expires_at"].as_i64().unwrap() > renewed["heartbeat_at"].as_i64().unwrap()
        );

        let mut owner_update = request(
            "api-test-project",
            "task.update",
            json!({
                "task_id": task_id, "patch": {"title": "Authorized"}
            }),
        );
        owner_update.lock_token = Some(token.clone());
        let updated = execute(owner_update, root.path()).unwrap();
        assert_eq!(updated["task"]["title"], "Authorized");

        let mut release = request(
            "api-test-project",
            "task.lock.release",
            json!({
                "task_id": task_id, "owner_id": owner_id, "fencing_generation": generation
            }),
        );
        release.lock_token = Some(token);
        execute(release, root.path()).unwrap();
        let final_task = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(final_task["task"]["title"], "Authorized");
    }

    #[test]
    fn api_exit_codes_are_stable_for_documented_error_classes() {
        assert_eq!(api_exit_code("invalid_request"), 2);
        assert_eq!(api_exit_code("task_not_found"), 3);
        assert_eq!(api_exit_code("task_locked"), 4);
        assert_eq!(api_exit_code("store_busy"), 5);
        assert_eq!(api_exit_code("migration_conflict"), 6);
        assert_eq!(api_exit_code("external_ref_not_found"), 3);
        assert_eq!(api_exit_code("review_version_not_found"), 3);
        assert_eq!(api_exit_code("external_ref_conflict"), 4);
        assert_eq!(api_exit_code("review_id_conflict"), 4);
        assert_eq!(api_exit_code("snapshot_checksum_mismatch"), 5);
        assert_eq!(api_exit_code("internal_error"), 70);
    }

    #[test]
    fn api_archive_restore_and_archive_state_filtering_are_consistent() {
        let root = setup_project();
        let first = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Archive candidate"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let first_id = first["task"]["id"].as_i64().unwrap();
        let second = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Active candidate"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let second_id = second["task"]["id"].as_i64().unwrap();
        execute(
            request(
                "api-test-project",
                "task.dependency.add",
                json!({
                    "task_id": second_id, "depends_on_task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();

        let archived = execute(
            request(
                "api-test-project",
                "task.archive",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(archived["no_op"], false);
        assert!(archived["task"]["archived_at"].is_string());
        // Audit attribution uses the OS principal, not the untrusted
        // envelope actor label (develop security model).
        assert_eq!(
            archived["task"]["archived_by"],
            crate::security::actor_key("api").unwrap()
        );

        let active = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(active["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(active["tasks"][0]["id"], second_id);

        let archive_view = execute(
            request(
                "api-test-project",
                "task.list",
                json!({
                    "archive_state": "archived"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(archive_view["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(archive_view["tasks"][0]["id"], first_id);

        let all = execute(
            request(
                "api-test-project",
                "task.list",
                json!({
                    "archive_state": "all"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(all["tasks"].as_array().unwrap().len(), 2);

        let dependency_state = execute(
            request(
                "api-test-project",
                "task.dependency.list",
                json!({
                    "task_id": second_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(dependency_state["dependencies"][0], first_id);
        assert_eq!(dependency_state["states"][0]["archived"], true);
        assert_eq!(dependency_state["states"][0]["locked"], false);

        let read = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(read["task"]["archived_at"], archived["task"]["archived_at"]);

        let denied = execute(
            request(
                "api-test-project",
                "task.update",
                json!({
                    "task_id": first_id, "patch": {"title": "cannot edit"}
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(denied.code, "task_archived");

        let lock_denied = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(lock_denied.code, "task_archived");

        let repeated = execute(
            request(
                "api-test-project",
                "task.archive",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(repeated["no_op"], true);

        let restored = execute(
            request(
                "api-test-project",
                "task.restore",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(restored["no_op"], false);
        assert!(restored["task"]["archived_at"].is_null());
        assert!(restored["task"]["archived_by"].is_null());

        let repeated_restore = execute(
            request(
                "api-test-project",
                "task.restore",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(repeated_restore["no_op"], true);

        let final_list = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(final_list["tasks"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn extension_operations_round_trip_references_reviews_and_final_commit() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Extension API task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();
        assert_eq!(created["task"]["revision_count"], 0);
        assert!(
            created["task"]["external_references"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        let reference = execute(
            request(
                "api-test-project",
                "task.external-ref.add",
                json!({
                    "task_id": task_id, "namespace": "openspec.change",
                    "value": "change-1", "relation": "implements", "scope": "project"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(reference["no_op"], false);
        let reference_id = reference["reference_id"].as_str().unwrap();
        let listed_refs = execute(
            request(
                "api-test-project",
                "task.external-ref.list",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(listed_refs["references"].as_array().unwrap().len(), 1);

        let comments = json!([{"path":"src/lib.rs","comment":"Review comment"}]);
        let review = execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": task_id, "review_id": "review-1", "version_no": 1,
                    "reviewer": "reviewer-a", "outcome": "changes_requested", "comments": comments
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(review["revision_count"], 1);
        assert_eq!(review["task_version_no"], 3);
        assert_eq!(review["no_op"], false);
        let repeated = execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": task_id, "review_id": "review-1", "version_no": 1,
                    "reviewer": "reviewer-a", "outcome": "changes_requested", "comments": comments
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(repeated["no_op"], true);
        assert_eq!(repeated["revision_count"], 1);
        let reviews = execute(
            request(
                "api-test-project",
                "task.review.list",
                json!({
                    "task_id": task_id, "limit": 10
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(reviews["reviews"].as_array().unwrap().len(), 1);
        assert_eq!(reviews["reviews"][0]["review_id"], "review-1");

        let removed = execute(
            request(
                "api-test-project",
                "task.external-ref.remove",
                json!({
                    "task_id": task_id, "reference_id": reference_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(removed["no_op"], false);
        let task = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(task["task"]["revision_count"], 1);
        assert!(
            task["task"]["external_references"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["config", "user.email", "todoing-test@example.invalid"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["config", "user.name", "Todoing Test"])
                .status()
                .unwrap()
                .success()
        );
        fs::write(root.path().join("final.txt"), "first").unwrap();
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["add", "final.txt"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["commit", "-m", "first final commit"])
                .status()
                .unwrap()
                .success()
        );
        let finalized = execute(
            request(
                "api-test-project",
                "task.commit.finalize",
                json!({
                    "task_id": task_id, "revision": "HEAD"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(finalized["final_commit_sha"].as_str().unwrap().len(), 40);
        assert_eq!(finalized["no_op"], false);
        let final_task = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(
            final_task["task"]["final_commit_sha"],
            finalized["final_commit_sha"]
        );
    }

    #[test]
    fn extension_operations_require_the_active_lock_owner() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Locked extension task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();

        let grant = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        let token = grant["lock_token"].as_str().unwrap().to_owned();
        let owner_id = grant["owner_id"].as_str().unwrap().to_owned();
        let generation = grant["fencing_generation"].as_i64().unwrap();

        let non_owner_get = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .expect("non-owner read succeeds while locked");
        assert_eq!(non_owner_get["task"]["id"].as_i64(), Some(task_id));
        let listed = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .unwrap();
        assert!(
            listed["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|task| { task["id"].as_i64() == Some(task_id) })
        );

        let non_owner_add = execute(
            request(
                "api-test-project",
                "task.external-ref.add",
                json!({
                    "task_id": task_id, "namespace": "issue", "value": "locked-1",
                    "relation": "tracks", "scope": "task"
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(non_owner_add.code, "task_locked");

        let mut owner_add = request(
            "api-test-project",
            "task.external-ref.add",
            json!({
                "task_id": task_id, "namespace": "issue", "value": "locked-1",
                "relation": "tracks", "scope": "task"
            }),
        );
        owner_add.lock_token = Some(token.clone());
        let reference = execute(owner_add, root.path()).unwrap();
        let reference_id = reference["reference_id"].as_str().unwrap().to_owned();

        let non_owner_list = execute(
            request(
                "api-test-project",
                "task.external-ref.list",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .expect("non-owner external-ref list succeeds while locked");
        assert_eq!(non_owner_list["references"].as_array().unwrap().len(), 1);

        let mut owner_review = request(
            "api-test-project",
            "task.review.add",
            json!({
                "task_id": task_id, "review_id": "locked-review", "version_no": 1,
                "reviewer": "reviewer", "outcome": "approved", "comments": []
            }),
        );
        owner_review.lock_token = Some(token.clone());
        execute(owner_review, root.path()).unwrap();

        let non_owner_review_add = execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": task_id, "review_id": "foreign-review", "version_no": 1,
                    "reviewer": "reviewer", "outcome": "approved", "comments": []
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(non_owner_review_add.code, "task_locked");

        let non_owner_review_list = execute(
            request(
                "api-test-project",
                "task.review.list",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .expect("non-owner review list succeeds while locked");
        assert_eq!(
            non_owner_review_list["reviews"].as_array().unwrap().len(),
            1
        );

        let mut owner_review_list = request(
            "api-test-project",
            "task.review.list",
            json!({
                "task_id": task_id
            }),
        );
        owner_review_list.lock_token = Some(token.clone());
        assert_eq!(
            execute(owner_review_list, root.path()).unwrap()["reviews"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["config", "user.email", "todoing-test@example.invalid"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["config", "user.name", "Todoing Test"])
                .status()
                .unwrap()
                .success()
        );
        fs::write(root.path().join("locked-final.txt"), "final").unwrap();
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["add", "locked-final.txt"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["commit", "-m", "locked final commit"])
                .status()
                .unwrap()
                .success()
        );

        let non_owner_finalize = execute(
            request(
                "api-test-project",
                "task.commit.finalize",
                json!({
                    "task_id": task_id, "revision": "HEAD"
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(non_owner_finalize.code, "task_locked");

        let mut owner_finalize = request(
            "api-test-project",
            "task.commit.finalize",
            json!({
                "task_id": task_id, "revision": "HEAD"
            }),
        );
        owner_finalize.lock_token = Some(token.clone());
        execute(owner_finalize, root.path()).unwrap();

        let non_owner_remove = execute(
            request(
                "api-test-project",
                "task.external-ref.remove",
                json!({
                    "task_id": task_id, "reference_id": reference_id
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(non_owner_remove.code, "task_locked");

        let mut owner_remove = request(
            "api-test-project",
            "task.external-ref.remove",
            json!({
                "task_id": task_id, "reference_id": reference_id
            }),
        );
        owner_remove.lock_token = Some(token.clone());
        execute(owner_remove, root.path()).unwrap();

        let mut release = request(
            "api-test-project",
            "task.lock.release",
            json!({
                "task_id": task_id, "owner_id": owner_id,
                "fencing_generation": generation
            }),
        );
        release.lock_token = Some(token);
        execute(release, root.path()).unwrap();
    }

    #[test]
    fn extension_error_codes_are_stable_in_api_responses() {
        let root = setup_project();
        let first = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "First error-contract task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let first_id = first["task"]["id"].as_i64().unwrap();
        let second = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Second error-contract task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let second_id = second["task"]["id"].as_i64().unwrap();

        execute(
            request(
                "api-test-project",
                "task.external-ref.add",
                json!({
                    "task_id": first_id, "namespace": "openspec.change",
                    "value": "unique-change", "relation": "implements", "scope": "project"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let reference_conflict = execute(
            request(
                "api-test-project",
                "task.external-ref.add",
                json!({
                    "task_id": second_id, "namespace": "openspec.change",
                    "value": "unique-change", "relation": "implements", "scope": "project"
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(reference_conflict.code, "external_ref_conflict");

        execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": first_id, "review_id": "stable-review", "version_no": 1,
                    "reviewer": "reviewer-a", "outcome": "approved", "comments": []
                }),
            ),
            root.path(),
        )
        .unwrap();
        let review_conflict = execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": first_id, "review_id": "stable-review", "version_no": 1,
                    "reviewer": "reviewer-a", "outcome": "changes_requested", "comments": []
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(review_conflict.code, "review_id_conflict");

        let missing_version = execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": first_id, "review_id": "missing-version", "version_no": 999,
                    "reviewer": "reviewer-a", "outcome": "approved", "comments": []
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(missing_version.code, "review_version_not_found");

        let missing_reference = execute(
            request(
                "api-test-project",
                "task.external-ref.remove",
                json!({
                    "task_id": first_id, "reference_id": "missing-reference"
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(missing_reference.code, "external_ref_not_found");
    }
    #[test]
    fn group_operations_are_available_through_json_api() {
        let root = setup_project();
        let call = |operation: &str, args: Value| {
            execute(request("api-test-project", operation, args), root.path())
        };
        let first_id = call("task.create", json!({"title": "First"})).unwrap()["task"]["id"]
            .as_i64()
            .unwrap();
        let second_id = call("task.create", json!({"title": "Second"})).unwrap()["task"]["id"]
            .as_i64()
            .unwrap();

        let create_args = json!({
            "group_id": "g-1",
            "title": "Queue",
            "goal": "Ship it",
            "done_when": "Everything is done"
        });
        let created = call("group.create", create_args.clone()).unwrap();
        assert_eq!(created["group"]["id"], "g-1");
        assert_eq!(created["group"]["state"]["status"], "empty");
        assert_eq!(created["group"]["state"]["total"], 0);

        let duplicate = call("group.create", create_args).unwrap_err();
        assert_eq!(duplicate.code, "group_already_exists");
        assert!(
            duplicate.details["hint"]
                .as_str()
                .unwrap()
                .contains("group ls"),
            "duplicate hint must point at the group list"
        );
        assert_eq!(api_exit_code("group_already_exists"), 4);

        let listed = call("group.list", json!({})).unwrap();
        assert_eq!(listed["groups"].as_array().unwrap().len(), 1);
        let single = call("group.get", json!({"group_id": "g-1"})).unwrap();
        assert_eq!(single["group"]["id"], "g-1");
        let missing = call("group.get", json!({"group_id": "nope"})).unwrap_err();
        assert_eq!(missing.code, "group_not_found");
        assert_eq!(api_exit_code("group_not_found"), 3);

        let added = call(
            "group.member.add",
            json!({"group_id": "g-1", "task_id": first_id, "position": 0, "reason": "join"}),
        )
        .unwrap();
        assert_eq!(added["no_op"], false);
        assert_eq!(added["group"]["members"][0]["reason"], "join");
        assert_eq!(added["group"]["state"]["status"], "pending");
        let task = call("task.get", json!({"task_id": first_id})).unwrap();
        assert_eq!(task["task"]["group_id"], "g-1");

        let again = call(
            "group.member.add",
            json!({"group_id": "g-1", "task_id": first_id, "position": 5, "reason": "join"}),
        )
        .unwrap();
        assert_eq!(again["no_op"], true);

        call(
            "group.create",
            json!({"group_id": "g-2", "title": "Other", "goal": "G2", "done_when": "D2"}),
        )
        .unwrap();
        let conflict = call(
            "group.member.add",
            json!({"group_id": "g-2", "task_id": first_id, "position": 0, "reason": "steal"}),
        )
        .unwrap_err();
        assert_eq!(conflict.code, "group_member_conflict");
        assert_eq!(api_exit_code("group_member_conflict"), 2);

        let blank = call(
            "group.member.add",
            json!({"group_id": "g-2", "task_id": second_id, "position": 0, "reason": "   "}),
        )
        .unwrap_err();
        assert_eq!(blank.code, "group_reason_required");
        assert_eq!(api_exit_code("group_reason_required"), 2);
        // An omitted reason is rejected with the same code, not invalid_request.
        let omitted = call(
            "group.member.add",
            json!({"group_id": "g-2", "task_id": second_id, "position": 0}),
        )
        .unwrap_err();
        assert_eq!(omitted.code, "group_reason_required");

        call(
            "group.member.add",
            json!({"group_id": "g-1", "task_id": second_id, "position": 1, "reason": "join"}),
        )
        .unwrap();
        let moved = call(
            "group.member.move",
            json!({"group_id": "g-1", "task_id": second_id, "position": 0, "reason": "promote"}),
        )
        .unwrap();
        assert_eq!(moved["group"]["members"][0]["task_id"], second_id);
        let not_member = call(
            "group.member.move",
            json!({"group_id": "g-1", "task_id": 999999, "position": 0, "reason": "x"}),
        )
        .unwrap_err();
        assert_eq!(not_member.code, "group_member_not_found");
        assert_eq!(api_exit_code("group_member_not_found"), 3);

        for index in 0..2 {
            call(
                "group.link.add",
                json!({
                    "group_id": "g-1",
                    "kind": "document",
                    "path": format!("docs/{index}.md"),
                    "answers": "answers",
                    "open_when": "open when",
                    "required": true,
                    "reason": "needed"
                }),
            )
            .unwrap();
        }
        let limit = call(
            "group.link.add",
            json!({
                "group_id": "g-1",
                "kind": "url",
                "path": "https://example.com",
                "answers": "answers",
                "open_when": "open when",
                "required": true,
                "reason": "needed"
            }),
        )
        .unwrap_err();
        assert_eq!(limit.code, "group_required_link_limit");
        assert_eq!(api_exit_code("group_required_link_limit"), 4);

        let link_id =
            call("group.get", json!({"group_id": "g-1"})).unwrap()["group"]["links"][0]["id"]
                .as_str()
                .unwrap()
                .to_owned();
        let removed_link = call(
            "group.link.remove",
            json!({"group_id": "g-1", "link_id": link_id, "reason": "obsolete"}),
        )
        .unwrap();
        assert_eq!(removed_link["group"]["links"].as_array().unwrap().len(), 1);
        let missing_link = call(
            "group.link.remove",
            json!({"group_id": "g-1", "link_id": "l-none", "reason": "x"}),
        )
        .unwrap_err();
        assert_eq!(missing_link.code, "group_link_not_found");
        assert_eq!(api_exit_code("group_link_not_found"), 3);

        let left = call(
            "group.member.remove",
            json!({"group_id": "g-1", "task_id": second_id, "reason": "left"}),
        )
        .unwrap();
        assert_eq!(left["group"]["members"].as_array().unwrap().len(), 1);
        let updated = call(
            "group.update",
            json!({"group_id": "g-1", "title": "New title", "reason": "rename"}),
        )
        .unwrap();
        assert_eq!(updated["group"]["title"], "New title");
        let blank_update = call(
            "group.update",
            json!({"group_id": "g-1", "title": "X", "reason": " "}),
        )
        .unwrap_err();
        assert_eq!(blank_update.code, "group_reason_required");
        let missing_update_reason = call(
            "group.update",
            json!({"group_id": "g-1", "title": "No reason"}),
        )
        .unwrap_err();
        assert_eq!(missing_update_reason.code, "group_reason_required");

        // With no filters every group is reported, including `g-2`, which
        // never received a member: a goal must be visible before its first
        // member joins (Q5).
        let listed = call("task.list", json!({})).unwrap();
        let mut listed_ids: Vec<String> = listed["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| group["id"].as_str().unwrap().to_owned())
            .collect();
        listed_ids.sort();
        assert_eq!(listed_ids, vec!["g-1", "g-2"]);
        // A filter selects groups by their members and never trims the
        // selected group: "first" matches the only member of g-1.
        let filtered = call("task.list", json!({"query": "first"})).unwrap();
        let filtered_groups = filtered["groups"].as_array().unwrap();
        assert_eq!(filtered_groups.len(), 1);
        assert_eq!(filtered_groups[0]["id"], "g-1");
        assert_eq!(filtered_groups[0]["members"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn unknown_group_operation_names_are_rejected_with_invalid_request() {
        let root = setup_project();
        // A 2.0.4 binary does not know the group names; every unknown name
        // (including `group.*`) fails with invalid_request and exit code 2.
        let error = execute(
            request("api-test-project", "group.bogus", json!({})),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(error.code, "invalid_request");
        assert_eq!(api_exit_code(error.code), 2);
        // The new binary accepts the nine names; an empty store lists none.
        let listed = execute(
            request("api-test-project", "group.list", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(listed["groups"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn group_errors_map_to_http_statuses() {
        let root = setup_project();
        let send = |operation: &str, args: Value| {
            let input = json!({
                "api_version": 1,
                "request_id": "http-test",
                "project_id": "api-test-project",
                "actor_id": "http-agent",
                "operation": operation,
                "args": args
            })
            .to_string();
            handle(&input, root.path())
        };
        let (status, body) = send("group.get", json!({"group_id": "nope"}));
        assert_eq!(status, 404);
        assert_eq!(body["code"], "group_not_found");
        send(
            "group.create",
            json!({"group_id": "g-1", "title": "T", "goal": "G", "done_when": "D"}),
        );
        let (status, body) = send(
            "group.create",
            json!({"group_id": "g-1", "title": "T", "goal": "G", "done_when": "D"}),
        );
        assert_eq!(status, 409);
        assert_eq!(body["code"], "group_already_exists");
        let (status, body) = send(
            "group.update",
            json!({"group_id": "g-1", "title": "X", "reason": " "}),
        );
        assert_eq!(status, 400);
        assert_eq!(body["code"], "group_reason_required");
        // A member conflict stays a 409 on the HTTP transport even though the
        // CLI and `todoing api` exit with code 2.
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title": "Grouped"}),
            ),
            root.path(),
        )
        .expect("create task");
        let task_id = created["task"]["id"].as_i64().expect("task id");
        send(
            "group.member.add",
            json!({"group_id": "g-1", "task_id": task_id, "position": 0, "reason": "join"}),
        );
        send(
            "group.create",
            json!({"group_id": "g-2", "title": "T", "goal": "G", "done_when": "D"}),
        );
        let (status, body) = send(
            "group.member.add",
            json!({"group_id": "g-2", "task_id": task_id, "position": 0, "reason": "steal"}),
        );
        assert_eq!(status, 409);
        assert_eq!(body["code"], "group_member_conflict");
    }

    #[test]
    fn task_list_reports_groups_only_when_groups_exist_and_filters_select_them() {
        let root = setup_project();
        let call = |operation: &str, args: Value| {
            execute(request("api-test-project", operation, args), root.path())
        };
        let plain = call("task.list", json!({})).unwrap();
        assert!(
            plain.get("groups").is_none(),
            "no groups property without groups"
        );

        let first_id = call("task.create", json!({"title": "First"})).unwrap()["task"]["id"]
            .as_i64()
            .unwrap();
        let second_id = call("task.create", json!({"title": "Second"})).unwrap()["task"]["id"]
            .as_i64()
            .unwrap();
        let third_id = call("task.create", json!({"title": "Third"})).unwrap()["task"]["id"]
            .as_i64()
            .unwrap();
        call(
            "task.status.set",
            json!({"task_id": second_id, "status_id": "in_progress"}),
        )
        .unwrap();
        call(
            "group.create",
            json!({"group_id": "g-1", "title": "Queue", "goal": "G", "done_when": "D"}),
        )
        .unwrap();
        for (index, task_id) in [first_id, second_id, third_id].into_iter().enumerate() {
            call(
                "group.member.add",
                json!({"group_id": "g-1", "task_id": task_id, "position": index as i64, "reason": "join"}),
            )
            .unwrap();
        }

        let listed = call("task.list", json!({})).unwrap();
        let groups = listed["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0]["goal"], "G");
        assert_eq!(groups[0]["done_when"], "D");
        assert_eq!(groups[0]["members"].as_array().unwrap().len(), 3);

        // A status filter selects the group but never trims its member list.
        let filtered = call("task.list", json!({"status_id": "in_progress"})).unwrap();
        let groups = filtered["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0]["members"].as_array().unwrap().len(), 3);

        // A filter with no matching member omits the group entirely.
        let filtered = call("task.list", json!({"query": "no-such-task"})).unwrap();
        assert!(filtered.get("groups").is_none());

        // limit and reverse affect only the tasks array.
        let paged = call("task.list", json!({"limit": 1, "reverse": true})).unwrap();
        assert_eq!(paged["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(paged["groups"][0]["members"].as_array().unwrap().len(), 3);
    }
}

#[cfg(test)]
mod cancel_reason_tests {
    use super::*;
    use std::fs;

    fn setup_project() -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("temporary project");
        let todoing_dir = root.path().join(".todoing");
        fs::create_dir_all(&todoing_dir).expect("create project metadata");
        // No [policy] section: legacy configs must keep working with the new defaults.
        fs::write(
            todoing_dir.join("config.toml"),
            r#"format_version = 1

[[statuses]]
id = "todo"
label = "To Do"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"

[[statuses]]
id = "blocked"
label = "Blocked"
enabled = false

[[transitions]]
from = "todo"
to = "cancelled"
"#,
        )
        .expect("write config");
        Store::initialize(root.path(), ProjectId::new("api-test-project").unwrap())
            .expect("initialize store");
        root
    }

    fn request(operation: &str, args: Value) -> Request {
        Request {
            api_version: 1,
            request_id: Some(mutation_request_id(operation, "cancel-reason-test".into())),
            project_id: "api-test-project".into(),
            actor_id: "cancel-reason-agent".into(),
            operation: operation.into(),
            args,
            lock_token: None,
        }
    }

    fn create_task(root: &std::path::Path, title: &str) -> i64 {
        let created =
            execute(request("task.create", json!({"title": title})), root).expect("create task");
        created["task"]["id"].as_i64().expect("task id")
    }

    #[test]
    fn task_cancel_requires_non_empty_reason() {
        let root = setup_project();
        let task_id = create_task(root.path(), "cancel via api");

        let missing = execute(
            request("task.cancel", json!({"task_id": task_id})),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(missing.code, "reason_required");
        assert_ne!(missing.code, "cancel_reason_required");
        let hint = missing.hint.as_deref().expect("hint");
        assert!(hint.contains("reason"), "hint names the field: {hint}");

        let blank = execute(
            request("task.cancel", json!({"task_id": task_id, "reason": "   "})),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(blank.code, "reason_required");

        let cancelled = execute(
            request(
                "task.cancel",
                json!({"task_id": task_id, "reason": "obsolete"}),
            ),
            root.path(),
        )
        .expect("cancel with reason");
        assert_eq!(cancelled["task"]["outcome"], "cancelled");
    }

    #[test]
    fn task_status_set_to_cancelled_status_requires_reason() {
        let root = setup_project();
        let task_id = create_task(root.path(), "status path");

        // Mirrors the payload the Kanban UI server sends for a drag without a reason.
        let missing = execute(
            request(
                "task.status.set",
                json!({"task_id": task_id, "status_id": "cancelled", "reason": null}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(missing.code, "reason_required");
        assert!(
            missing
                .hint
                .as_deref()
                .unwrap_or_default()
                .contains("reason")
        );

        let cancelled = execute(
            request(
                "task.status.set",
                json!({"task_id": task_id, "status_id": "cancelled", "reason": "dragged with reason"}),
            ),
            root.path(),
        )
        .expect("status set with reason");
        assert_eq!(cancelled["task"]["outcome"], "cancelled");
        assert_eq!(cancelled["task"]["status_id"], "cancelled");
    }

    #[test]
    fn task_create_defaults_to_the_first_enabled_status() {
        let root = setup_project();
        let created = execute(
            request("task.create", json!({"title": "default status"})),
            root.path(),
        )
        .expect("create without status_id");
        assert_eq!(created["task"]["status_id"], "todo");
    }

    #[test]
    fn task_create_with_unknown_or_disabled_status_is_invalid_status() {
        let root = setup_project();
        for status in ["nope", "blocked"] {
            let error = execute(
                request(
                    "task.create",
                    json!({"title": "bad status", "status_id": status}),
                ),
                root.path(),
            )
            .unwrap_err();
            assert_eq!(error.code, "invalid_status", "status {status}");
        }
    }

    #[test]
    fn task_create_in_cancelled_status_requires_and_records_reason() {
        let root = setup_project();
        let missing = execute(
            request(
                "task.create",
                json!({"title": "born cancelled", "status_id": "cancelled"}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(missing.code, "reason_required");
        assert!(
            missing
                .hint
                .as_deref()
                .unwrap_or_default()
                .contains("reason")
        );

        let created = execute(
            request(
                "task.create",
                json!({"title": "born cancelled", "status_id": "cancelled", "reason": "obsolete"}),
            ),
            root.path(),
        )
        .expect("create cancelled task with reason");
        assert_eq!(created["task"]["outcome"], "cancelled");

        let history = execute(
            request(
                "task.history.list",
                json!({"task_id": created["task"]["id"]}),
            ),
            root.path(),
        )
        .expect("history");
        let entry = history["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["operation"] == "task.create")
            .expect("creation event");
        let details: Value = serde_json::from_str(entry["details_json"].as_str().unwrap()).unwrap();
        assert_eq!(details["reason"], "obsolete");
    }
}

#[cfg(test)]
mod status_contract_tests {
    use super::*;
    use std::fs;

    const FULL_CONFIG: &str = r#"format_version = 1

[[statuses]]
id = "todo"
label = "To Do"

[[statuses]]
id = "in_progress"
label = "In Progress"

[[statuses]]
id = "done"
label = "Done"
outcome = "completed"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"
"#;

    const NO_COMPLETED_CONFIG: &str = r#"format_version = 1

[[statuses]]
id = "todo"
label = "To Do"

[[statuses]]
id = "in_progress"
label = "In Progress"
"#;

    fn setup_project(config: &str) -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("temporary project");
        let todoing_dir = root.path().join(".todoing");
        fs::create_dir_all(&todoing_dir).expect("create project metadata");
        fs::write(todoing_dir.join("config.toml"), config).expect("write config");
        Store::initialize(root.path(), ProjectId::new("api-test-project").unwrap())
            .expect("initialize store");
        root
    }

    fn request(operation: &str, args: Value) -> Request {
        Request {
            api_version: 1,
            request_id: Some(mutation_request_id(
                operation,
                "status-contract-test".into(),
            )),
            project_id: "api-test-project".into(),
            actor_id: "status-contract-agent".into(),
            operation: operation.into(),
            args,
            lock_token: None,
        }
    }

    fn call(root: &std::path::Path, operation: &str, args: Value) -> Result<Value, ApiError> {
        execute(request(operation, args), root)
    }

    fn create_task(root: &std::path::Path, title: &str) -> i64 {
        let created = call(root, "task.create", json!({"title": title})).expect("create task");
        created["task"]["id"].as_i64().expect("task id")
    }

    fn history_operations(root: &std::path::Path, task_id: i64) -> Vec<String> {
        let history =
            call(root, "task.history.list", json!({"task_id": task_id})).expect("history result");
        history["events"]
            .as_array()
            .expect("events array")
            .iter()
            .map(|entry| entry["operation"].as_str().expect("operation").to_owned())
            .collect()
    }

    // 1.3.1 Every synonym writes history under the base operation name.
    #[test]
    fn task_status_set_base_operation_and_synonym_operations_share_one_path() {
        let root = setup_project(FULL_CONFIG);
        let task_id = create_task(root.path(), "one path");

        let completed =
            call(root.path(), "task.complete", json!({"task_id": task_id})).expect("complete");
        assert_eq!(completed["task"]["status_id"], "done");
        assert_eq!(completed["task"]["outcome"], "completed");

        let reopened = call(
            root.path(),
            "task.reopen",
            json!({"task_id": task_id, "reason": "back to work"}),
        )
        .expect("reopen");
        assert_eq!(reopened["task"]["status_id"], "todo");
        assert!(reopened["task"]["outcome"].is_null());

        let cancelled = call(
            root.path(),
            "task.cancel",
            json!({"task_id": task_id, "reason": "obsolete"}),
        )
        .expect("cancel");
        assert_eq!(cancelled["task"]["status_id"], "cancelled");
        assert_eq!(cancelled["task"]["outcome"], "cancelled");

        let reopened_again = call(
            root.path(),
            "task.reopen",
            json!({"task_id": task_id, "reason": "second round"}),
        )
        .expect("reopen again");
        assert_eq!(reopened_again["task"]["status_id"], "todo");

        let moved = call(
            root.path(),
            "task.status.set",
            json!({"task_id": task_id, "status_id": "in_progress"}),
        )
        .expect("status set");
        assert_eq!(moved["task"]["status_id"], "in_progress");

        // Rejected moves are recorded under the base operation too.
        let rejected = call(
            root.path(),
            "task.status.set",
            json!({"task_id": task_id, "status_id": "todo"}),
        )
        .unwrap_err();
        assert_eq!(rejected.code, "reason_required");

        let operations = history_operations(root.path(), task_id);
        // Creation is its own entry; every status-pipeline event (including
        // the rejected one) must carry the base operation name (D1).
        let status_operations: Vec<&String> = operations
            .iter()
            .filter(|operation| operation.as_str() != "task.create")
            .collect();
        assert_eq!(status_operations.len(), 6, "history: {operations:?}");
        for operation in status_operations {
            assert_eq!(
                operation, "task.status.set",
                "synonym history must carry the base operation name"
            );
        }
    }

    // 1.3.2 The reason refusal names the `reason` field and never the old code.
    #[test]
    fn reason_refusals_carry_hint_naming_the_reason_field() {
        let root = setup_project(FULL_CONFIG);
        let task_id = create_task(root.path(), "hinted refusal");

        let cancel_missing =
            call(root.path(), "task.cancel", json!({"task_id": task_id})).unwrap_err();
        assert_eq!(cancel_missing.code, "reason_required");
        let hint = cancel_missing
            .hint
            .as_deref()
            .expect("reason_required hint");
        assert!(hint.contains("reason"), "hint must name the field: {hint}");

        let forward = call(
            root.path(),
            "task.status.set",
            json!({"task_id": task_id, "status_id": "in_progress"}),
        )
        .expect("forward");
        assert_eq!(forward["task"]["status_id"], "in_progress");
        let backward_missing = call(
            root.path(),
            "task.status.set",
            json!({"task_id": task_id, "status_id": "todo"}),
        )
        .unwrap_err();
        assert_eq!(backward_missing.code, "reason_required");
        assert!(
            backward_missing
                .hint
                .as_deref()
                .unwrap_or_default()
                .contains("reason")
        );
        assert_ne!(cancel_missing.code, "cancel_reason_required");
        assert_ne!(backward_missing.code, "cancel_reason_required");
    }

    // 1.3.3 Terminal synonyms fail loudly when the outcome status is missing.
    #[test]
    fn task_complete_without_completed_status_is_rejected_with_target_status_unavailable() {
        let root = setup_project(NO_COMPLETED_CONFIG);
        let task_id = create_task(root.path(), "no done status");

        let error = call(root.path(), "task.complete", json!({"task_id": task_id})).unwrap_err();
        assert_eq!(error.code, "target_status_unavailable");
        let hint = error
            .hint
            .as_deref()
            .expect("target_status_unavailable hint");
        assert!(
            hint.contains("[[statuses]]"),
            "hint names the entry: {hint}"
        );
        assert!(hint.contains("todo"), "hint lists enabled statuses: {hint}");
        let task = call(root.path(), "task.get", json!({"task_id": task_id})).expect("get")["task"]
            .clone();
        assert_eq!(task["status_id"], "todo");
        assert!(task["outcome"].is_null());
    }

    #[test]
    fn task_reopen_without_nonterminal_status_is_rejected_with_target_status_unavailable() {
        let root = setup_project(
            r#"format_version = 1

[[statuses]]
id = "done"
label = "Done"
outcome = "completed"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"
"#,
        );
        let task_id = create_task(root.path(), "born done");
        // The first enabled status is terminal, so the task is born done.
        let born = call(root.path(), "task.get", json!({"task_id": task_id})).expect("get")["task"]
            .clone();
        assert_eq!(born["status_id"], "done");

        let error = call(
            root.path(),
            "task.reopen",
            json!({"task_id": task_id, "reason": "need it back"}),
        )
        .unwrap_err();
        assert_eq!(error.code, "target_status_unavailable");
        assert!(
            error
                .hint
                .as_deref()
                .unwrap_or_default()
                .contains("[[statuses]]")
        );

        // An explicit target that carries an outcome is rejected the same way.
        let targeted = call(
            root.path(),
            "task.reopen",
            json!({"task_id": task_id, "target_status_id": "done", "reason": "need it back"}),
        )
        .unwrap_err();
        assert_eq!(targeted.code, "target_status_unavailable");
    }

    // 1.3.4 Reopen accepts a reason, requires it for terminal tasks, and
    // honors an explicit non-outcome target.
    #[test]
    fn task_reopen_accepts_reason_and_requires_it_for_terminal_tasks() {
        let root = setup_project(FULL_CONFIG);
        let task_id = create_task(root.path(), "reopen flow");
        call(root.path(), "task.complete", json!({"task_id": task_id})).expect("complete");

        let missing = call(root.path(), "task.reopen", json!({"task_id": task_id})).unwrap_err();
        assert_eq!(missing.code, "reason_required");
        assert!(
            missing
                .hint
                .as_deref()
                .unwrap_or_default()
                .contains("reason")
        );

        let reopened = call(
            root.path(),
            "task.reopen",
            json!({"task_id": task_id, "reason": "  second chance  "}),
        )
        .expect("reopen with reason");
        assert!(reopened["task"]["outcome"].is_null());
        assert_eq!(reopened["task"]["status_id"], "todo");

        let history = call(
            root.path(),
            "task.history.list",
            json!({"task_id": task_id}),
        )
        .expect("history");
        let entry = history["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| {
                entry["operation"] == "task.status.set"
                    && entry["outcome"] == "succeeded"
                    && serde_json::from_str::<Value>(entry["details_json"].as_str().unwrap())
                        .map(|details| details["reason"] == json!("second chance"))
                        .unwrap_or(false)
            })
            .expect("reopen reason in history");
        let _ = entry;

        // An explicit enabled target without an outcome is honored.
        call(root.path(), "task.complete", json!({"task_id": task_id})).expect("complete again");
        let targeted = call(
            root.path(),
            "task.reopen",
            json!({"task_id": task_id, "target_status_id": "in_progress", "reason": "to work"}),
        )
        .expect("reopen at explicit target");
        assert_eq!(targeted["task"]["status_id"], "in_progress");
        assert!(targeted["task"]["outcome"].is_null());
    }

    // 1.3.5 store.info carries the shared status hint.
    #[test]
    fn store_info_config_includes_status_hint() {
        let root = setup_project(FULL_CONFIG);
        let info = call(root.path(), "store.info", json!({})).expect("store.info");
        let hint = &info["config"]["status_hint"];
        let statuses = hint["statuses"].as_array().expect("statuses");
        let ids: Vec<&str> = statuses
            .iter()
            .map(|status| status["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["todo", "in_progress", "done", "cancelled"]);
        assert!(statuses[0]["outcome"].is_null());
        assert_eq!(statuses[0]["enabled"], true);
        assert_eq!(statuses[2]["outcome"], "completed");
        assert_eq!(hint["synonyms"]["complete"], "done");
        assert_eq!(hint["synonyms"]["cancel"], "cancelled");
        assert_eq!(hint["synonyms"]["reopen"], "todo");
        assert!(hint["next"].as_str().unwrap().contains("todoing complete"));
    }

    // 1.3.6 Task objects always carry the integer `returns`.
    #[test]
    fn task_objects_carry_returns_integer() {
        let root = setup_project(FULL_CONFIG);
        let task_id = create_task(root.path(), "returns projection");

        let got = call(root.path(), "task.get", json!({"task_id": task_id})).expect("get");
        assert_eq!(got["task"]["returns"], 0);
        let listed = call(root.path(), "task.list", json!({})).expect("list");
        assert_eq!(listed["tasks"][0]["returns"], 0);

        call(
            root.path(),
            "task.status.set",
            json!({"task_id": task_id, "status_id": "in_progress"}),
        )
        .expect("forward");
        call(
            root.path(),
            "task.status.set",
            json!({"task_id": task_id, "status_id": "todo", "reason": "backlog grooming"}),
        )
        .expect("backward with reason");

        let got = call(root.path(), "task.get", json!({"task_id": task_id})).expect("get");
        assert_eq!(got["task"]["returns"], 1);
        let listed = call(root.path(), "task.list", json!({})).expect("list");
        assert_eq!(listed["tasks"][0]["returns"], 1);
    }

    // 1.3.7 Status-pipeline refusals carry hints; unrelated errors stay clean.
    #[test]
    fn status_pipeline_errors_carry_optional_hint() {
        let root = setup_project(FULL_CONFIG);
        let task_id = create_task(root.path(), "hinted errors");

        let reason = call(root.path(), "task.cancel", json!({"task_id": task_id})).unwrap_err();
        assert_eq!(reason.code, "reason_required");
        assert!(reason.hint.is_some());

        let invalid = call(
            root.path(),
            "task.status.set",
            json!({"task_id": task_id, "status_id": "nope"}),
        )
        .unwrap_err();
        assert_eq!(invalid.code, "invalid_status");
        assert!(invalid.hint.is_some());

        call(root.path(), "task.complete", json!({"task_id": task_id})).expect("complete");
        let terminal = call(
            root.path(),
            "task.status.set",
            json!({"task_id": task_id, "status_id": "in_progress"}),
        )
        .unwrap_err();
        assert_eq!(terminal.code, "task_terminal");
        assert!(
            terminal
                .hint
                .as_deref()
                .unwrap_or_default()
                .contains("todoing reopen")
        );

        let unavailable = call(
            root.path(),
            "task.reopen",
            json!({"task_id": task_id, "target_status_id": "done", "reason": "x"}),
        )
        .unwrap_err();
        assert_eq!(unavailable.code, "target_status_unavailable");
        assert!(unavailable.hint.is_some());

        call(
            root.path(),
            "task.reopen",
            json!({"task_id": task_id, "reason": "y"}),
        )
        .expect("reopen");
        call(root.path(), "task.archive", json!({"task_id": task_id})).expect("archive");
        let archived = call(
            root.path(),
            "task.status.set",
            json!({"task_id": task_id, "status_id": "todo"}),
        )
        .unwrap_err();
        assert_eq!(archived.code, "task_archived");
        assert!(
            archived
                .hint
                .as_deref()
                .unwrap_or_default()
                .contains("todoing restore")
        );

        // Errors outside the status pipeline stay hint-free.
        let missing = call(root.path(), "task.get", json!({"task_id": 9999})).unwrap_err();
        assert_eq!(missing.code, "task_not_found");
        assert!(missing.hint.is_none());
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_snapshot_requires_distinct_one_hop_sink_configuration() {
        assert!(valid_fallback_snapshot(&json!({
            "sink_id": "primary",
            "fallback": {
                "sink_id": "secondary",
                "recipient_snapshot": {"sink_id": "secondary", "chat_id": "42"}
            }
        })));
        assert!(!valid_fallback_snapshot(&json!({
            "sink_id": "primary",
            "fallback": {
                "sink_id": "primary",
                "recipient_snapshot": {"sink_id": "primary"}
            }
        })));
        assert!(!valid_fallback_snapshot(&json!({
            "sink_id": "primary",
            "fallback": {
                "sink_id": "secondary",
                "recipient_snapshot": {
                    "sink_id": "secondary",
                    "fallback": {
                        "sink_id": "tertiary",
                        "recipient_snapshot": {"sink_id": "tertiary"}
                    }
                }
            }
        })));
    }
    use std::fs;

    fn setup_project() -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("temporary project");
        let todoing_dir = root.path().join(".todoing");
        fs::create_dir_all(&todoing_dir).expect("create project metadata");
        let mut config = ProjectConfig::default();
        // Allow reopening a completed task so the lifecycle test can complete
        // and reopen the same task.
        config
            .transitions
            .push(crate::config::StatusTransition::new("done", "in_progress"));
        // The cancel synonym needs a cancelled-outcome status to land in (D4).
        config
            .statuses
            .push(crate::config::StatusDefinition::with_outcome(
                "cancelled",
                "Cancelled",
                crate::domain::TaskOutcome::Cancelled,
            ));
        fs::write(
            todoing_dir.join("config.toml"),
            config.to_toml().expect("serialize config"),
        )
        .expect("write config");
        Store::initialize(root.path(), ProjectId::new("api-test-project").unwrap())
            .expect("initialize store");
        root
    }

    fn request(project_id: &str, operation: &str, args: Value) -> Request {
        static NEXT_REQUEST_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let sequence = NEXT_REQUEST_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Request {
            api_version: 1,
            request_id: Some(format!("00000000-0000-4000-8000-{sequence:012x}")),
            project_id: project_id.into(),
            actor_id: "api-test-agent".into(),
            operation: operation.into(),
            args,
            lock_token: None,
        }
    }

    #[test]
    fn api_capabilities_advertise_the_active_contract_and_delivery_features() {
        let root = setup_project();
        let capabilities = execute(
            request("api-test-project", "api.capabilities", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(capabilities["api_version"], 1);
        assert_eq!(capabilities["schema_version"], 20);
        assert_eq!(capabilities["operation_schemas"]["version"], 1);
        assert_eq!(capabilities["response_schemas"]["version"], 1);
        assert_eq!(capabilities["recurrence_grammar_version"], "1");
        assert_eq!(
            capabilities["response_schemas"]["index"],
            "docs/api/v1/operation-responses.schema.json"
        );
        assert_eq!(capabilities["features"]["request_idempotency"], true);
        assert_eq!(
            capabilities["features"]["idempotency_scope"],
            "project_client_type_os_actor_operation_request_id"
        );
        assert_eq!(capabilities["features"]["structured_needs_input"], true);
        assert_eq!(
            capabilities["platform_security"]["idempotency_actor_identity"],
            "os_process_identity"
        );
        assert_eq!(capabilities["features"]["delivery_history"], true);
        assert_eq!(capabilities["features"]["manual_delivery_retry"], true);
        assert!(
            capabilities["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|value| value == "api.capabilities")
        );
    }

    #[test]
    fn every_idempotent_mutation_uses_an_atomic_transaction_boundary() {
        let mut idempotent = API_IDEMPOTENT_WRITE_OPERATIONS.to_vec();
        let mut atomic = API_ATOMIC_WRITE_OPERATIONS.to_vec();
        idempotent.sort_unstable();
        atomic.sort_unstable();
        assert_eq!(
            idempotent, atomic,
            "every mutating API operation must persist its claim and response atomically"
        );
        assert_eq!(
            idempotent.len(),
            idempotent.iter().copied().collect::<HashSet<_>>().len(),
            "idempotent mutation registry contains duplicates"
        );
        assert_eq!(
            atomic.len(),
            atomic.iter().copied().collect::<HashSet<_>>().len(),
            "atomic mutation registry contains duplicates"
        );
    }

    #[test]
    fn per_operation_request_schemas_cover_the_complete_api_registry() {
        let schema: Value =
            serde_json::from_str(include_str!("../docs/api/v1/operations.schema.json")).unwrap();
        let response_schemas: Value = serde_json::from_str(include_str!(
            "../docs/api/v1/operation-responses.schema.json"
        ))
        .unwrap();
        assert_eq!(
            schema["oneOf"].as_array().unwrap().len(),
            API_OPERATIONS.len()
        );
        for operation in API_OPERATIONS {
            let key = operation.replace('.', "_");
            let definition = schema["$defs"]
                .get(&key)
                .expect("operation schema is missing");
            assert_eq!(
                response_schemas["properties"][*operation]["$ref"],
                format!("#/$defs/{key}")
            );
            assert!(
                response_schemas["$defs"].get(&key).is_some(),
                "operation response schema is missing for {operation}"
            );
            assert_eq!(definition["properties"]["operation"]["const"], *operation);
            let required = definition["required"].as_array().unwrap();
            assert!(required.iter().any(|field| field == "args"));
            assert_eq!(
                required.iter().any(|field| field == "request_id"),
                API_IDEMPOTENT_WRITE_OPERATIONS.contains(operation)
            );
            assert_eq!(definition["properties"]["args"]["type"], "object");
            assert_eq!(
                definition["properties"]["args"]["additionalProperties"],
                false
            );
        }
    }

    #[test]
    fn every_registered_api_v1_operation_reaches_its_dispatch_handler() {
        let schema: Value =
            serde_json::from_str(include_str!("../schemas/api-v1.schema.json")).unwrap();
        let mut schema_operations = schema["properties"]["operation"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect::<Vec<_>>();
        let mut registered_operations = API_OPERATIONS.to_vec();
        schema_operations.sort_unstable();
        registered_operations.sort_unstable();
        assert_eq!(schema_operations, registered_operations);
        assert!(
            API_IDEMPOTENT_WRITE_OPERATIONS
                .iter()
                .all(|operation| API_OPERATIONS.contains(operation))
        );

        let root = setup_project();
        let mut seen = HashSet::new();
        for operation in API_OPERATIONS {
            assert!(seen.insert(*operation), "duplicate operation: {operation}");
            let result = execute(
                request(
                    "api-test-project",
                    operation,
                    json!({"__contract_probe__":true}),
                ),
                root.path(),
            );
            let error = result.unwrap_err();
            assert_eq!(
                error.code, "invalid_request",
                "operation {operation} must reject unknown argument properties"
            );
            assert!(
                !error.message.contains("Unknown operation"),
                "registered operation has no dispatch handler: {operation}"
            );
        }
        assert_eq!(seen.len(), API_OPERATIONS.len());
    }

    #[test]
    fn weekdays_recurrence_requires_coverage_and_retries_after_local_refresh() {
        let root = setup_project();
        crate::region::set_project_region(root.path(), "ES", None).unwrap();
        let task = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title":"Holiday-aware task"}),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        let mut create = request(
            "api-test-project",
            "recurrence.series.create",
            json!({
                "series_id":"holiday-series",
                "task_id":task_id,
                "recurrence_rule":"WEEKDAYS",
                "timezone_id":"Europe/Madrid",
                "dtstart":"2026-12-24",
                "all_day":true,
                "duration_days":1,
                "range_start":"2026-12-24",
                "range_end":"2026-12-29"
            }),
        );
        create.request_id = Some("00000000-0000-4000-8000-000000000777".into());

        let missing = execute(create.clone(), root.path()).unwrap();
        assert_eq!(missing["status"], "needs_input");
        assert_eq!(missing["code"], "holiday.coverage_missing");
        assert_eq!(missing["mutation_applied"], false);
        assert_eq!(missing["context"]["required_from"], "2026-12-24");
        let store = Store::open(root.path(), None).unwrap();
        let before: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM recurrence_series", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(before, 0);

        crate::holiday::install_test_dataset(
            root.path(),
            "ES",
            2026,
            &[("2026-12-25", "Christmas Day")],
        )
        .unwrap();
        let created = execute(create, root.path()).unwrap();
        assert_eq!(created["all_day"], true);
        assert_eq!(created["materialized_count"], 2);
        let dates = created["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["start_date"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(dates, vec!["2026-12-24", "2026-12-28"]);
        assert!(created["holiday_dataset_version"].as_str().is_some());

        let mut expand = request(
            "api-test-project",
            "recurrence.series.expand",
            json!({
                "series_id":"holiday-series",
                "range_start":"2027-01-01",
                "range_end":"2027-01-06"
            }),
        );
        expand.request_id = Some("00000000-0000-4000-8000-000000000778".into());
        let missing_next_year = execute(expand.clone(), root.path()).unwrap();
        assert_eq!(missing_next_year["status"], "needs_input");
        assert_eq!(missing_next_year["code"], "holiday.coverage_missing");
        crate::holiday::install_test_dataset(
            root.path(),
            "ES",
            2027,
            &[("2027-01-01", "New Year's Day")],
        )
        .unwrap();
        let next_year = execute(expand, root.path()).unwrap();
        assert_eq!(next_year["materialized_count"], 2);
        assert!(next_year["holiday_dataset_version"].as_str().is_some());
    }

    #[test]
    fn api_uses_os_actor_for_audit_and_ignores_client_actor_label() {
        let root = setup_project();
        let mut first = request(
            "api-test-project",
            "task.create",
            json!({"title":"OS actor audit test"}),
        );
        first.request_id = Some("00000000-0000-4000-8000-000000000909".into());
        first.actor_id = "spoofed-client-actor".into();

        let created = execute(first.clone(), root.path()).unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();
        let expected_actor = crate::identity::actor_key("api").unwrap();
        let store = Store::open(root.path(), None).unwrap();
        let connection = store.connection().unwrap();

        let stored_actor: String = connection
            .query_row(
                "SELECT actor_id FROM api_requests WHERE request_id=?1",
                ["00000000-0000-4000-8000-000000000909"],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_actor, expected_actor);

        let history_actor: String = connection.query_row(
            "SELECT actor_id FROM operation_history WHERE task_id=?1 ORDER BY event_id DESC LIMIT 1",
            [task_id],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(history_actor, expected_actor);

        first.actor_id = "a-different-untrusted-label".into();
        let replayed = execute(first, root.path()).unwrap();
        assert_eq!(created, replayed);
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title='OS actor audit test'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn mutating_api_requests_require_valid_uuid_v4_or_v7_before_mutation() {
        let root = setup_project();
        for request_id in [
            None,
            Some("not-a-uuid"),
            Some("00000000-0000-4000-7000-000000000001"),
            Some("00000000-0000-5000-8000-000000000001"),
        ] {
            let mut mutation = request(
                "api-test-project",
                "task.create",
                json!({"title":"must not be created"}),
            );
            mutation.request_id = request_id.map(str::to_owned);
            let error = execute(mutation, root.path()).unwrap_err();
            assert_eq!(error.code, "invalid_request");
        }
        let count: i64 = Store::open(root.path(), None)
            .unwrap()
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title='must not be created'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn mutation_request_ids_require_uuid_v4_or_v7_but_reads_do_not() {
        let root = setup_project();
        for request_id in [
            None,
            Some("not-a-uuid"),
            Some("00000000-0000-1000-8000-000000000104"),
        ] {
            let mut mutation = request(
                "api-test-project",
                "task.create",
                json!({"title":"must not be created"}),
            );
            mutation.request_id = request_id.map(str::to_owned);
            let error = execute(mutation, root.path()).unwrap_err();
            assert_eq!(error.code, "invalid_request");

            let store = Store::open(root.path(), None).unwrap();
            let connection = store.connection().unwrap();
            let claims: i64 = connection
                .query_row("SELECT COUNT(*) FROM api_requests", [], |row| row.get(0))
                .unwrap();
            let tasks: i64 = connection
                .query_row("SELECT COUNT(*) FROM tasks", [], |row| row.get(0))
                .unwrap();
            assert_eq!(claims, 0, "invalid request ID must not reserve a claim");
            assert_eq!(tasks, 0, "invalid request ID must not mutate tasks");
        }

        let mut read = request("api-test-project", "api.capabilities", json!({}));
        read.request_id = None;
        let capabilities = execute(read, root.path()).unwrap();
        assert_eq!(capabilities["api_version"], 1);

        let store = Store::open(root.path(), None).unwrap();
        let claims: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM api_requests", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            claims, 0,
            "read-only requests must not reserve mutation claims"
        );
    }

    #[test]
    fn validation_failure_does_not_reserve_mutation_request_id() {
        let root = setup_project();
        let request_id = "00000000-0000-4000-8000-000000000105";
        let mut invalid_request = request("api-test-project", "task.create", json!({}));
        invalid_request.request_id = Some(request_id.into());
        let error = execute(invalid_request, root.path()).unwrap_err();
        assert_eq!(error.code, "invalid_request");

        let store = Store::open(root.path(), None).unwrap();
        let os_actor_id = crate::identity::actor_key("api").unwrap();
        let remaining_claims: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM api_requests
                 WHERE project_id='api-test-project' AND actor_id=?1
                   AND operation='task.create' AND request_id=?2",
                rusqlite::params![os_actor_id, request_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(remaining_claims, 0);

        let mut corrected_request = request(
            "api-test-project",
            "task.create",
            json!({"title":"created after correcting validation"}),
        );
        corrected_request.request_id = Some(request_id.into());
        let created = execute(corrected_request, root.path()).unwrap();
        assert_eq!(
            created["task"]["title"],
            "created after correcting validation"
        );
    }

    #[test]
    fn request_idempotency_fails_closed_for_an_interrupted_request() {
        let root = setup_project();
        let request = request(
            "api-test-project",
            "task.create",
            json!({
                "title":"must not run twice","body":"interrupted request"
            }),
        );
        let request = Request {
            request_id: Some("00000000-0000-4000-8000-000000000101".into()),
            ..request
        };
        let canonical_request = serde_json::to_vec(&json!({
            "api_version": request.api_version,
            "project_id": request.project_id,
            "client_type": "api",
            "operation": request.operation,
            "args": request.args,
            "lock_token": request.lock_token
        }))
        .unwrap();
        let request_hash = hex::encode(Sha256::digest(&canonical_request));
        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        store.connection().unwrap().execute(
            "INSERT INTO api_requests(project_id,actor_id,operation,request_id,request_hash,state,started_at)
             VALUES (?1,?2,'task.create',?3,?4,'processing','2026-01-01T00:00:00Z')",
            rusqlite::params![
                "api-test-project",
                crate::identity::actor_key("api").unwrap(),
                "00000000-0000-4000-8000-000000000101",
                request_hash
            ],
        ).unwrap();

        let error = execute(request, root.path()).unwrap_err();
        assert_eq!(error.code, "request_in_progress");
        let count: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title='must not run twice'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn request_idempotency_rejects_legacy_unscoped_keys_after_upgrade() {
        let root = setup_project();
        let mut request = request(
            "api-test-project",
            "task.create",
            json!({"title":"must not run twice"}),
        );
        request.request_id = Some("00000000-0000-4000-8000-000000000103".into());
        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        store.connection().unwrap().execute(
            "INSERT INTO api_requests_legacy_v16(
                project_id,actor_id,request_id,request_hash,state,response_json,started_at,completed_at
             ) VALUES ('api-test-project','legacy-actor','00000000-0000-4000-8000-000000000103',
                       'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                       'completed','{}','2026-01-01T00:00:00Z','2026-01-01T00:00:01Z')",
            [],
        ).unwrap();

        let error = execute(request, root.path()).unwrap_err();
        assert_eq!(error.code, "idempotency_key_legacy_scope");
        let count: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title='must not run twice'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn task_create_commits_claim_with_mutation_and_replays_without_duplicate() {
        let root = setup_project();
        let mut mutation = request(
            "api-test-project",
            "task.create",
            json!({"title":"Atomic task create","body":"created exactly once"}),
        );
        let request_id = "00000000-0000-4000-8000-000000000842";
        mutation.request_id = Some(request_id.into());

        let canonical_request = serde_json::to_vec(&json!({
            "api_version": mutation.api_version,
            "project_id": mutation.project_id,
            "client_type": "api",
            "operation": mutation.operation,
            "args": mutation.args,
            "lock_token": mutation.lock_token
        }))
        .unwrap();
        let request_hash = hex::encode(Sha256::digest(&canonical_request));
        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        let actor_key = crate::identity::actor_key("api").unwrap();
        let claims_before: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM api_requests WHERE project_id=?1 AND actor_id=?2
                 AND operation='task.create' AND request_id=?3",
                rusqlite::params!["api-test-project", actor_key, request_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(claims_before, 0);

        let response = execute(mutation.clone(), root.path()).unwrap();
        let persisted: (String, String, String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT state,response_json,transaction_mode,request_hash FROM api_requests
                 WHERE project_id='api-test-project' AND actor_id=?1
                   AND operation='task.create' AND request_id=?2",
                rusqlite::params![actor_key, request_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(persisted.0, "completed");
        assert_eq!(persisted.2, "atomic_v1");
        assert_eq!(persisted.3, request_hash);
        assert_eq!(
            serde_json::from_str::<Value>(&persisted.1).unwrap(),
            response
        );

        let task_count: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title='Atomic task create'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let history_count: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM operation_history
                 WHERE operation='task.create' AND task_id IN (
                     SELECT task_id FROM tasks WHERE title='Atomic task create'
                 )",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(task_count, 1);
        assert_eq!(history_count, 1);
        assert_eq!(execute(mutation, root.path()).unwrap(), response);
    }

    #[test]
    fn task_repository_rolls_back_create_when_atomic_response_claim_is_missing() {
        let root = setup_project();
        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        let actor_id = crate::identity::actor_key("api").unwrap();
        let actor = ActorContext::new(ActorId::new(actor_id.clone()).unwrap());
        let request_id = "00000000-0000-4000-8000-000000000843";
        store.connection().unwrap().execute(
            "INSERT INTO api_requests(
                project_id,actor_id,operation,request_id,request_hash,state,started_at,transaction_mode
             ) VALUES (?1,?2,'task.create',?3,?4,'processing','2026-12-01T00:00:00Z','atomic_v1')",
            rusqlite::params![
                "api-test-project", actor_id, request_id,
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            ],
        ).unwrap();
        let repository = TaskRepository::new(store.clone(), ProjectConfig::default())
            .unwrap()
            .with_api_idempotency(ApiIdempotencyContext {
                project_id: "api-test-project".into(),
                actor_id,
                operation: "task.create".into(),
                request_id: request_id.into(),
                request_hash: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                    .into(),
                started_at: "2026-12-01T00:00:00Z".into(),
            });

        let error = repository
            .create(
                NewTask {
                    title: "Must roll back".into(),
                    status_id: StatusId::new("todo").unwrap(),
                    outcome: None,
                    body: String::new(),
                    labels: Vec::new(),
                    commit_refs: Vec::new(),
                    cancel_reason: None,
                },
                &actor,
            )
            .unwrap_err();
        assert!(matches!(error, StoreError::ApiIdempotencyKeyReused));

        let connection = store.connection().unwrap();
        let task_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title='Must roll back'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let audit_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM operation_history WHERE operation='task.create'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(task_count, 0);
        assert_eq!(audit_count, 0);
    }

    #[test]
    fn atomic_idempotency_sql_handler_rejects_missing_context() {
        let root = setup_project();
        let store = Store::open(root.path(), None).unwrap();
        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();

        let error =
            persist_api_response_in_transaction(&transaction, None, &json!({})).unwrap_err();

        assert_eq!(error.code, "idempotency_context_missing");
    }

    #[test]
    fn atomic_idempotency_commit_failure_rolls_back_task_create() {
        let root = setup_project();
        let store = Store::open(root.path(), None).unwrap();
        store
            .connection()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_task_create_idempotency
             BEFORE INSERT ON api_requests
             WHEN NEW.operation = 'task.create'
             BEGIN
                 SELECT RAISE(ABORT, 'injected idempotency persistence failure');
             END;",
            )
            .unwrap();

        let mutation = request(
            "api-test-project",
            "task.create",
            json!({"title":"Must roll back with response claim"}),
        );
        assert!(execute(mutation, root.path()).is_err());

        let connection = store.connection().unwrap();
        let task_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title='Must roll back with response claim'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let audit_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM operation_history WHERE operation='task.create'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let claim_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM api_requests WHERE operation='task.create'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!((task_count, audit_count, claim_count), (0, 0, 0));
    }

    #[test]
    fn atomic_idempotency_commit_failure_rolls_back_calendar_event_create() {
        let root = setup_project();
        let store = Store::open(root.path(), None).unwrap();
        store
            .connection()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_calendar_event_idempotency
             BEFORE INSERT ON api_requests
             WHEN NEW.operation = 'calendar.event.create'
             BEGIN
                 SELECT RAISE(ABORT, 'injected idempotency persistence failure');
             END;",
            )
            .unwrap();

        let mutation = request(
            "api-test-project",
            "calendar.event.create",
            json!({
                "event_id":"must-roll-back",
                "title":"Must roll back with response claim",
                "timezone_id":"UTC",
                "start_at":"2026-12-01T10:00:00Z",
                "end_at":"2026-12-01T11:00:00Z",
                "participants":[]
            }),
        );
        assert!(execute(mutation, root.path()).is_err());

        let connection = store.connection().unwrap();
        let event_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM calendar_events WHERE event_id='must-roll-back'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let audit_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM calendar_event_history WHERE event_id='must-roll-back'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let claim_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM api_requests WHERE operation='calendar.event.create'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!((event_count, audit_count, claim_count), (0, 0, 0));
    }

    #[test]
    fn atomic_idempotency_commit_failure_rolls_back_lock_acquire() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title":"Lock target"}),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();
        let store = Store::open(root.path(), None).unwrap();
        store
            .connection()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_lock_acquire_idempotency
             BEFORE INSERT ON api_requests
             WHEN NEW.operation = 'task.lock.acquire'
             BEGIN
                 SELECT RAISE(ABORT, 'injected idempotency persistence failure');
             END;",
            )
            .unwrap();

        let mutation = request(
            "api-test-project",
            "task.lock.acquire",
            json!({"task_id":task_id}),
        );
        assert!(execute(mutation, root.path()).is_err());

        let connection = store.connection().unwrap();
        let lock_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM task_locks WHERE task_id=?1",
                [task_id],
                |row| row.get(0),
            )
            .unwrap();
        let claim_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM api_requests WHERE operation='task.lock.acquire'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!((lock_count, claim_count), (0, 0));
    }

    #[test]
    fn concurrent_same_request_id_creates_one_task_and_replays_one_response() {
        let root = setup_project();
        let root_path = root.path().to_path_buf();
        let mutation = request(
            "api-test-project",
            "task.create",
            json!({"title":"Concurrent idempotent create","body":"exactly once"}),
        );
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let spawn = |request: Request| {
            let path = root_path.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                execute(request, &path).unwrap()
            })
        };
        let first = spawn(mutation.clone());
        let second = spawn(mutation);
        barrier.wait();
        let first_response = first.join().unwrap();
        let second_response = second.join().unwrap();
        assert_eq!(first_response, second_response);

        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        let connection = store.connection().unwrap();
        let task_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title='Concurrent idempotent create'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let request_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM api_requests
                 WHERE operation='task.create' AND state='completed'
                   AND response_json IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(task_count, 1);
        assert_eq!(request_count, 1);
    }

    #[test]
    fn request_idempotency_replays_success_and_rejects_payload_reuse() {
        let root = setup_project();
        let mut first = request(
            "api-test-project",
            "task.create",
            json!({
                "title":"idempotent task","body":"created once"
            }),
        );
        first.request_id = Some("00000000-0000-4000-8000-000000000102".into());
        let created = execute(first.clone(), root.path()).unwrap();
        let mut replay_claim = first.clone();
        replay_claim.actor_id = "untrusted-other-actor".into();
        let replayed = execute(replay_claim, root.path()).unwrap();
        assert_eq!(created, replayed);

        let task_id = created["task"]["id"].as_i64().unwrap();
        let mut second_operation = request(
            "api-test-project",
            "task.update",
            json!({"task_id": task_id, "patch": {"title": "updated under same UUID"}}),
        );
        second_operation.request_id = first.request_id.clone();
        let updated = execute(second_operation, root.path()).unwrap();
        assert_eq!(updated["task"]["title"], "updated under same UUID");

        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        let count: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title='updated under same UUID'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);

        first.args = json!({"title":"different payload","body":"must not run"});
        let reused = execute(first, root.path()).unwrap_err();
        assert_eq!(reused.code, "idempotency_key_reused");
    }

    #[test]
    fn snapshot_and_restore_journals_commit_replay_responses() {
        let root = setup_project();
        let before = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title":"Present in snapshot"}),
            ),
            root.path(),
        )
        .unwrap();
        let before_id = before["task"]["id"].as_i64().unwrap();

        let mut snapshot_request = request(
            "api-test-project",
            "store.snapshot",
            json!({"output_path":"api-atomic-snapshot.db","overwrite":false}),
        );
        let snapshot_request_id = "00000000-0000-4000-8000-000000000844";
        snapshot_request.request_id = Some(snapshot_request_id.into());
        let snapshot_response = execute(snapshot_request.clone(), root.path()).unwrap();
        assert!(Path::new(snapshot_response["snapshot_path"].as_str().unwrap()).is_file());
        assert_eq!(
            execute(snapshot_request, root.path()).unwrap(),
            snapshot_response
        );

        let after = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title":"Must disappear after restore"}),
            ),
            root.path(),
        )
        .unwrap();
        let after_id = after["task"]["id"].as_i64().unwrap();

        let mut restore_request = request(
            "api-test-project",
            "store.snapshot.restore",
            json!({
                "snapshot_path":snapshot_response["snapshot_path"],
                "expected_sha256":snapshot_response["sha256"]
            }),
        );
        let restore_request_id = "00000000-0000-4000-8000-000000000845";
        restore_request.request_id = Some(restore_request_id.into());
        let restore_response = execute(restore_request.clone(), root.path()).unwrap();
        assert_eq!(restore_response["restored"]["schema_version"], 20);
        assert_eq!(
            execute(restore_request, root.path()).unwrap(),
            restore_response
        );

        let listing = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .unwrap();
        let ids = listing["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|task| task["id"].as_i64())
            .collect::<Vec<_>>();
        assert!(ids.contains(&before_id));
        assert!(!ids.contains(&after_id));

        let store = Store::open(root.path(), None).unwrap();
        let connection = store.connection().unwrap();
        let restore_cache: Option<String> = connection
            .query_row(
                "SELECT response_json FROM api_requests
                 WHERE operation='store.snapshot.restore' AND request_id=?1 AND state='completed'",
                [restore_request_id],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(restore_cache.as_deref().unwrap()).unwrap(),
            restore_response
        );
    }

    #[test]
    fn api_temporal_write_commits_claim_with_mutation_and_replays_response() {
        let root = setup_project();
        let store = Store::open(root.path(), None).unwrap();
        let repository = TaskRepository::new(store.clone(), ProjectConfig::default()).unwrap();
        let task = repository
            .create(
                NewTask {
                    title: "Atomic API transaction".into(),
                    status_id: StatusId::new("todo").unwrap(),
                    outcome: None,
                    body: String::new(),
                    labels: Vec::new(),
                    commit_refs: Vec::new(),
                    cancel_reason: None,
                },
                &ActorContext::new(ActorId::new("test-actor").unwrap()),
            )
            .unwrap();

        let mut mutation = request(
            "api-test-project",
            "task.temporal.set",
            json!({
                "task_id": task.id.get(),
                "start_at": "2026-12-01T10:00:00Z",
                "due_at": "2026-12-01T11:00:00Z",
                "timezone_id": "UTC",
                "all_day": false,
                "duration_seconds": 3600
            }),
        );
        let request_id = "00000000-0000-4000-8000-000000000841";
        mutation.request_id = Some(request_id.into());

        let actor_key = crate::identity::actor_key("api").unwrap();
        let claims_before: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM api_requests WHERE project_id='api-test-project'
                 AND actor_id=?1 AND operation='task.temporal.set' AND request_id=?2",
                rusqlite::params![actor_key, request_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(claims_before, 0);

        let response = execute(mutation.clone(), root.path()).unwrap();
        let persisted: (String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT state,response_json FROM api_requests
                 WHERE project_id='api-test-project' AND actor_id=?1
                   AND operation='task.temporal.set' AND request_id=?2",
                rusqlite::params![actor_key, request_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(persisted.0, "completed");
        assert_eq!(
            serde_json::from_str::<Value>(&persisted.1).unwrap(),
            response
        );

        let history_count: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM operation_history
                 WHERE task_id=?1 AND operation='task.temporal.set'",
                [task.id.get()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(history_count, 1);
        assert_eq!(execute(mutation, root.path()).unwrap(), response);
    }

    #[test]
    fn delivery_history_and_manual_retry_preserve_key_and_rotate_cycle_identity() {
        let root = setup_project();
        let event = execute(
            request(
                "api-test-project",
                "calendar.event.create",
                json!({
                    "event_id":"delivery-event","title":"Delivery event","timezone_id":"UTC",
                    "start_at":"2026-01-01T10:00:00Z","end_at":"2026-01-01T11:00:00Z"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(event["event"]["event_id"], "delivery-event");
        execute(
            request(
                "api-test-project",
                "alarm.create",
                json!({
                    "alarm_id":"delivery-alarm","event_id":"delivery-event","trigger_type":"absolute",
                    "trigger_at":"2026-01-01T09:00:00Z","busy_policy":"deliver_anyway",
                    "recipients":[{"recipient_key":"user-1","recipient_snapshot":{"channel":"local"}}]
                }),
            ),
            root.path(),
        )
        .unwrap();

        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        let connection = store.connection().unwrap();
        connection
            .execute(
                r#"INSERT INTO deliveries(
                    delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,
                    status,scheduled_at,cycle_id,attempt_count,error_classification,failure_reason,
                    created_at,updated_at
                 ) VALUES (
                    'delivery-retry','delivery-alarm','user-1','{"channel":"local"}','old-key',
                    'dead_letter','2026-01-01T09:00:00Z','old-cycle',10,'transient','max_attempts',
                    '2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'
                 )"#,
                [],
            )
            .unwrap();
        connection.execute(
            "INSERT INTO delivery_attempts(
                delivery_id,cycle_id,attempt_number,started_at,completed_at,outcome,error_code,diagnostic
             ) VALUES ('delivery-retry','old-cycle',10,'2026-01-01T08:00:00Z','2026-01-01T08:00:01Z',
                       'transient_failure','timeout','private diagnostic')",
            [],
        ).unwrap();
        drop(connection);

        let history = execute(
            request(
                "api-test-project",
                "delivery.history.list",
                json!({
                    "delivery_id":"delivery-retry"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(history["attempts"].as_array().unwrap().len(), 1);
        assert_eq!(history["attempts"][0]["error_code"], "timeout");
        assert!(history["attempts"][0].get("diagnostic").is_none());

        let retried = execute(
            request(
                "api-test-project",
                "delivery.retry",
                json!({
                    "delivery_id":"delivery-retry"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(retried["status"], "pending");
        assert_eq!(retried["previous_cycle_id"], "old-cycle");
        assert_ne!(retried["cycle_id"], "old-cycle");

        let row: (String, String, String, i64) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT status,cycle_id,idempotency_key,attempt_count FROM deliveries WHERE delivery_id='delivery-retry'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(row.0, "pending");
        assert_eq!(row.1, retried["cycle_id"]);
        assert_eq!(row.2, "old-key");
        assert_eq!(row.3, 0);

        let repeated = execute(
            request(
                "api-test-project",
                "delivery.retry",
                json!({
                    "delivery_id":"delivery-retry"
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(repeated.code, "delivery_not_retryable");

        let history_after = execute(
            request(
                "api-test-project",
                "delivery.history.list",
                json!({
                    "delivery_id":"delivery-retry"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(history_after["attempts"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn delivery_history_normalizes_busy_skip_status_without_rewriting_rows() {
        let root = setup_project();
        execute(
            request(
                "api-test-project",
                "calendar.event.create",
                json!({
                    "event_id":"skip-event","title":"Skip event","timezone_id":"UTC",
                    "start_at":"2026-01-01T10:00:00Z","end_at":"2026-01-01T11:00:00Z"
                }),
            ),
            root.path(),
        )
        .unwrap();
        execute(
            request(
                "api-test-project",
                "alarm.create",
                json!({
                    "alarm_id":"skip-alarm","event_id":"skip-event","trigger_type":"absolute",
                    "trigger_at":"2026-01-01T09:00:00Z","busy_policy":"skip",
                    "recipients":[{"recipient_key":"user-1","recipient_snapshot":{"channel":"local"}}]
                }),
            ),
            root.path(),
        )
        .unwrap();

        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        let connection = store.connection().unwrap();
        // Historical busy-skip row persisted as 'cancelled' (pre-v20).
        connection
            .execute(
                "INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at,skipped_at,failure_reason)
                 VALUES ('delivery-legacy-skip','skip-alarm','user-1','{}','legacy-key','cancelled','2026-01-01T09:00:00Z','legacy-cycle',0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z','2026-01-01T09:00:00Z','busy_policy')",
                [],
            )
            .unwrap();
        // New busy-skip row persisted as 'skipped' (v20+).
        connection
            .execute(
                "INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at,skipped_at,failure_reason)
                 VALUES ('delivery-new-skip','skip-alarm','user-2','{}','new-key','skipped','2026-01-01T09:00:00Z','new-cycle',0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z','2026-01-01T09:00:00Z','busy_policy')",
                [],
            )
            .unwrap();
        // Ordinary cancellation (alarm disabled source) stays 'cancelled'.
        connection
            .execute(
                "INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at,failure_reason)
                 VALUES ('delivery-disabled','skip-alarm','user-3','{}','disabled-key','cancelled','2026-01-01T09:00:00Z','disabled-cycle',0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z','alarm_disabled')",
                [],
            )
            .unwrap();
        drop(connection);

        let legacy = execute(
            request(
                "api-test-project",
                "delivery.history.list",
                json!({"delivery_id":"delivery-legacy-skip"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(legacy["delivery"]["status"], "skipped");
        assert_eq!(legacy["delivery"]["original_status"], "cancelled");

        let new_skip = execute(
            request(
                "api-test-project",
                "delivery.history.list",
                json!({"delivery_id":"delivery-new-skip"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(new_skip["delivery"]["status"], "skipped");
        assert!(new_skip["delivery"].get("original_status").is_none());

        let disabled = execute(
            request(
                "api-test-project",
                "delivery.history.list",
                json!({"delivery_id":"delivery-disabled"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(disabled["delivery"]["status"], "cancelled");

        // The stored values were never rewritten.
        let stored: Vec<(String, String)> = store
            .connection()
            .unwrap()
            .prepare("SELECT delivery_id,status FROM deliveries ORDER BY delivery_id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            stored,
            vec![
                ("delivery-disabled".to_string(), "cancelled".to_string()),
                ("delivery-legacy-skip".to_string(), "cancelled".to_string()),
                ("delivery-new-skip".to_string(), "skipped".to_string()),
            ]
        );
    }

    #[test]
    fn delivery_user_actions_record_immutable_audit_and_stay_idempotent() {
        let root = setup_project();
        execute(
            request(
                "api-test-project",
                "calendar.event.create",
                json!({
                    "event_id":"action-event","title":"Action event","timezone_id":"UTC",
                    "start_at":"2026-01-01T10:00:00Z","end_at":"2026-01-01T11:00:00Z"
                }),
            ),
            root.path(),
        )
        .unwrap();
        execute(
            request(
                "api-test-project",
                "alarm.create",
                json!({
                    "alarm_id":"action-alarm","event_id":"action-event","trigger_type":"absolute",
                    "trigger_at":"2026-01-01T09:00:00Z","busy_policy":"deliver_anyway",
                    "recipients":[{"recipient_key":"user-1","recipient_snapshot":{"channel":"local"}}]
                }),
            ),
            root.path(),
        )
        .unwrap();

        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at)
                 VALUES
                 ('delivery-act','action-alarm','user-1','{}','act-key','pending','2026-01-01T09:00:00Z','act-cycle',0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'),
                 ('delivery-act2','action-alarm','user-2','{}','act2-key','pending','2026-01-01T09:00:00Z','act2-cycle',0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'),
                 ('delivery-done','action-alarm','user-3','{}','done-key','delivered','2026-01-01T09:00:00Z','done-cycle',1,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'),
                 ('delivery-dead','action-alarm','user-4','{}','dead-key','cancelled','2026-01-01T09:00:00Z','dead-cycle',0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();

        let acknowledged = execute(
            request(
                "api-test-project",
                "delivery.acknowledge",
                json!({"delivery_id":"delivery-act"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(acknowledged["changed"], true);
        assert_eq!(acknowledged["status"], "pending");
        assert!(acknowledged["acknowledged_at"].is_string());

        // Repeating the action is a no-op and never duplicates the audit row.
        let repeated = execute(
            request(
                "api-test-project",
                "delivery.acknowledge",
                json!({"delivery_id":"delivery-act"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(repeated["changed"], false);
        assert_eq!(repeated["acknowledged_at"], acknowledged["acknowledged_at"]);

        let impossible = execute(
            request(
                "api-test-project",
                "delivery.acknowledge",
                json!({"delivery_id":"delivery-dead"}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(impossible.code, "delivery_not_actionable");
        let unknown = execute(
            request(
                "api-test-project",
                "delivery.acknowledge",
                json!({"delivery_id":"delivery-unknown"}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(unknown.code, "delivery_not_found");

        // Completion is only possible for a delivered reminder and never
        // infers completion of any underlying task.
        let premature = execute(
            request(
                "api-test-project",
                "delivery.complete",
                json!({"delivery_id":"delivery-act"}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(premature.code, "delivery_not_actionable");
        let completed = execute(
            request(
                "api-test-project",
                "delivery.complete",
                json!({"delivery_id":"delivery-done"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(completed["changed"], true);
        let completed_again = execute(
            request(
                "api-test-project",
                "delivery.complete",
                json!({"delivery_id":"delivery-done"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(completed_again["changed"], false);

        // A user skip persists the single lifecycle term 'skipped'.
        let skipped = execute(
            request(
                "api-test-project",
                "delivery.skip",
                json!({"delivery_id":"delivery-act","reason":"not relevant anymore"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(skipped["status"], "skipped");
        assert_eq!(skipped["changed"], true);
        let skipped_again = execute(
            request(
                "api-test-project",
                "delivery.skip",
                json!({"delivery_id":"delivery-act"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(skipped_again["changed"], false);
        let skipped_default = execute(
            request(
                "api-test-project",
                "delivery.skip",
                json!({"delivery_id":"delivery-act2"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(skipped_default["changed"], true);

        let (status, failure_reason): (String, Option<String>) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT status,failure_reason FROM deliveries WHERE delivery_id='delivery-act'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(status, "skipped");
        assert_eq!(failure_reason.as_deref(), Some("not relevant anymore"));
        let default_reason: Option<String> = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT failure_reason FROM deliveries WHERE delivery_id='delivery-act2'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(default_reason.as_deref(), Some("user_skip"));
        let acknowledged_at: Option<String> = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT acknowledged_at FROM deliveries WHERE delivery_id='delivery-act'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(acknowledged_at.is_some());
        let completed_at: Option<String> = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT completed_at FROM deliveries WHERE delivery_id='delivery-done'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(completed_at.is_some());

        // One immutable audit row per effective action, in action order.
        let actions: Vec<(String, String, String)> = store
            .connection()
            .unwrap()
            .prepare("SELECT delivery_id,action,actor_id FROM delivery_actions ORDER BY action_id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let pairs: Vec<(String, String)> = actions
            .iter()
            .map(|(delivery_id, action, _)| (delivery_id.clone(), action.clone()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("delivery-act".to_string(), "acknowledge".to_string()),
                ("delivery-done".to_string(), "complete".to_string()),
                ("delivery-act".to_string(), "skip".to_string()),
                ("delivery-act2".to_string(), "skip".to_string()),
            ]
        );
        assert!(
            actions
                .iter()
                .all(|(_, _, actor_id)| !actor_id.trim().is_empty())
        );

        // The audit history is append-only.
        assert!(store
            .connection()
            .unwrap()
            .execute(
                "UPDATE delivery_actions SET reason='tampered' WHERE delivery_id='delivery-act'",
                [],
            )
            .is_err());
        assert!(
            store
                .connection()
                .unwrap()
                .execute(
                    "DELETE FROM delivery_actions WHERE delivery_id='delivery-act'",
                    [],
                )
                .is_err()
        );
    }

    #[test]
    fn delivery_snooze_creates_one_off_child_without_touching_the_source() {
        let root = setup_project();
        execute(
            request(
                "api-test-project",
                "calendar.event.create",
                json!({
                    "event_id":"snooze-event","title":"Snooze event","timezone_id":"UTC",
                    "start_at":"2026-01-01T10:00:00Z","end_at":"2026-01-01T11:00:00Z"
                }),
            ),
            root.path(),
        )
        .unwrap();
        execute(
            request(
                "api-test-project",
                "alarm.create",
                json!({
                    "alarm_id":"snooze-alarm","event_id":"snooze-event","trigger_type":"absolute",
                    "trigger_at":"2026-01-01T09:00:00Z","busy_policy":"deliver_anyway",
                    "recipients":[{"recipient_key":"user-1","recipient_snapshot":{"channel":"local"}}]
                }),
            ),
            root.path(),
        )
        .unwrap();

        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at)
                 VALUES
                 ('delivery-snooze','snooze-alarm','user-1','{}','snooze-key','pending','2026-01-01T09:00:00Z','snooze-cycle',0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'),
                 ('delivery-snooze-done','snooze-alarm','user-2','{}','snooze-done-key','delivered','2026-01-01T09:00:00Z','snooze-done-cycle',1,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
        let alarm_before: (String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT trigger_at,busy_policy FROM alarms WHERE alarm_id='snooze-alarm'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let occurrences_before: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM occurrences", [], |row| row.get(0))
            .unwrap();

        let snoozed = execute(
            request(
                "api-test-project",
                "delivery.snooze",
                json!({
                    "delivery_id":"delivery-snooze","snooze_until":"2030-01-01T09:00:00Z",
                    "reason":"remind me later"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let child_id = snoozed["snooze_delivery_id"].as_str().unwrap().to_string();
        assert_eq!(snoozed["delivery_id"], "delivery-snooze");
        assert_eq!(snoozed["status"], "pending");
        assert_eq!(snoozed["scheduled_at"], "2030-01-01T09:00:00.000000Z");

        let child: (String, String, String, Option<String>, Option<String>, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT delivery_kind,COALESCE(parent_delivery_id,''),status,scheduled_at,next_attempt_at,idempotency_key
                 FROM deliveries WHERE delivery_id=?1",
                [&child_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(child.0, "snooze");
        assert_eq!(child.1, "delivery-snooze");
        assert_eq!(child.2, "pending");
        assert_eq!(child.3.as_deref(), Some("2030-01-01T09:00:00.000000Z"));
        assert_eq!(child.4.as_deref(), Some("2030-01-01T09:00:00.000000Z"));
        assert_ne!(child.5, "snooze-key");

        // The source delivery, the alarm trigger and the occurrence set are
        // untouched: snooze never modifies recurrence or the original trigger.
        let parent: (String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT status,scheduled_at FROM deliveries WHERE delivery_id='delivery-snooze'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            parent,
            ("pending".to_string(), "2026-01-01T09:00:00Z".to_string())
        );
        let alarm_after: (String, String) = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT trigger_at,busy_policy FROM alarms WHERE alarm_id='snooze-alarm'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(alarm_before, alarm_after);
        let occurrences_after: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM occurrences", [], |row| row.get(0))
            .unwrap();
        assert_eq!(occurrences_before, occurrences_after);

        // A second snooze while the child is pending is not actionable.
        let repeated = execute(
            request(
                "api-test-project",
                "delivery.snooze",
                json!({"delivery_id":"delivery-snooze","snooze_until":"2030-02-01T09:00:00Z"}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(repeated.code, "delivery_not_actionable");

        // A past snooze instant is rejected before any state change.
        let past = execute(
            request(
                "api-test-project",
                "delivery.snooze",
                json!({"delivery_id":"delivery-snooze","snooze_until":"2020-01-01T09:00:00Z"}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(past.code, "invalid_request");

        // Delivered reminders cannot be snoozed.
        let delivered = execute(
            request(
                "api-test-project",
                "delivery.snooze",
                json!({"delivery_id":"delivery-snooze-done","snooze_until":"2030-01-01T09:00:00Z"}),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(delivered.code, "delivery_not_actionable");

        // The audit row records the child identity in its payload.
        let payload: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT payload_json FROM delivery_actions WHERE action='snooze'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            payload.contains(&child_id),
            "payload must reference {child_id}"
        );
    }

    #[test]
    fn alarm_api_snapshots_recipients_and_keeps_existing_delivery_snapshot_immutable() {
        let root = setup_project();
        let event = execute(
            request(
                "api-test-project",
                "calendar.event.create",
                json!({
                    "event_id":"alarm-event","title":"Alarm event","timezone_id":"UTC",
                    "start_at":"2026-01-01T10:00:00Z","end_at":"2026-01-01T11:00:00Z"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(event["event"]["event_id"], "alarm-event");

        let alarm = execute(request("api-test-project", "alarm.create", json!({
            "alarm_id":"alarm-one","event_id":"alarm-event","trigger_type":"absolute",
            "trigger_at":"2026-01-01T09:00:00Z","busy_policy":"deliver_anyway",
            "recipients":[{"recipient_key":"user-1","recipient_snapshot":{"channel":"local","address":"opaque:1"}}]
        })), root.path()).unwrap();
        assert_eq!(
            alarm["recipients"][0]["recipient_snapshot"]["channel"],
            "local"
        );
        assert_eq!(alarm["busy_policy"], "deliver_anyway");

        let store = Store::open(
            root.path(),
            Some(&ProjectId::new("api-test-project").unwrap()),
        )
        .unwrap();
        store.connection().unwrap().execute(
            "INSERT INTO deliveries(delivery_id,alarm_id,recipient_key,recipient_snapshot_json,idempotency_key,status,scheduled_at,cycle_id,attempt_count,created_at,updated_at)
             VALUES ('delivery-one','alarm-one','user-1','{\"channel\":\"local\",\"address\":\"opaque:1\"}','delivery-key','pending','2026-01-01T09:00:00Z','cycle-one',0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();

        execute(request("api-test-project", "alarm.update", json!({
            "alarm_id":"alarm-one","event_id":"alarm-event","trigger_type":"absolute",
            "trigger_at":"2026-01-01T09:05:00Z","busy_policy":"skip",
            "recipients":[{"recipient_key":"user-2","recipient_snapshot":{"channel":"webhook","address":"opaque:2"}}]
        })), root.path()).unwrap();

        let connection = store.connection().unwrap();
        let snapshot: String = connection
            .query_row(
                "SELECT recipient_snapshot_json FROM deliveries WHERE delivery_id='delivery-one'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(snapshot.contains("opaque:1"));
        let listed = execute(
            request(
                "api-test-project",
                "alarm.list",
                json!({"event_id":"alarm-event"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(listed["alarms"].as_array().unwrap().len(), 1);
        assert_eq!(
            listed["alarms"][0]["recipients"][0]["recipient_key"],
            "user-2"
        );
    }

    #[test]
    fn snapshot_verify_and_restore_are_available_through_json_api() {
        let root = setup_project();
        let snapshot = execute(
            request(
                "api-test-project",
                "store.snapshot",
                json!({"output_path": "api-snapshot.db"}),
            ),
            root.path(),
        )
        .expect("create snapshot");
        let snapshot_path = snapshot["snapshot_path"]
            .as_str()
            .expect("snapshot path")
            .to_owned();
        let checksum = snapshot["sha256"]
            .as_str()
            .expect("snapshot checksum")
            .to_owned();

        let verified = execute(
            request(
                "api-test-project",
                "store.snapshot.verify",
                json!({
                    "snapshot_path": snapshot_path,
                    "expected_sha256": checksum
                }),
            ),
            root.path(),
        )
        .expect("verify snapshot");
        assert_eq!(verified["integrity"]["integrity_check"], "ok");

        let mismatch = execute(
            request(
                "api-test-project",
                "store.snapshot.verify",
                json!({
                    "snapshot_path": snapshot_path,
                    "expected_sha256": "0".repeat(64)
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(mismatch.code, "snapshot_checksum_mismatch");

        execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title": "Must be removed by restore"}),
            ),
            root.path(),
        )
        .expect("create post-snapshot task");
        let restored = execute(
            request(
                "api-test-project",
                "store.snapshot.restore",
                json!({
                    "snapshot_path": snapshot_path,
                    "expected_sha256": checksum
                }),
            ),
            root.path(),
        )
        .expect("restore snapshot");
        assert_eq!(restored["restored"]["integrity_check"], "ok");
        assert!(
            Path::new(
                restored["safety_snapshot"]["snapshot_path"]
                    .as_str()
                    .expect("safety snapshot path")
            )
            .is_file()
        );
        let info = execute(
            request("api-test-project", "store.info", json!({})),
            root.path(),
        )
        .expect("read restored store");
        assert_eq!(info["task_count"], 0);
    }

    #[test]
    fn api_operations_cover_task_lifecycle_dependencies_versions_and_git_refs() {
        let root = setup_project();
        let info = execute(
            request("api-test-project", "store.info", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(info["task_count"], 0);
        assert_eq!(info["holiday_datasets"].as_array().unwrap().len(), 0);
        let verified = execute(
            request("api-test-project", "store.verify", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(verified["integrity_check"], "ok");

        let first = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "First API task", "body": "initial body", "labels": ["backend"]
                }),
            ),
            root.path(),
        )
        .unwrap();
        let first_id = first["task"]["id"].as_i64().unwrap();
        assert_eq!(first["version_no"], 1);
        let second = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Second API task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let second_id = second["task"]["id"].as_i64().unwrap();

        let listed = execute(
            request(
                "api-test-project",
                "task.list",
                json!({
                    "labels": ["BACKEND"], "limit": 10
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(listed["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(listed["tasks"][0]["id"], first_id);

        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id": first_id})),
            root.path(),
        )
        .unwrap();
        assert_eq!(fetched["task"]["title"], "First API task");
        let updated = execute(request("api-test-project", "task.update", json!({
            "task_id": first_id, "patch": {"title": "Updated API task", "body": "updated body"}
        })), root.path()).unwrap();
        assert_eq!(updated["task"]["body"], "updated body");
        let status = execute(
            request(
                "api-test-project",
                "task.status.set",
                json!({
                    "task_id": first_id, "status_id": "in_progress"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(status["task"]["status_id"], "in_progress");

        let label = execute(
            request(
                "api-test-project",
                "task.label.add",
                json!({
                    "task_id": first_id, "label": "urgent"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(label["no_op"], false);
        let duplicate = execute(
            request(
                "api-test-project",
                "task.label.add",
                json!({
                    "task_id": first_id, "label": "URGENT"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(duplicate["no_op"], true);
        execute(
            request(
                "api-test-project",
                "task.label.remove",
                json!({
                    "task_id": first_id, "label": "urgent"
                }),
            ),
            root.path(),
        )
        .unwrap();

        execute(
            request(
                "api-test-project",
                "task.dependency.add",
                json!({
                    "task_id": second_id, "depends_on_task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        let dependencies = execute(
            request(
                "api-test-project",
                "task.dependency.list",
                json!({
                    "task_id": second_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(dependencies["dependencies"].as_array().unwrap().len(), 1);
        let cycle = execute(
            request(
                "api-test-project",
                "task.dependency.add",
                json!({
                    "task_id": first_id, "depends_on_task_id": second_id
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(cycle.code, "dependency_cycle");
        execute(
            request(
                "api-test-project",
                "task.dependency.remove",
                json!({
                    "task_id": second_id, "depends_on_task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();

        let version_list = execute(
            request(
                "api-test-project",
                "task.version.list",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        let versions = version_list["versions"].as_array().unwrap();
        assert!(versions.len() >= 4);
        let latest_version = versions[0]["version_no"].as_i64().unwrap();
        let version = execute(
            request(
                "api-test-project",
                "task.version.get",
                json!({
                    "task_id": first_id, "version_no": 1
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(version["version"]["version_no"], 1);
        let comparison = execute(
            request(
                "api-test-project",
                "task.version.compare",
                json!({
                    "task_id": first_id, "from_version_no": 1, "to_version_no": latest_version
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(comparison.is_object());
        let baseline = execute(
            request(
                "api-test-project",
                "task.version.approve",
                json!({
                    "task_id": first_id, "version_no": latest_version
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(baseline["baseline"]["version_no"], latest_version);

        let history = execute(
            request(
                "api-test-project",
                "task.history.list",
                json!({
                    "task_id": first_id, "limit": 100
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(history["events"].as_array().unwrap().len() >= 5);

        std::process::Command::new("git")
            .current_dir(root.path())
            .args(["init", "-q"])
            .status()
            .unwrap();
        std::process::Command::new("git")
            .current_dir(root.path())
            .args(["config", "user.email", "todoing-test@example.invalid"])
            .status()
            .unwrap();
        std::process::Command::new("git")
            .current_dir(root.path())
            .args(["config", "user.name", "Todoing Test"])
            .status()
            .unwrap();
        fs::write(root.path().join("api-commit.txt"), "test commit").unwrap();
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["add", "api-commit.txt"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["commit", "-m", "API contract test"])
                .status()
                .unwrap()
                .success()
        );
        let commit = execute(
            request(
                "api-test-project",
                "task.commit.add",
                json!({
                    "task_id": first_id, "revision": "HEAD"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(commit["commit_sha"].as_str().unwrap().len(), 40);

        let completed = execute(
            request(
                "api-test-project",
                "task.complete",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(completed["task"]["outcome"], "completed");
        let reopened = execute(
            request(
                "api-test-project",
                "task.reopen",
                json!({
                    "task_id": first_id, "reason": "rework needed"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(reopened["task"]["outcome"].is_null());

        let cancelled = execute(
            request(
                "api-test-project",
                "task.cancel",
                json!({
                    "task_id": second_id, "reason": "obsolete"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(cancelled["task"]["outcome"], "cancelled");
        let reopened = execute(
            request(
                "api-test-project",
                "task.reopen",
                json!({
                    "task_id": second_id, "reason": "second round"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(reopened["task"]["outcome"].is_null());

        let mismatch = execute(
            request("wrong-project-id", "task.list", json!({})),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(mismatch.code, "project_id_mismatch");
        let missing = execute(
            request("api-test-project", "task.get", json!({"task_id": 9999})),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(missing.code, "task_not_found");
        let bad_args = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": first_id, "unexpected": true
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(bad_args.code, "invalid_request");
    }

    #[test]
    fn api_lock_heartbeat_and_owner_write_enforcement_are_consistent() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Locked task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();
        let locked = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        let token = locked["lock_token"].as_str().unwrap().to_owned();
        let owner_id = locked["owner_id"].as_str().unwrap().to_owned();
        let generation = locked["fencing_generation"].as_i64().unwrap();

        let denied = execute(
            request(
                "api-test-project",
                "task.update",
                json!({
                    "task_id": task_id, "patch": {"title": "Unauthorized"}
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(denied.code, "task_locked");

        let mut heartbeat = request(
            "api-test-project",
            "task.lock.heartbeat",
            json!({
                "task_id": task_id, "owner_id": owner_id, "fencing_generation": generation
            }),
        );
        heartbeat.lock_token = Some(token.clone());
        let renewed = execute(heartbeat, root.path()).unwrap();
        assert!(
            renewed["expires_at"].as_i64().unwrap() > renewed["heartbeat_at"].as_i64().unwrap()
        );

        let mut owner_update = request(
            "api-test-project",
            "task.update",
            json!({
                "task_id": task_id, "patch": {"title": "Authorized"}
            }),
        );
        owner_update.lock_token = Some(token.clone());
        let updated = execute(owner_update, root.path()).unwrap();
        assert_eq!(updated["task"]["title"], "Authorized");

        let mut release = request(
            "api-test-project",
            "task.lock.release",
            json!({
                "task_id": task_id, "owner_id": owner_id, "fencing_generation": generation
            }),
        );
        release.lock_token = Some(token);
        execute(release, root.path()).unwrap();
        let final_task = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(final_task["task"]["title"], "Authorized");
    }

    #[test]
    fn api_exit_codes_are_stable_for_documented_error_classes() {
        assert_eq!(api_exit_code("invalid_request"), 2);
        assert_eq!(api_exit_code("task_not_found"), 3);
        assert_eq!(api_exit_code("task_locked"), 4);
        assert_eq!(api_exit_code("store_busy"), 5);
        assert_eq!(api_exit_code("migration_conflict"), 6);
        assert_eq!(api_exit_code("external_ref_not_found"), 3);
        assert_eq!(api_exit_code("review_version_not_found"), 3);
        assert_eq!(api_exit_code("external_ref_conflict"), 4);
        assert_eq!(api_exit_code("review_id_conflict"), 4);
        assert_eq!(api_exit_code("snapshot_checksum_mismatch"), 5);
        assert_eq!(api_exit_code("delivery_not_found"), 3);
        assert_eq!(api_exit_code("delivery_not_retryable"), 4);
        assert_eq!(api_exit_code("idempotency_key_reused"), 4);
        assert_eq!(api_exit_code("request_in_progress"), 5);
        assert_eq!(api_exit_code("internal_error"), 70);
    }

    #[test]
    fn api_archive_restore_and_archive_state_filtering_are_consistent() {
        let root = setup_project();
        let first = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Archive candidate"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let first_id = first["task"]["id"].as_i64().unwrap();
        let second = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Active candidate"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let second_id = second["task"]["id"].as_i64().unwrap();
        execute(
            request(
                "api-test-project",
                "task.dependency.add",
                json!({
                    "task_id": second_id, "depends_on_task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();

        let archived = execute(
            request(
                "api-test-project",
                "task.archive",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(archived["no_op"], false);
        assert!(archived["task"]["archived_at"].is_string());
        assert_eq!(
            archived["task"]["archived_by"],
            crate::identity::actor_key("api").unwrap()
        );

        let active = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(active["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(active["tasks"][0]["id"], second_id);

        let archive_view = execute(
            request(
                "api-test-project",
                "task.list",
                json!({
                    "archive_state": "archived"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(archive_view["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(archive_view["tasks"][0]["id"], first_id);

        let all = execute(
            request(
                "api-test-project",
                "task.list",
                json!({
                    "archive_state": "all"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(all["tasks"].as_array().unwrap().len(), 2);

        let dependency_state = execute(
            request(
                "api-test-project",
                "task.dependency.list",
                json!({
                    "task_id": second_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(dependency_state["dependencies"][0], first_id);
        assert_eq!(dependency_state["states"][0]["archived"], true);
        assert_eq!(dependency_state["states"][0]["locked"], false);

        let read = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(read["task"]["archived_at"], archived["task"]["archived_at"]);

        let denied = execute(
            request(
                "api-test-project",
                "task.update",
                json!({
                    "task_id": first_id, "patch": {"title": "cannot edit"}
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(denied.code, "task_archived");

        let lock_denied = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(lock_denied.code, "task_archived");

        let repeated = execute(
            request(
                "api-test-project",
                "task.archive",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(repeated["no_op"], true);

        let restored = execute(
            request(
                "api-test-project",
                "task.restore",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(restored["no_op"], false);
        assert!(restored["task"]["archived_at"].is_null());
        assert!(restored["task"]["archived_by"].is_null());

        let repeated_restore = execute(
            request(
                "api-test-project",
                "task.restore",
                json!({
                    "task_id": first_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(repeated_restore["no_op"], true);

        let final_list = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .unwrap();
        assert_eq!(final_list["tasks"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn extension_operations_round_trip_references_reviews_and_final_commit() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Extension API task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();
        assert_eq!(created["task"]["revision_count"], 0);
        assert!(
            created["task"]["external_references"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        let reference = execute(
            request(
                "api-test-project",
                "task.external-ref.add",
                json!({
                    "task_id": task_id, "namespace": "openspec.change",
                    "value": "change-1", "relation": "implements", "scope": "project"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(reference["no_op"], false);
        let reference_id = reference["reference_id"].as_str().unwrap();
        let listed_refs = execute(
            request(
                "api-test-project",
                "task.external-ref.list",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(listed_refs["references"].as_array().unwrap().len(), 1);

        let comments = json!([{"path":"src/lib.rs","comment":"Review comment"}]);
        let review = execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": task_id, "review_id": "review-1", "version_no": 1,
                    "reviewer": "reviewer-a", "outcome": "changes_requested", "comments": comments
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(review["revision_count"], 1);
        assert_eq!(review["task_version_no"], 3);
        assert_eq!(review["no_op"], false);
        let repeated = execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": task_id, "review_id": "review-1", "version_no": 1,
                    "reviewer": "reviewer-a", "outcome": "changes_requested", "comments": comments
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(repeated["no_op"], true);
        assert_eq!(repeated["revision_count"], 1);
        let reviews = execute(
            request(
                "api-test-project",
                "task.review.list",
                json!({
                    "task_id": task_id, "limit": 10
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(reviews["reviews"].as_array().unwrap().len(), 1);
        assert_eq!(reviews["reviews"][0]["review_id"], "review-1");

        let removed = execute(
            request(
                "api-test-project",
                "task.external-ref.remove",
                json!({
                    "task_id": task_id, "reference_id": reference_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(removed["no_op"], false);
        let task = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(task["task"]["revision_count"], 1);
        assert!(
            task["task"]["external_references"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["config", "user.email", "todoing-test@example.invalid"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["config", "user.name", "Todoing Test"])
                .status()
                .unwrap()
                .success()
        );
        fs::write(root.path().join("final.txt"), "first").unwrap();
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["add", "final.txt"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["commit", "-m", "first final commit"])
                .status()
                .unwrap()
                .success()
        );
        let finalized = execute(
            request(
                "api-test-project",
                "task.commit.finalize",
                json!({
                    "task_id": task_id, "revision": "HEAD"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(finalized["final_commit_sha"].as_str().unwrap().len(), 40);
        assert_eq!(finalized["no_op"], false);
        let final_task = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(
            final_task["task"]["final_commit_sha"],
            finalized["final_commit_sha"]
        );
    }

    #[test]
    fn extension_operations_require_the_active_lock_owner() {
        let root = setup_project();
        let created = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Locked extension task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();

        let grant = execute(
            request(
                "api-test-project",
                "task.lock.acquire",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .unwrap();
        let token = grant["lock_token"].as_str().unwrap().to_owned();
        let owner_id = grant["owner_id"].as_str().unwrap().to_owned();
        let generation = grant["fencing_generation"].as_i64().unwrap();

        let non_owner_get = execute(
            request(
                "api-test-project",
                "task.get",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .expect("non-owner read succeeds while locked");
        assert_eq!(non_owner_get["task"]["id"].as_i64(), Some(task_id));
        let listed = execute(
            request("api-test-project", "task.list", json!({})),
            root.path(),
        )
        .unwrap();
        assert!(
            listed["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|task| { task["id"].as_i64() == Some(task_id) })
        );

        let non_owner_add = execute(
            request(
                "api-test-project",
                "task.external-ref.add",
                json!({
                    "task_id": task_id, "namespace": "issue", "value": "locked-1",
                    "relation": "tracks", "scope": "task"
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(non_owner_add.code, "task_locked");

        let mut owner_add = request(
            "api-test-project",
            "task.external-ref.add",
            json!({
                "task_id": task_id, "namespace": "issue", "value": "locked-1",
                "relation": "tracks", "scope": "task"
            }),
        );
        owner_add.lock_token = Some(token.clone());
        let reference = execute(owner_add, root.path()).unwrap();
        let reference_id = reference["reference_id"].as_str().unwrap().to_owned();

        let non_owner_list = execute(
            request(
                "api-test-project",
                "task.external-ref.list",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .expect("non-owner external-ref list succeeds while locked");
        assert_eq!(non_owner_list["references"].as_array().unwrap().len(), 1);

        let mut owner_review = request(
            "api-test-project",
            "task.review.add",
            json!({
                "task_id": task_id, "review_id": "locked-review", "version_no": 1,
                "reviewer": "reviewer", "outcome": "approved", "comments": []
            }),
        );
        owner_review.lock_token = Some(token.clone());
        execute(owner_review, root.path()).unwrap();

        let non_owner_review_list = execute(
            request(
                "api-test-project",
                "task.review.list",
                json!({
                    "task_id": task_id
                }),
            ),
            root.path(),
        )
        .expect("non-owner review list succeeds while locked");
        assert_eq!(
            non_owner_review_list["reviews"].as_array().unwrap().len(),
            1
        );

        let mut owner_review_list = request(
            "api-test-project",
            "task.review.list",
            json!({
                "task_id": task_id
            }),
        );
        owner_review_list.lock_token = Some(token.clone());
        assert_eq!(
            execute(owner_review_list, root.path()).unwrap()["reviews"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["config", "user.email", "todoing-test@example.invalid"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["config", "user.name", "Todoing Test"])
                .status()
                .unwrap()
                .success()
        );
        fs::write(root.path().join("locked-final.txt"), "final").unwrap();
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["add", "locked-final.txt"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(["commit", "-m", "locked final commit"])
                .status()
                .unwrap()
                .success()
        );

        let non_owner_finalize = execute(
            request(
                "api-test-project",
                "task.commit.finalize",
                json!({
                    "task_id": task_id, "revision": "HEAD"
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(non_owner_finalize.code, "task_locked");

        let mut owner_finalize = request(
            "api-test-project",
            "task.commit.finalize",
            json!({
                "task_id": task_id, "revision": "HEAD"
            }),
        );
        owner_finalize.lock_token = Some(token.clone());
        execute(owner_finalize, root.path()).unwrap();

        let non_owner_remove = execute(
            request(
                "api-test-project",
                "task.external-ref.remove",
                json!({
                    "task_id": task_id, "reference_id": reference_id
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(non_owner_remove.code, "task_locked");

        let mut owner_remove = request(
            "api-test-project",
            "task.external-ref.remove",
            json!({
                "task_id": task_id, "reference_id": reference_id
            }),
        );
        owner_remove.lock_token = Some(token.clone());
        execute(owner_remove, root.path()).unwrap();

        let mut release = request(
            "api-test-project",
            "task.lock.release",
            json!({
                "task_id": task_id, "owner_id": owner_id,
                "fencing_generation": generation
            }),
        );
        release.lock_token = Some(token);
        execute(release, root.path()).unwrap();
    }

    #[test]
    fn extension_error_codes_are_stable_in_api_responses() {
        let root = setup_project();
        let first = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "First error-contract task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let first_id = first["task"]["id"].as_i64().unwrap();
        let second = execute(
            request(
                "api-test-project",
                "task.create",
                json!({
                    "title": "Second error-contract task"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let second_id = second["task"]["id"].as_i64().unwrap();

        execute(
            request(
                "api-test-project",
                "task.external-ref.add",
                json!({
                    "task_id": first_id, "namespace": "openspec.change",
                    "value": "unique-change", "relation": "implements", "scope": "project"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let reference_conflict = execute(
            request(
                "api-test-project",
                "task.external-ref.add",
                json!({
                    "task_id": second_id, "namespace": "openspec.change",
                    "value": "unique-change", "relation": "implements", "scope": "project"
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(reference_conflict.code, "external_ref_conflict");

        execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": first_id, "review_id": "stable-review", "version_no": 1,
                    "reviewer": "reviewer-a", "outcome": "approved", "comments": []
                }),
            ),
            root.path(),
        )
        .unwrap();
        let review_conflict = execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": first_id, "review_id": "stable-review", "version_no": 1,
                    "reviewer": "reviewer-a", "outcome": "changes_requested", "comments": []
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(review_conflict.code, "review_id_conflict");

        let missing_version = execute(
            request(
                "api-test-project",
                "task.review.add",
                json!({
                    "task_id": first_id, "review_id": "missing-version", "version_no": 999,
                    "reviewer": "reviewer-a", "outcome": "approved", "comments": []
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(missing_version.code, "review_version_not_found");

        let missing_reference = execute(
            request(
                "api-test-project",
                "task.external-ref.remove",
                json!({
                    "task_id": first_id, "reference_id": "missing-reference"
                }),
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(missing_reference.code, "external_ref_not_found");
    }

    #[test]
    #[rustfmt::skip]
    fn temporal_task_and_calendar_event_operations_round_trip() {
        let root = setup_project();
        let created = execute(
            request("api-test-project", "task.create", json!({"title":"Timed task"})),
            root.path(),
        ).unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();
        let temporal = execute(
            request("api-test-project", "task.temporal.set", json!({
                "task_id":task_id,
                "start_at":"2026-12-01T09:00:00+02:00",
                "due_at":"2026-12-01T10:00:00+02:00",
                "timezone_id":"Europe/Tallinn",
                "all_day":false,
                "duration_seconds":3600
            })),
            root.path(),
        ).unwrap();
        assert_eq!(temporal["temporal"]["timezone_id"], "Europe/Tallinn");
        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id":task_id})),
            root.path(),
        ).unwrap();
        assert_eq!(fetched["temporal"]["start_at"], "2026-12-01T09:00:00+02:00");
        assert_eq!(fetched["temporal"]["duration_seconds"], 3600);

        let event = json!({
            "event_id":"event-1",
            "title":"Planning",
            "description":"Quarterly planning",
            "timezone_id":"Europe/Tallinn",
            "start_at":"2026-12-02T10:00:00+02:00",
            "end_at":"2026-12-02T11:00:00+02:00",
            "participants":[
                {"participant_id":"person-1","display_label":"Analyst","routing_key":"local:analyst"},
                {"participant_id":"person-2","display_label":"Reviewer"}
            ]
        });
        execute(
            request("api-test-project", "calendar.event.create", event.clone()),
            root.path(),
        ).unwrap();
        let fetched_event=execute(
            request("api-test-project","calendar.event.get",json!({"event_id":"event-1"})),
            root.path(),
        ).unwrap();
        assert_eq!(fetched_event["participants"].as_array().unwrap().len(),2);
        assert_eq!(fetched_event["participants"][1]["position"],1);
        let mut updated=event;
        updated["title"]=json!("Planning updated");
        updated["participants"]=json!([{"participant_id":"person-3","display_label":"Owner"}]);
        execute(
            request("api-test-project","calendar.event.update",updated),
            root.path(),
        ).unwrap();
        let fetched_updated=execute(
            request("api-test-project","calendar.event.get",json!({"event_id":"event-1"})),
            root.path(),
        ).unwrap();
        assert_eq!(fetched_updated["event"]["title"],"Planning updated");
        assert_eq!(fetched_updated["participants"].as_array().unwrap().len(),1);
        execute(
            request("api-test-project","calendar.event.cancel",json!({"event_id":"event-1"})),
            root.path(),
        ).unwrap();
        let active=execute(
            request("api-test-project","calendar.event.list",json!({})),
            root.path(),
        ).unwrap();
        assert!(active["events"].as_array().unwrap().is_empty());
        let all=execute(
            request("api-test-project","calendar.event.list",json!({"include_cancelled":true})),
            root.path(),
        ).unwrap();
        assert_eq!(all["events"][0]["status"],"cancelled");
    }

    #[test]
    #[rustfmt::skip]
    fn temporal_and_event_operations_reject_invalid_ranges() {
        let root=setup_project();
        let created=execute(
            request("api-test-project","task.create",json!({"title":"Invalid temporal"})),
            root.path(),
        ).unwrap();
        let task_id=created["task"]["id"].as_i64().unwrap();
        let invalid_temporal=execute(
            request("api-test-project","task.temporal.set",json!({
                "task_id":task_id,"start_at":"2026-12-01T10:00:00Z",
                "due_at":"2026-12-01T09:00:00Z","timezone_id":"Etc/UTC"
            })),
            root.path(),
        ).unwrap_err();
        assert_eq!(invalid_temporal.code,"invalid_request");
        let invalid_event=execute(
            request("api-test-project","calendar.event.create",json!({
                "event_id":"bad-event","title":"Bad","timezone_id":"Etc/UTC",
                "start_at":"2026-12-01T10:00:00Z","end_at":"2026-12-01T09:00:00Z"
            })),
            root.path(),
        ).unwrap_err();
        assert_eq!(invalid_event.code,"invalid_request");
    }

    #[test]
    #[rustfmt::skip]
    fn all_day_task_and_event_dates_round_trip_without_utc_conversion() {
        let root = setup_project();
        let created = execute(
            request("api-test-project", "task.create", json!({"title":"All-day task"})),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();

        execute(
            request("api-test-project", "task.temporal.set", json!({
                "task_id": task_id,
                "timezone_id": "Europe/Madrid",
                "all_day": true,
                "start_date": "2026-12-24",
                "due_date": "2026-12-26"
            })),
            root.path(),
        )
        .unwrap();

        let fetched = execute(
            request("api-test-project", "task.get", json!({"task_id": task_id})),
            root.path(),
        )
        .unwrap();
        assert_eq!(fetched["temporal"]["start_date"], "2026-12-24");
        assert_eq!(fetched["temporal"]["due_date"], "2026-12-26");
        assert_eq!(fetched["temporal"]["timezone_id"], "Europe/Madrid");
        assert!(fetched["temporal"]["all_day"].as_bool().unwrap());
        assert!(fetched["temporal"]["start_at"].is_null());
        assert!(fetched["temporal"]["due_at"].is_null());
        assert!(fetched["temporal"]["duration_seconds"].is_null());

        let invalid_duration = execute(
            request("api-test-project", "task.temporal.set", json!({
                "task_id": task_id,
                "timezone_id": "Europe/Madrid",
                "all_day": true,
                "start_date": "2026-12-24",
                "due_date": "2026-12-26",
                "duration_seconds": 172800
            })),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(invalid_duration.code, "invalid_request");

        let unchanged = execute(
            request("api-test-project", "task.get", json!({"task_id": task_id})),
            root.path(),
        )
        .unwrap();
        assert_eq!(unchanged["temporal"]["start_date"], "2026-12-24");
        assert_eq!(unchanged["temporal"]["due_date"], "2026-12-26");

        execute(
            request("api-test-project", "calendar.event.create", json!({
                "event_id": "all-day-event",
                "title": "Holiday",
                "timezone_id": "Europe/Madrid",
                "start_date": "2026-12-24",
                "end_date": "2026-12-26"
            })),
            root.path(),
        )
        .unwrap();
        let event = execute(
            request("api-test-project", "calendar.event.get", json!({"event_id":"all-day-event"})),
            root.path(),
        )
        .unwrap();
        assert_eq!(event["event"]["start_date"], "2026-12-24");
        assert_eq!(event["event"]["end_date"], "2026-12-26");
        assert!(event["event"]["start_at"].is_null());
        assert!(event["event"]["end_at"].is_null());
    }

    #[test]
    #[rustfmt::skip]
    fn all_day_ranges_reject_invalid_or_non_increasing_dates() {
        let root = setup_project();
        let created = execute(
            request("api-test-project", "task.create", json!({"title":"Invalid all-day"})),
            root.path(),
        )
        .unwrap();
        let task_id = created["task"]["id"].as_i64().unwrap();

        for (start, end) in [
            ("2026-02-30", "2026-03-01"),
            ("2026-12-26", "2026-12-24"),
            ("2026-12-24", "2026-12-24"),
        ] {
            let error = execute(
                request("api-test-project", "task.temporal.set", json!({
                    "task_id": task_id,
                    "timezone_id": "Etc/UTC",
                    "all_day": true,
                    "start_date": start,
                    "due_date": end
                })),
                root.path(),
            )
            .unwrap_err();
            assert_eq!(error.code, "invalid_request");
        }
    }

    #[test]
    #[rustfmt::skip]
    fn agenda_busy_and_overlap_queries_include_events_and_opt_in_tasks_without_rejecting_mutations() {
        let root = setup_project();
        let task = execute(
            request("api-test-project", "task.create", json!({"title":"Blocking task"})),
            root.path(),
        ).unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        let task_set = execute(
            request("api-test-project", "task.temporal.set", json!({
                "task_id": task_id,
                "start_at": "2026-12-01T09:00:00Z",
                "due_at": "2026-12-01T10:00:00Z",
                "timezone_id": "Etc/UTC",
                "time_blocking": true
            })),
            root.path(),
        ).unwrap();
        assert_eq!(task_set["temporal"]["time_blocking"], true);
        assert!(task_set["conflicts"].as_array().unwrap().is_empty());

        let event = execute(
            request("api-test-project", "calendar.event.create", json!({
                "event_id": "overlapping-event",
                "title": "Overlapping event",
                "timezone_id": "Etc/UTC",
                "start_at": "2026-12-01T09:30:00Z",
                "end_at": "2026-12-01T10:30:00Z"
            })),
            root.path(),
        ).unwrap();
        assert_eq!(event["warning"], "schedule_overlap");
        assert_eq!(event["conflicts"].as_array().unwrap().len(), 1);
        assert_eq!(event["conflicts"][0]["task_id"], task_id);

        let busy = execute(
            request("api-test-project", "schedule.busy", json!({
                "start_at": "2026-12-01T09:00:00Z",
                "end_at": "2026-12-01T11:00:00Z"
            })),
            root.path(),
        ).unwrap();
        assert_eq!(busy["items"].as_array().unwrap().len(), 2);

        let agenda = execute(
            request("api-test-project", "schedule.agenda", json!({
                "start_at": "2026-12-01T09:00:00Z",
                "end_at": "2026-12-01T11:00:00Z"
            })),
            root.path(),
        ).unwrap();
        assert_eq!(agenda["items"].as_array().unwrap().len(), 2);

        let adjacent = execute(
            request("api-test-project", "schedule.overlaps", json!({
                "start_at": "2026-12-01T10:30:00Z",
                "end_at": "2026-12-01T11:00:00Z",
                "timezone_id": "Etc/UTC"
            })),
            root.path(),
        ).unwrap();
        assert!(adjacent["conflicts"].as_array().unwrap().is_empty());
    }

    #[test]
    #[rustfmt::skip]
    fn recurrence_series_creation_materializes_stable_occurrences_and_history() {
        let root = setup_project();
        let task = execute(request("api-test-project", "task.create", json!({"title":"Recurring task"})), root.path()).unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        execute(
            request(
                "api-test-project",
                "task.temporal.set",
                json!({
                    "task_id": task_id,
                    "all_day": true,
                    "start_date": "2027-03-27",
                    "due_date": "2027-03-29",
                    "timezone_id": "Europe/Brussels",
                    "time_blocking": true
                }),
            ),
            root.path(),
        )
        .unwrap();
        let created = execute(request("api-test-project", "recurrence.series.create", json!({
            "series_id":"series-daily",
            "task_id":task_id,
            "recurrence_rule":"DAILY;COUNT=3",
            "timezone_id":"Europe/Berlin",
            "dtstart":"2027-03-27T09:00:00",
            "duration_seconds":3600,
            "range_start":"2027-03-26T00:00:00Z",
            "range_end":"2027-03-31T00:00:00Z"
        })), root.path()).unwrap();
        assert_eq!(created["materialized_count"], 3);
        assert_eq!(created["occurrences"][1]["start_at"], "2027-03-28T07:00:00.000000Z");
        let fetched = execute(request("api-test-project", "recurrence.series.get", json!({
            "series_id":"series-daily"
        })), root.path()).unwrap();
        assert_eq!(fetched["series"]["series_id"], "series-daily");
        assert_eq!(fetched["occurrences"].as_array().unwrap().len(), 3);
        let store = Store::open(root.path(), None).unwrap();
        let connection = store.connection().unwrap();
        let history_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM occurrence_history WHERE operation = 'created'",
            [], |row| row.get(0)
        ).unwrap();
        assert_eq!(history_count, 3);
    }

    #[test]
    #[rustfmt::skip]
    fn occurrence_exclusion_and_override_preserve_identity_and_override_wins() {
        let root = setup_project();
        let task = execute(request("api-test-project", "task.create", json!({"title":"Exception task"})), root.path()).unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        execute(request("api-test-project", "recurrence.series.create", json!({
            "series_id":"series-exceptions",
            "task_id":task_id,
            "recurrence_rule":"DAILY;COUNT=3",
            "timezone_id":"Etc/UTC",
            "dtstart":"2027-03-27T09:00:00",
            "duration_seconds":3600,
            "range_start":"2027-03-26T00:00:00Z",
            "range_end":"2027-03-31T00:00:00Z"
        })), root.path()).unwrap();
        let occurrence_id = crate::recurrence::stable_occurrence_id("series-exceptions","2027-03-28T09:00:00").unwrap();
        let excluded = execute(request("api-test-project","recurrence.occurrence.exclude",json!({
            "occurrence_id":occurrence_id
        })),root.path()).unwrap();
        assert_eq!(excluded["excluded"],true);
        let excluded_again = execute(request("api-test-project","recurrence.occurrence.override",json!({
            "occurrence_id":occurrence_id,
            "start_at":"2027-04-01T09:00:00Z",
            "end_at":"2027-04-01T10:00:00Z"
        })),root.path()).unwrap();
        assert_eq!(excluded_again["excluded"],true);
        assert_eq!(excluded_again["start_at"],"2027-04-01T09:00:00Z");

        let original_window = execute(request("api-test-project","schedule.agenda",json!({
            "start_at":"2027-03-28T00:00:00Z","end_at":"2027-03-29T00:00:00Z"
        })),root.path()).unwrap();
        assert!(!original_window["items"].as_array().unwrap().iter().any(|item| item["id"] == occurrence_id || item["occurrence_id"] == occurrence_id));

        let moved_window = execute(request("api-test-project","schedule.agenda",json!({
            "start_at":"2027-04-01T00:00:00Z","end_at":"2027-04-02T00:00:00Z"
        })),root.path()).unwrap();
        assert!(moved_window["items"].as_array().unwrap().iter().any(|item| item["occurrence_id"] == occurrence_id && item["start_at"] == "2027-04-01T09:00:00Z"));

        let store = Store::open(root.path(),None).unwrap();
        let connection = store.connection().unwrap();
        let audit: i64 = connection.query_row(
            "SELECT COUNT(*) FROM occurrence_history WHERE occurrence_id=?1 AND operation IN ('excluded','overridden')",
            [&occurrence_id], |row| row.get(0)
        ).unwrap();
        assert_eq!(audit,2);
        let exdate_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM recurrence_exdates WHERE series_id='series-exceptions' AND recurrence_id='2027-03-28T09:00:00'",
            [], |row| row.get(0)
        ).unwrap();
        assert_eq!(exdate_count,1);
    }

    #[test]
    #[rustfmt::skip]
    fn recurrence_occurrence_lifecycle_requires_reopen_and_preserves_history() {
        let root = setup_project();
        let task = execute(request("api-test-project","task.create",json!({"title":"Lifecycle task"})),root.path()).unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        execute(request("api-test-project","recurrence.series.create",json!({
            "series_id":"series-lifecycle","task_id":task_id,
            "recurrence_rule":"DAILY;COUNT=3","timezone_id":"Etc/UTC",
            "dtstart":"2027-05-01T09:00:00","duration_seconds":1800,
            "range_start":"2027-05-01T00:00:00Z","range_end":"2027-05-05T00:00:00Z"
        })),root.path()).unwrap();
        let first = crate::recurrence::stable_occurrence_id("series-lifecycle","2027-05-01T09:00:00").unwrap();
        let second = crate::recurrence::stable_occurrence_id("series-lifecycle","2027-05-02T09:00:00").unwrap();
        let skipped = execute(request("api-test-project","recurrence.occurrence.status.set",json!({
            "occurrence_id":first,"status":"skipped"
        })),root.path()).unwrap();
        assert_eq!(skipped["status"],"skipped");
        let direct_complete = execute(request("api-test-project","recurrence.occurrence.status.set",json!({
            "occurrence_id":first,"status":"completed"
        })),root.path()).unwrap_err();
        assert_eq!(direct_complete.code,"invalid_request");
        let reopened = execute(request("api-test-project","recurrence.occurrence.status.set",json!({
            "occurrence_id":first,"status":"in_progress"
        })),root.path()).unwrap();
        assert_eq!(reopened["status"],"in_progress");
        let completed = execute(request("api-test-project","recurrence.occurrence.status.set",json!({
            "occurrence_id":first,"status":"completed"
        })),root.path()).unwrap();
        assert_eq!(completed["status"],"completed");
        let store = Store::open(root.path(),None).unwrap();
        let connection = store.connection().unwrap();
        let statuses: (String,String) = connection.query_row(
            "SELECT (SELECT status FROM occurrences WHERE occurrence_id=?1),(SELECT status FROM occurrences WHERE occurrence_id=?2)",
            rusqlite::params![first,second], |row| Ok((row.get(0)?,row.get(1)?))
        ).unwrap();
        assert_eq!(statuses,("completed".into(),"pending".into()));
        let history: i64 = connection.query_row(
            "SELECT COUNT(*) FROM occurrence_history WHERE occurrence_id=?1 AND operation='status_changed'",
            [&first], |row| row.get(0)
        ).unwrap();
        assert_eq!(history,3);
        let invalid_reopen = execute(request("api-test-project","recurrence.occurrence.status.set",json!({
            "occurrence_id":first,"status":"in_progress"
        })),root.path()).unwrap_err();
        assert_eq!(invalid_reopen.code,"invalid_request");
    }

    #[test]
    #[rustfmt::skip]
    fn recurrence_series_expansion_is_idempotent_and_preserves_materialized_overrides() {
        let root = setup_project();
        let task = execute(request("api-test-project","task.create",json!({"title":"Expand series"})),root.path()).unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        execute(request("api-test-project","recurrence.series.create",json!({
            "series_id":"series-expand",
            "task_id":task_id,
            "recurrence_rule":"DAILY;COUNT=5",
            "timezone_id":"Etc/UTC",
            "dtstart":"2027-03-27T09:00:00",
            "duration_seconds":3600,
            "range_start":"2027-03-27T00:00:00Z",
            "range_end":"2027-03-29T00:00:00Z"
        })),root.path()).unwrap();
        let first_id = crate::recurrence::stable_occurrence_id("series-expand","2027-03-27T09:00:00").unwrap();
        execute(request("api-test-project","recurrence.occurrence.override",json!({
            "occurrence_id":first_id,
            "start_at":"2027-04-10T11:00:00Z",
            "end_at":"2027-04-10T12:00:00Z"
        })),root.path()).unwrap();
        let expanded = execute(request("api-test-project","recurrence.series.expand",json!({
            "series_id":"series-expand","range_start":"2027-03-27T00:00:00Z","range_end":"2027-04-05T00:00:00Z"
        })),root.path()).unwrap();
        assert_eq!(expanded["materialized_count"],3);
        assert_eq!(expanded["preserved_count"],2);
        let repeated = execute(request("api-test-project","recurrence.series.expand",json!({
            "series_id":"series-expand","range_start":"2027-03-27T00:00:00Z","range_end":"2027-04-05T00:00:00Z"
        })),root.path()).unwrap();
        assert_eq!(repeated["materialized_count"],0);
        assert_eq!(repeated["preserved_count"],5);
        let moved = execute(request("api-test-project","schedule.agenda",json!({
            "start_at":"2027-04-10T00:00:00Z","end_at":"2027-04-11T00:00:00Z"
        })),root.path()).unwrap();
        assert!(moved["items"].as_array().unwrap().iter().any(|item| item["occurrence_id"] == first_id && item["start_at"] == "2027-04-10T11:00:00Z"));
        let store = Store::open(root.path(),None).unwrap();
        let connection = store.connection().unwrap();
        let count: i64 = connection.query_row("SELECT COUNT(*) FROM occurrences WHERE series_id='series-expand'",[],|row|row.get(0)).unwrap();
        assert_eq!(count,5);
    }

    #[test]
    fn all_day_recurrence_materializes_local_dates_and_expands_idempotently() {
        let root = setup_project();
        let task = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title":"All-day recurrence"}),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        execute(
            request(
                "api-test-project",
                "task.temporal.set",
                json!({
                    "task_id": task_id,
                    "all_day": true,
                    "start_date": "2027-03-27",
                    "due_date": "2027-03-29",
                    "timezone_id": "Europe/Brussels",
                    "time_blocking": true
                }),
            ),
            root.path(),
        )
        .unwrap();
        let created = execute(
            request(
                "api-test-project",
                "recurrence.series.create",
                json!({
                    "series_id":"series-all-day",
                    "task_id":task_id,
                    "recurrence_rule":"DAILY;COUNT=4",
                    "timezone_id":"Europe/Brussels",
                    "dtstart":"2027-03-27",
                    "all_day":true,
                    "duration_days":2,
                    "range_start":"2027-03-27",
                    "range_end":"2027-03-30"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(created["all_day"], true);
        assert_eq!(created["materialized_count"], 3);
        assert_eq!(created["occurrences"][0]["recurrence_id"], "2027-03-27");
        assert_eq!(created["occurrences"][0]["start_date"], "2027-03-27");
        assert_eq!(created["occurrences"][0]["end_date"], "2027-03-29");

        let expanded = execute(
            request(
                "api-test-project",
                "recurrence.series.expand",
                json!({
                    "series_id":"series-all-day",
                    "range_start":"2027-03-27",
                    "range_end":"2027-03-31"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(expanded["materialized_count"], 1);
        assert_eq!(expanded["preserved_count"], 3);

        let repeated = execute(
            request(
                "api-test-project",
                "recurrence.series.expand",
                json!({
                    "series_id":"series-all-day",
                    "range_start":"2027-03-27",
                    "range_end":"2027-03-31"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(repeated["materialized_count"], 0);
        assert_eq!(repeated["preserved_count"], 4);

        let series = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({
                    "series_id":"series-all-day"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(series["series"]["all_day"], 1);
        assert_eq!(series["occurrences"][0]["start_date"], "2027-03-27");
        assert_eq!(series["occurrences"][0]["end_date"], "2027-03-29");
        assert!(series["occurrences"][0]["start_at"].is_null());

        let overridden_occurrence_id = created["occurrences"][1]["occurrence_id"].as_str().unwrap();
        let overridden = execute(
            request(
                "api-test-project",
                "recurrence.occurrence.override",
                json!({
                    "occurrence_id": overridden_occurrence_id,
                    "start_date": "2027-03-31",
                    "end_date": "2027-04-02"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(overridden["start_date"], "2027-03-31");
        assert_eq!(overridden["end_date"], "2027-04-02");
        assert!(overridden["start_at"].is_null());

        let busy = execute(
            request(
                "api-test-project",
                "schedule.busy",
                json!({
                    "start_at": "2027-03-30T22:00:00Z",
                    "end_at": "2027-04-01T22:00:00Z"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(busy["items"].as_array().unwrap().iter().any(|item| {
            item["occurrence_id"] == overridden_occurrence_id
                && item["start_date"] == "2027-03-31"
                && item["end_date"] == "2027-04-02"
                && item["busy"] == true
        }));

        let agenda = execute(
            request(
                "api-test-project",
                "schedule.agenda",
                json!({
                    "start_at": "2027-03-30T22:00:00Z",
                    "end_at": "2027-04-01T22:00:00Z"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert!(agenda["items"].as_array().unwrap().iter().any(|item| {
            item["occurrence_id"] == overridden_occurrence_id
                && item["start_date"] == "2027-03-31"
                && item["end_date"] == "2027-04-02"
                && item["all_day"] == true
        }));

        let excluded_occurrence_id = created["occurrences"][2]["occurrence_id"].as_str().unwrap();
        let excluded = execute(
            request(
                "api-test-project",
                "recurrence.occurrence.exclude",
                json!({"occurrence_id": excluded_occurrence_id}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(excluded["excluded"], true);
        let excluded_status = execute(
            request(
                "api-test-project",
                "recurrence.occurrence.status.set",
                json!({
                    "occurrence_id": overridden_occurrence_id,
                    "status": "in_progress"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(excluded_status["status"], "in_progress");

        let store = Store::open(root.path(), None).unwrap();
        let connection = store.connection().unwrap();
        let (count, timed_count): (i64, i64) = connection
            .query_row(
                "SELECT COUNT(*), SUM(CASE WHEN start_at IS NOT NULL OR end_at IS NOT NULL THEN 1 ELSE 0 END) FROM occurrences WHERE series_id='series-all-day'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(count, 4);
        assert_eq!(timed_count, 0);
    }

    #[test]
    fn recurrence_needs_input_options_cover_every_stable_decision_code() {
        let cases = [
            ("recurrence.segment_inactive", "expand_root_series"),
            ("recurrence.boundary_mismatch", "select_matching_boundary"),
            ("recurrence.boundary_invalid", "select_valid_boundary"),
            ("recurrence.boundary_not_candidate", "select_valid_boundary"),
            ("recurrence.dtstart_derived", "derive_dtstart"),
            ("recurrence.segment_scope", "target_root_series"),
            ("recurrence.segment_has_children", "target_latest_segment"),
            ("recurrence.segment_not_latest", "target_latest_segment"),
            (
                "recurrence.result_limit_exceeded",
                "narrow_evaluation_window",
            ),
            ("recurrence.identity_collision", "revise_recurrence_rule"),
            ("recurrence.no_future_candidate", "revise_rule_or_window"),
            (
                "timezone.local_time_unresolvable",
                "choose_resolvable_local_time",
            ),
            ("recurrence.unknown", "revise_recurrence_parameters"),
        ];
        for (code, expected_option) in cases {
            let response = series_edit_needs_input(
                code,
                "A decision is required",
                json!({"series_id":"probe"}),
            );
            assert_eq!(response["status"], "needs_input");
            assert_eq!(response["code"], code);
            assert_eq!(response["context"]["series_id"], "probe");
            assert_eq!(response["options"][0]["id"], expected_option);
            assert_eq!(response["options"][1]["id"], "cancel_edit");
            assert_eq!(response["mutation_applied"], false);
        }
    }

    #[test]
    fn recurrence_series_edit_preview_is_read_only_and_commit_rejects_stale_state() {
        let root = setup_project();
        let task = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title":"Series edit"}),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        let created = execute(
            request(
                "api-test-project",
                "recurrence.series.create",
                json!({
                    "series_id":"series-edit-whole",
                    "task_id":task_id,
                    "recurrence_rule":"DAILY;COUNT=3",
                    "timezone_id":"Europe/Brussels",
                    "dtstart":"2027-03-27",
                    "all_day":true,
                    "duration_days":1,
                    "range_start":"2027-03-27",
                    "range_end":"2027-03-30"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let occurrence_id = created["occurrences"][0]["occurrence_id"].as_str().unwrap();
        let completed_occurrence_id = created["occurrences"][1]["occurrence_id"].as_str().unwrap();
        let in_progress_occurrence_id =
            created["occurrences"][2]["occurrence_id"].as_str().unwrap();
        execute(
            request(
                "api-test-project",
                "recurrence.occurrence.status.set",
                json!({"occurrence_id":completed_occurrence_id,"status":"completed"}),
            ),
            root.path(),
        )
        .unwrap();
        execute(
            request(
                "api-test-project",
                "recurrence.occurrence.status.set",
                json!({"occurrence_id":in_progress_occurrence_id,"status":"in_progress"}),
            ),
            root.path(),
        )
        .unwrap();
        let store = Store::open(root.path(), None).unwrap();
        let connection = store.connection().unwrap();
        let completed_history_before: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM occurrence_history WHERE occurrence_id=?1",
                [completed_occurrence_id],
                |row| row.get(0),
            )
            .unwrap();
        let in_progress_history_before: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM occurrence_history WHERE occurrence_id=?1",
                [in_progress_occurrence_id],
                |row| row.get(0),
            )
            .unwrap();
        drop(connection);
        let preview_args = json!({
            "series_id":"series-edit-whole",
            "scope":"series",
            "recurrence_rule":"WEEKLY;BYDAY=MO",
            "range_start":"2027-03-27",
            "range_end":"2027-04-15",
            "max_results":100
        });
        let mut bounded_args = preview_args.clone();
        bounded_args["max_results"] = json!(1);
        let bounded = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                bounded_args,
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(bounded["status"], "needs_input");
        assert_eq!(bounded["code"], "recurrence.result_limit_exceeded");
        assert_eq!(bounded["api_version"], 1);
        assert!(bounded["request_id"].as_str().is_some());
        assert_eq!(bounded["context"]["series_id"], "series-edit-whole");
        assert_eq!(bounded["options"][0]["id"], "narrow_evaluation_window");
        assert_eq!(bounded["mutation_applied"], false);
        let preview = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                preview_args.clone(),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(preview["status"], "preview");
        assert_eq!(preview["mutation_applied"], false);
        assert_eq!(preview["pinned_occurrences"].as_array().unwrap().len(), 3);
        let before = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":"series-edit-whole"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(before["series"]["recurrence_rule"], "DAILY;COUNT=3");

        execute(
            request(
                "api-test-project",
                "recurrence.occurrence.override",
                json!({
                    "occurrence_id":occurrence_id,
                    "start_date":"2027-03-28",
                    "end_date":"2027-03-29"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let mut stale_args = preview_args.clone();
        stale_args["preview_id"] = json!(preview["preview_id"]);
        let stale = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.commit",
                stale_args,
            ),
            root.path(),
        )
        .unwrap_err();
        assert_eq!(stale.code, "recurrence.preview_stale");
        assert_eq!(stale.details["mutation_applied"], false);

        let fresh_preview = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                preview_args.clone(),
            ),
            root.path(),
        )
        .unwrap();
        let mut commit_args = preview_args.clone();
        commit_args["preview_id"] = fresh_preview["preview_id"].clone();
        let committed = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.commit",
                commit_args.clone(),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(committed["status"], "committed");
        assert_eq!(committed["mutation_applied"], true);
        let repeated = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.commit",
                commit_args,
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(repeated, committed);

        let after = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":"series-edit-whole"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(after["series"]["recurrence_rule"], "WEEKLY;BYDAY=MO");
        assert_eq!(after["occurrences"].as_array().unwrap().len(), 3);
        assert_eq!(after["occurrences"][0]["start_date"], "2027-03-27");
        assert_eq!(after["occurrences"][1]["status"], "completed");
        assert_eq!(after["occurrences"][2]["status"], "in_progress");
        let store = Store::open(root.path(), None).unwrap();
        let connection = store.connection().unwrap();
        let completed_history: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM occurrence_history WHERE occurrence_id=?1",
                [completed_occurrence_id],
                |row| row.get(0),
            )
            .unwrap();
        let in_progress_history: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM occurrence_history WHERE occurrence_id=?1",
                [in_progress_occurrence_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(completed_history, completed_history_before);
        assert_eq!(in_progress_history, in_progress_history_before);
        drop(connection);
        let store = Store::open(root.path(), None).unwrap();
        let connection = store.connection().unwrap();
        let audits: i64 = connection.query_row(
            "SELECT COUNT(*) FROM operation_history WHERE operation='recurrence.series.edit.commit'",
            [], |row| row.get(0)
        ).unwrap();
        assert_eq!(audits, 1);
    }

    #[test]
    fn recurrence_this_and_following_creates_a_linked_segment_without_moving_occurrences() {
        let root = setup_project();
        let task = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title":"Segmented recurrence"}),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        let created = execute(
            request(
                "api-test-project",
                "recurrence.series.create",
                json!({
                    "series_id":"series-edit-following",
                    "task_id":task_id,
                    "recurrence_rule":"DAILY;COUNT=5",
                    "timezone_id":"Europe/Brussels",
                    "dtstart":"2027-03-27",
                    "all_day":true,
                    "duration_days":1,
                    "range_start":"2027-03-27",
                    "range_end":"2027-04-01"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let original_ids = created["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["occurrence_id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        let preview_args = json!({
            "series_id":"series-edit-following",
            "scope":"this_and_following",
            "boundary_recurrence_id":"2027-03-28",
            "recurrence_rule":"WEEKLY;BYDAY=MO",
            "range_start":"2027-03-27",
            "range_end":"2027-04-15",
            "max_results":100
        });
        let preview = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                preview_args.clone(),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(preview["status"], "preview");
        assert_eq!(preview["effective_dtstart"], "2027-03-29");
        assert_eq!(preview["pinned_occurrences"].as_array().unwrap().len(), 5);
        let mut commit_args = preview_args;
        commit_args["preview_id"] = preview["preview_id"].clone();
        let committed = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.commit",
                commit_args,
            ),
            root.path(),
        )
        .unwrap();
        let new_series_id = committed["new_series_id"].as_str().unwrap();
        assert_eq!(committed["effective_dtstart"], "2027-03-29");

        let old_series = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":"series-edit-following"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(old_series["series"]["recurrence_rule"], "DAILY;COUNT=2");
        assert_eq!(old_series["occurrences"].as_array().unwrap().len(), 5);
        let preserved_ids = old_series["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["occurrence_id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(preserved_ids, original_ids);

        let new_series = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":new_series_id}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(
            new_series["series"]["parent_series_id"],
            "series-edit-following"
        );
        assert_eq!(
            new_series["series"]["segment_start_recurrence_id"],
            "2027-03-29"
        );
        assert_eq!(
            new_series["series"]["segment_boundary_recurrence_id"],
            "2027-03-28"
        );
        assert_eq!(new_series["series"]["recurrence_rule"], "WEEKLY;BYDAY=MO");

        let store = Store::open(root.path(), None).unwrap();
        let connection = store.connection().unwrap();
        connection
            .execute(
                "INSERT INTO recurrence_exdates(series_id, recurrence_id, created_at)
             VALUES ('series-edit-following', '2027-04-05', '2027-03-01T00:00:00Z')",
                [],
            )
            .unwrap();
        drop(connection);
        let expanded = execute(
            request(
                "api-test-project",
                "recurrence.series.expand",
                json!({
                    "series_id":new_series_id,
                    "range_start":"2027-03-29",
                    "range_end":"2027-04-15"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(expanded["materialized_count"], 1);
        assert_eq!(expanded["preserved_count"], 1);
        assert_eq!(expanded["occurrences"][0]["recurrence_id"], "2027-04-12");
        let store = Store::open(root.path(), None).unwrap();
        let connection = store.connection().unwrap();
        let root_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM occurrences WHERE series_id='series-edit-following'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let child_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM occurrences WHERE series_id=?1",
                [new_series_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(root_count, 5);
        assert_eq!(child_count, 1);

        let root_after_first_split = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":"series-edit-following"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(
            root_after_first_split["segments"].as_array().unwrap().len(),
            1
        );
        assert_eq!(root_after_first_split["segments"][0]["segment_active"], 1);

        let root_split_again = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                json!({
                    "series_id":"series-edit-following",
                    "scope":"this_and_following",
                    "boundary_recurrence_id":"2027-03-28",
                    "recurrence_rule":"DAILY;COUNT=10",
                    "range_start":"2027-03-27",
                    "range_end":"2027-04-25",
                    "max_results":100
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(root_split_again["status"], "needs_input");
        assert_eq!(root_split_again["code"], "recurrence.segment_has_children");
        assert_eq!(root_split_again["mutation_applied"], false);

        let child_whole_edit = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                json!({
                    "series_id":new_series_id,
                    "scope":"series",
                    "recurrence_rule":"WEEKLY;BYDAY=MO",
                    "range_start":"2027-03-29",
                    "range_end":"2027-04-25",
                    "max_results":100
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(child_whole_edit["status"], "needs_input");
        assert_eq!(child_whole_edit["code"], "recurrence.segment_scope");

        let derived_all_day_dtstart = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                json!({
                    "series_id":new_series_id,
                    "scope":"series",
                    "recurrence_rule":"WEEKLY;BYDAY=MO",
                    "dtstart":"2027-03-29",
                    "range_start":"2027-03-29",
                    "range_end":"2027-04-25",
                    "max_results":100
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(derived_all_day_dtstart["status"], "needs_input");
        assert_eq!(
            derived_all_day_dtstart["code"],
            "recurrence.dtstart_derived"
        );

        let second_preview_args = json!({
            "series_id":new_series_id,
            "scope":"this_and_following",
            "boundary_recurrence_id":"2027-04-12",
            "recurrence_rule":"DAILY;COUNT=10",
            "range_start":"2027-03-29",
            "range_end":"2027-04-25",
            "max_results":100
        });
        let mut boundary_before_start_args = second_preview_args.clone();
        boundary_before_start_args["boundary_recurrence_id"] = json!("2027-03-28");
        let boundary_before_start = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                boundary_before_start_args,
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(boundary_before_start["status"], "needs_input");
        assert_eq!(boundary_before_start["code"], "recurrence.boundary_invalid");
        assert_eq!(boundary_before_start["mutation_applied"], false);

        let mut invalid_boundary_args = second_preview_args.clone();
        invalid_boundary_args["boundary_recurrence_id"] = json!("2027-04-11");
        let invalid_boundary = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                invalid_boundary_args,
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(invalid_boundary["status"], "needs_input");
        assert_eq!(
            invalid_boundary["code"],
            "recurrence.boundary_not_candidate"
        );
        assert_eq!(
            invalid_boundary["options"][0]["id"],
            "select_valid_boundary"
        );
        assert_eq!(invalid_boundary["mutation_applied"], false);
        let second_preview = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                second_preview_args.clone(),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(second_preview["status"], "preview");
        assert_eq!(second_preview["effective_dtstart"], "2027-04-13");
        let mut second_commit_args = second_preview_args.clone();
        second_commit_args["preview_id"] = second_preview["preview_id"].clone();
        let second_committed = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.commit",
                second_commit_args,
            ),
            root.path(),
        )
        .unwrap();
        let second_series_id = second_committed["new_series_id"].as_str().unwrap();
        assert_eq!(second_committed["effective_dtstart"], "2027-04-13");

        let stale_segment_edit = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                second_preview_args.clone(),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(stale_segment_edit["status"], "needs_input");
        assert_eq!(stale_segment_edit["code"], "recurrence.segment_not_latest");

        let no_future_candidate = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                json!({
                    "series_id":second_series_id,
                    "scope":"this_and_following",
                    "boundary_recurrence_id":"2027-04-15",
                    "recurrence_rule":"MONTHLY;BYMONTHDAY=31",
                    "range_start":"2027-04-13",
                    "range_end":"2027-04-25",
                    "max_results":100
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(no_future_candidate["status"], "needs_input");
        assert_eq!(
            no_future_candidate["code"],
            "recurrence.no_future_candidate"
        );

        let root_after_second_split = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":"series-edit-following"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(
            root_after_second_split["segments"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            root_after_second_split["segments"][1]["series_id"],
            second_series_id
        );
        assert_eq!(root_after_second_split["segments"][1]["segment_active"], 1);

        let whole_preview_args = json!({
            "series_id":"series-edit-following",
            "scope":"series",
            "recurrence_rule":"DAILY;COUNT=30",
            "range_start":"2027-03-27",
            "range_end":"2027-04-30",
            "max_results":100
        });
        let whole_preview = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                whole_preview_args.clone(),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(whole_preview["status"], "preview");
        assert_eq!(
            whole_preview["pinned_occurrences"]
                .as_array()
                .unwrap()
                .len(),
            6
        );
        let mut whole_commit_args = whole_preview_args;
        whole_commit_args["preview_id"] = whole_preview["preview_id"].clone();
        let whole_committed = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.commit",
                whole_commit_args,
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(whole_committed["superseded_segments"], 2);

        let after_whole_edit = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":"series-edit-following"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(
            after_whole_edit["series"]["recurrence_rule"],
            "DAILY;COUNT=30"
        );
        assert_eq!(after_whole_edit["segments"].as_array().unwrap().len(), 2);
        assert!(
            after_whole_edit["segments"]
                .as_array()
                .unwrap()
                .iter()
                .all(|segment| segment["segment_active"] == 0)
        );

        let inactive_request = request(
            "api-test-project",
            "recurrence.series.expand",
            json!({
                "series_id":new_series_id,
                "range_start":"2027-03-29",
                "range_end":"2027-04-25"
            }),
        );
        let inactive_request_id = inactive_request.request_id.clone().unwrap();
        let inactive_expand = execute(inactive_request, root.path()).unwrap();
        assert_eq!(inactive_expand["status"], "needs_input");
        assert_eq!(inactive_expand["code"], "recurrence.segment_inactive");
        assert_eq!(inactive_expand["api_version"], 1);
        assert_eq!(inactive_expand["request_id"], inactive_request_id);
        assert_eq!(inactive_expand["context"]["series_id"], new_series_id);
        assert_eq!(inactive_expand["options"][0]["id"], "expand_root_series");
        assert_eq!(inactive_expand["mutation_applied"], false);

        let store = Store::open(root.path(), None).unwrap();
        let os_actor_id = crate::identity::actor_key("api").unwrap();
        let remaining_claims: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM api_requests
                 WHERE project_id=?1 AND actor_id=?2 AND operation='recurrence.series.expand' AND request_id=?3",
                rusqlite::params!["api-test-project", os_actor_id, inactive_request_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(remaining_claims, 0);

        let root_expand = execute(
            request(
                "api-test-project",
                "recurrence.series.expand",
                json!({
                    "series_id":"series-edit-following",
                    "range_start":"2027-03-27",
                    "range_end":"2027-04-30"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(root_expand["materialized_count"], 23);
        assert_eq!(root_expand["preserved_count"], 6);

        let final_root = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":"series-edit-following"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(final_root["occurrences"].as_array().unwrap().len(), 28);
        let second_segment = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":second_series_id}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(second_segment["series"]["segment_active"], 0);
    }

    #[test]
    fn recurrence_series_edit_preview_resolves_dst_gap_and_enforces_bounded_window() {
        let root = setup_project();
        let task = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title":"DST series"}),
            ),
            root.path(),
        )
        .unwrap();
        let task_id = task["task"]["id"].as_i64().unwrap();
        let created = execute(
            request(
                "api-test-project",
                "recurrence.series.create",
                json!({
                    "series_id":"series-edit-dst",
                    "task_id":task_id,
                    "recurrence_rule":"DAILY;COUNT=4",
                    "timezone_id":"Europe/Brussels",
                    "dtstart":"2027-03-27T02:30:00",
                    "duration_seconds":3600,
                    "range_start":"2027-03-27T00:00:00+01:00",
                    "range_end":"2027-03-28T00:00:00+01:00"
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(created["materialized_count"], 1);

        let boundary_mismatch = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                json!({
                    "series_id":"series-edit-dst",
                    "scope":"this_and_following",
                    "boundary_recurrence_id":"2027-03-28T03:30:00",
                    "recurrence_rule":"DAILY;COUNT=4",
                    "range_start":"2027-03-27T00:00:00+01:00",
                    "range_end":"2027-04-02T00:00:00+02:00",
                    "max_results":100
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(boundary_mismatch["status"], "needs_input");
        assert_eq!(boundary_mismatch["code"], "recurrence.boundary_mismatch");

        let preview_args = json!({
            "series_id":"series-edit-dst",
            "scope":"series",
            "recurrence_rule":"DAILY;COUNT=4",
            "range_start":"2027-03-27T00:00:00+01:00",
            "range_end":"2027-03-31T00:00:00+02:00",
            "max_results":100
        });
        let mut bounded_args = preview_args.clone();
        bounded_args["max_results"] = json!(1);
        let bounded = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                bounded_args,
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(bounded["status"], "needs_input");
        assert_eq!(bounded["code"], "recurrence.result_limit_exceeded");
        assert_eq!(bounded["mutation_applied"], false);

        let preview = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                preview_args,
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(preview["status"], "preview");
        let gap_candidate = preview["new_candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|candidate| candidate["recurrence_id"] == "2027-03-28T02:30:00")
            .unwrap();
        assert_eq!(gap_candidate["resolved_local"], "2027-03-28T03:30:00");
        assert_eq!(gap_candidate["resolution"], "GapShiftedForward");
        let resolved_instant =
            chrono::DateTime::parse_from_rfc3339(gap_candidate["start_at"].as_str().unwrap())
                .unwrap()
                .with_timezone(&chrono::Utc);
        assert_eq!(
            resolved_instant.format("%Y-%m-%dT%H:%M:%S").to_string(),
            "2027-03-28T01:30:00"
        );
        let expanded_for_collision = execute(
            request(
                "api-test-project",
                "recurrence.series.expand",
                json!({
                    "series_id":"series-edit-dst",
                    "range_start":"2027-03-27T00:00:00+01:00",
                    "range_end":"2027-03-30T00:00:00+02:00",
                    "max_results":100
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(expanded_for_collision["materialized_count"], 2);

        let identity_collision = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                json!({
                    "series_id":"series-edit-dst",
                    "scope":"this_and_following",
                    "boundary_recurrence_id":"2027-03-28T02:30:00",
                    "recurrence_rule":"DAILY;COUNT=3",
                    "dtstart":"2027-03-29T03:30:00",
                    "range_start":"2027-03-27T00:00:00+01:00",
                    "range_end":"2027-04-01T00:00:00+02:00",
                    "max_results":100
                }),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(identity_collision["status"], "needs_input");
        assert_eq!(identity_collision["code"], "recurrence.identity_collision");

        let fold_task = execute(
            request(
                "api-test-project",
                "task.create",
                json!({"title":"DST fold series"}),
            ),
            root.path(),
        )
        .unwrap();
        let fold_task_id = fold_task["task"]["id"].as_i64().unwrap();
        execute(
            request(
                "api-test-project",
                "recurrence.series.create",
                json!({
                    "series_id":"series-edit-fold",
                    "task_id":fold_task_id,
                    "recurrence_rule":"DAILY;COUNT=4",
                    "timezone_id":"Europe/Brussels",
                    "dtstart":"2027-10-29T01:30:00",
                    "duration_seconds":3600,
                    "range_start":"2027-10-29T00:00:00+02:00",
                    "range_end":"2027-10-30T00:00:00+02:00"
                }),
            ),
            root.path(),
        )
        .unwrap();
        let fold_resolution = execute(
            request(
                "api-test-project",
                "recurrence.series.edit.preview",
                json!({
                    "series_id":"series-edit-fold",
                    "scope":"this_and_following",
                    "boundary_recurrence_id":"2027-10-30T01:30:00",
                    "recurrence_rule":"DAILY;COUNT=3",
                    "dtstart":"2027-10-31T02:30:00",
                    "range_start":"2027-10-29T00:00:00+02:00",
                    "range_end":"2027-11-03T00:00:00+01:00",
                    "max_results":100
                }),
            ),
            root.path(),
        )
        .unwrap();
        // Ambiguous local times resolve to the first occurrence by policy, so
        // this request must remain a preview rather than asking for input.
        assert_eq!(fold_resolution["status"], "preview");
        assert_eq!(fold_resolution["mutation_applied"], false);

        let after_preview = execute(
            request(
                "api-test-project",
                "recurrence.series.get",
                json!({"series_id":"series-edit-dst"}),
            ),
            root.path(),
        )
        .unwrap();
        assert_eq!(after_preview["occurrences"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn legacy_api_v1_contract_fixture_remains_compatible() {
        let root = setup_project();
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../tests/fixtures/api-v1-legacy-contract.json"
        ))
        .expect("legacy API v1 contract fixture");

        for case in cases {
            let request: Request = serde_json::from_value(case["request"].clone())
                .expect("legacy request remains deserializable");
            let request_id = request.request_id.clone();
            let data = execute(request, root.path()).expect("legacy operation succeeds");
            for key in case["legacy_data_keys"].as_array().unwrap() {
                let key = key.as_str().unwrap();
                assert!(data.get(key).is_some(), "legacy response lost field {key}");
            }

            // Preserve the v1 envelope and request_id while allowing additive data fields.
            let response = serde_json::to_value(Success {
                api_version: 1,
                request_id: request_id.clone(),
                ok: true,
                data,
            })
            .unwrap();
            assert_eq!(response["api_version"], 1);
            assert_eq!(response["ok"], true);
            assert_eq!(response["request_id"], request_id.unwrap());
            assert!(response.get("data").is_some());
        }
    }
}
