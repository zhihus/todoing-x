//! Embedded loopback UI server.
//!
//! `todoing ui` serves the built Kanban front-end (embedded at compile time via
//! `rust-embed`) and a small JSON API on `127.0.0.1` only. API routes reuse the
//! exact same in-process JSON API v1 handler as `todoing api`, so the portable
//! build needs no Node.js/Fastify bridge — the front-end talks to the same
//! business logic as the CLI.

use crate::{api, config::ProjectConfig, storage::Store};
use serde_json::{Value, json};
use std::path::Path;
use tiny_http::{Header, Response, Server};

/// Front-end build output, embedded into the binary at compile time.
#[derive(rust_embed::RustEmbed)]
#[folder = "ui/dist"]
struct Assets;

const ACTOR_ID: &str = "todoing-ui";

struct Ctx {
    root: std::path::PathBuf,
    project_id: String,
}

/// Start the UI server and block until the process is terminated.
pub fn run(port: u16, root: &Path) -> Result<(), String> {
    // Resolve the project id from the store itself so the UI is always bound to
    // the project that owns the current working directory.
    let store = Store::open(root, None).map_err(|error| {
        format!(
            "Cannot open the Todoing store: {error}. Run `todoing init` in this directory first."
        )
    })?;
    let project_id = store.project_id().as_str().to_string();
    let ctx = Ctx {
        root: root.to_path_buf(),
        project_id,
    };

    let addr = format!("127.0.0.1:{port}");
    let server = Server::http(&addr).map_err(|error| format!("Cannot bind {addr}: {error}"))?;

    println!("Todoing UI listening at http://{addr} (loopback only)");
    for mut request in server.incoming_requests() {
        let method = request.method().to_string();
        let url = request.url().to_string();
        let mut body_bytes = Vec::new();
        let _ = request.as_reader().read_to_end(&mut body_bytes);
        let body = match std::str::from_utf8(&body_bytes) {
            Ok(text) => text.to_string(),
            Err(_) => {
                // Malformed request encoding: reject instead of corrupting storage.
                let response = Response::from_string(
                    json!({ "error": "Request body is not valid UTF-8" }).to_string(),
                )
                .with_status_code(400)
                .with_header(
                    Header::from_bytes(
                        &b"content-type"[..],
                        &b"application/json; charset=utf-8"[..],
                    )
                    .expect("valid header"),
                );
                let _ = request.respond(response);
                continue;
            }
        };
        let (status, content_type, payload) = route(&method, &url, &body, &ctx);
        let response = Response::from_string(payload)
            .with_status_code(status)
            .with_header(
                Header::from_bytes(&b"content-type"[..], &content_type[..])
                    .expect("valid content-type header"),
            );
        let _ = request.respond(response);
    }
    Ok(())
}

fn route(method: &str, url: &str, body: &str, ctx: &Ctx) -> (u16, String, String) {
    let (path, query) = match url.split_once('?') {
        Some((p, q)) => (p, q),
        None => (url, ""),
    };
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();

    // /api/... routes
    if segments.first() == Some(&"api") {
        return api_route(method, &segments, query, body, ctx);
    }
    static_file(path, ctx)
}

fn api_route(
    method: &str,
    segments: &[&str],
    query: &str,
    body: &str,
    ctx: &Ctx,
) -> (u16, String, String) {
    // segments[0] == "api"
    // Sub-resource routes first: /api/tasks/:id/{status,labels}
    if segments.get(1) == Some(&"tasks")
        && let Some(id) = segments.get(2)
        && let Some(kind) = segments.get(3).copied()
    {
        let task_id = match id.parse::<i64>() {
            Ok(value) if value >= 1 => value,
            _ => return err(400, "Invalid task ID".to_string()),
        };
        return match (method, kind) {
            ("PATCH", "status") => status_set(task_id, body, ctx),
            ("POST", "labels") => label_add(task_id, body, ctx),
            ("DELETE", "labels") => label_remove(task_id, body, ctx),
            _ => not_found(),
        };
    }
    match (method, segments.get(1).copied()) {
        ("GET", Some("health")) => json_ok(json!({ "ok": true, "project_id": ctx.project_id })),
        ("GET", Some("board")) => board(query, ctx),
        ("POST", Some("tasks")) => call_http(ctx, "task.create", parse_body(body)),
        ("GET", Some("tasks")) => task_get(segments.get(2).copied(), ctx),
        ("PATCH", Some("tasks")) => task_update(segments.get(2).copied(), body, ctx),
        _ => not_found(),
    }
}

