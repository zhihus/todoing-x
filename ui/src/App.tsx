import { useCallback, useEffect, useState } from "react";
import "./style.css";
import "./demo.css";

type Status = { id: string; label: string; outcome?: string | null };
type Task = {
  id: number;
  title: string;
  body: string;
  status_id: string;
  labels: string[];
  outcome?: string | null;
};
type BoardData = { statuses: Status[]; tasks: Task[] };

const TONES = ["blue", "violet", "amber", "green", "blue", "violet"];

async function api<T>(url: string, init?: RequestInit): Promise<T> {
  const response = await fetch(url, {
    ...init,
    headers: { "content-type": "application/json", ...init?.headers },
  });
  const data = await response.json();
  if (!response.ok) throw new Error(data.error || `Request failed: ${response.status}`);
  return data as T;
}

function App() {
  const [board, setBoard] = useState<BoardData>({ statuses: [], tasks: [] });
  const [selected, setSelected] = useState<Task | null>(null);
  const [creating, setCreating] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [labels, setLabels] = useState("");

  const refresh = useCallback(async () => {
    try {
      setBoard(await api<BoardData>("/api/board"));
      setError("");
    } catch (e) {
      setError(e instanceof Error ? e.message : "Cannot load the Todoing board");
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  function openTask(task: Task) {
    setSelected(task);
    setCreating(false);
    setTitle(task.title);
    setBody(task.body || "");
    setLabels((task.labels || []).join(", "));
  }

  function startCreate() {
    setSelected(null);
    setCreating(true);
    setTitle("");
    setBody("");
    setLabels("");
  }

  function closePanel() {
    setSelected(null);
    setCreating(false);
  }

  async function moveCard(id: number, statusId: string) {
    const task = board.tasks.find((item) => item.id === id);
    if (!task || task.status_id === statusId) return;
    const target = board.statuses.find((status) => status.id === statusId);
    let reason: string | undefined;
    if (target?.outcome === "cancelled") {
      const answer = window.prompt("Cancellation reason (required):");
      if (answer === null || answer.trim() === "") {
        setError("A cancellation reason is required to move a task to a cancelled column.");
        return;
      }
      reason = answer.trim();
    }
    try {
      await api(`/api/tasks/${id}/status`, {
        method: "PATCH",
        body: JSON.stringify({ status_id: statusId, ...(reason ? { reason } : {}) }),
      });
      await refresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Status change failed");
      await refresh();
    }
  }

  async function saveTask(event: React.FormEvent) {
    event.preventDefault();
    setBusy(true);
    try {
      const cleanLabels = labels.split(",").map((value) => value.trim()).filter(Boolean);
      if (creating) {
        await api("/api/tasks", {
          method: "POST",
          body: JSON.stringify({
            title,
            body,
            labels: cleanLabels,
            ...(board.statuses[0] ? { status_id: board.statuses[0].id } : {}),
          }),
        });
      } else if (selected) {
        await api(`/api/tasks/${selected.id}`, {
          method: "PATCH",
          body: JSON.stringify({ title, body }),
        });
        const oldLabels = selected.labels || [];
        for (const label of oldLabels) {
          if (!cleanLabels.some((item) => item.toLowerCase() === label.toLowerCase())) {
            await api(`/api/tasks/${selected.id}/labels`, {
              method: "DELETE",
              body: JSON.stringify({ label }),
            });
          }
        }
        for (const label of cleanLabels) {
          if (!oldLabels.some((item) => item.toLowerCase() === label.toLowerCase())) {
            await api(`/api/tasks/${selected.id}/labels`, {
              method: "POST",
              body: JSON.stringify({ label }),
            });
          }
        }
      }
      closePanel();
      await refresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Save failed");
    } finally {
      setBusy(false);
    }
  }

  const columns = board.statuses;

  return (
    <main className="app-shell demo-shell">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark">T</span>
          <div>
            <strong>todoing</strong>
            <small>PROJECT TASK BOARD</small>
          </div>
        </div>
        <div className="top-actions">
          <button className="primary" onClick={startCreate}>＋ Новая задача</button>
        </div>
      </header>

      <section className="board-heading">
        <div>
          <p className="eyebrow">WORKSPACE</p>
          <h1>Доска задач</h1>
          <p className="subheading">Задачи хранятся в Todoing. Доска — только интерфейс.</p>
        </div>
        <div className="board-stats">
          <strong>{board.tasks.length}</strong>
          <span>задач</span>
        </div>
      </section>

      {error && (
        <div className="error-banner">
          <span>{error}</span>
          <button onClick={() => setError("")}>×</button>
        </div>
      )}

      <section className="demo-board" style={{ gridTemplateColumns: `repeat(${Math.max(columns.length, 1)}, minmax(230px, 1fr))` }}>
        {columns.length === 0 && (
          <div className="empty-state">Не найдены включённые статусы в .todoing/config.toml</div>
        )}
        {columns.map((column, index) => {
          const cards = board.tasks.filter((task) => task.status_id === column.id);
          return (
            <div
              key={column.id}
              className="demo-column"
              onDragOver={(e) => e.preventDefault()}
              onDrop={(e) => {
                e.preventDefault();
                const id = Number(e.dataTransfer.getData("text/plain"));
                if (id) void moveCard(id, column.id);
              }}
            >
              <div className="demo-column-head">
                <span className={`status-dot ${TONES[index % TONES.length]}`} />
                <strong>{column.label}</strong>
                <span className="column-count">{cards.length}</span>
              </div>
              <div className="demo-cards">
                {cards.map((task) => (
                  <article
                    key={task.id}
                    className="demo-card"
                    draggable
                    onDragStart={(e) => e.dataTransfer.setData("text/plain", String(task.id))}
                    onClick={() => openTask(task)}
                  >
                    <div className="demo-card-top">
                      <span>#{task.id}</span>
                      <span>⋯</span>
                    </div>
                    <h3>{task.title}</h3>
                    {task.body ? <p>{task.body}</p> : null}
                    {task.labels.length > 0 && (
                      <div className="demo-tags">
                        {task.labels.map((label) => (
                          <span key={label}>{label}</span>
                        ))}
                      </div>
                    )}
                  </article>
                ))}
              </div>
              <button className="add-card" onClick={startCreate}>＋ Добавить задачу</button>
            </div>
          );
        })}
      </section>

      {(selected || creating) && (
        <div
          className="modal-backdrop"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) closePanel();
          }}
        >
          <form className="task-panel" onSubmit={saveTask}>
            <div className="panel-head">
              <div>
                <p className="eyebrow">{creating ? "NEW TASK" : `TASK #${selected?.id}`}</p>
                <h2>{creating ? "Новая задача" : "Карточка задачи"}</h2>
              </div>
              <button type="button" className="icon-button" onClick={closePanel}>×</button>
            </div>
            <label>
              Название
              <input autoFocus required value={title} onChange={(e) => setTitle(e.target.value)} maxLength={240} />
            </label>
            <label>
              Описание
              <textarea rows={8} value={body} onChange={(e) => setBody(e.target.value)} />
            </label>
            <label>
              Метки
              <input value={labels} onChange={(e) => setLabels(e.target.value)} placeholder="backend, urgent, docs" />
              <small>Разделяйте метки запятыми</small>
            </label>
            <div className="panel-actions">
              <span className="spacer" />
              <button type="button" className="secondary" onClick={closePanel}>Закрыть</button>
              <button type="submit" className="primary" disabled={busy}>
                {busy ? "Сохранение…" : "Сохранить"}
              </button>
            </div>
          </form>
        </div>
      )}
    </main>
  );
}

export default App;