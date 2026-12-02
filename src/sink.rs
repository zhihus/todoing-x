use reqwest::{
    Url,
    blocking::Client,
    header::{CONTENT_TYPE, HeaderName, HeaderValue},
    redirect::Policy,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_REQUEST_BYTES: usize = 256 * 1024;
const MAX_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize)]
pub struct SinkRequest {
    pub schema: String,
    pub project_id: String,
    pub delivery_id: String,
    pub idempotency_key: String,
    pub attempt_number: u32,
    pub cycle_id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_delivery_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_code: Option<String>,
    pub alarm_id: String,
    pub entity_id: String,
    pub occurrence_id: Option<String>,
    pub scheduled_at: String,
    pub timezone_id: String,
    pub text: String,
    pub recipient_key: String,
    pub recipient_snapshot: Value,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SinkFailureClass {
    Transient,
    Permanent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SinkOutcome {
    Success,
    Failure {
        classification: SinkFailureClass,
        error_code: String,
        diagnostic: String,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SinkRegistry {
    pub version: u32,
    #[serde(default)]
    pub allowed_executables: Vec<PathBuf>,
    #[serde(default)]
    pub sinks: Vec<SinkConfig>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SinkConfig {
    Exec {
        id: String,
        executable: PathBuf,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default = "default_exec_timeout_seconds")]
        timeout_seconds: u64,
        #[serde(default)]
        environment: BTreeMap<String, String>,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Webhook {
        id: String,
        url: String,
        allowed_hosts: Vec<String>,
        #[serde(default = "default_webhook_timeout_seconds")]
        timeout_seconds: u64,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default = "default_true")]
        enabled: bool,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SinkResponse {
    schema: String,
    accepted: bool,
    classification: String,
    #[serde(default)]
    error_code: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

fn parse_sink_response(bytes: &[u8]) -> SinkOutcome {
    let response: SinkResponse = match serde_json::from_slice(bytes) {
        Ok(response) => response,
        Err(_) => {
            return permanent(
                "sink_protocol_error",
                "sink returned a malformed versioned response",
            );
        }
    };
    if response.schema != "todoing.sink.v1" {
        return permanent(
            "sink_protocol_error",
            "sink response schema is not todoing.sink.v1",
        );
    }
    if response.accepted && response.classification == "success" {
        return SinkOutcome::Success;
    }
    let Some(error_code) = response
        .error_code
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    else {
        return permanent(
            "sink_protocol_error",
            "rejected sink response has no stable error_code",
        );
    };
    let Some(message) = response
        .message
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    else {
        return permanent(
            "sink_protocol_error",
            "rejected sink response has no safe message",
        );
    };
    match (response.accepted, response.classification.as_str()) {
        (false, "transient") => transient(error_code, message),
        (false, "permanent") => permanent(error_code, message),
        _ => permanent(
            "sink_protocol_error",
            "sink response accepted/classification fields are inconsistent",
        ),
    }
}

impl SinkRegistry {
    pub fn load_optional(project_root: &Path) -> Result<Option<Self>, String> {
        let path = project_root.join(".todoing").join("sinks.toml");
        let source = match fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
        };
        let registry: Self = toml::from_str(&source)
            .map_err(|error| format!("invalid sink registry {}: {error}", path.display()))?;
        registry.validate()?;
        Ok(Some(registry))
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!(
                "unsupported sink registry version: {}",
                self.version
            ));
        }
        let mut ids = HashSet::new();
        let allowed = self
            .allowed_executables
            .iter()
            .map(|path| canonical_executable(path))
            .collect::<Result<HashSet<_>, _>>()?;
        for sink in &self.sinks {
            let id = sink.id();
            if id.trim().is_empty() || id.len() > 128 || !ids.insert(id.to_string()) {
                return Err(format!("invalid or duplicate sink id: {id}"));
            }
            match sink {
                SinkConfig::Exec {
                    executable,
                    args,
                    timeout_seconds,
                    environment,
                    ..
                } => {
                    let canonical = canonical_executable(executable)?;
                    if !allowed.contains(&canonical) {
                        return Err(format!(
                            "executable for sink {id} is not in allowed_executables"
                        ));
                    }
                    if !(1..=60).contains(timeout_seconds) {
                        return Err(format!("invalid timeout for sink {id}"));
                    }
                    if args.iter().any(|arg| arg.contains('\0')) {
                        return Err(format!("NUL byte in arguments for sink {id}"));
                    }
                    validate_env_map(environment, id)?;
                }
                SinkConfig::Webhook {
                    url,
                    allowed_hosts,
                    timeout_seconds,
                    headers,
                    ..
                } => {
                    validate_webhook_config(url, allowed_hosts, *timeout_seconds, headers, id)?;
                }
            }
        }
        Ok(())
    }

    pub fn dispatch(&self, request: &SinkRequest) -> SinkOutcome {
        let sink_id = request
            .recipient_snapshot
            .get("sink_id")
            .and_then(Value::as_str);
        let Some(sink_id) = sink_id else {
            return permanent("missing_sink_id", "recipient snapshot has no sink_id");
        };
        let Some(sink) = self.sinks.iter().find(|sink| sink.id() == sink_id) else {
            return permanent(
                "unknown_sink",
                "sink_id is not present in the local allowlist",
            );
        };
        if !sink.enabled() {
            return permanent("sink_disabled", "configured sink is disabled");
        }
        match sink {
            SinkConfig::Exec {
                executable,
                args,
                timeout_seconds,
                environment,
                ..
            } => dispatch_exec(executable, args, *timeout_seconds, environment, request),
            SinkConfig::Webhook {
                url,
                allowed_hosts,
                timeout_seconds,
                headers,
                ..
            } => dispatch_webhook(url, allowed_hosts, *timeout_seconds, headers, request),
        }
    }
}

impl SinkConfig {
    fn id(&self) -> &str {
        match self {
            Self::Exec { id, .. } | Self::Webhook { id, .. } => id,
        }
    }

    fn enabled(&self) -> bool {
        match self {
            Self::Exec { enabled, .. } | Self::Webhook { enabled, .. } => *enabled,
        }
    }
}

fn default_exec_timeout_seconds() -> u64 {
    30
}

fn default_webhook_timeout_seconds() -> u64 {
    15
}

fn default_true() -> bool {
    true
}

fn canonical_executable(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!(
            "executable path must be absolute: {}",
            path.display()
        ));
    }
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect executable {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!(
            "executable must be a regular non-symlink file: {}",
            path.display()
        ));
    }
    path.canonicalize()
        .map_err(|error| format!("cannot resolve executable {}: {error}", path.display()))
}