fn not_found() -> (u16, String, String) {
    err(404, "Not found".to_string())
}

fn status_set(task_id: i64, body: &str, ctx: &Ctx) -> (u16, String, String) {
    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let status_id = match parsed.get("status_id").and_then(Value::as_str) {
        Some(value) => value.to_string(),
        None => return err(400, "Invalid status update".to_string()),
    };
    // The cancellation reason is optional here; the repository enforces the
    // policy when the target status cancels the task.
    let reason = parsed
        .get("reason")
        .and_then(Value::as_str)
        .map(str::to_owned);
    call_http(
        ctx,
        "task.status.set",
        json!({ "task_id": task_id, "status_id": status_id, "reason": reason }),
    )
}

fn label_add(task_id: i64, body: &str, ctx: &Ctx) -> (u16, String, String) {
    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let label = match parsed.get("label").and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => return err(400, "Invalid label".to_string()),
    };
    call_http(
        ctx,
        "task.label.add",
        json!({ "task_id": task_id, "label": label }),
    )
}

fn label_remove(task_id: i64, body: &str, ctx: &Ctx) -> (u16, String, String) {
    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let label = match parsed.get("label").and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => return err(400, "Invalid label".to_string()),
    };
    call_http(
        ctx,
        "task.label.remove",
        json!({ "task_id": task_id, "label": label }),
    )
}

fn board(query: &str, ctx: &Ctx) -> (u16, String, String) {
    let archive_state = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("archive_state="))
        .filter(|value| matches!(*value, "active" | "archived" | "all"))
        .unwrap_or("active");

    // Statuses come from .todoing/config.toml, never from a static list.
    let config_path = ctx.root.join(".todoing").join("config.toml");
    let config_text = match std::fs::read_to_string(&config_path) {
        Ok(text) => text,
        Err(error) => {
            return err(
                400,
                format!("Cannot read {}: {error}", config_path.display()),
            );
        }
    };
    let config = match ProjectConfig::from_toml(&config_text) {
        Ok(config) => config,
        Err(error) => return err(400, error.to_string()),
    };
    let statuses: Vec<Value> = config
        .statuses
        .iter()
        .filter(|status| status.enabled)
        .map(|status| {
            json!({
                "id": status.id,
                "label": status.label,
                "outcome": status.outcome.map(|outcome| match outcome {
                    crate::domain::TaskOutcome::Completed => "completed",
                    crate::domain::TaskOutcome::Cancelled => "cancelled",
                }),
            })
        })
        .collect();

    let args = json!({ "archive_state": archive_state });
    let (status, data) = call(ctx, "task.list", args, None);
    if status != 200 {
        return err_with_code(
            status,
            data.get("error")
                .and_then(Value::as_str)
                .unwrap_or("Task list failed")
                .to_string(),
            data.get("code").and_then(Value::as_str),
        );
    }
    let tasks = data
        .get("tasks")
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    json_ok(json!({ "statuses": statuses, "tasks": tasks }))
}

fn task_get(task_id: Option<&str>, ctx: &Ctx) -> (u16, String, String) {
    let task_id = match task_id.and_then(|raw| raw.parse::<i64>().ok()) {
        Some(id) if id >= 1 => id,
        _ => return err(400, "Invalid task ID".to_string()),
    };
    call_http(ctx, "task.get", json!({ "task_id": task_id }))
}

