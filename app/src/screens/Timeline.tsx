import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import { plural } from '../format';
import { AlertTriangle, ArrowDownUp, ArrowRight, Camera, Check, ChevronDown, CircleCheck, Clock3, FileCog, Gamepad2, GitCompareArrows, History, Layers3, LoaderCircle, Package, PackageMinus, Pin, Power, RotateCcw, ShieldCheck, Sparkles, Star, WandSparkles, Wrench, X, Boxes, Shirt, ScrollText, PencilLine } from 'lucide-react';
import { api, openLocalPath } from '../api';
import type { RestorePlan, SnapshotDiff, TimelineEvent, TimelineEventKind } from '../api/contract';
import { isMissingCommand } from '../api/preflightCompat';
import { IniUndoButton } from '../components/IniUndo';
import { Modal } from '../components/Dialogs';
import { useApp } from '../state/store';
import '../Timeline.css';
import type { TimelineTarget } from './Crashes';
import { TimelineRegenBadge } from '../components/Regen';
import { PulseBadge } from '../components/PulseBadge';

const PAGE_SIZE = 12;
let restoreInProgress = false;
const filters = ['Все', 'Изменения', 'Игра', 'Вылеты', 'Закреплённые'] as const;
type Filter = typeof filters[number];
const icons = { edit: PencilLine, recipe: ScrollText, ini: FileCog, 'try-on': Shirt, dedup: Boxes, install: Package, update: Package, uninstall: PackageMinus, enable: Power, disable: Power, order: ArrowDownUp, plugins: Layers3, sort: ArrowDownUp, tool: Wrench, 'preflight-fix': ShieldCheck, starter: WandSparkles, restore: RotateCcw, external: FileCog, game: Gamepad2, manual: Camera } satisfies Record<TimelineEventKind, typeof History>;
const time = (at: string) => new Date(at).toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit' });
const date = (at: string) => new Date(at).toLocaleDateString('ru-RU', { day: 'numeric', month: 'long' });
const duration = (ms: number) => ms < 60_000 ? `${Math.round(ms / 1_000)} с` : `${Math.round(ms / 60_000)} мин`;
const stamp = (event: TimelineEvent) => `${date(event.at)}, ${time(event.at)}`;
function dayLabel(at: string) {
  const day = new Date(at).toDateString();
  const now = new Date(), yesterday = new Date(now); yesterday.setDate(now.getDate() - 1);
  return day === now.toDateString() ? 'Сегодня' : day === yesterday.toDateString() ? 'Вчера' : new Date(at).toLocaleDateString('ru-RU', { day: 'numeric', month: 'long', ...(new Date(at).getFullYear() !== now.getFullYear() ? { year: 'numeric' } : {}) });
}
const merge = (previous: TimelineEvent[], incoming: TimelineEvent[], overwrite = true) => {
  const map = new Map(previous.map(event => [event.id, event]));
  incoming.forEach(event => { if (overwrite || !map.has(event.id)) map.set(event.id, event); });
  return [...map.values()].sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
};

/** Only sessions before the latest crash are evidence for this suggestion. */
export function lastWorkingSnapshot(events: TimelineEvent[]) {
  const ordered = [...events].sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
  const crash = ordered.find(event => event.game?.outcome === 'crash');
  if (!crash) return null;
  const ok = ordered.find(event => event.game?.outcome === 'ok' && Date.parse(event.at) < Date.parse(crash.at));
  return ok ? ordered.find(event => event.snapshotId && Date.parse(event.at) <= Date.parse(ok.at)) ?? null : null;
}