fn validate_env_map(values: &BTreeMap<String, String>, sink_id: &str) -> Result<(), String> {
    for (key, value) in values {
        if key.is_empty()
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
            || !value.starts_with("env:")
            || value.len() <= 4
        {
            return Err(format!(
                "sink {sink_id} environment values must be env:NAME references"
            ));
        }
    }
    Ok(())
}

fn validate_webhook_config(
    url: &str,
    allowed_hosts: &[String],
    timeout_seconds: u64,
    headers: &BTreeMap<String, String>,
    sink_id: &str,
) -> Result<(), String> {
    if !(1..=60).contains(&timeout_seconds) {
        return Err(format!("invalid timeout for sink {sink_id}"));
    }
    let parsed = Url::parse(url).map_err(|error| format!("invalid webhook URL: {error}"))?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
        || parsed.query().is_some()
    {
        return Err(format!("webhook sink {sink_id} must use a clean HTTPS URL"));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| format!("webhook sink {sink_id} has no host"))?
        .to_ascii_lowercase();
    if allowed_hosts.is_empty()
        || !allowed_hosts
            .iter()
            .any(|allowed| allowed.to_ascii_lowercase() == host)
    {
        return Err(format!(
            "webhook host for sink {sink_id} is not allowlisted"
        ));
    }
    for (name, value) in headers {
        HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| format!("invalid header name for sink {sink_id}"))?;
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "host"
                | "content-type"
                | "content-length"
                | "transfer-encoding"
                | "connection"
                | "proxy-connection"
                | "te"
                | "trailer"
                | "upgrade"
        ) {
            return Err(format!(
                "header {name} is controlled by the webhook adapter"
            ));
        }
        if value.starts_with("env:") {
            if value.len() <= 4 {
                return Err(format!("empty environment reference for sink {sink_id}"));
            }
        } else if matches!(
            name.to_ascii_lowercase().as_str(),
            "authorization" | "proxy-authorization" | "cookie" | "x-api-key"
        ) {
            return Err(format!(
                "sensitive webhook header {name} must use an env:NAME reference"
            ));
        }
        if value.contains('\r') || value.contains('\n') {
            return Err(format!("newline in webhook header for sink {sink_id}"));
        }
    }
    Ok(())
}

