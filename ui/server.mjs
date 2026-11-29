import Fastify from "fastify";
import fastifyStatic from "@fastify/static";
import { parse as parseToml } from "smol-toml";
import { spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(process.env.TODOING_ROOT || path.join(here, ".."));
const binary = process.env.TODOING_BIN || (process.platform === "win32" ? "todoing.exe" : "todoing");
const projectId = process.env.TODOING_PROJECT_ID;
const actorId = process.env.TODOING_ACTOR_ID || "todoing-ui";
const port = Number(process.env.TODOING_UI_PORT || 4174);
const dist = path.join(here, "dist");

if (!projectId) {
  console.error("TODOING_PROJECT_ID is required. Set it to the project ID returned by todoing init/store.info.");
  process.exit(1);
}

class TodoingError extends Error {
  constructor(response) {
    super(response?.error?.message || "Todoing request failed");
    this.code = response?.error?.code || "todoing_error";
    this.retryable = Boolean(response?.error?.retryable);
  }
}

function callTodoing(operation, args = {}) {
  const request = {
    api_version: 1,
    project_id: projectId,
    actor_id: actorId,
    operation,
    args
  };

  return new Promise((resolve, reject) => {
    const child = spawn(binary, ["api"], {
      cwd: root,
      windowsHide: true,
      stdio: ["pipe", "pipe", "pipe"]
    });
    let stdout = "";
    let stderr = "";
    const timeout = setTimeout(() => child.kill(), 15000);

    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", chunk => {
      stdout += chunk;
      if (stdout.length > 2_000_000) child.kill();
    });
    child.stderr.on("data", chunk => {
      stderr += chunk;
      if (stderr.length > 16_000) stderr = stderr.slice(-16_000);
    });
    child.on("error", error => {
      clearTimeout(timeout);
      reject(new Error(`Cannot start Todoing CLI "${binary}": ${error.message}`));
    });
    child.on("close", code => {
      clearTimeout(timeout);
      let response;
      try {
        response = JSON.parse(stdout);
      } catch {
        reject(new Error(`Todoing returned invalid JSON (exit ${code}). ${stderr.trim()}`));
        return;
      }
      if (!response.ok || code !== 0) {
        reject(new TodoingError(response));
        return;
      }
      resolve(response.data);
    });
    child.stdin.end(JSON.stringify(request));
  });
}

function readStatuses() {
  const configPath = path.join(root, ".todoing", "config.toml");
  if (!existsSync(configPath)) throw new Error(`Todoing config not found: ${configPath}`);
  const config = parseToml(readFileSync(configPath, "utf8"));
  if (config.format_version !== 1 || !Array.isArray(config.statuses)) {
    throw new Error("Unsupported or invalid .todoing/config.toml");
  }
  return config.statuses
    .filter(status => status.enabled !== false)
    .map(status => ({ id: status.id, label: status.label, outcome: status.outcome || null }));
}

const app = Fastify({ logger: false, bodyLimit: 1_000_000 });

app.addHook("onRequest", async (request, reply) => {
  const host = (request.headers.host || "").toLowerCase();
  if (![ `127.0.0.1:${port}`, `localhost:${port}`, `[::1]:${port}` ].includes(host)) {
    return reply.code(403).send({ error: "Localhost access only" });
  }
  const origin = request.headers.origin;
  if (origin) {
    let url;
    try { url = new URL(origin); } catch { return reply.code(403).send({ error: "Invalid Origin" }); }
    const allowedOrigins = new Set([
      "http://127.0.0.1:5173",
      "http://localhost:5173",
      `http://127.0.0.1:${port}`,
      `http://localhost:${port}`
    ]);
    if (!allowedOrigins.has(origin)) {
      return reply.code(403).send({ error: "Cross-origin request rejected" });
    }
  }
});

app.get("/api/health", async () => ({ ok: true, project_id: projectId }));

app.get("/api/board", async request => {
  const archiveState = ["active", "archived", "all"].includes(request.query?.archive_state)
    ? request.query.archive_state : "active";
  const [statuses, result] = await Promise.all([
    Promise.resolve(readStatuses()),
    callTodoing("task.list", { archive_state: archiveState })
  ]);
  return { statuses, tasks: result.tasks || [] };
});

