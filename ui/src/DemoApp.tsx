import { useMemo, useState } from "react";
import "./style.css";

type Task = { id:number; title:string; body:string; status:string; labels:string[] };
const initial: Task[] = [
  {id:104,title:"Подготовить API для интеграций",body:"Описать контракт JSON API и примеры запросов.",status:"todo",labels:["api","backend"]},
  {id:103,title:"Обновить документацию",body:"Добавить руководство по установке и настройке проекта.",status:"todo",labels:["docs"]},
  {id:102,title:"Проверить обработку ошибок",body:"Проверить граничные случаи и сообщения об ошибках.",status:"progress",labels:["qa","backend"]},
  {id:101,title:"Сверстать Kanban-доску",body:"Адаптивная доска задач с быстрым поиском.",status:"progress",labels:["ui"]},
  {id:100,title:"Согласовать модель статусов",body:"Уточнить переходы между статусами workflow.",status:"review",labels:["workflow"]},
  {id:99,title:"Создать структуру проекта",body:"Базовая структура и конфигурация сборки.",status:"done",labels:["setup"]}
];
const columns = [{id:"todo",name:"К выполнению",tone:"blue"},{id:"progress",name:"В работе",tone:"violet"},{id:"review",name:"На проверке",tone:"amber"},{id:"done",name:"Готово",tone:"green"}];

export default function DemoApp(){
 const [tasks,setTasks]=useState(initial),[query,setQuery]=useState(""),[selected,setSelected]=useState<Task|null>(null),[creating,setCreating]=useState(false),[title,setTitle]=useState(""),[body,setBody]=useState(""),[labels,setLabels]=useState(""),[archive,setArchive]=useState(false);
 const filtered=useMemo(()=>tasks.filter(t=>(!query||[t.title,t.body,...t.labels].join(" ").toLowerCase().includes(query.toLowerCase()))),[tasks,query]);
 function edit(t:Task){setSelected(t);setCreating(false);setTitle(t.title);setBody(t.body);setLabels(t.labels.join(", "))}
 function save(e:React.FormEvent){e.preventDefault();const clean=labels.split(",").map(x=>x.trim()).filter(Boolean);if(creating){setTasks(v=>[{id:Math.max(0,...v.map(x=>x.id))+1,title,body,labels:clean,status:"todo"},...v])}else if(selected){setTasks(v=>v.map(t=>t.id===selected.id?{...t,title,body,labels:clean}:t))}setSelected(null);setCreating(false)}
 function move(id:number,status:string){setTasks(v=>v.map(t=>t.id===id?{...t,status}:t))}
 return <main className="app-shell demo-shell">
  <header className="topbar"><div className="brand"><span className="brand-mark">T</span><div><strong>todoing</strong><small>PROJECT TASK BOARD</small></div></div><div className="top-actions"><label className="search"><span>⌕</span><input value={query} onChange={e=>setQuery(e.target.value)} placeholder="Поиск задач..."/></label><button className="secondary" onClick={()=>setArchive(!archive)}>{archive?"Активные":"Архив"}</button><button className="primary" onClick={()=>{setCreating(true);setSelected(null);setTitle("");setBody("");setLabels("")}}>＋ Новая задача</button></div></header>
  <div className="demo-ribbon"><span>ДЕМО-РЕЖИМ</span> Тестовые данные · изменения не сохраняются</div>
  <section className="board-heading"><div><p className="eyebrow">WORKSPACE / DEMO PROJECT</p><h1>{archive?"Архив задач":"Доска задач"}</h1><p className="subheading">Задачи хранятся в Todoing. Доска — только интерфейс.</p></div><div className="board-stats"><strong>{filtered.length}</strong><span>задач</span></div></section>
  <section className="demo-board">{columns.map(c=><div className="demo-column" key={c.id} onDragOver={e=>e.preventDefault()} onDrop={e=>{const id=Number(e.dataTransfer.getData("text/plain"));if(id)move(id,c.id)}}><div className="demo-column-head"><span className={"status-dot "+c.tone}/><strong>{c.name}</strong><span className="column-count">{filtered.filter(t=>t.status===c.id).length}</span><button className="column-more" aria-label="Дополнительно">···</button></div><div className="demo-cards">{filtered.filter(t=>t.status===c.id).map(t=><article className="demo-card" key={t.id} draggable onDragStart={e=>e.dataTransfer.setData("text/plain",String(t.id))} onClick={()=>edit(t)}><div className="demo-card-top"><span>#{t.id}</span><span>⋯</span></div><h3>{t.title}</h3><p>{t.body}</p><div className="demo-tags">{t.labels.map(l=><span key={l}>{l}</span>)}</div></article>)}</div><button className="add-card" onClick={()=>{setCreating(true);setSelected(null);setTitle("");setBody("");setLabels("")}}>＋ Добавить задачу</button></div>)}</section>
  <footer className="footer"><span>LOCAL FIRST</span><span>Интерактивная демонстрация · Todoing Kanban</span></footer>
  {(selected||creating)&&<div className="modal-backdrop" onMouseDown={e=>{if(e.target===e.currentTarget){setSelected(null);setCreating(false)}}}><form className="task-panel" onSubmit={save}><div className="panel-head"><div><p className="eyebrow">{creating?"NEW TASK":`TASK #${selected?.id}`}</p><h2>{creating?"Новая задача":"Карточка задачи"}</h2></div><button type="button" className="icon-button" onClick={()=>{setSelected(null);setCreating(false)}}>×</button></div><label>Название<input autoFocus required value={title} onChange={e=>setTitle(e.target.value)}/></label><label>Описание<textarea rows={8} value={body} onChange={e=>setBody(e.target.value)}/></label><label>Метки<input value={labels} onChange={e=>setLabels(e.target.value)} placeholder="backend, urgent, docs"/><small>Разделяйте метки запятыми</small></label><div className="panel-actions"><span className="spacer"/><button type="button" className="secondary" onClick={()=>{setSelected(null);setCreating(false)}}>Закрыть</button><button type="submit" className="primary">Сохранить</button></div></form></div>}
 </main>
}