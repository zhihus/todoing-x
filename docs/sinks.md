# Sink adapters

Todoing tick reads the local-only .todoing/sinks.toml registry. The file is not tracked by Git. A recipient snapshot must contain a configured sink_id; there is no fallback to arbitrary commands or URLs.

## Example

~~~toml
version = 1
allowed_executables = ["/opt/todoing/bin/notify"]

[[sinks]]
id = "notify-command"
type = "exec"
executable = "/opt/todoing/bin/notify"
args = ["--protocol", "todoing.sink.v1"]
timeout_seconds = 15
enabled = true

[sinks.environment]
NOTIFY_TOKEN = "env:TODOING_NOTIFY_TOKEN"

[[sinks]]
id = "operations-webhook"
type = "webhook"
url = "https://notify.example.com/todoing"
allowed_hosts = ["notify.example.com"]
timeout_seconds = 15
enabled = true

[sinks.headers]
Authorization = "env:TODOING_WEBHOOK_TOKEN"
~~~

Recipient snapshots are immutable per delivery, for example:

~~~json
{"sink_id":"notify-command","route":{"to":"operations"}}
~~~

## Command protocol

- The executable path must be absolute, regular, non-symlink and listed in allowed_executables.
- Todoing starts the executable directly; it does not invoke a shell.
- A version 1 JSON request is written to stdin. It contains the delivery ID, stable idempotency key, alarm/occurrence IDs, recipient key, scheduled time and recipient snapshot.
- Exit code 0 with empty stdout means success. Otherwise stdout may contain a JSON response with outcome equal to success, transient_failure or permanent_failure.
- Exit codes 64–69 are permanent failures; other non-zero exit codes and timeouts are transient.
- Request and response sizes are bounded. Stderr is never copied into delivery diagnostics.

## Webhook protocol

- HTTPS only; exact host allowlist is mandatory.
- DNS results are pinned for the request. Private, loopback, link-local, multicast and reserved IP ranges are rejected.
- Redirects and environment proxies are disabled. TLS certificate validation remains enabled.
- 2xx is success, 429/5xx are transient failures, and other non-2xx statuses are permanent failures.
- Sensitive headers must use env:NAME references. URL query strings and user-info are rejected.

## Running

todoing tick --plan-only persists planned deliveries and advances the tick watermark without dispatching.

todoing tick plans, claims and dispatches due deliveries. If no sink registry exists, due rows remain pending and the command reports that dispatch was deferred. The default claim lease is 120 seconds; configured sink timeouts are capped at 60 seconds.