fn task_update(task_id: Option<&str>, body: &str, ctx: &Ctx) -> (u16, String, String) {
    let task_id = match task_id.and_then(|raw| raw.parse::<i64>().ok()) {
        Some(id) if id >= 1 => id,
        _ => return err(400, "Invalid task ID".to_string()),
    };
    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let mut patch = serde_json::Map::new();
    if let Some(title) = parsed.get("title").and_then(Value::as_str) {
        patch.insert("title".into(), json!(title));
    }
    if let Some(body_text) = parsed.get("body").and_then(Value::as_str) {
        patch.insert("body".into(), json!(body_text));
    }
    if patch.is_empty() {
        return err(400, "Invalid task update".to_string());
    }
    call_http(
        ctx,
        "task.update",
        json!({ "task_id": task_id, "patch": patch }),
    )
}

/// Fresh UUIDv4-shaped request id for the embedded UI server. Mutating API
/// operations are idempotency-gated and reject requests without one; every
/// UI action is a distinct mutation, so a monotonically numbered id is enough.
fn ui_request_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    format!(
        "00000000-0000-4000-8000-{:012x}",
        COUNTER.fetch_add(1, Ordering::SeqCst) + 1
    )
}

/// Build a JSON API v1 request and run it in-process via `api::handle`.
fn call(ctx: &Ctx, operation: &str, args: Value, lock_token: Option<&str>) -> (u16, Value) {
    let mut request = json!({
        "api_version": 1,
        "request_id": ui_request_id(),
        "project_id": ctx.project_id,
        "actor_id": ACTOR_ID,
        "operation": operation,
        "args": args,
    });
    if let Some(token) = lock_token {
        request
            .as_object_mut()
            .expect("request object")
            .insert("lock_token".into(), json!(token));
    }
    api::handle(&request.to_string(), &ctx.root)
}

/// Run an operation and format the result as an HTTP JSON response.
fn call_http(ctx: &Ctx, operation: &str, args: Value) -> (u16, String, String) {
    let (status, data) = call(ctx, operation, args, None);
    (status, json_content_type().into(), data.to_string())
}

fn parse_body(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or(Value::Null)
}

fn static_file(path: &str, _ctx: &Ctx) -> (u16, String, String) {
    // Normalize: strip leading slash, reject traversal.
    let relative = path.trim_start_matches('/');
    if relative.is_empty() || relative == "/" {
        return serve_index();
    }
    if relative.contains("..") {
        return (403, "text/plain; charset=utf-8".into(), "Forbidden".into());
    }
    if let Some(file) = Assets::get(relative) {
        let content_type = content_type_for(relative);
        return (
            200,
            content_type.to_string(),
            String::from_utf8_lossy(&file.data).into_owned(),
        );
    }
    // SPA fallback: paths without an extension are front-end routes.
    if !relative.contains('.') {
        return serve_index();
    }
    (404, "text/plain; charset=utf-8".into(), "Not found".into())
}

fn serve_index() -> (u16, String, String) {
    match Assets::get("index.html") {
        Some(file) => (
            200,
            "text/html; charset=utf-8".into(),
            String::from_utf8_lossy(&file.data).into_owned(),
        ),
        None => (
            500,
            "text/plain; charset=utf-8".into(),
            "UI assets are not embedded in this build. Run the UI build step before `cargo build`."
                .into(),
        ),
    }
}

fn content_type_for(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "map" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn json_content_type() -> &'static str {
    "application/json; charset=utf-8"
}

fn json_ok(value: Value) -> (u16, String, String) {
    (200, json_content_type().into(), value.to_string())
}

fn err(status: u16, message: String) -> (u16, String, String) {
    err_with_code(status, message, None)
}

