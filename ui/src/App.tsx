import { useCallback, useEffect, useMemo, useState } from "react";
import { Kanban, WillowDark } from "@svar-ui/react-kanban";
import "@svar-ui/react-kanban/all.css";

type Status = { id: string; label: string; outcome?: string | null };
type Task = {
  id: number;
  title: string;
  status_id: string;
  body: string;
  labels: string[];
  outcome?: string | null;
};
type BoardData = { statuses: Status[]; tasks: Task[] };
type BoardApi = { on: (name: string, handler: (payload: any) => void) => unknown };

async function api<T>(url: string, init?: RequestInit): Promise<T> {
  const response = await fetch(url, {
    ...init,
    headers: { "content-type": "application/json", ...init?.headers }
  });
  const data = await response.json();
  if (!response.ok) throw new Error(data.error || `Request failed: ${response.status}`);
  return data as T;
}

function App() {
  const [board, setBoard] = useState<BoardData>({ statuses: [], tasks: [] });
  const [archiveState, setArchiveState] = useState<"active" | "archived">("active");
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<Task | null>(null);
  const [boardApi, setBoardApi] = useState<BoardApi | null>(null);
  const [creating, setCreating] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [labels, setLabels] = useState("");

  const refresh = useCallback(async () => {
    try {
      const data = await api<BoardData>(`/api/board?archive_state=${archiveState}`);
      setBoard(data);
      setError("");
    } catch (e) {
      setError(e instanceof Error ? e.message : "Cannot load Todoing board");
    }
  }, [archiveState]);

  useEffect(() => { void refresh(); }, [refresh]);

  useEffect(() => {
    if (!boardApi) return;
    boardApi.on("select-card", ({ id }: { id: number }) => {
      void api<{ task: Task }>(`/api/tasks/${id}`)
        .then(result => openTask(result.task))
        .catch(e => setError(e instanceof Error ? e.message : "Cannot open task"));
    });
  }, [boardApi]);

  function openTask(task: Task) {
    setSelected(task);
    setCreating(false);
    setTitle(task.title);
    setBody(task.body || "");
    setLabels((task.labels || []).join(", "));
  }

  const visibleTasks = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return needle ? board.tasks.filter(task =>
      task.title.toLowerCase().includes(needle) ||
      (task.body || "").toLowerCase().includes(needle) ||
      (task.labels || []).some(label => label.toLowerCase().includes(needle))
    ) : board.tasks;
  }, [board.tasks, query]);

  const cards = useMemo(() => visibleTasks.map(task => ({
    id: task.id,
    label: task.title,
    column: task.status_id,
    description: task.body,
    tags: task.labels || [],
    priority: 0
  })), [visibleTasks]);

  const columns = useMemo(() => board.statuses.map(status => ({
    id: status.id,
    label: status.label
  })), [board.statuses]);

  async function moveCard({ id, column }: { id: number; column?: string }) {
    const task = board.tasks.find(item => item.id === Number(id));
    if (!task || !column || task.status_id === column) return;
    try {
      await api(`/api/tasks/${id}/status`, {
        method: "PATCH",
        body: JSON.stringify({ status_id: column })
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
      const cleanLabels = labels.split(",").map(value => value.trim()).filter(Boolean);
      if (creating) {
        await api("/api/tasks", {
          method: "POST",
          body: JSON.stringify({
            title,
            body,
            labels: cleanLabels,
            ...(board.statuses[0] ? { status_id: board.statuses[0].id } : {})
          })
        });
      } else if (selected) {
        await api(`/api/tasks/${selected.id}`, {
          method: "PATCH",
          body: JSON.stringify({ title, body })
        });
        const oldLabels = selected.labels || [];
        for (const label of oldLabels) {
          if (!cleanLabels.some(item => item.toLowerCase() === label.toLowerCase())) {
            await api(`/api/tasks/${selected.id}/labels`, {
              method: "DELETE",
              body: JSON.stringify({ label })
            });
          }
        }
        for (const label of cleanLabels) {
          if (!oldLabels.some(item => item.toLowerCase() === label.toLowerCase())) {
            await api(`/api/tasks/${selected.id}/labels`, {
              method: "POST",
              body: JSON.stringify({ label })
            });
          }
        }
      }
      setSelected(null);
      setCreating(false);
      await refresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Save failed");
    } finally {
      setBusy(false);
    }
  }

  async function action(name: "complete" | "cancel" | "archive" | "restore") {
    if (!selected) return;
    setBusy(true);
    try {
      await api(`/api/tasks/${selected.id}/${name}`, {
        method: "POST",
        body: JSON.stringify({})
      });
      setSelected(null);
      await refresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Operation failed");
    } finally {
      setBusy(false);
    }
  }

  function startCreate() {
    setSelected(null);
    setCreating(true);
    setTitle("");
    setBody("");
    setLabels("");
  }

  return (
    <WillowDark>
      <main className="app-shell">
        <header className="topbar">
          <div className="brand"><span className="brand-mark">T</span><div><strong>todoing</strong><small>PROJECT TASK BOARD</small></div></div>
          <div className="top-actions">
            <label className="search"><span>⌕</span><input value={query} onChange={event => setQuery(event.target.value)} placeholder="Поиск задач..." /></label>
            <button className="secondary" onClick={() => setArchiveState(value => value === "active" ? "archived" : "active")}>{archiveState === "active" ? "Архив" : "Активные"}</button>
            {archiveState === "active" && <button className="primary" onClick={startCreate}>＋ Новая задача</button>}
          </div>
        </header>

        <section className="board-heading">
          <div><p className="eyebrow">WORKSPACE</p><h1>{archiveState === "active" ? "Доска задач" : "Архив задач"}</h1><p className="subheading">Задачи хранятся в Todoing. Доска — только интерфейс.</p></div>
          <div className="board-stats"><strong>{visibleTasks.length}</strong><span>задач</span></div>
        </section>

        {error && <div className="error-banner"><span>{error}</span><button onClick={() => setError("")}>×</button></div>}
        {board.tasks.some(task => task.outcome) && archiveState === "active" &&
          <p className="hint">Завершённые и отменённые задачи остаются в своих статусных колонках до архивирования.</p>}

        <section className="board-area">
          {columns.length ? (
            <Kanban init={setBoardApi} cards={cards} columns={columns} onMoveCard={moveCard} />
          ) : <div className="empty-state">Не найдены включённые статусы в .todoing/config.toml</div>}
        </section>

        {(selected || creating) && (
          <div className="modal-backdrop" onMouseDown={event => { if (event.target === event.currentTarget) { setSelected(null); setCreating(false); } }}>
            <form className="task-panel" onSubmit={saveTask}>
              <div className="panel-head"><div><p className="eyebrow">{creating ? "NEW TASK" : `TASK #${selected?.id}`}</p><h2>{creating ? "Новая задача" : "Карточка задачи"}</h2></div><button type="button" className="icon-button" onClick={() => { setSelected(null); setCreating(false); }}>×</button></div>
              <label>Название<input autoFocus value={title} onChange={event => setTitle(event.target.value)} required maxLength={240} /></label>
              <label>Описание<textarea rows={8} value={body} onChange={event => setBody(event.target.value)} /></label>
              <label>Метки<input value={labels} onChange={event => setLabels(event.target.value)} placeholder="backend, urgent, docs" /><small>Разделяйте метки запятыми</small></label>
              {!creating && selected && <div className="task-meta"><span>Статус: {board.statuses.find(item => item.id === selected.status_id)?.label || selected.status_id}</span><span>Результат: {selected.outcome || "активна"}</span></div>}
              <div className="panel-actions">
                {!creating && selected && archiveState === "active" && <>
                  <button type="button" className="secondary" disabled={busy} onClick={() => void action("archive")}>В архив</button>
                  {!selected.outcome && <button type="button" className="secondary" disabled={busy} onClick={() => void action("complete")}>Завершить</button>}
                  {!selected.outcome && <button type="button" className="secondary" disabled={busy} onClick={() => void action("cancel")}>Отменить</button>}
                </>}
                {!creating && selected && archiveState === "archived" && <button type="button" className="secondary" disabled={busy} onClick={() => void action("restore")}>Восстановить</button>}
                <span className="spacer" />
                <button type="button" className="secondary" onClick={() => { setSelected(null); setCreating(false); }}>Закрыть</button>
                <button type="submit" className="primary" disabled={busy}>{busy ? "Сохранение…" : "Сохранить"}</button>
              </div>
            </form>
          </div>
        )}
        <footer className="footer"><span>LOCAL FIRST</span><span>Powered by Todoing JSON API v1</span></footer>
      </main>
    </WillowDark>
  );
}

export default App;