fn dispatch_exec(
    executable: &Path,
    args: &[String],
    timeout_seconds: u64,
    environment: &BTreeMap<String, String>,
    request: &SinkRequest,
) -> SinkOutcome {
    let payload = match serde_json::to_vec(request) {
        Ok(mut payload) if payload.len() < MAX_REQUEST_BYTES => {
            payload.push(b'\n');
            payload
        }
        Ok(_) => return permanent("request_too_large", "sink request exceeds 256 KiB"),
        Err(_) => return permanent("request_serialization", "could not serialize sink request"),
    };
    let mut command = Command::new(executable);
    command
        .args(args)
        .env_clear()
        .env("TODOING_PROTOCOL_VERSION", "1")
        .env("TODOING_DELIVERY_ID", &request.delivery_id)
        .env("TODOING_IDEMPOTENCY_KEY", &request.idempotency_key)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if cfg!(windows)
        && let Ok(system_root) = std::env::var("SystemRoot")
    {
        command.env("SystemRoot", system_root);
    }
    let mut resolved_secrets = Vec::new();
    for (key, reference) in environment {
        match resolve_env_reference(reference) {
            Ok(value) => {
                resolved_secrets.push(value.clone());
                command.env(key, value);
            }
            Err(error) => return permanent("missing_environment", &error),
        }
    }

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return permanent(
                "sink_spawn_failed",
                &format!("could not start configured executable: {error}"),
            );
        }
    };
    let Some(stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return permanent("sink_protocol_error", "sink stdin pipe is unavailable");
    };
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    let stdin_writer = thread::spawn(move || {
        let mut stdin = stdin;
        stdin.write_all(&payload)
    });
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let stdout_reader = read_bounded(stdout, MAX_RESPONSE_BYTES);
    let stderr_reader = read_bounded(stderr, MAX_RESPONSE_BYTES);
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                timed_out = true;
                let _ = child.kill();
                break child.wait().ok();
            }
            Err(_) => {
                let _ = child.kill();
                break child.wait().ok();
            }
        }
    };
    let stdin_written = stdin_writer.join().ok().and_then(Result::ok).is_some();
    let stdout = stdout_reader
        .join()
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    let _stderr = stderr_reader
        .join()
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    if timed_out {
        return transient("sink_timeout", "configured sink exceeded its timeout");
    }
    if !stdin_written {
        return transient("sink_stdin_failed", "could not write request to sink");
    }
    if stdout.len() > MAX_RESPONSE_BYTES {
        return permanent("sink_response_too_large", "sink response exceeds 64 KiB");
    }
    let Some(status) = status else {
        return transient("sink_wait_failed", "could not collect sink process status");
    };
    if !status.success() {
        let code = status.code().unwrap_or(-1);
        return if (64..=69).contains(&code) {
            permanent(
                "sink_rejected",
                &format!("sink exited with permanent code {code}"),
            )
        } else {
            transient(
                "sink_process_failed",
                &format!("sink exited with code {code}"),
            )
        };
    }
    redact_outcome(parse_sink_response(&stdout), &resolved_secrets)
}

fn read_bounded<R>(reader: R, limit: usize) -> thread::JoinHandle<Result<Vec<u8>, std::io::Error>>
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let mut bytes = Vec::new();
        reader.take((limit + 1) as u64).read_to_end(&mut bytes)?;
        Ok(bytes)
    })
}

