import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { plural } from '../format';
import { useVirtualizer } from '@tanstack/react-virtual';
import { ChevronRight, File, Folder, Layers, Search, X } from 'lucide-react';
import { api } from '../api';
import { isMissingCommand } from '../api/preflightCompat';
import { ROOT_PATH } from '../api/contract';
import type { VDataEntry, VDataFileKind, VDataFilters, VDataSort, VDataStatus } from '../api/contract';
import { Dropdown } from '../components/Dropdown';
import { VDataFileDetails, dataNumber, dataSize } from '../components/VDataPreview';
import { useApp } from '../state/store';
import '../VData.css';

export interface VDataTarget { path?: string; modId?: number; nonce: number }
const kindLabels: [VDataFileKind, string][] = [['texture', 'Текстуры'], ['mesh', 'Меши'], ['animation', 'Анимации'], ['script', 'Скрипты'], ['sound', 'Звуки'], ['plugin', 'Плагины'], ['archive', 'Архивы'], ['interface', 'Интерфейс'], ['other', 'Другое']];
const clean = (path: string) => path.replace(/\//g, '\\').replace(/^\\|\\$/g, '');
const parent = (path: string) => clean(path).split('\\').slice(0, -1).join('\\');
const badges = { none: '', loose: 'спорный', 'over-archive': 'поверх архива', archives: 'между архивами' };
const PAGE = 500;

/** Sparse, bounded page cache. Scrollbar covers the whole folder, while only visible pages cross IPC.
 * A jump to entry 78,377 requests its page directly instead of loading the preceding 156 pages. */
function VDataList({ path, query, filters, sort, selected, focusPath, onSelect, onFolder }: { path: string; query: string; filters: VDataFilters; sort: VDataSort; selected: string | null; focusPath?: string; onSelect: (path: string) => void; onFolder: (path: string) => void }) {
  const viewport = useRef<HTMLDivElement>(null);
  const navigate = useRef(onFolder); navigate.current = onFolder;
  const [pages, setPages] = useState<Map<number, VDataEntry[]>>(new Map());
  const [total, setTotal] = useState(0), [matched, setMatched] = useState(0);
  const [building, setBuilding] = useState(false), [capped, setCapped] = useState(false);
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const session = useRef({ active: true, pending: new Set<number>(), done: new Set<number>() });
  const totalRef = useRef(0);
  const positioned = useRef(false);
  const virtual = useVirtualizer({ count: total, getScrollElement: () => viewport.current, estimateSize: () => 64, overscan: 6 });
  const items = virtual.getVirtualItems();
  const firstIndex = items[0]?.index ?? 0, lastIndex = items[items.length - 1]?.index ?? 0;
  const load = useCallback(async (offset: number) => {
    const current = session.current;
    if (!current.active || current.pending.has(offset) || current.done.has(offset)) return;
    current.pending.add(offset);
    try {
      const result = await api.listVData(path, { ...filters, offset, limit: PAGE, sort });
      if (!current.active) return;
      totalRef.current = result.total; setTotal(result.total); setMatched(result.total); setBuilding(result.building); setError('');
      current.done.add(offset);
      setPages(previous => {
        const next = new Map(previous); next.set(offset, result.entries);
        // Keep at most 10 pages (~5,000 entries), including the page just requested.
        if (next.size > 10) { const farthest = [...next.keys()].sort((a, b) => Math.abs(b - offset) - Math.abs(a - offset))[0]; next.delete(farthest); current.done.delete(farthest); }
        return next;
      });
    } catch (e) {
      if (current.active) {
        const text = e instanceof Error ? e.message : String(e);
        if (path && offset === 0 && !isMissingCommand(e) && /не найд|not found|does not exist/i.test(text)) navigate.current(parent(path));
        else setError(text);
      }
    }
    finally { current.pending.delete(offset); }
  }, [path, filters, sort]);
  useEffect(() => {
    const current = { active: true, pending: new Set<number>(), done: new Set<number>() }; session.current = current;
    setError(''); setPages(new Map()); setTotal(0); setMatched(0); totalRef.current = 0; positioned.current = false;
    if (query) {
      void api.searchVData(query, { ...filters, ...(path.startsWith(ROOT_PATH) ? { under: ROOT_PATH } : {}), limit: 1000 }).then(result => {
        if (!current.active) return;
        const next = new Map<number, VDataEntry[]>(); for (let i = 0; i < result.entries.length; i += PAGE) next.set(i, result.entries.slice(i, i + PAGE));
        setPages(next); setTotal(result.entries.length); setMatched(result.total); setCapped(result.capped);
      }).catch(e => { if (current.active) setError(e instanceof Error ? e.message : String(e)); });
    } else void load(0);
    return () => { current.active = false; };
  }, [query, path, filters, load, attempt]);
  useEffect(() => {
    if (query || !totalRef.current) return;
    const firstPage = Math.floor(firstIndex / PAGE) * PAGE, lastPage = Math.floor(lastIndex / PAGE) * PAGE;
    for (let offset = firstPage; offset <= lastPage; offset += PAGE) void load(offset);
    if ((lastIndex % PAGE) > PAGE - 80 && lastPage + PAGE < totalRef.current) void load(lastPage + PAGE);
  }, [firstIndex, lastIndex, query, load]);
  useEffect(() => {
    if (!focusPath || query || !total || positioned.current || sort !== 'name') return;
    positioned.current = true;
    const current = session.current, wanted = clean(focusPath).toLowerCase();
    // Locate an incoming file link by binary-searching sorted pages, rather than reading the folder.
    void (async () => {
      let low = 0, high = Math.ceil(total / PAGE) - 1;
      while (low <= high && current.active) {
        const page = Math.floor((low + high) / 2), offset = page * PAGE;
        const rows = pages.get(offset) ?? (await api.listVData(path, { ...filters, offset, limit: PAGE, sort: 'name' })).entries;
        if (!current.active) return;
        const found = rows.findIndex(row => row.path.toLowerCase() === wanted);
        if (found >= 0) { setPages(previous => new Map(previous).set(offset, rows)); current.done.add(offset); virtual.scrollToIndex(offset + found, { align: 'center' }); return; }
        const last = rows[rows.length - 1];
        if (!last) return;
        if (last.isFolder || last.name.toLowerCase() < wanted.split('\\').slice(-1)[0]) low = page + 1;
        else high = page - 1;
      }
    })().catch(e => { if (current.active) setError(e instanceof Error ? e.message : String(e)); });
  }, [focusPath, query, total, sort, path, filters, pages, virtual]);
  return <div className="vd-list">
    <div className="vd-list-head"><span data-testid="vdata-total">{query ? `Найдено ${dataNumber(matched)}` : `${dataNumber(total)} элементов`}{building && ' · Собираю карту файлов…'}</span><span>ИСТОЧНИКИ</span></div>
    {error && <div className="vd-list-error" role="alert">{error} <button onClick={() => setAttempt(v => v + 1)}>Повторить</button></div>}
    <div className="vd-viewport" ref={viewport} data-testid="vdata-viewport" role="grid" aria-label="Файлы виртуального Data" aria-rowcount={total} tabIndex={0} onKeyDown={e => { if (e.target !== e.currentTarget) return; if (e.key === 'End') { e.preventDefault(); virtual.scrollToIndex(total - 1, { align: 'end' }); } if (e.key === 'Home') { e.preventDefault(); virtual.scrollToIndex(0); } }}>
      <div className="vd-virtual-space" style={{ height: virtual.getTotalSize() }}>{items.map(item => {
        const entry = pages.get(Math.floor(item.index / PAGE) * PAGE)?.[item.index % PAGE];
        return entry ? <button key={item.index} role="row" aria-rowindex={item.index + 1} aria-selected={entry.path.toLowerCase() === selected?.toLowerCase()} aria-label={entry.name} data-path={entry.path} className={`vd-row ${entry.isFolder ? 'vd-folder' : ''}`} style={{ transform: `translateY(${item.start}px)` }} onClick={() => entry.isFolder ? onFolder(entry.path) : onSelect(entry.path)}>
          {entry.isFolder ? <Folder size={19} /> : <File size={17} />}
          <span className="vd-row-text"><strong title={entry.path}>{query ? entry.path : entry.name}</strong><span className="vd-row-meta">{entry.isFolder ? <span>{dataNumber(entry.files)} {plural(entry.files, 'файл', 'файла', 'файлов')} · конфликтов: {dataNumber(entry.conflicts)}</span> : <><span>{dataSize(entry.sizeBytes ?? 0)}</span><span className="vd-winner" title={entry.winner?.kind === 'archive' ? `Из архива ${entry.winner.archive} (${entry.winner.name})` : `Игра возьмёт файл из «${entry.winner?.name}»: у него приоритет выше`}>{entry.winner?.kind === 'archive' ? `архив ${entry.winner.archive}` : entry.winner?.name}</span><span title="Количество источников">{entry.providers} ист.</span></>}</span></span>
          {entry.conflict !== 'none' && <span className={`vd-badge ${entry.conflict}`} title={entry.conflict === 'over-archive' ? 'Отдельные файлы всегда важнее архивов — так задумано игрой' : entry.conflict === 'archives' ? 'Игра берёт копию из архива, загруженного позже' : 'Несколько отдельных копий файла'}>{badges[entry.conflict]}</span>}{entry.isFolder && <ChevronRight size={15} />}
        </button> : <div key={item.index} className="vd-row" style={{ transform: `translateY(${item.start}px)` }} role="row" aria-rowindex={item.index + 1}><span className="skeleton">Загрузка страницы…</span></div>;
      })}</div>
      {total === 0 && <div className="vd-empty"><Search size={28} /><p>{building ? 'Собираю карту файлов…' : 'Здесь пока нет файлов. Измените фильтры или откройте другую папку.'}</p></div>}
    </div>
    {capped && <div className="vd-list-head" role="status">Показаны первые {dataNumber(total)} из {dataNumber(matched)} — уточните запрос</div>}
  </div>;
}

export function VDataScreen({ target, onShowMod }: { target: VDataTarget | null; onShowMod: (name: string) => void }) {
  const { mods, instance } = useApp();
  const [path, setPath] = useState(target?.path ? parent(target.path) : '');
  const [selected, setSelected] = useState<string | null>(target?.path ? clean(target.path) : null);
  const [search, setSearch] = useState(''), [query, setQuery] = useState('');
  const [onlyConflicts, setOnlyConflicts] = useState(false), [modId, setModId] = useState<number | null>(target?.modId ?? null);
  const [kind, setKind] = useState(''), [source, setSource] = useState<'all' | 'loose' | 'archives'>('all');
  const [sort, setSort] = useState<VDataSort>('name'), [modSearch, setModSearch] = useState('');
  const [status, setStatus] = useState<VDataStatus | null>(null), [error, setError] = useState('');
  const [reload, setReload] = useState(0), [update, setUpdate] = useState(0);
  const previousProfile = useRef(instance?.activeProfile);
  useEffect(() => { if (previousProfile.current !== instance?.activeProfile) { previousProfile.current = instance?.activeProfile; setModId(null); } }, [instance?.activeProfile]);
  useEffect(() => { const timer = setTimeout(() => setQuery(search.trim()), 260); return () => clearTimeout(timer); }, [search]);
  useEffect(() => {
    setPath(target?.path ? parent(target.path) : ''); setSelected(target?.path ? clean(target.path) : null);
    setModId(target?.modId ?? null); setOnlyConflicts(false); setKind(''); setSource('all'); setSort('name'); setSearch(''); setQuery('');
  }, [target]);
  useEffect(() => {
    let active = true, received = false; setStatus(null); setError('');
    const receive = (s: VDataStatus) => { received = true; if (active) { setStatus(s); setUpdate(v => v + 1); } };
    // onVData includes the initial get_vdata_status snapshot; do not issue a second request.
    const unsubscribe = api.onVData(receive);
    const changed = api.onModsChanged(() => { void api.getVDataStatus().then(receive).catch(e => { if (active) setError(String(e)); }); });
    // A failed snapshot is also displayed locally instead of leaving the screen waiting forever.
    const timer = setTimeout(() => { if (active && !received) void api.getVDataStatus().then(s => { if (active) setStatus(previous => previous ?? s); }).catch(e => { if (active) setError(e instanceof Error ? e.message : String(e)); }); }, 5000);
    return () => { active = false; clearTimeout(timer); unsubscribe(); changed(); };
  }, [instance?.path, instance?.activeProfile, reload]);
  const filters = useMemo<VDataFilters>(() => ({ onlyConflicts, modId, kinds: kind ? [kind as VDataFileKind] : [], source }), [onlyConflicts, modId, kind, source]);
  const modOptions = useMemo(() => [{ value: '', label: 'Мод: Все' }, ...mods.filter(m => !m.isSeparator && (m.id === modId || m.displayName.toLowerCase().includes(modSearch.toLowerCase()))).map(m => ({ value: String(m.id), label: `Мод: ${m.displayName}` }))], [mods, modSearch, modId]);
  const root = path.startsWith(ROOT_PATH), segments = path ? path.split('\\') : [];
  const openFolder = (next: string) => { setPath(next); setSelected(null); setSearch(''); setQuery(''); };
  const unavailable = status?.state === 'error' && status.files === 0;
  return <section className="vdata-screen" aria-label="Данные">
    <nav className="vd-breadcrumbs" aria-label="Путь в Data"><button onClick={() => openFolder(root ? ROOT_PATH : '')}>{root ? 'Root' : 'Data'}</button>{segments.filter(p => p !== ROOT_PATH).map((segment, i) => <span key={i}><ChevronRight size={13} /><button onClick={() => openFolder(segments.slice(0, i + (root ? 2 : 1)).join('\\'))}>{segment}</button></span>)}<button className="vd-root" aria-pressed={root} onClick={() => openFolder(root ? '' : ROOT_PATH)}>Корень игры (Root)</button></nav>
    {unavailable || error ? <div className="vd-empty" role="status"><Layers size={36} /><h3>{unavailable ? 'Нужна новая версия ядра' : 'Не удалось прочитать карту файлов'}</h3><p>{error || status?.message}</p><button className="button" onClick={() => setReload(v => v + 1)}>Повторить</button></div> : <>
      <div className="vd-toolbar"><label className="search-box"><Search size={18} /><input aria-label="Поиск в Data" placeholder="Найти путь или файл · * и ?" value={search} onChange={e => setSearch(e.target.value)} />{search && <button className="icon-button" aria-label="Очистить поиск Data" onClick={() => setSearch('')}><X size={15} /></button>}</label><span>{query ? root ? 'Поиск в Root' : 'Поиск во всём Data' : 'Итоговая папка игры'}</span></div>
      <div className="vd-filters"><button className="vd-chip" aria-pressed={onlyConflicts} onClick={() => setOnlyConflicts(v => !v)}>Только конфликты</button><Dropdown label="Мод в Data" value={modId === null ? '' : String(modId)} options={modOptions} search={{ value: modSearch, onChange: setModSearch, hint: 'Найти мод…' }} onChange={v => setModId(v ? Number(v) : null)} /><Dropdown label="Тип файла" value={kind} options={[{ value: '', label: 'Тип: Всё' }, ...kindLabels.map(([value, label]) => ({ value, label: `Тип: ${label}` }))]} onChange={setKind} /><Dropdown label="Источник файлов" value={source} options={[{ value: 'all', label: 'Источник: Всё' }, { value: 'loose', label: 'Источник: Файлы' }, { value: 'archives', label: 'Источник: Архивы' }]} onChange={v => setSource(v as typeof source)} /><Dropdown label="Сортировка Data" value={sort} options={[{ value: 'name', label: 'По имени' }, { value: 'size', label: 'По размеру' }, { value: 'winner', label: 'По победителю' }, { value: 'providers', label: 'По источникам' }]} onChange={v => setSort(v as VDataSort)} />{(onlyConflicts || modId !== null || kind || source !== 'all') && <button className="vd-chip" onClick={() => { setOnlyConflicts(false); setModId(null); setKind(''); setSource('all'); }}>Сбросить фильтры</button>}</div>
      <div className="vd-columns">{status ? <VDataList key={`${path}:${query}:${JSON.stringify(filters)}:${sort}:${status.generation}:${update}`} path={path} query={query} filters={filters} sort={sort} selected={selected} focusPath={target?.path && parent(target.path).toLowerCase() === path.toLowerCase() ? target.path : undefined} onSelect={setSelected} onFolder={openFolder} /> : <div className="vd-empty" role="status">Собираю карту файлов…</div>}<div className="vd-detail-scroll">{selected ? <VDataFileDetails key={`${selected}:${status?.generation}`} path={selected} generation={status?.generation} onShowMod={onShowMod} /> : <div className="vd-empty"><Layers size={36} /><h3>Откуда игра берёт файл</h3><p>Выберите файл слева — здесь появятся все его копии, победитель и предпросмотр.</p><p>Папки открываются одним нажатием.</p></div>}</div></div>
    </>}
    {status && !unavailable && <footer className="vd-status"><strong>{dataNumber(status.files)} {plural(status.files, 'файл', 'файла', 'файлов')} · только в архивах: {dataNumber(status.archiveFiles)} · конфликтов: {dataNumber(status.conflicts)}</strong>{status.state === 'building' && <p>Собираю карту файлов…</p>}{status.archiveLayer === 'building' && <p>Архивы ещё читаются…</p>}{status.message && <p>{status.message}</p>}{status.archiveLayer === 'error' && <p>Не удалось прочитать слой архивов. Файлы из модов доступны.</p>}<details><summary>Архивы: загружено {status.archives.loaded} · не загружено {status.archives.notLoaded.length} · нет на диске {status.archives.missingInIni.length}</summary>{status.archives.notLoaded.map(name => <p key={name}>Архив «{name}» игра не загружает: он не включён в INI или нет включённого плагина с таким же именем.</p>)}{status.archives.missingInIni.map(name => <p key={name}>В INI указан архив «{name}», но его нет ни в игре, ни в модах — игра его просто пропустит.</p>)}</details></footer>}
  </section>;
}