export function DiffGroups({ diff }: { diff: SnapshotDiff }) {
  const lists: [string, string[], string][] = [
    ['Добавлены', diff.modsAdded, 'added'], ['Удалены из списка', diff.modsRemoved, 'removed'],
    ['Включены', diff.modsEnabled, 'added'], ['Отключены', diff.modsDisabled, 'removed'],
  ];
  const plugins: [string, string[]][] = [['Добавлены', diff.pluginsAdded], ['Удалены', diff.pluginsRemoved], ['Включены', diff.pluginsEnabled], ['Отключены', diff.pluginsDisabled]];
  return <div className="tm-diff" data-testid="snapshot-diff">
    {diff.identical ? <div className="tm-identical"><CircleCheck size={19} /><div><b>Состояния совпадают</b><p>Списки модов, плагинов и INI одинаковы.</p></div></div> : <>
      {lists.filter(([, rows]) => rows.length).map(([title, rows, tone]) => <section className={`tm-diff-group ${tone}`} key={title}><h4>{title}<span>{rows.length}</span></h4><ul>{rows.map(row => <li key={row}>{row}</li>)}</ul></section>)}
      {!!diff.modsRenamed?.length && <section className="tm-diff-group"><h4>Переименованы<span>{diff.modsRenamed.length}</span></h4><ul>{diff.modsRenamed.map(row => <li key={`${row.from}>${row.to}`}>{row.to}<small className="tm-versions">было «{row.from}»</small></li>)}</ul></section>}
      {diff.modsUpdated.length > 0 && <section className="tm-diff-group"><h4>Обновлены<span>{diff.modsUpdated.length}</span></h4><ul>{diff.modsUpdated.map(row => <li key={row.mod}>{row.mod}<small className="tm-versions">{row.from ?? 'без версии'} <ArrowRight size={12} /> {row.to ?? 'без версии'}</small></li>)}</ul></section>}
      {diff.modsMoved > 0 && <section className="tm-diff-group tm-count-group"><h4>Перемещены моды</h4><span>{diff.modsMoved}</span></section>}
      {(plugins.some(([, rows]) => rows.length) || diff.pluginsMoved > 0) && <section className="tm-diff-group"><h4>Плагины</h4>{plugins.filter(([, rows]) => rows.length).map(([title, rows]) => <div className="tm-plugin-group" key={title}><p>{title} · {rows.length}</p><ul>{rows.map(row => <li key={row}>{row}</li>)}</ul></div>)}{diff.pluginsMoved > 0 && <p>Перемещены · {diff.pluginsMoved}</p>}</section>}
      {diff.iniChanged.length > 0 && <section className="tm-diff-group"><h4>INI<span>{diff.iniChanged.length}</span></h4><ul>{diff.iniChanged.map(row => <li key={row}>{row}</li>)}</ul></section>}
    </>}
  </div>;
}

