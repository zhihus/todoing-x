use crate::{
    config::ProjectConfig,
    domain::{ActorContext, ActorId, ProjectId, StatusId, TaskId},
    storage::{
        Group, GroupInput, GroupRepository, GroupUpdate, HintSurface, LockGrant, NewTask, Store,
        StoreError, Task, TaskRepository, owner_id_for_root, task_locked_refusal_hint,
    },
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    process::Command,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    api_version: u32,
    #[serde(default)]
    request_id: Option<String>,
    project_id: String,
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
        required: &["group_id", "task_id", "position"],
        optional: &["reason"],
        errors: &[
            "group_member_not_found",
            "group_not_found",
            "group_reason_required",
            "task_not_found",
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
        .is_some_and(|value| value.is_empty() || value.len() > 128)
    {
        return Err(ApiError {
            code: "invalid_request",
            message: "request_id must contain 1 to 128 characters".into(),
            retryable: false,
            details: json!({}),
            hint: None,
        });
    }
    let operations = schema_operations();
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
    let project_id = ProjectId::new(request.project_id).map_err(|e| ApiError {
        code: "invalid_request",
        message: e.to_string(),
        retryable: false,
        details: json!({}),
        hint: None,
    })?;
    let actor_id = ActorId::new(request.actor_id).map_err(|e| ApiError {
        code: "invalid_request",
        message: e.to_string(),
        retryable: false,
        details: json!({}),
        hint: None,
    })?;
    let actor = ActorContext::new(actor_id);
    if request.operation == "store.init" {
        if request.lock_token.is_some() {
            return Err(invalid("lock_token is not accepted by store.init".into()));
        }
        parse_args::<EmptyArgs>(request.args.clone()).map_err(invalid)?;
        let report = crate::initialization::initialize(root, Some(project_id.clone()))
            .map_err(initialization_error)?;
        return Ok(json!({
            "project_id": report.project_id,
            "schema_version": report.schema_version,
            "api_version": 1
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
    let mut repository = TaskRepository::new(store.clone(), config.clone())
        .map_err(store_error)?
        .with_local_owner_id(owner_id_for_root(root));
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
            Ok(
                json!({"project_id": store.project_id(), "schema_version": schema_version, "api_version": 1, "task_count": task_count, "todoing_version": crate::VERSION, "config": config_json}),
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
            Ok(
                json!({"task": task, "version_no": version_no, "baseline_version_no": baseline.map(|value| value.version_no)}),
            )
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
            let updated = repository.update(&task, &actor).map_err(store_error)?;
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
            let updated = repository.update(&task, &actor).map_err(store_error)?;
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
            let updated = repository.update(&task, &actor).map_err(store_error)?;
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
            let report = store
                .snapshot(args.output_path, args.overwrite)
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
            let report = store
                .restore_snapshot(args.snapshot_path, args.expected_sha256.as_deref())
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
                .map_err(store_error)?;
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
                .map_err(store_error)?;
            Ok(json!({"group": group, "no_op": no_op}))
        }
        "group.member.move" => {
            let args: GroupMemberArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let group = groups
                .member_move(
                    &args.group_id,
                    args.task_id,
                    args.position,
                    &args.reason,
                    &actor,
                )
                .map_err(store_error)?;
            Ok(json!({"group": group}))
        }
        "group.member.remove" => {
            let args: GroupMemberRemoveArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let group = groups
                .member_remove(&args.group_id, args.task_id, &args.reason, &actor)
                .map_err(store_error)?;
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
                .map_err(store_error)?;
            Ok(json!({"group": group}))
        }
        "group.link.remove" => {
            let args: GroupLinkRemoveArgs = parse_args(request.args).map_err(invalid)?;
            let groups = open_group_repository(&store, &config)?;
            let group = groups
                .link_remove(&args.group_id, &args.link_id, &args.reason, &actor)
                .map_err(store_error)?;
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

fn invalid(message: String) -> ApiError {
    ApiError {
        code: "invalid_request",
        message,
        retryable: false,
        details: json!({}),
        hint: None,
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
        | "group_reason_required" => 2,
        "task_not_found"
        | "version_not_found"
        | "dependency_not_found"
        | "external_ref_not_found"
        | "review_version_not_found"
        | "group_not_found"
        | "group_member_not_found"
        | "group_link_not_found" => 3,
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
        | "group_required_link_limit" => 4,
        "io_error"
        | "store_corrupt"
        | "store_busy"
        | "history_record_failed"
        | "snapshot_checksum_mismatch" => 5,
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
            serde_json::from_str::<Request>(&input)
                .map_err(|error| invalid(format!("Invalid JSON request: {error}")))
        });
    let (request_id, response) = match result {
        Ok(request) => {
            let request_id = request.request_id.clone();
            // The CLI stdin transport may supply the lock credential through
            // the environment; the envelope field still takes precedence.
            let fallback = std::env::var("TODOING_LOCK_TOKEN").ok();
            let response = execute_with_lock_fallback(request, Path::new("."), fallback.as_deref());
            (request_id, response)
        }
        Err(error) => (None, Err(error)),
    };
    match response {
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

/// Execute a JSON API v1 request (the same format `todoing api` reads from
/// stdin) and return the HTTP status code plus the response body.
///
/// On success the body is the `data` field of the API response; on failure it
/// is `{"error": message, "code": code}`. This lets the embedded UI server
/// reuse the exact same business logic as the CLI without spawning a
/// subprocess. Client errors (bad request, missing resource, state conflict)
/// map to 4xx; store, IO, and internal failures stay 500.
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
                | "group_link_not_found" => 404,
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
                | "group_required_link_limit" => 409,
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
mod tests {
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
            request_id: Some("test-request".into()),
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
            request_id: Some("contract-test".into()),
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
        assert_eq!(archived["task"]["archived_by"], "contract-test-agent");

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
        assert_eq!(api_exit_code("group_member_conflict"), 4);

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
            request_id: Some("cancel-reason-test".into()),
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
            request_id: Some("status-contract-test".into()),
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
