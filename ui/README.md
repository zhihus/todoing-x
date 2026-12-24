# Todoing UI prototype

A local Kanban companion for Todoing. It uses SVAR React Kanban for the board and Todoing JSON API v1 as the only task store. It does not create a second database and does not change Todoing's Rust core.

## Requirements

- Node.js 20+
- npm
- A built Todoing CLI available on PATH (or set `TODOING_BIN`)
- An initialized Todoing project

## Configure and run

Run from the Todoing project root.

**PowerShell**
```powershell
$env:TODOING_PROJECT_ID = "<project-id>"
$env:TODOING_ROOT = (Get-Location).Path
npm --prefix ui install
npm --prefix ui run dev
```

**Linux/macOS**
```bash
export TODOING_PROJECT_ID="<project-id>"
export TODOING_ROOT="$PWD"
npm --prefix ui install
npm --prefix ui run dev
```

Open http://127.0.0.1:5173. The dev script starts Vite and the Fastify adapter. The adapter listens only on 127.0.0.1:4174.

For a production-like local run:

```bash
npm --prefix ui run build
npm --prefix ui start
```

Then open http://127.0.0.1:4174.

## Supported prototype operations

- Read active or archived tasks.
- Read workflow columns from `.todoing/config.toml`.
- Create tasks.
- Edit task title, description, and labels.
- Move tasks between configured statuses (Todoing validates transitions).
- Complete, cancel, archive, and restore tasks.
- Search title, description, and labels.

The board intentionally does not persist ordering within a status column: Todoing v1 has no task-order operation. Locked tasks are shown on the board; task locks gate writes only.

## Architecture

```
Browser (React + Vite + SVAR Kanban)
              |
          HTTP /api
              |
       Fastify localhost adapter
              |
    spawn("todoing", ["api"])
              |
      Todoing JSON API v1
              |
       .todoing/todoing.db
```

The adapter starts one Todoing CLI process per API request and passes one JSON envelope over stdin. It reads status definitions from the project's TOML config because API v1 does not expose a status-list operation.

## Security notes

- The adapter binds to loopback only and rejects non-local Host/Origin headers.
- Do not expose this prototype on a LAN or the public internet.
- `TODOING_PROJECT_ID` is a namespace identifier, not an authentication secret.
- This is a local single-user prototype, not a multi-user service.