fn dispatch_webhook(
    url: &str,
    allowed_hosts: &[String],
    timeout_seconds: u64,
    headers: &BTreeMap<String, String>,
    request: &SinkRequest,
) -> SinkOutcome {
    let parsed = match Url::parse(url) {
        Ok(parsed) => parsed,
        Err(_) => return permanent("invalid_webhook_url", "configured webhook URL is invalid"),
    };
    let Some(host) = parsed.host_str() else {
        return permanent("invalid_webhook_host", "configured webhook URL has no host");
    };
    if !allowed_hosts
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(host))
    {
        return permanent(
            "webhook_host_not_allowlisted",
            "webhook host is not allowlisted",
        );
    }
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addresses = match resolve_public_addresses(host, port) {
        Ok(addresses) => addresses,
        Err(error)
            if error.starts_with("webhook DNS resolution failed")
                || error == "webhook host resolved to no addresses" =>
        {
            return transient("webhook_dns", &error);
        }
        Err(error) => return permanent("webhook_address_rejected", &error),
    };
    let client = match Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(timeout_seconds))
        .no_proxy()
        .resolve_to_addrs(host, &addresses)
        .build()
    {
        Ok(client) => client,
        Err(_) => {
            return permanent(
                "webhook_client_config",
                "could not configure webhook client",
            );
        }
    };
    let mut builder = client.post(parsed).header(CONTENT_TYPE, "application/json");
    let mut resolved_secrets = Vec::new();
    for (name, value) in headers {
        let value = match resolve_header_value(value) {
            Ok(value) => value,
            Err(error) => return permanent("missing_environment", &error),
        };
        resolved_secrets.push(value.clone());
        let name = match HeaderName::from_bytes(name.as_bytes()) {
            Ok(name) => name,
            Err(_) => return permanent("invalid_header", "configured webhook header is invalid"),
        };
        let value = match HeaderValue::from_str(&value) {
            Ok(value) => value,
            Err(_) => {
                return permanent(
                    "invalid_header",
                    "configured webhook header value is invalid",
                );
            }
        };
        builder = builder.header(name, value);
    }
    let payload = match serde_json::to_vec(request) {
        Ok(payload) if payload.len() <= MAX_REQUEST_BYTES => payload,
        Ok(_) => return permanent("request_too_large", "sink request exceeds 64 KiB"),
        Err(_) => return permanent("request_serialization", "could not serialize sink request"),
    };
    let mut response = match builder.body(payload).send() {
        Ok(response) => response,
        Err(error) if error.is_timeout() || error.is_connect() => {
            return transient("webhook_transport", "webhook transport failed");
        }
        Err(_) => return transient("webhook_request_failed", "webhook request failed"),
    };
    let status = response.status();
    let mut body = Vec::new();
    if response
        .by_ref()
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut body)
        .is_err()
        || body.len() > MAX_RESPONSE_BYTES
    {
        return transient(
            "webhook_response_read",
            "webhook response could not be read safely",
        );
    }
    if status.is_success() {
        redact_outcome(parse_sink_response(&body), &resolved_secrets)
    } else if status.as_u16() == 429 || status.is_server_error() {
        transient(
            &format!("http_{}", status.as_u16()),
            "webhook returned a retryable HTTP status",
        )
    } else {
        permanent(
            &format!("http_{}", status.as_u16()),
            "webhook rejected the delivery",
        )
    }
}

fn redact_outcome(outcome: SinkOutcome, secrets: &[String]) -> SinkOutcome {
    let SinkOutcome::Failure {
        classification,
        error_code,
        diagnostic,
    } = outcome
    else {
        return outcome;
    };
    let redact = |mut value: String| {
        for secret in secrets.iter().filter(|secret| secret.len() >= 3) {
            value = value.replace(secret, "[REDACTED]");
        }
        value
    };
    SinkOutcome::Failure {
        classification,
        error_code: redact(error_code),
        diagnostic: redact(diagnostic),
    }
}

fn resolve_public_addresses(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    let addresses = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        (host, port)
            .to_socket_addrs()
            .map_err(|error| format!("webhook DNS resolution failed: {error}"))?
            .collect::<Vec<_>>()
    };
    if addresses.is_empty() {
        return Err("webhook host resolved to no addresses".into());
    }
    if addresses.iter().any(|address| !is_public_ip(address.ip())) {
        return Err("webhook host resolves to a private or reserved address".into());
    }
    Ok(addresses)
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_ipv4(ip),
        IpAddr::V6(ip) => is_public_ipv6(ip),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let in_range = |network: [u8; 4], mask: u8| {
        let mask_value = u32::MAX << (32 - mask);
        (u32::from(ip) & mask_value) == (u32::from(Ipv4Addr::from(network)) & mask_value)
    };
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || octets[0] == 0
        || octets[0] >= 240
        || in_range([100, 64, 0, 0], 10)
        || in_range([192, 0, 0, 0], 24)
        || in_range([192, 0, 2, 0], 24)
        || in_range([192, 88, 99, 0], 24)
        || in_range([198, 18, 0, 0], 15)
        || in_range([198, 51, 100, 0], 24)
        || in_range([203, 0, 113, 0], 24))
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_public_ipv4(mapped);
    }
    let segments = ip.segments();
    if (segments[0] & 0xe000) != 0x2000 {
        return false;
    }
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_unicast_link_local()
        || ip.is_unique_local()
        || segments[0] == 0x2001 && segments[1] <= 0x01ff
        || segments[0] == 0x2001 && segments[1] == 0x0db8
        || segments[0] == 0x2001 && (segments[1] & 0xfff0) == 0x0010
        || segments[0] == 0x2001 && (segments[1] & 0xfff0) == 0x0020
        || segments[0] == 0x2002
        || segments[0] == 0x3fff && (segments[1] & 0xfff0) == 0
        || segments[0] == 0x0064 && segments[1] == 0xff9b)
}