export function TimelineScreen({ target }: { target?: TimelineTarget | null }) {
  const { instance, setToast, setToastAction, setError, refreshMods, refreshPlugins, effects, reduced } = useApp();
  const [events, setEvents] = useState<TimelineEvent[]>([]);
  const [loading, setLoading] = useState(true);
  const [more, setMore] = useState(true);
  const [pageError, setPageError] = useState('');
  const [oldCore, setOldCore] = useState(false);
  const [filter, setFilter] = useState<Filter>('Все');
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [comparing, setComparing] = useState(false);
  const [compareId, setCompareId] = useState('current');
  const [diff, setDiff] = useState<SnapshotDiff | null>(null);
  const [diffError, setDiffError] = useState('');
  const [pinLabel, setPinLabel] = useState('Рабочая сборка');
  const [pinBusy, setPinBusy] = useState(false);
  const [manual, setManual] = useState(false);
  const [manualLabel, setManualLabel] = useState('');
  const [markBusy, setMarkBusy] = useState(false);
  const [restoreTarget, setRestoreTarget] = useState<TimelineEvent | null>(null);
  const [plan, setPlan] = useState<RestorePlan | null>(null);
  const [planError, setPlanError] = useState('');
  const [restoring, setRestoring] = useState(false);
  const [rewind, setRewind] = useState(false);
  const [actionError, setActionError] = useState('');
  const scroll = useRef<HTMLDivElement>(null);
  const rail = useRef<HTMLDivElement>(null);
  const sentinel = useRef<HTMLDivElement>(null);
  const cursor = useRef<string | null>(null);
  const inFlight = useRef(false);
  const alive = useRef(true);
  const requestVersion = useRef(0);
  const planVersion = useRef(0);
  const marking = useRef(false);
  const pinning = useRef(false);
  const [glow, setGlow] = useState({ top: 0, height: 0 });
  const openedTarget = useRef<string | null>(null);
  const selected = events.find(event => event.id === selectedId);
  const best = useMemo(() => lastWorkingSnapshot(events), [events]);
  const upsert = useCallback((event: TimelineEvent) => { if (alive.current) setEvents(previous => merge(previous, [event])); }, []);
  const failure = useCallback((error: unknown, show: (message: string) => void) => {
    if (!alive.current) return;
    if (isMissingCommand(error)) { setOldCore(true); return; }
    show(error instanceof Error ? error.message : 'Не удалось получить историю. Попробуйте ещё раз.');
  }, []);
  const load = useCallback(async () => {
    if (inFlight.current) return;
    inFlight.current = true; setLoading(true); setPageError('');
    try {
      const rows = await api.listTimeline({ limit: PAGE_SIZE, before: cursor.current });
      if (!alive.current) return;
      // A push received during paging is newer than the requested page's copy.
      setEvents(previous => merge(previous, rows, false));
      if (rows.length) cursor.current = rows[rows.length - 1].id;
      setMore(rows.length === PAGE_SIZE);
    } catch (error) { failure(error, setPageError); }
    finally { inFlight.current = false; if (alive.current) setLoading(false); }
  }, [failure]);
  useEffect(() => {
    alive.current = true;
    const off = api.onTimeline(upsert);
    void load();
    return () => { alive.current = false; off(); };
  }, [load, upsert]);
  useEffect(() => {
    if (loading || !more || pageError || oldCore || !sentinel.current) return;
    const observer = new IntersectionObserver(entries => { if (entries.some(entry => entry.isIntersecting)) void load(); }, { root: scroll.current, rootMargin: '80px' });
    observer.observe(sentinel.current);
    return () => observer.disconnect();
  }, [load, loading, more, pageError, oldCore, filter]);
  useEffect(() => {
    const version = ++requestVersion.current;
    setDiff(null); setDiffError('');
    if (!selected?.snapshotId || (comparing && compareId === 'current')) return;
    let active = true;
    void api.diffSnapshots(selected.snapshotId, comparing ? compareId : 'current').then(value => {
      if (active && version === requestVersion.current) setDiff(value);
    }).catch(error => { if (active) failure(error, setDiffError); });
    return () => { active = false; };
  }, [selected?.snapshotId, comparing, compareId, events, failure]);
  useEffect(() => { setPinLabel(selected?.label || 'Рабочая сборка'); }, [selectedId, selected?.label]);
  useEffect(() => {
    if (!rewind) return;
    const timer = setTimeout(() => setRewind(false), 900);
    return () => clearTimeout(timer);
  }, [rewind]);
  const visible = events.filter(event => filter === 'Все' || filter === 'Изменения' && event.kind !== 'game' || filter === 'Игра' && event.kind === 'game' || filter === 'Вылеты' && event.game?.outcome === 'crash' || filter === 'Закреплённые' && event.pinned);
  useLayoutEffect(() => {
    const measure = () => {
      const row = rail.current?.querySelector<HTMLElement>('[data-selected="true"]');
      if (row && rail.current) setGlow({ top: row.offsetTop, height: row.offsetHeight });
      else setGlow({ top: 0, height: 0 });
    };
    measure(); const observer = new ResizeObserver(measure); if (rail.current) observer.observe(rail.current);
    return () => observer.disconnect();
  }, [selectedId, events, filter]);
  const select = (event: TimelineEvent) => { setSelectedId(event.id); setComparing(false); setCompareId('current'); setActionError(''); };
  const openLog = (path: string) => void openLocalPath(path).then(result => {
    if (result === 'demo') setToast('Демо: лог вылета откроется из папки сборки в настольной версии.');
  }).catch(error => failure(error, setActionError));
  const prepareRestore = async (event: TimelineEvent) => {
    if (!event.snapshotId) return;
    const version = ++planVersion.current;
    setRestoreTarget(event); setPlan(null); setPlanError('');
    try { const value = await api.planRestore(event.snapshotId); if (alive.current && version === planVersion.current) setPlan(value); }
    catch (error) { if (version === planVersion.current) failure(error, setPlanError); }
  };
  const closeRestore = () => { if (!restoring) { planVersion.current++; setRestoreTarget(null); } };
  const applyRestore = async (snapshotId: string, undo = false) => {
    if (restoreInProgress) return;
    restoreInProgress = true;
    setRestoring(true); setPlanError(''); setActionError('');
    try {
      const active = await api.getInstance();
      if (!active || active.path !== instance?.path || active.activeProfile !== instance.activeProfile) throw new Error('Для отката откройте исходную сборку и профиль.');
      // A separate pre-restore event makes Undo exact, even if the latest event was a game session.
      const safety = await api.markSnapshot(undo ? 'До отмены отката' : 'До отката');
      upsert(safety);
      const restored = await api.restoreSnapshot(snapshotId);
      upsert(restored);
      if (alive.current) { setRestoreTarget(null); setSelectedId(restored.id); setComparing(false); setCompareId('current'); setFilter('Все'); setRewind(effects !== 'off' && !reduced); scroll.current?.scrollTo({ top: 0, behavior: 'instant' }); }
      setToast(undo ? 'Откат отменён. Предыдущее состояние возвращено.' : 'Сборка восстановлена. Можно вернуться к состоянию до отката.');
      if (!undo && safety.snapshotId) setToastAction({ label: 'Отменить', action: () => { void applyRestore(safety.snapshotId!, true); } });
      // The restore already succeeded; refresh errors must not be presented as a failed restore.
      void Promise.all([refreshMods(), refreshPlugins()]).catch(() => setError('Сборка восстановлена, но списки не удалось обновить. Переоткройте раздел.'));
    } catch (error) {
      if (!alive.current) setToast(isMissingCommand(error) ? 'Машина времени недоступна: окно и ядро DXMod разных версий. Переустановите DXMod.' : error instanceof Error ? error.message : 'Не удалось отменить откат.');
      else failure(error, !undo && restoreTarget ? setPlanError : setActionError);
    }
    finally { restoreInProgress = false; if (alive.current) setRestoring(false); }
  };
  useEffect(() => {
    if (!target || oldCore || loading || pageError) return;
    const key = `${target.eventId}:${target.restore}`;
    if (openedTarget.current === key) return;
    const event = events.find(row => row.id === target.eventId);
    if (!event) {
      if (more) void load();
      else { openedTarget.current = key; setActionError('Связанное событие не найдено в истории этого профиля.'); }
      return;
    }
    openedTarget.current = key;
    setFilter('Все'); select(event);
    requestAnimationFrame(() => rail.current?.querySelector<HTMLElement>('[data-selected="true"]')?.scrollIntoView({ block: 'center', behavior: 'instant' }));
    if (target.restore) void prepareRestore(event);
  }, [target, events, loading, more, oldCore, pageError, load]);
  const pin = async (pinned: boolean) => {
    if (!selected || pinning.current) return;
    pinning.current = true;
    setPinBusy(true); setActionError('');
    try { upsert(await api.pinSnapshot(selected.id, pinned, pinned ? pinLabel.trim() || null : null)); }
    catch (error) { failure(error, setActionError); }
    finally { pinning.current = false; if (alive.current) setPinBusy(false); }
  };
  const mark = async () => {
    if (marking.current) return;
    marking.current = true;
    setMarkBusy(true); setActionError('');
    try { const event = await api.markSnapshot(manualLabel.trim()); upsert(event); setManual(false); setManualLabel(''); select(event); setFilter('Все'); scroll.current?.scrollTo({ top: 0, behavior: 'instant' }); setToast('Снимок сборки сохранён.'); }
    catch (error) { failure(error, setActionError); }
    finally { marking.current = false; if (alive.current) setMarkBusy(false); }
  };

  if (oldCore) return <section className="tm-screen tm-unavailable" aria-label="Машина времени"><div className="tm-empty-clock"><History size={35} /><Sparkles size={16} /></div><span className="tm-eyebrow">ВСЁ В СВОЁ ВРЕМЯ</span><h2>Машина времени<br />недоступна</h2><p>Окно и ядро DXMod разных версий. Переустановите DXMod — история сборки и снимки вернутся.</p><span className="tm-quiet-chip">Ваша сборка на месте</span></section>;
  return <section className={`tm-screen ${rewind ? 'tm-rewinding' : ''}`} aria-label="Машина времени" onAnimationEnd={event => { if (event.animationName === 'tm-rewind') setRewind(false); }}>
    <div className="tm-toolbar"><div><span className="tm-eyebrow">ИСТОРИЯ ВАШЕГО МИРА</span><p>Каждое изменение — точка возвращения.</p></div><button className="button" onClick={() => setManual(true)} disabled={restoring}><Camera size={16} />Снимок сейчас</button></div>
    <article className={`tm-best ${best ? '' : 'tm-best-pending'}`} data-testid="last-working"><div className="tm-best-icon"><History size={24} /></div><div className="tm-best-copy"><span className="tm-eyebrow">ПОСЛЕДНЯЯ РАБОЧАЯ СБОРКА</span><h2>{best ? best.label || best.title : loading ? 'Ищем рабочую точку…' : 'Нужно больше истории'}</h2><p>{best ? <><CircleCheck size={13} />{stamp(best)} · после снимка игра работала нормально</> : 'Ищем снимок с успешным сеансом перед последним вылетом.'}</p><small>Среди загруженных событий{best && ' · до последнего вылета'}</small></div>{best && <button className="button primary" onClick={() => void prepareRestore(best)} disabled={restoring}><RotateCcw size={15} />Откатить сюда</button>}</article>
    <div className="tm-filters" role="group" aria-label="Фильтры истории">{filters.map(name => <button key={name} aria-pressed={filter === name} className={filter === name ? 'chosen' : ''} onClick={() => setFilter(name)}>{name === 'Закреплённые' && <Star size={13} />}{name}</button>)}<span>{events.length} {plural(events.length, 'событие', 'события', 'событий')}</span></div>
    {actionError && <div className="tm-error" role="alert"><AlertTriangle size={15} /><span>{actionError}</span><button aria-label="Скрыть ошибку действия" onClick={() => setActionError('')}><X size={14} /></button></div>}
    <div className={`tm-body ${selected ? 'tm-has-selection' : ''}`}>
      <div className="tm-scroll" ref={scroll} tabIndex={0} aria-label="Лента событий" aria-busy={loading}>
        <div className="tm-events" ref={rail}>
          <i className="tm-rail" aria-hidden="true" /><i className="tm-selection-glow" aria-hidden="true" style={{ top: glow.top, height: glow.height }} />
          {visible.map((event, index) => {
            const Icon = icons[event.kind] ?? History;
            const previous = visible[index - 1];
            const outcome = event.game?.outcome;
            return <div key={event.id} className="tm-event-wrap">
              {(!previous || new Date(previous.at).toDateString() !== new Date(event.at).toDateString()) && <div className="tm-day">{dayLabel(event.at)}<span>{new Date(event.at).toLocaleDateString('ru-RU', { day: '2-digit', month: '2-digit' })}</span></div>}
              <article data-event-id={event.id} data-selected={selectedId === event.id} className={`tm-event ${event.game ? `tm-game tm-game-${outcome}` : ''} ${event.kind === 'restore' ? 'tm-restore-event' : ''}`} style={{ '--tm-delay': `${Math.min(index, 8) * 35}ms` } as CSSProperties}>
                <button className="tm-event-select" aria-label={`${event.title}, ${stamp(event)}`} aria-pressed={selectedId === event.id} onClick={() => select(event)}>
                  <span className="tm-marker">{outcome === 'crash' ? <AlertTriangle size={16} /> : outcome === 'ok' ? <Check size={16} /> : <Icon size={16} />}</span>
                  <span className="tm-event-content"><span className="tm-event-meta"><time dateTime={event.at}>{time(event.at)}</time>{event.kind === 'external' && <span className="tm-external">изменено вне DXMod</span>}{event.pinned && <span className="tm-pin"><Star size={12} fill="currentColor" />{event.label || 'Закреплённый снимок'}</span>}{event.kind === 'restore' && <span className="tm-restore-tag">возвращение</span>}</span>
                    <strong>{outcome === 'ok' ? 'игра работала нормально' : outcome === 'crash' ? 'вылет' : outcome === 'running' ? 'Игра запущена' : event.title}{outcome !== 'unknown' && event.game?.durationMs != null && <span className="tm-duration"> · {duration(event.game.durationMs)}</span>}</strong>
                    <span className="tm-event-detail">{event.detail}{event.label && !event.pinned && <span className="tm-manual-label">{event.label}</span>}</span>
                    {event.regen && <TimelineRegenBadge badge={event.regen} />}
                    {event.game?.pulse && <PulseBadge badge={event.game.pulse} />}
                  </span><ChevronDown size={14} className="tm-event-arrow" />
                </button>
                {event.game?.crashLog && <button className="tm-crash-link" onClick={() => openLog(event.game!.crashLog!)}>Открыть лог вылета <ArrowRight size={12} /></button>}
              </article>
            </div>;
          })}
        </div>
        {!visible.length && !loading && <div className="tm-empty-list"><History size={27} /><h3>{filter === 'Все' ? 'История начинается здесь' : 'Пока нет таких событий'}</h3><p>{filter === 'Все' ? 'Сделайте первый снимок своей сборки.' : 'Выберите другой фильтр или загрузите более ранние события.'}</p></div>}
        {pageError && <div className="tm-error" role="alert"><AlertTriangle size={16} /><span>{pageError}</span><button className="button small-button" onClick={() => void load()}>Повторить</button></div>}
        <div ref={sentinel} className="tm-load-more">{loading ? <span><LoaderCircle size={15} className="soft-spinner" />Загружаем историю…</span> : more ? <button className="button small-button" onClick={() => void load()}>Загрузить ещё<ChevronDown size={14} /></button> : <span>Начало истории · все события загружены</span>}</div>
      </div>
      {selected && <aside className="tm-inspector" aria-label="Выбранное событие"><header><div><span className="tm-eyebrow">{stamp(selected)}</span><h3>{selected.label || selected.title}</h3></div><button className="icon-button" aria-label="Закрыть событие" onClick={() => setSelectedId(null)}><X size={17} /></button></header>
        <div className="tm-inspector-scroll">
          {selected.kind === 'ini' && <div className="ini-timeline-edits"><h4>Правки INI</h4>{selected.fileEdits?.length ? selected.fileEdits.map(file => <div key={file.path}><p>{file.label}</p><code style={{ overflowWrap: 'anywhere', fontSize: 12 }}>{file.path}</code><IniUndoButton eventId={selected.id} file={file.path} event={selected} disabled={!file.undoable} onError={setActionError} onRestored={doc => setToast(`Вернул ${doc.file.name} к версии до правки.`)} /></div>) : <IniUndoButton eventId={selected.id} event={selected} onError={setActionError} onRestored={doc => setToast(`Вернул ${doc.file.name} к версии до правки.`)} />}</div>}
          {selected.snapshotId ? <>
            <div className="tm-diff-heading"><GitCompareArrows size={16} /><b>{comparing ? 'Два снимка' : 'Снимок → сейчас'}</b></div>
            <p className="tm-diff-explainer">{comparing ? 'Из выбранного снимка в снимок ниже.' : 'Что изменилось с этого момента до текущего состояния.'}</p>
            {comparing && <label className="tm-field">Сравнить со снимком<select aria-label="Второй снимок" value={compareId} onChange={event => setCompareId(event.target.value)}><option value="current">Выберите событие…</option>{events.filter(event => event.snapshotId && event.id !== selected.id).map(event => <option key={event.id} value={event.snapshotId!}>{stamp(event)} · {event.label || event.title}</option>)}</select></label>}
            {diffError ? <div className="tm-error" role="alert">{diffError}</div> : diff ? <DiffGroups diff={diff} /> : comparing && compareId === 'current' ? <p className="tm-helper">Выберите вторую точку на загруженном участке истории.</p> : <p className="tm-helper" role="status">Сравниваем состояния…</p>}
            <div className="tm-side-actions"><button className="button primary" onClick={() => void prepareRestore(selected)} disabled={restoring}><RotateCcw size={15} />Откатить сюда</button><button className="button" onClick={() => { setComparing(value => !value); setCompareId('current'); }}><GitCompareArrows size={15} />{comparing ? 'Сравнить с текущим' : 'Сравнить с…'}</button></div>
            <form className="tm-pin-form" onSubmit={event => { event.preventDefault(); void pin(true); }}><label className="tm-field"><span><Star size={14} />Метка снимка</span><input aria-label="Метка снимка" maxLength={120} value={pinLabel} onChange={event => setPinLabel(event.target.value)} placeholder="Рабочая сборка" disabled={pinBusy} /></label><div><button type="submit" className="button small-button" disabled={pinBusy}><Pin size={14} />{pinBusy ? 'Сохраняем…' : selected.pinned ? 'Сохранить метку' : 'Закрепить'}</button>{selected.pinned && <button type="button" className="tm-text-button" disabled={pinBusy} onClick={() => void pin(false)}>Открепить</button>}</div><p>Закреплённый снимок хранится постоянно.</p></form>
          </> : <div className="tm-session-detail"><Gamepad2 size={28} /><h4>{selected.game?.outcome === 'crash' ? 'Сеанс завершился вылетом' : selected.game?.outcome === 'ok' ? 'Игра работала нормально' : 'Игровой сеанс'}</h4><p>{selected.game?.exe}</p>{selected.game?.durationMs != null && <p><Clock3 size={14} />{duration(selected.game.durationMs)} в игре</p>}{selected.game?.crashLog && <button className="button" onClick={() => openLog(selected.game!.crashLog!)}>Открыть лог вылета</button>}<p>У сеанса нет отдельного снимка. Выберите изменение перед запуском игры, чтобы сравнить сборку или откатиться.</p></div>}
        </div>
      </aside>}
    </div>
    {manual && <Modal title="Снимок сейчас" subtitle="ТОЧКА ВОЗВРАЩЕНИЯ" onClose={() => { if (!markBusy) setManual(false); }} className="tm-dialog"><form onSubmit={event => { event.preventDefault(); void mark(); }}><p className="modal-intro">Сохраним текущее состояние модов, плагинов и INI.</p><label className="tm-field">Название · необязательно<input aria-label="Название снимка" value={manualLabel} onChange={event => setManualLabel(event.target.value)} maxLength={120} placeholder="Перед новыми модами" autoFocus disabled={markBusy} /></label>{actionError && <p className="tm-error" role="alert">{actionError}</p>}<footer><button type="button" className="button" disabled={markBusy} onClick={() => setManual(false)}>Отмена</button><button type="submit" className="button primary" disabled={markBusy}><Camera size={16} />{markBusy ? 'Сохраняем…' : 'Сохранить снимок'}</button></footer></form></Modal>}
    {restoreTarget && <Modal title="Вернуться к этому моменту?" subtitle="МАШИНА ВРЕМЕНИ" onClose={closeRestore} className="tm-dialog tm-restore-dialog"><div className="tm-restore-content" tabIndex={0} aria-label="План отката"><div className="tm-restore-destination"><RotateCcw size={21} /><div><b>{restoreTarget.label || restoreTarget.title}</b><p>{stamp(restoreTarget)} · {instance?.activeProfile}</p></div></div>
      {planError && <div className="tm-error" role="alert">{planError}<button className="button small-button" onClick={() => void prepareRestore(restoreTarget)} disabled={restoring}>Повторить</button></div>}
      {!plan && !planError && <p className="tm-helper" role="status">Проверяем, что понадобится для отката…</p>}
      {plan && <>
        {plan.blocked && <div className="tm-blocked" role="alert"><AlertTriangle size={20} /><div><b>Сейчас откат недоступен</b><p>{plan.blocked}</p></div></div>}
        {plan.warnings.length > 0 && <div className="tm-warnings" role="status">{plan.warnings.map((warning, index) => <p key={index}><AlertTriangle size={16} />{warning}</p>)}</div>}
        <div className="tm-plan-summary"><h3>Что изменится</h3><p>Текущее состояние → выбранный снимок</p><DiffGroups diff={plan.diff} /></div>
        {plan.modsToDisable.length > 0 && <section className="tm-plan-group"><h3>Будут отключены <span>не удаляются</span></h3><ul>{plan.modsToDisable.map(mod => <li key={mod}><Power size={13} />{mod}</li>)}</ul></section>}
        {plan.modsToBringBack.length > 0 && <section className="tm-plan-group"><h3>Вернутся в сборку</h3><ul>{plan.modsToBringBack.map(row => <li key={row.mod} className={row.from === 'missing' ? 'tm-missing' : ''}>{row.from === 'missing' ? <AlertTriangle size={14} /> : <Package size={14} />}<span>{row.mod}</span><small>{row.from === 'replaced' ? 'из dxmod/replaced' : row.from === 'archive' ? 'из архива' : 'не найден — вернуть не получится'}</small></li>)}</ul></section>}
        <p className="tm-safety"><ShieldCheck size={15} />Перед откатом сохраним снимок «До отката». После отката в ленте появится событие «Откат…»; чтобы вернуть всё как было, откатитесь на событие перед ним. Это же делает кнопка «Отменить».</p></>}
      </div>
      <footer><button className="button" onClick={closeRestore} disabled={restoring}>Остаться здесь</button><button className="button primary" disabled={!plan || !!plan.blocked || restoring || !!planError} onClick={() => void applyRestore(restoreTarget.snapshotId!)}><RotateCcw size={15} />{restoring ? 'Возвращаем сборку…' : 'Подтвердить откат'}</button></footer>
    </Modal>}
  </section>;
}