fn err_with_code(status: u16, message: String, code: Option<&str>) -> (u16, String, String) {
    let mut body = serde_json::Map::new();
    body.insert("error".into(), json!(message));
    if let Some(code) = code {
        body.insert("code".into(), json!(code));
    }
    (
        status,
        json_content_type().into(),
        Value::Object(body).to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ProjectId;

    fn test_context() -> (tempfile::TempDir, Ctx) {
        let root = tempfile::tempdir().expect("temporary project");
        let todoing_dir = root.path().join(".todoing");
        std::fs::create_dir_all(&todoing_dir).expect("create project metadata");
        std::fs::write(
            todoing_dir.join("config.toml"),
            r#"format_version = 1

[[statuses]]
id = "todo"
label = "To Do"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"

[[transitions]]
from = "todo"
to = "cancelled"
"#,
        )
        .expect("write config");
        let store = Store::initialize(root.path(), ProjectId::new("ui-server-tests").unwrap())
            .expect("initialize store");
        let ctx = Ctx {
            root: root.path().to_path_buf(),
            project_id: store.project_id().as_str().to_string(),
        };
        (root, ctx)
    }

    fn dummy_context() -> Ctx {
        Ctx {
            root: std::path::PathBuf::from("."),
            project_id: "ui-server-test".into(),
        }
    }

    #[test]
    fn status_route_maps_reason_required_to_http_400() {
        let (_root, ctx) = test_context();
        let create_body = json!({ "title": "ui smoke", "status_id": "todo" }).to_string();
        let create = route("POST", "/api/tasks", &create_body, &ctx);
        assert_eq!(create.0, 200, "task create failed: {}", create.2);

        let status_body = json!({ "status_id": "cancelled" }).to_string();
        let (status, _, payload) = route("PATCH", "/api/tasks/1/status", &status_body, &ctx);
        assert_eq!(status, 400, "client error must not be a server error");
        let body: Value = serde_json::from_str(&payload).expect("error JSON");
        assert_eq!(body["code"], "reason_required");
        assert!(
            body["error"]
                .as_str()
                .unwrap_or_default()
                .contains("reason is required"),
            "error text must survive next to the code: {body}"
        );
    }

    #[test]
    fn create_route_maps_invalid_status_to_http_400() {
        let (_root, ctx) = test_context();
        let body = json!({ "title": "unknown status", "status_id": "nope" }).to_string();
        let (status, _, payload) = route("POST", "/api/tasks", &body, &ctx);
        assert_eq!(status, 400, "client error must not be a server error");
        let body: Value = serde_json::from_str(&payload).expect("error JSON");
        assert_eq!(body["code"], "invalid_status");
    }

    #[test]
    fn health_route_returns_project_identity() {
        let (status, content_type, body) = route("GET", "/api/health", "", &dummy_context());

        assert_eq!(status, 200);
        assert!(content_type.starts_with("application/json"));
        let payload: Value = serde_json::from_str(&body).expect("valid JSON");
        assert!(payload["ok"].as_bool().unwrap_or(false));
        assert_eq!(payload["project_id"], "ui-server-test");
    }

    #[test]
    fn label_route_rejects_empty_label_before_storage_access() {
        let (status, _, body) = route("POST", "/api/tasks/1/labels", "{}", &dummy_context());

        assert_eq!(status, 400);
        let payload: Value = serde_json::from_str(&body).expect("valid JSON");
        assert_eq!(payload["error"], "Invalid label");
    }

    #[test]
    fn unknown_api_route_returns_not_found() {
        let (status, _, body) = route("GET", "/api/not-a-route", "", &dummy_context());

        assert_eq!(status, 404);
        let payload: Value = serde_json::from_str(&body).expect("valid JSON");
        assert_eq!(payload["error"], "Not found");
    }

    #[test]
    fn static_file_route_rejects_path_traversal() {
        let (status, _, body) = route("GET", "/../Cargo.toml", "", &dummy_context());

        assert_eq!(status, 403);
        assert_eq!(body, "Forbidden");
    }
}