app.get("/api/tasks/:id", async request => {
  const taskId = Number(request.params.id);
  if (!Number.isSafeInteger(taskId) || taskId < 1) throw Object.assign(new Error("Invalid task ID"), { statusCode: 400 });
  return callTodoing("task.get", { task_id: taskId });
});

app.post("/api/tasks", async request => {
  const { title, body = "", labels = [], status_id } = request.body || {};
  if (typeof title !== "string" || !title.trim()) throw Object.assign(new Error("Title is required"), { statusCode: 400 });
  if (typeof body !== "string" || !Array.isArray(labels) || labels.some(label => typeof label !== "string" || !label.trim())) {
    throw Object.assign(new Error("Invalid task body or labels"), { statusCode: 400 });
  }
  return callTodoing("task.create", {
    title: title.trim(),
    body,
    labels,
    ...(status_id ? { status_id } : {})
  });
});

app.patch("/api/tasks/:id", async request => {
  const taskId = Number(request.params.id);
  const { title, body } = request.body || {};
  const patch = {};
  if (title !== undefined) patch.title = title;
  if (body !== undefined) patch.body = body;
  if (!Number.isSafeInteger(taskId) || taskId < 1 || !Object.keys(patch).length) {
    throw Object.assign(new Error("Invalid task update"), { statusCode: 400 });
  }
  return callTodoing("task.update", { task_id: taskId, patch });
});

app.patch("/api/tasks/:id/status", async request => {
  const taskId = Number(request.params.id);
  const { status_id } = request.body || {};
  if (!Number.isSafeInteger(taskId) || taskId < 1 || typeof status_id !== "string") {
    throw Object.assign(new Error("Invalid status update"), { statusCode: 400 });
  }
  return callTodoing("task.status.set", { task_id: taskId, status_id });
});

app.post("/api/tasks/:id/labels", async request => {
  const taskId = Number(request.params.id);
  const { label } = request.body || {};
  if (!Number.isSafeInteger(taskId) || taskId < 1 || typeof label !== "string" || !label.trim()) {
    throw Object.assign(new Error("Invalid label"), { statusCode: 400 });
  }
  return callTodoing("task.label.add", { task_id: taskId, label: label.trim() });
});

app.delete("/api/tasks/:id/labels", async request => {
  const taskId = Number(request.params.id);
  const { label } = request.body || {};
  if (!Number.isSafeInteger(taskId) || taskId < 1 || typeof label !== "string" || !label.trim()) {
    throw Object.assign(new Error("Invalid label"), { statusCode: 400 });
  }
  return callTodoing("task.label.remove", { task_id: taskId, label: label.trim() });
});

for (const [action, operation] of [
  ["complete", "task.complete"],
  ["cancel", "task.cancel"],
  ["archive", "task.archive"],
  ["restore", "task.restore"]
]) {
  app.post(`/api/tasks/:id/${action}`, async request => {
    const taskId = Number(request.params.id);
    if (!Number.isSafeInteger(taskId) || taskId < 1) {
      throw Object.assign(new Error("Invalid task ID"), { statusCode: 400 });
    }
    const args = { task_id: taskId };
    if (action === "cancel" && typeof request.body?.reason === "string") args.reason = request.body.reason;
    return callTodoing(operation, args);
  });
}

app.setErrorHandler((error, request, reply) => {
  const conflictCodes = ["invalid_status_transition", "task_terminal", "task_archived", "task_locked", "lock_expired"];
  const notFoundCodes = ["task_not_found"];
  const status = error.statusCode || (conflictCodes.includes(error.code) ? 409 : notFoundCodes.includes(error.code) ? 404 : 400);
  reply.code(status).send({ error: error.message, code: error.code || "request_failed", retryable: Boolean(error.retryable) });
});

if (existsSync(dist)) {
  await app.register(fastifyStatic, { root: dist, prefix: "/" });
  app.setNotFoundHandler((request, reply) => {
    if (request.method === "GET" && !request.url.startsWith("/api/")) return reply.sendFile("index.html");
    return reply.code(404).send({ error: "Not found" });
  });
}

await app.listen({ host: "127.0.0.1", port });
console.log(`Todoing UI API listening at http://127.0.0.1:${port}`);