fn resolve_env_reference(reference: &str) -> Result<String, String> {
    let name = reference
        .strip_prefix("env:")
        .ok_or_else(|| "secret values must use env:NAME references".to_string())?;
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err("invalid environment variable reference".into());
    }
    std::env::var(name).map_err(|_| format!("required environment variable {name} is missing"))
}

fn resolve_header_value(value: &str) -> Result<String, String> {
    if value.starts_with("env:") {
        resolve_env_reference(value)
    } else {
        Ok(value.to_string())
    }
}

fn transient(error_code: &str, diagnostic: &str) -> SinkOutcome {
    SinkOutcome::Failure {
        classification: SinkFailureClass::Transient,
        error_code: truncate(error_code, 128),
        diagnostic: truncate(diagnostic, 2048),
    }
}

fn permanent(error_code: &str, diagnostic: &str) -> SinkOutcome {
    SinkOutcome::Failure {
        classification: SinkFailureClass::Permanent,
        error_code: truncate(error_code, 128),
        diagnostic: truncate(diagnostic, 2048),
    }
}

fn truncate(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sink_diagnostics_redact_resolved_secret_values() {
        let outcome = SinkOutcome::Failure {
            classification: SinkFailureClass::Permanent,
            error_code: "remote_secret_value".into(),
            diagnostic: "Authorization rejected: remote_secret_value".into(),
        };
        assert_eq!(
            redact_outcome(outcome, &["remote_secret_value".into()]),
            SinkOutcome::Failure {
                classification: SinkFailureClass::Permanent,
                error_code: "[REDACTED]".into(),
                diagnostic: "Authorization rejected: [REDACTED]".into(),
            }
        );
    }

    #[test]
    fn recovery_summary_payload_is_serialized_separately_from_recipient_snapshot() {
        let request = SinkRequest {
            schema: "todoing.sink.v1".into(),
            project_id: "test-project".into(),
            attempt_number: 1,
            cycle_id: "test-cycle".into(),
            kind: "recovery_summary".into(),
            parent_delivery_id: None,
            failure_code: None,
            entity_id: "event-1".into(),
            timezone_id: "UTC".into(),
            text: "Recovery summary".into(),
            created_at: "2026-01-01T11:00:00Z".into(),
            delivery_id: "recovery-1".into(),
            idempotency_key: "recovery-key".into(),
            alarm_id: "recovery:recovery-1".into(),
            occurrence_id: None,
            recipient_key: "recipient-1".into(),
            scheduled_at: "2026-01-01T11:00:00Z".into(),
            recipient_snapshot: serde_json::json!({"sink_id":"local"}),
            payload: Some(serde_json::json!({"count":3,"delivery_ids":["d1","d2","d3"]})),
        };
        let value = serde_json::to_value(request).unwrap();
        assert_eq!(value["recipient_snapshot"]["sink_id"], "local");
        assert_eq!(value["payload"]["count"], 3);
        assert_eq!(value["kind"], "recovery_summary");
    }

    #[test]
    fn sink_request_serializes_fallback_kind_and_parent_failure() {
        let request = SinkRequest {
            schema: "todoing.sink.v1".into(),
            project_id: "test-project".into(),
            attempt_number: 1,
            cycle_id: "test-cycle".into(),
            kind: "fallback_notice".into(),
            parent_delivery_id: Some("primary-1".into()),
            failure_code: Some("primary_timeout".into()),
            entity_id: "event-1".into(),
            timezone_id: "UTC".into(),
            text: "Fallback notice".into(),
            created_at: "2026-01-01T10:00:00Z".into(),
            delivery_id: "fallback-1".into(),
            idempotency_key: "fallback-key".into(),
            alarm_id: "alarm-1".into(),
            occurrence_id: None,
            recipient_key: "recipient-1".into(),
            scheduled_at: "2026-01-01T10:00:00Z".into(),
            recipient_snapshot: serde_json::json!({"sink_id":"secondary"}),
            payload: None,
        };
        let value = serde_json::to_value(request).unwrap();
        assert_eq!(value["kind"], "fallback_notice");
        assert_eq!(value["parent_delivery_id"], "primary-1");
        assert_eq!(value["failure_code"], "primary_timeout");
    }

    #[test]
    fn rejects_private_and_reserved_ip_ranges() {
        for value in [
            "0.1.2.3",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "192.0.2.1",
            "198.18.0.1",
            "203.0.113.1",
            "240.0.0.1",
            "::1",
            "fc00::1",
            "fe80::1",
            "2001:db8::1",
            "2002::1",
        ] {
            assert!(
                !is_public_ip(value.parse().unwrap()),
                "{value} must be blocked"
            );
        }
        assert!(is_public_ip("1.1.1.1".parse().unwrap()));
        assert!(is_public_ip("2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn webhook_requires_https_and_exact_host_allowlist() {
        assert!(
            validate_webhook_config(
                "http://example.com/hook",
                &["example.com".into()],
                10,
                &BTreeMap::new(),
                "test"
            )
            .is_err()
        );
        assert!(
            validate_webhook_config(
                "https://example.com/hook",
                &["other.example".into()],
                10,
                &BTreeMap::new(),
                "test"
            )
            .is_err()
        );
        assert!(
            validate_webhook_config(
                "https://example.com/hook",
                &["example.com".into()],
                10,
                &BTreeMap::new(),
                "test"
            )
            .is_ok()
        );
    }

    #[test]
    fn sensitive_webhook_headers_must_reference_environment() {
        let headers = BTreeMap::from([("Authorization".into(), "Bearer literal-secret".into())]);
        assert!(
            validate_webhook_config(
                "https://example.com/hook",
                &["example.com".into()],
                10,
                &headers,
                "test"
            )
            .is_err()
        );
    }

    #[test]
    fn allowlisted_command_sink_executes_without_implicit_shell() {
        if !cfg!(windows) && !cfg!(target_os = "linux") {
            return;
        }
        let (executable, args) = if cfg!(windows) {
            let system_root = std::env::var("SystemRoot").unwrap();
            (
                PathBuf::from(system_root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe"),
                vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    r#"Get-Content -Raw | Out-Null; Write-Output '{"schema":"todoing.sink.v1","accepted":true,"classification":"success"}'"#.into(),
                ],
            )
        } else {
            let executable = ["/usr/bin/printf", "/bin/printf"]
                .iter()
                .map(PathBuf::from)
                .find(|path| path.is_file())
                .unwrap();
            (
                executable,
                vec![
                    "{\"schema\":\"todoing.sink.v1\",\"accepted\":true,\"classification\":\"success\"}\n".into(),
                ],
            )
        };
        let executable = executable.canonicalize().unwrap();
        let registry = SinkRegistry {
            version: 1,
            allowed_executables: vec![executable.clone()],
            sinks: vec![SinkConfig::Exec {
                id: "local".into(),
                executable,
                args,
                timeout_seconds: 10,
                environment: BTreeMap::new(),
                enabled: true,
            }],
        };
        registry.validate().unwrap();
        let request = SinkRequest {
            schema: "todoing.sink.v1".into(),
            project_id: "test-project".into(),
            attempt_number: 1,
            cycle_id: "test-cycle".into(),
            kind: "reminder".into(),
            parent_delivery_id: None,
            failure_code: None,
            entity_id: "event-1".into(),
            timezone_id: "UTC".into(),
            text: "Reminder".into(),
            created_at: "2026-01-01T10:00:00Z".into(),
            delivery_id: "delivery-1".into(),
            idempotency_key: "key-1".into(),
            alarm_id: "alarm-1".into(),
            occurrence_id: None,
            recipient_key: "recipient-1".into(),
            scheduled_at: "2026-01-01T10:00:00Z".into(),
            recipient_snapshot: serde_json::json!({"sink_id":"local"}),
            payload: None,
        };
        assert_eq!(registry.dispatch(&request), SinkOutcome::Success);
    }

    #[test]
    fn executable_sink_timeout_is_classified_as_transient() {
        if !cfg!(windows) && !cfg!(target_os = "linux") {
            return;
        }
        let (executable, args) = if cfg!(windows) {
            let system_root = std::env::var("SystemRoot").unwrap();
            (
                PathBuf::from(system_root)
                    .join("System32")
                    .join("WindowsPowerShell")
                    .join("v1.0")
                    .join("powershell.exe"),
                vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    "Start-Sleep -Seconds 3".into(),
                ],
            )
        } else {
            let executable = ["/usr/bin/sleep", "/bin/sleep"]
                .iter()
                .map(PathBuf::from)
                .find(|path| path.is_file())
                .unwrap();
            (executable, vec!["3".into()])
        };
        let executable = executable.canonicalize().unwrap();
        let registry = SinkRegistry {
            version: 1,
            allowed_executables: vec![executable.clone()],
            sinks: vec![SinkConfig::Exec {
                id: "slow".into(),
                executable,
                args,
                timeout_seconds: 1,
                environment: BTreeMap::new(),
                enabled: true,
            }],
        };
        registry.validate().unwrap();
        let request = SinkRequest {
            schema: "todoing.sink.v1".into(),
            project_id: "test-project".into(),
            attempt_number: 1,
            cycle_id: "test-cycle".into(),
            kind: "reminder".into(),
            parent_delivery_id: None,
            failure_code: None,
            entity_id: "event-timeout".into(),
            timezone_id: "UTC".into(),
            text: "Reminder timeout".into(),
            created_at: "2026-01-01T10:00:00Z".into(),
            delivery_id: "delivery-timeout".into(),
            idempotency_key: "key-timeout".into(),
            alarm_id: "alarm-timeout".into(),
            occurrence_id: None,
            recipient_key: "recipient-timeout".into(),
            scheduled_at: "2026-01-01T10:00:00Z".into(),
            recipient_snapshot: serde_json::json!({"sink_id":"slow"}),
            payload: None,
        };
        assert!(matches!(
            registry.dispatch(&request),
            SinkOutcome::Failure {
                classification: SinkFailureClass::Transient,
                error_code,
                ..
            } if error_code == "sink_timeout"
        ));
    }

    #[test]
    fn unknown_sink_id_is_permanent_and_does_not_fall_back_to_a_command() {
        let registry = SinkRegistry {
            version: 1,
            allowed_executables: Vec::new(),
            sinks: Vec::new(),
        };
        let request = SinkRequest {
            schema: "todoing.sink.v1".into(),
            project_id: "test-project".into(),
            attempt_number: 1,
            cycle_id: "test-cycle".into(),
            kind: "reminder".into(),
            parent_delivery_id: None,
            failure_code: None,
            delivery_id: "delivery-1".into(),
            idempotency_key: "key-1".into(),
            alarm_id: "alarm-1".into(),
            entity_id: "event-1".into(),
            occurrence_id: None,
            scheduled_at: "2026-01-01T10:00:00Z".into(),
            timezone_id: "UTC".into(),
            text: "Reminder".into(),
            recipient_key: "recipient-1".into(),
            recipient_snapshot: serde_json::json!({"sink_id":"not-configured"}),
            created_at: "2026-01-01T10:00:00Z".into(),
            payload: None,
        };
        assert!(matches!(
            registry.dispatch(&request),
            SinkOutcome::Failure {
                classification: SinkFailureClass::Permanent,
                ..
            }
        ));
    }

    #[test]
    fn sink_response_requires_versioned_success_and_classified_failures() {
        assert_eq!(
            parse_sink_response(
                br#"{ "schema":"todoing.sink.v1","accepted":true,"classification":"success" }"#
            ),
            SinkOutcome::Success
        );
        assert!(matches!(
            parse_sink_response(br#"{ "schema":"todoing.sink.v1","accepted":false,"classification":"transient","error_code":"busy","message":"retry later" }"#),
            SinkOutcome::Failure { classification: SinkFailureClass::Transient, error_code, .. } if error_code == "busy"
        ));
        assert!(matches!(
            parse_sink_response(br#"{ "schema":"todoing.sink.v1","accepted":true,"classification":"success","secret":"leak" }"#),
            SinkOutcome::Failure {
                classification: SinkFailureClass::Permanent,
                error_code,
                ..
            } if error_code == "sink_protocol_error"
        ));
        assert!(matches!(
            parse_sink_response(br#"{ "protocol_version":1,"outcome":"success" }"#),
            SinkOutcome::Failure { classification: SinkFailureClass::Permanent, error_code, .. } if error_code == "sink_protocol_error"
        ));
    }
}
