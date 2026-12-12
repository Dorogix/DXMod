import { useLayoutEffect, useRef, useState } from "react";
import { Minus, Square, X, Download, Settings, Sparkles, Check, CircleAlert } from "lucide-react";
import { plural } from "../format";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useApp } from "../state/store";
import { Dropdown } from "./Dropdown";
import { ExecutableIcon } from "./ExecutableIcon";
import { useNexus } from './NexusContext';
import { api } from '../api';

export const tabs = ["Моды", "Плагины", "Данные", "Загрузки", "Инструменты", "Стартовый пакет", "Сейвы", "Вылеты", "BSA/BA2", "INI", "Настройки"] as const;
export type Tab = (typeof tabs)[number] | "Проверка сборки" | "Машина времени" | "Пульс" | "Склад" | "Примерочная" | "Карта клавиш" | "Русификатор" | "Умные патчи" | "Карта мира" | "Рецепты";
export function TitleBar() {
  const { run, setToast } = useApp();
  const control = (action: "minimize" | "toggleMaximize" | "close") => {
    if (!("__TAURI_INTERNALS__" in window)) { setToast("Управление окном доступно в настольной версии DXMod"); return; }
    void run(() => getCurrentWindow()[action]());
  };
  return <header className="titlebar"><div data-tauri-drag-region className="drag-region" />
    <button aria-label="Свернуть" onClick={() => control("minimize")}><Minus size={17} /></button>
    <button aria-label="Развернуть" onClick={() => control("toggleMaximize")}><Square size={13} /></button>
    <button className="close-window" aria-label="Закрыть" onClick={() => control("close")}><X size={17} /></button>
  </header>;
}
export function Navigation({ current, onChange, onShowcase }: { current: Tab; onChange: (tab: Tab) => void; onShowcase: () => void }) {
  const secondaryTabs: Tab[] = [...tabs.slice(5, 10), 'Карта клавиш', 'Машина времени', 'Пульс', 'Склад', 'Примерочная', 'Русификатор', 'Умные патчи', 'Карта мира', 'Рецепты'];
  const { highlightedId } = useNexus();
  const nav = useRef<HTMLElement>(null);
  const [line, setLine] = useState({ left: 0, width: 0 });
  useLayoutEffect(() => {
    const measure = () => {
      const selected = nav.current?.querySelector<HTMLElement>(".nav-tab.active");
      if (selected) setLine({ left: selected.offsetLeft, width: selected.offsetWidth });
      else setLine({ left: 0, width: 0 });
    };
    measure(); const observer = new ResizeObserver(measure); if (nav.current) observer.observe(nav.current);
    return () => observer.disconnect();
  }, [current]);
  return <div className="workspace-topbar">
    <a className="dx-brand" href="#" aria-label="DXMod — Моды" onClick={e => { e.preventDefault(); onChange("Моды"); }}><b>DX</b><i /><strong>DXMod</strong></a>
    <nav className="workspace-tabs" ref={nav} aria-label="Разделы">
      {tabs.slice(0, 5).map(tab => <button key={tab} aria-label={tab} aria-current={current === tab ? "page" : undefined} className={`nav-tab ${current === tab ? "active" : ""}`} onClick={() => onChange(tab)}>{tab}{tab === 'Загрузки' && highlightedId && <i className="nexus-nav-indicator" aria-label="Новая загрузка" />}</button>)}
      <Dropdown label="Ещё" className={`more-tabs ${secondaryTabs.includes(current) ? "active" : ""}`} placeholder={secondaryTabs.includes(current) ? current : "Ещё"} options={secondaryTabs.map(tab => ({ value: tab, label: tab }))} onChange={value => onChange(value as Tab)} />
      <i className="tab-underline" style={{ transform: `translateX(${line.left}px) scaleX(${line.width})` }} />
    </nav>
    <button className="icon-button showcase-trigger" aria-label="Фишки DXMod" title="Фишки DXMod" onClick={onShowcase}><Sparkles size={18} /></button>
    <button className={`icon-button settings-trigger ${current === "Настройки" ? "active" : ""}`} aria-label="Настройки" onClick={() => onChange("Настройки")}><Settings size={19} /></button>
  </div>;
}
function Counter({ value }: { value: number }) {
  const { effects, reduced } = useApp();
  const node = useRef<HTMLElement>(null);
  const previous = useRef(0);
  useLayoutEffect(() => {
    let frame = 0; const start = performance.now(); const from = previous.current; previous.current = value;
    const update = (now: number) => {
      const t = effects === "off" || reduced || document.hidden ? 1 : Math.min(1, (now - start) / 800);
      if (node.current) node.current.textContent = Math.round(from + (value - from) * (1 - (1 - t) ** 3)).toLocaleString("ru-RU");
      if (t < 1) frame = requestAnimationFrame(update);
    };
    frame = requestAnimationFrame(update); return () => cancelAnimationFrame(frame);
  }, [value, effects, reduced]);
  return <strong ref={node} key={value} className="count-value">{value.toLocaleString("ru-RU")}</strong>;
}
export function WorkspaceHeader({ tab }: { tab: Tab }) {
  const { mods, plugins } = useApp();
  const count = mods.filter(m => !m.isSeparator).length;
  const sections = mods.length - count;
  return <header className="workspace-heading"><div className="heading-line"><h1>{tab === "Моды" ? "Порядок загрузки" : tab === "Вылеты" ? "Охотник на вылеты" : tab}</h1><div className="header-counter"><Counter value={count} /><span>{plural(count, "мод", "мода", "модов")}</span></div><div className="header-counter"><Counter value={plugins.length} /><span>{plural(plugins.length, "плагин", "плагина", "плагинов")}</span></div></div>
    <p>{sections.toLocaleString("ru-RU")} {plural(sections, "раздел", "раздела", "разделов")} <span>·</span> {mods.filter(m => !m.isSeparator && m.enabled).length.toLocaleString("ru-RU")} включено <span>·</span> Ваш мир, ваш порядок.</p>
  </header>;
}
export function StatusStrip({ onDownloads, onArchives }: { onDownloads: () => void; onArchives?: () => void }) {
  const { tasks: allTasks, dismissTask, instance, run } = useApp();
  const [stopping, setStopping] = useState(false);
  const isArchive = (id: string) => /^archive-(check|extract)/.test(id);
  const tasks = [...allTasks].sort((a, b) => Number(isArchive(b.id) && b.finishedAt === null) - Number(isArchive(a.id) && a.finishedAt === null));
  const archiveTask = tasks.find(t => isArchive(t.id) && t.finishedAt === null);
  const container = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const element = container.current;
    if (!element) return;
    const measure = () => setWidth(element.clientWidth);
    measure(); const observer = new ResizeObserver(measure); observer.observe(element);
    return () => observer.disconnect();
  }, []);
  // Reserve a full chip before rendering it; the rest remain accessible via the overflow button.
  const capacity = Math.max(0, Math.floor((width + 6) / 166));
  const visibleCount = tasks.length <= capacity ? tasks.length : Math.max(0, Math.floor((width - 40) / 166));
  const visible = tasks.slice(0, visibleCount);
  const hidden = tasks.slice(visibleCount);
  const description = (task: typeof tasks[number]) => [task.title, task.outcome === 'failed' ? 'Ошибка' : task.outcome === 'cancelled' ? 'Остановлено' : task.outcome === 'done' ? 'Готово' : null, task.detail].filter(Boolean).join(' · ');
  return <div className="status-strip"><span><i className={instance ? "vfs-dot" : "vfs-dot disconnected"} />{instance ? "Виртуальная папка готова" : "Сборка не открыта"}</span><div className="status-tasks" ref={container} aria-label="Фоновые задачи" aria-live="polite">{visible.map(task => <button key={task.id} data-task-id={task.id} onClick={() => { if (isArchive(task.id)) { if (task.finishedAt !== null) dismissTask(task.id); onArchives?.(); } else { dismissTask(task.id); onDownloads(); } }} className={`task-chip ${task.finishedAt === null ? '' : 'task-finished'} ${task.outcome ? `task-${task.outcome}` : ''} ${task.fading ? 'task-fading' : ''}`} title={description(task)} aria-label={description(task)}>{task.outcome === 'failed' ? <CircleAlert size={13} /> : task.outcome === 'cancelled' ? <Square size={12} /> : task.outcome === 'done' ? <Check size={13} /> : <Download size={13} />}<span className="task-title">{task.title}</span><b>{task.outcome === 'failed' ? 'Ошибка' : task.outcome === 'cancelled' ? 'Стоп' : task.progress === null ? '…' : `${Math.round(Math.min(1, Math.max(0, task.progress)) * 100)}%`}</b><i className={`mini-progress ${task.progress === null && task.finishedAt === null ? 'indeterminate' : ''}`}><i style={{ transform: `scaleX(${Math.min(1, Math.max(0, task.progress ?? 0.4))})` }} /></i></button>)}{hidden.length > 0 && <button className="task-overflow" onClick={onDownloads} title={hidden.map(description).join('\n')} aria-label={`Ещё ${hidden.length} ${plural(hidden.length, 'задача', 'задачи', 'задач')}. Показать в Загрузках`}>+{hidden.length}</button>}</div>{archiveTask && <button className="ar-task-stop" disabled={stopping} onClick={() => void run(async () => { setStopping(true); try { await api.cancelArchiveTask(); } finally { setStopping(false); } })}>{stopping ? 'Останавливаем…' : 'Остановить'}</button>}</div>;
}
export function QuickTools({ onLaunch }: { onLaunch: (title: string) => void }) {
  const { executables } = useApp();
  return <Dropdown label="Быстрые инструменты" className="quick-tools" placeholder="Инструменты" options={executables.filter(exe => !exe.isPrimary).map(exe => ({ value: exe.title, label: exe.title, icon: <ExecutableIcon exe={exe} />, hint: exe.binary, disabled: exe.missing }))} onChange={onLaunch} />;
}

