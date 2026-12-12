import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { plural } from '../format';
import { useVirtualizer } from '@tanstack/react-virtual';
import { Archive, ChevronRight, File, Folder, FolderOpen, Search, ShieldCheck, X } from 'lucide-react';
import { api, openLocalPath } from '../api';
import type { ArchiveCheck, ArchiveEntry, ArchiveList, ArchivePreview, ArchiveRow, ArchiveSearchResult, ExtractPlan, ExtractResult, ExtractSelection, ExtractTarget, TextureView } from '../api/contract';
import { archiveNumber as num, archivesUnavailable } from '../api/archivesCompat';
import { dedupGB } from '../api/dedupCompat';
import { Modal } from '../components/Dialogs';
import { TextureViewer } from '../components/VDataPreview';
import type { ArchiveTarget } from '../state/archiveNavigation';
import { useApp } from '../state/store';
import '../Archives.css';

const MeshViewer = lazy(() => import('../components/VDataMesh'));
const PAGE = 500;
const size = (bytes: number) => dedupGB(bytes).replace(/[\u00a0\u202f]/g, '\u2009');
const parent = (path: string) => path.split(/[\\/]/).slice(0, -1).join('\\');
const message = (e: unknown) => e instanceof Error ? e.message : String(e);
const groups = [ ['loaded', 'Загружаются'], ['not-loaded', 'Не загружаются'], ['shadowed', 'Перекрыты другим модом'], ['disabled-mod', 'В выключенных модах'] ] as const;
const kinds: Record<string, string> = { texture: 'Текстура', mesh: 'Меш', script: 'Скрипт', sound: 'Звук', animation: 'Анимация', other: 'Текст / файл', interface: 'Интерфейс', plugin: 'Плагин', archive: 'Архив' };
const kindExtensions: Record<string, string[]> = { texture: ['.dds'], mesh: ['.nif'], script: ['.pex', '.psc'], sound: ['.fuz', '.wav', '.xwm'], text: ['.txt', '.ini', '.json', '.xml', '.psc'] };
const entryState = (entry: ArchiveEntry) => entry.state === null ? 'Уточняется при чтении записи' : entry.state === 'used' ? 'Используется игрой' : entry.state === 'hidden-by-loose' ? `Перекрыт свободным файлом из «${entry.winner?.name ?? 'другого мода'}»` : entry.state === 'hidden-by-archive' ? `Перекрыт архивом «${entry.winner?.archive ?? entry.winner?.name}», он загружается позже` : 'Архив не загружается — файл в игре не участвует';
const stateLabel = (r: ArchiveRow) => r.state === 'loaded' ? `Загружается · ${num(r.loadOrder ?? 0)}-й` : r.state === 'shadowed' ? 'Перекрыт' : r.state === 'disabled-mod' ? 'Выключен' : 'Не загружается';
const loadReason = (r: ArchiveRow) => r.problem ?? (r.state === 'loaded' ? `Загружает ${r.loadedBy ? `плагин «${r.loadedBy}»` : 'Skyrim.ini'} · ${num(r.loadOrder ?? 0)}-й по порядку (поздний важнее)` : r.state === 'shadowed' ? `Не используется: архив с тем же именем есть в моде «${r.shadowedBy}», он стоит выше` : r.state === 'disabled-mod' ? 'Мод выключен в активном профиле' : r.name === 'Skyrim - Voices_en0.bsa' ? 'Не загружается: список архивов в INI называет «Skyrim - Voices_ru0.bsa» вместо него' : `Не загружается: нет включённого плагина «${r.name.replace(/(?: - Textures| - MeshScript)?\.bsa$/i, '.esp')}»`);

function ArchiveListPane({ list, selected, onSelect, busy, onCheckAll }: { list: ArchiveList; selected?: string; onSelect: (row: ArchiveRow) => void; busy: boolean; onCheckAll: () => void }) {
  const [filter, setFilter] = useState(''), [scripts, setScripts] = useState(false), [compressed, setCompressed] = useState(false);
  const [integrity, setIntegrity] = useState('all');
  const viewport = useRef<HTMLDivElement>(null);
  const rows = useMemo(() => groups.map(([state, title]) => {
    const all = list.archives.filter(r => r.state === state || state === 'not-loaded' && r.state === 'other-game');
    return { title, state, count: all.length, entries: all.filter(r => `${r.name} ${r.origin}`.toLowerCase().includes(filter.toLowerCase()) && (!scripts || r.scripts > 0) && (!compressed || r.compressed) && (integrity === 'all' || integrity === 'checked' && !!r.check && !r.check.stale || integrity === 'errors' && !!r.check?.errors && !r.check.stale)) };
  }), [list, filter, scripts, compressed, integrity]);
  const flat = useMemo(() => rows.flatMap(group => [{ group }, ...group.entries.map(row => ({ row }))]), [rows]);
  const virtual = useVirtualizer({ count: flat.length, getScrollElement: () => viewport.current, estimateSize: i => 'row' in flat[i] ? 106 : 40, overscan: 4 });
  useEffect(() => { virtual.scrollToOffset(0); }, [filter, scripts, compressed, integrity]);
  return <aside className="ar-sidebar" aria-label="Архивы сборки">
    <label className="search-box"><Search size={16} /><input aria-label="Фильтр архивов" placeholder="Архив или мод…" value={filter} onChange={e => setFilter(e.target.value)} /></label>
    <div className="ar-filters"><button aria-pressed={scripts} onClick={() => setScripts(v => !v)}>со скриптами</button><button aria-pressed={compressed} onClick={() => setCompressed(v => !v)}>сжатые</button><button aria-pressed={integrity === 'checked'} onClick={() => setIntegrity(v => v === 'checked' ? 'all' : 'checked')}>проверены</button><button aria-pressed={integrity === 'errors'} onClick={() => setIntegrity(v => v === 'errors' ? 'all' : 'errors')}>с ошибками</button></div>
    <nav className="ar-group-index" aria-label="Группы архивов">{rows.map(group => <button key={group.state} onClick={() => virtual.scrollToIndex(flat.findIndex(item => 'group' in item && item.group.state === group.state), { align: 'start' })}><span>{group.title}</span><b>{num(group.count)}</b></button>)}</nav>
    <div className="ar-archive-viewport" ref={viewport} data-testid="archives-list">
      <div className="ar-virtual-space" style={{ height: virtual.getTotalSize() }}>{virtual.getVirtualItems().map(item => {
        const value = flat[item.index];
        return 'group' in value ? <h3 className="ar-group-heading" key={item.key} style={{ height: item.size, transform: `translateY(${item.start}px)` }}>{value.group.title} · {num(value.group.entries.length)}</h3> : <button key={item.key} className="ar-archive-row" style={{ height: item.size, transform: `translateY(${item.start}px)` }} aria-pressed={selected === value.row.id} aria-label={`${value.row.name} · ${value.row.origin}`} onClick={() => onSelect(value.row)}>
          <strong title={value.row.name}>{value.row.name}</strong><span className="ar-origin" title={value.row.origin}>{value.row.origin}</span><span>{size(value.row.sizeBytes)} · {num(value.row.files)} {plural(value.row.files, 'файл', 'файла', 'файлов')}</span><span className="ar-row-bottom"><span className={`ar-state ar-${value.row.state}`}>{stateLabel(value.row)}</span><i className={`ar-integrity ${value.row.check?.stale ? 'stale' : value.row.check ? value.row.check.ok ? 'ok' : 'bad' : ''}`} aria-label={value.row.check?.stale ? 'Проверка устарела' : value.row.check ? value.row.check.ok ? 'Проверен: цел' : 'Проверен: с ошибками' : 'Не проверен'} title={value.row.check?.checkedAt ?? 'Ещё не проверен'} /></span>
        </button>;
      })}</div>
    </div>
    <button className="ar-check-all" disabled={busy || list.building || !list.archives.some(r => r.format === 'bsa')} onClick={onCheckAll}><ShieldCheck size={15} />Проверить все</button>
  </aside>;
}

/** Sparse pages; jumps to the end fetch that page directly, with at most 5,000 entries retained. */
function ArchiveFiles({ archive, folder, focused, selected, sort, onSort, onToggle, onOpen, onFocus }: { archive: ArchiveRow; folder: string; focused: ArchiveEntry | null; selected: Set<string>; sort: string; onSort: (sort: string) => void; onToggle: (entry: ArchiveEntry) => void; onOpen: (path: string) => void; onFocus: (entry: ArchiveEntry) => void }) {
  const viewport = useRef<HTMLDivElement>(null);
  const [pages, setPages] = useState(new Map<number, ArchiveEntry[]>()), [total, setTotal] = useState(0), [error, setError] = useState(''), [retry, setRetry] = useState(0);
  const session = useRef({ active: true, pending: new Set<number>(), done: new Set<number>() });
  const virtual = useVirtualizer({ count: total, getScrollElement: () => viewport.current, estimateSize: () => 66, overscan: 6 });
  const items = virtual.getVirtualItems(), first = items[0]?.index ?? 0, last = items[items.length - 1]?.index ?? 0;
  const load = useCallback(async (offset: number) => {
    const current = session.current;
    if (!current.active || current.pending.has(offset) || current.done.has(offset)) return;
    current.pending.add(offset);
    try {
      const page = await api.listArchive(archive.id, folder, { offset, limit: PAGE, sort: sort === 'name-desc' ? 'name' : sort as 'name' | 'size' | 'state', desc: sort === 'name-desc' || sort === 'size' });
      if (!current.active) return;
      setTotal(page.total); current.done.add(offset); setError('');
      setPages(old => { const next = new Map(old).set(offset, page.entries); if (next.size > 10) { const far = [...next.keys()].sort((a, b) => Math.abs(b - offset) - Math.abs(a - offset))[0]; next.delete(far); current.done.delete(far); } return next; });
    } catch (e) { if (current.active) setError(message(e)); }
    finally { current.pending.delete(offset); }
  }, [archive.id, folder, sort]);
  useEffect(() => { const current = { active: true, pending: new Set<number>(), done: new Set<number>() }; session.current = current; setPages(new Map()); setTotal(0); setError(''); void load(0); return () => { current.active = false; }; }, [load, retry]);
  useEffect(() => { for (let offset = Math.floor(first / PAGE) * PAGE; offset <= Math.floor(last / PAGE) * PAGE; offset += PAGE) void load(offset); }, [first, last, load]);
  // Locate a linked entry in sorted pages without fetching the preceding tens of thousands of rows.
  const located = useRef(false);
  useEffect(() => {
    if (!focused || parent(focused.path).toLowerCase() !== folder.toLowerCase() || !total || located.current || sort !== 'name') return;
    located.current = true; const current = session.current, wanted = focused.path.toLowerCase();
    void (async () => {
      let low = 0, high = Math.ceil(total / PAGE) - 1;
      while (low <= high && current.active) {
        const offset = Math.floor((low + high) / 2) * PAGE;
        const page = pages.get(offset) ?? (await api.listArchive(archive.id, folder, { offset, limit: PAGE, sort: 'name' })).entries;
        if (!current.active) return;
        const index = page.findIndex(e => e.path.toLowerCase() === wanted);
        if (index >= 0) { current.done.add(offset); setPages(old => new Map(old).set(offset, page)); onFocus(page[index]); virtual.scrollToIndex(offset + index, { align: 'center' }); return; }
        if (page[page.length - 1]?.isFolder || (page[page.length - 1]?.name.toLowerCase() ?? '') < focused.name.toLowerCase()) low = offset / PAGE + 1; else high = offset / PAGE - 1;
      }
    })().catch(e => { if (current.active) setError(message(e)); });
  }, [focused, total, archive.id, folder, pages, virtual, sort]);
  return <div className="ar-files">
    <div className="ar-file-count" data-testid="archive-file-count"><span>{num(total)} {plural(total, 'элемент', 'элемента', 'элементов')}</span><select aria-label="Сортировка архива" value={sort} onChange={e => onSort(e.target.value)}><option value="name">Имя: А–Я</option><option value="name-desc">Имя: Я–А</option><option value="size">Размер: сначала большие</option><option value="state">По состоянию</option></select></div>
    <div className="ar-file-head"><span>Имя</span><span>Сжато → распаковано</span><span>Тип</span><span>Состояние</span></div>
    {error && <p role="alert" className="ar-notice">{error} <button onClick={() => setRetry(v => v + 1)}>Повторить</button></p>}
    <div className="ar-file-viewport" ref={viewport} data-testid="archive-files" role="grid" aria-label="Содержимое архива" aria-rowcount={total} aria-multiselectable tabIndex={0} onKeyDown={e => { if (e.target !== e.currentTarget) return; if (e.key === 'End') { e.preventDefault(); virtual.scrollToIndex(total - 1, { align: 'end' }); } if (e.key === 'Home') { e.preventDefault(); virtual.scrollToIndex(0); } }}>
      <div className="ar-virtual-space" style={{ height: virtual.getTotalSize() }}>{items.map(item => {
        const entry = pages.get(Math.floor(item.index / PAGE) * PAGE)?.[item.index % PAGE];
        return <div key={item.key} className={`ar-file-row ${focused?.path === entry?.path ? 'focused' : ''}`} style={{ transform: `translateY(${item.start}px)` }} role="row" aria-rowindex={item.index + 1} aria-selected={entry ? selected.has(entry.path) : false}>
          {entry ? <><input type="checkbox" aria-label={`Выбрать ${entry.name}`} checked={selected.has(entry.path)} onChange={() => onToggle(entry)} /><button className="ar-file-name" title={entry.path} onClick={() => entry.isFolder ? onOpen(entry.path) : onFocus(entry)}>{entry.isFolder ? <Folder size={17} /> : <File size={15} />}<span>{entry.name}</span>{entry.isFolder && <ChevronRight size={14} />}</button><span className="ar-file-size">{size(entry.storedBytes)} → {entry.unpackedBytes === null ? 'при чтении' : size(entry.unpackedBytes)}</span><span className="ar-file-kind">{entry.isFolder ? 'Папка' : kinds[entry.kind ?? 'other']}</span><span className="ar-file-state" title={entry.isFolder ? '' : entryState(entry)}>{entry.isFolder ? `${num(entry.files)} ${plural(entry.files, 'файл', 'файла', 'файлов')}` : entry.state === 'used' ? 'используется' : entry.state === 'unused' ? 'не участвует' : 'перекрыт'}</span></> : <span role="status">Загрузка страницы…</span>}
        </div>;
      })}</div>
      {!total && !error && <p className="ar-empty">В этой папке нет записей.</p>}
    </div>
  </div>;
}

function EntryPreview({ entry, onData }: { entry: ArchiveEntry; onData: (path: string) => void }) {
  const [preview, setPreview] = useState<ArchivePreview | null>(null), [error, setError] = useState(''), [retry, setRetry] = useState(0);
  const loadTexture = useCallback(async (size: number, opts: { view: TextureView }) => { const result = await api.previewArchiveEntry(entry.ref!, size, opts); if (!result.texture) throw new Error(result.note ?? 'Превью текстуры недоступно.'); return result.texture; }, [entry.ref]);
  useEffect(() => { let active = true; setPreview(null); setError(''); void api.previewArchiveEntry(entry.ref!, 1024).then(p => { if (active) setPreview(p); }).catch(e => { if (active) setError(message(e)); }); return () => { active = false; }; }, [entry.ref, retry]);
  const meshes = useMemo(() => preview?.mesh ? [preview.mesh] : undefined, [preview]);
  return <aside className="ar-preview" data-testid="archive-preview"><span className="eyebrow">ЗАПИСЬ АРХИВА</span><h3>{entry.name}</h3><code>{entry.path}</code>
    {error && <p role="alert">{error} <button onClick={() => setRetry(v => v + 1)}>Повторить</button></p>}
    {!preview && !error && <p role="status">Готовим просмотр…</p>}
    {preview?.texture && <TextureViewer file={{ path: entry.path, origins: [] }} a={entry.ref!} b={null} revision={retry} load={loadTexture} />}
    {meshes && <Suspense fallback={<p role="status">Загружаем 3D…</p>}><MeshViewer path={entry.path} a={entry.ref!} b={null} labels={['Из архива']} provided={meshes} /></Suspense>}
    {preview?.text !== null && preview?.text !== undefined && <pre className="ar-text-preview" data-testid="archive-text">{preview.text}</pre>}
    {preview?.note && <p className="ar-notice">{preview.note}</p>}
    <dl className="ar-facts"><dt>В архиве</dt><dd>{size(entry.storedBytes)}</dd><dt>После распаковки</dt><dd>{entry.unpackedBytes === null ? 'Уточняется при чтении' : size(entry.unpackedBytes)}</dd><dt>Сжатие</dt><dd>{entry.packed ? 'Да' : 'Нет'}</dd><dt>В игре</dt><dd>{entryState(entry)}</dd></dl>
    <button className="button small-button" onClick={() => onData(entry.path)}>Открыть в «Данных»</button>
  </aside>;
}

function ExtractionDialog({ archive, selection, onClose, onExtract }: { archive: ArchiveRow; selection: ExtractSelection; onClose: () => void; onExtract: (target: ExtractTarget) => void }) {
  const { run } = useApp();
  const [kind, setKind] = useState<'new-mod' | 'folder'>('new-mod'), [name, setName] = useState(`${archive.name.replace(/\.bsa$/i, '')} (распаковано)`), [path, setPath] = useState('');
  const [plan, setPlan] = useState<ExtractPlan | null>(null), [error, setError] = useState(''), [picking, setPicking] = useState(false);
  const target = useMemo<ExtractTarget>(() => kind === 'new-mod' ? { kind, name } : { kind, path }, [kind, name, path]);
  useEffect(() => { let active = true; setPlan(null); setError(''); const timer = setTimeout(() => { void api.planExtract(archive.id, selection, target).then(result => { if (active) setPlan(result); }).catch(e => { if (active) setError(message(e)); }); }, 180); return () => { active = false; clearTimeout(timer); }; }, [archive.id, selection, target]);
  return <Modal title={`Распаковать ${plan ? num(plan.files) : '…'} файлов${plan ? ` (${size(plan.unpackedBytes)})` : ''}`} subtitle="НОВЫЕ ОТДЕЛЬНЫЕ ФАЙЛЫ" className="ar-dialog" onClose={onClose}>
    <div className="ar-targets" role="group" aria-label="Куда распаковать"><button aria-pressed={kind === 'new-mod'} onClick={() => setKind('new-mod')}><Archive size={22} /><strong>В новый мод (выключен)</strong><span>Над «{archive.origin}». Пока он выключен, в игре ничего не меняется.</span></button><button aria-pressed={kind === 'folder'} onClick={() => setKind('folder')}><FolderOpen size={22} /><strong>В папку вне сборки</strong><span>Для просмотра и правки в других программах.</span></button></div>
    {kind === 'new-mod' ? <label className="ar-field">Имя нового мода<input aria-label="Имя нового мода" value={name} onChange={e => setName(e.target.value)} /></label> : <div className="ar-field"><label htmlFor="extract-folder">Папка вне сборки</label><div className="ar-folder-picker"><input id="extract-folder" aria-label="Папка вне сборки" placeholder="Выберите папку…" value={path} onChange={e => setPath(e.target.value)} /><button className="button small-button" disabled={picking} onClick={() => void run(async () => { setPicking(true); try { const folder = await api.pickExtractFolder(); if (folder) setPath(folder); } finally { setPicking(false); } })}>{picking ? 'Выбираем…' : 'Выбрать папку'}</button></div></div>}
    <p className="ar-loose-note">Если включить его, эти файлы станут свободными: свободный файл важнее любого архива, и кто победит, решает уже место мода в списке.</p>
    {error && <p role="alert" className="ar-blocked">{error}</p>}
    {!plan && !error && <p role="status">Рассчитываем место и проверяем папку…</p>}
    {plan && <><dl className="ar-plan-facts"><dt>Распаковано будет</dt><dd>{num(plan.files)} {plural(plan.files, 'файл', 'файла', 'файлов')} · {size(plan.unpackedBytes)}</dd><dt>Свободно на диске</dt><dd>{size(plan.freeBytes)} · нужен запас 1 ГБ</dd><dt>Уже есть свободными</dt><dd>{num(plan.alreadyLoose)}</dd><dt>Новая папка</dt><dd>{plan.resolvedPath}</dd>{plan.placement && <><dt>Место в списке</dt><dd>{plan.placement}</dd></>}</dl>{plan.warnings.map(w => <p className="ar-notice" key={w}>{w}</p>)}{plan.blocked && <p className="ar-blocked" role="alert">{plan.blocked}</p>}</>}
    <footer><button className="button" onClick={onClose}>Отмена</button><button className="button primary-button" disabled={!plan || !!plan.blocked || !!error || picking} onClick={() => onExtract(target)}>Распаковать</button></footer>
  </Modal>;
}

export function ArchivesScreen({ target, onData, onShowMod }: { target?: ArchiveTarget | null; onData?: (path: string) => void; onShowMod?: (id: number) => void }) {
  const { instance, run, setToast } = useApp();
  const [list, setList] = useState<ArchiveList | null>(null), [error, setError] = useState(''), [attempt, setAttempt] = useState(0);
  const [archiveId, setArchiveId] = useState(''), [folder, setFolder] = useState(''), [focused, setFocused] = useState<ArchiveEntry | null>(null), [selected, setSelected] = useState(new Set<string>());
  const [sort, setSort] = useState('name'), [kind, setKind] = useState(''), [searchScope, setSearchScope] = useState('all');
  const [search, setSearch] = useState(''), [results, setResults] = useState<ArchiveSearchResult | null>(null), [searching, setSearching] = useState(false), [searchError, setSearchError] = useState('');
  const [selection, setSelection] = useState<ExtractSelection | null>(null), [checks, setChecks] = useState<ArchiveCheck[] | null>(null), [result, setResult] = useState<ExtractResult | null>(null);
  const [busy, setBusy] = useState(false), pending = useRef(false), linkRequest = useRef(0), consumedTarget = useRef<number | null>(null);
  const lastGeneration = useRef<number | undefined>(undefined);
  const archive = list?.archives.find(r => r.id === archiveId);
  const navigate = useCallback((r: ArchiveRow) => { setArchiveId(r.id); setFolder(''); setFocused(null); setSelected(new Set()); setSearch(''); setResults(null); setKind(''); setSort('name'); }, []);
  useEffect(() => {
    let active = true; setList(null); setError(''); setArchiveId(''); setFocused(null); setFolder(''); setSelected(new Set()); setSearch(''); setResults(null);
    const accept = (next: ArchiveList) => {
      if (!active) return;
      if (lastGeneration.current !== undefined && lastGeneration.current !== next.generation) { setFocused(null); setFolder(''); setSelected(new Set()); setSearch(''); setResults(null); setKind(''); }
      lastGeneration.current = next.generation;
      setList(next); setError(''); setArchiveId(id => next.archives.some(r => r.id === id) ? id : next.archives[0]?.id ?? '');
    };
    const off = api.onArchives(accept);
    // An explicit read also surfaces genuine snapshot failures, which event subscriptions cannot report.
    void api.listArchives().then(accept).catch(e => { if (active) setError(message(e)); });
    return () => { active = false; off(); };
  }, [instance?.path, instance?.activeProfile, attempt]);
  useEffect(() => {
    if (!target || !list || consumedTarget.current === target.nonce) return;
    const r = list.archives.find(r => r.name.toLowerCase() === target.archiveName.toLowerCase() && r.modId === target.modId);
    if (!r) { setError('Этот архив больше не найден в профиле. Обновите список.'); return; }
    consumedTarget.current = target.nonce; navigate(r); setFolder(parent(target.path));
    const id = ++linkRequest.current;
    void api.searchArchives(target.path, { archiveId: r.id, limit: 1000 }).then(s => { if (id !== linkRequest.current) return; const hit = s.hits.find(h => h.path.toLowerCase() === target.path.toLowerCase()); if (hit) focusHit(hit); else setError('Запись больше не найдена в архиве.'); }).catch(e => { if (id === linkRequest.current) setError(message(e)); });
    return () => { linkRequest.current++; };
  }, [target?.nonce, list?.generation]);
  const searchArchiveId = searchScope === 'selected' || kind ? archiveId : null;
  useEffect(() => {
    let active = true; setResults(null); setSearchError(''); setSearching(!!search.trim() || !!kind);
    if (!search.trim() && !kind) return;
    const timer = setTimeout(() => {
      const patterns = kind ? kindExtensions[kind].map(ext => search.trim().toLowerCase().endsWith(ext) ? `*${search.trim()}` : `*${search.trim()}*${ext}`) : [search.trim()];
      void Promise.all(patterns.map(query => api.searchArchives(query, { archiveId: searchArchiveId, limit: 1000 }))).then(parts => {
        if (!active) return;
        const hits = parts.flatMap(p => p.hits).slice(0, 1000), total = parts.reduce((n, p) => n + p.total, 0);
        setResults({ generation: parts[0].generation, total, capped: total > hits.length, hits }); setSearching(false);
      }).catch(e => { if (active) { setSearchError(message(e)); setSearching(false); } });
    }, 260);
    return () => { active = false; clearTimeout(timer); };
  }, [search, kind, searchArchiveId, list?.generation]);
  const resultGroups = useMemo(() => { const groups = new Map<string, NonNullable<typeof results>['hits']>(); results?.hits.forEach(h => groups.set(h.archiveId, [...(groups.get(h.archiveId) ?? []), h])); return [...groups]; }, [results]);
  function focusHit(hit: NonNullable<typeof results>['hits'][number]) {
    setArchiveId(hit.archiveId); setFolder(parent(hit.path)); setSelected(new Set());
    setFocused({ name: hit.path.split(/[\\/]/).pop()!, path: hit.path, isFolder: false, files: 1, storedBytes: hit.storedBytes, unpackedBytes: null, packed: hit.packed, kind: /\.dds$/i.test(hit.path) ? 'texture' : /\.nif$/i.test(hit.path) ? 'mesh' : 'other', state: list?.archives.find(r => r.id === hit.archiveId)?.state === 'loaded' ? null : 'unused', winner: null, ref: hit.ref });
    // Resolve full entry facts from its page; the preview ref is usable immediately.
    void api.listArchive(hit.archiveId, parent(hit.path), { offset: 0, limit: PAGE, sort: 'name' }).then(p => { const e = p.entries.find(e => e.path.toLowerCase() === hit.path.toLowerCase()); if (e) setFocused(current => current?.ref === hit.ref ? e : current); }).catch(e => setError(message(e)));
  }
  const start = async (action: () => Promise<void>) => { if (pending.current) return; pending.current = true; setBusy(true); try { await run(action); } finally { pending.current = false; setBusy(false); } };
  return <section className="archives-screen">
    <div className="ar-intro"><Archive size={22} /><p>Архивы сборки — что внутри, что загружается и что перекрыто. Распаковка в новый мод или в папку вне сборки.</p>{list && list.generation >= 0 && <strong>{num(list.archives.length)} {plural(list.archives.length, 'архив', 'архива', 'архивов')}<br /><span>{num(list.archives.reduce((n, r) => n + r.files, 0))} {plural(list.archives.reduce((n, r) => n + r.files, 0), 'файл', 'файла', 'файлов')}</span></strong>}</div>
    {error && <p className="ar-blocked" role="alert">{error} <button onClick={() => setAttempt(v => v + 1)}>Повторить</button></p>}
    {list?.generation === -1 ? <div className="ar-empty" data-testid="archives-legacy"><Archive size={38} /><h2>BSA/BA2 пока недоступны</h2><p>{archivesUnavailable}</p><button className="button" onClick={() => setAttempt(v => v + 1)}>Проверить снова</button></div> : !list ? <p role="status">Читаем список архивов…</p> : <div className="ar-layout">
      <ArchiveListPane list={list} selected={archiveId} onSelect={navigate} busy={busy} onCheckAll={() => void start(async () => setChecks(await api.checkArchive('all')))} />
      <main className="ar-workbench">{archive ? <>
        <header className="ar-header"><div className="ar-title"><span className="eyebrow">{archive.origin}</span><h2>{archive.name}</h2><span className={`ar-state ar-${archive.state}`}>{stateLabel(archive)}</span><p>{loadReason(archive)}</p></div><dl className="ar-header-facts"><div><dt>Формат</dt><dd>{archive.format.toUpperCase()} · v{archive.version ?? '?'}</dd></div><div><dt>Сжатие</dt><dd>{archive.compressed ? 'По умолчанию' : 'Нет'}</dd></div><div><dt>Встроенные имена</dt><dd>{archive.embedNames ? 'Есть' : 'Нет'}</dd></div><div><dt>Общие данные</dt><dd>{archive.sharedEntries ? `${num(archive.sharedEntries)} ${plural(archive.sharedEntries, 'запись', 'записи', 'записей')}` : 'Нет'}</dd></div><div><dt>Файлы</dt><dd>{num(archive.files)} · {size(archive.sizeBytes)}</dd></div><div><dt>Целостность</dt><dd>{archive.check?.stale ? 'Проверка устарела' : archive.check ? archive.check.ok ? 'Проверен: цел' : `Ошибок: ${num(archive.check.errors)}` : 'Не проверен'}</dd></div></dl>
        <div className="ar-actions"><button className="button small-button" disabled={busy || archive.format === 'ba2'} onClick={() => void start(async () => { setChecks(await api.checkArchive(archive.id)); })}><ShieldCheck size={15} />Проверить</button><button className="button small-button" disabled={busy || archive.format === 'ba2'} onClick={() => setSelection('all')}>Распаковать всё</button><button className="button small-button" onClick={() => void run(() => api.revealArchive(archive.id))}><FolderOpen size={15} />Показать в Проводнике</button></div></header>
        {archive.version === 104 && <p className="ar-blocked">Архив Skyrim 2011 (версия 104): Skyrim SE может на нём вылететь. Его можно распаковать</p>}
        <div className="ar-search-line"><label className="search-box ar-search"><Search size={17} /><input aria-label="Поиск во всех архивах" placeholder={searchArchiveId ? 'Найти в выбранном архиве · * и ?' : 'Найти файл во всех архивах · * и ?'} value={search} onChange={e => setSearch(e.target.value)} />{search && <button aria-label="Очистить поиск архивов" onClick={() => setSearch('')}><X size={16} /></button>}</label><select aria-label="Область поиска архивов" value={kind ? 'selected' : searchScope} disabled={!!kind} onChange={e => setSearchScope(e.target.value)}><option value="all">Во всех архивах</option><option value="selected">В выбранном</option></select><select aria-label="Тип файлов в архиве" value={kind} disabled={archive.format === 'ba2'} onChange={e => setKind(e.target.value)}><option value="">Все типы</option><option value="texture">Текстуры</option><option value="mesh">Меши</option><option value="script">Скрипты</option><option value="sound">Звуки</option><option value="text">Текст</option></select></div>
        <div className="ar-content"><div className="ar-browser">
          <nav className="ar-breadcrumbs" aria-label="Папка архива"><button onClick={() => { setFolder(''); setSearch(''); setKind(''); }}>Корень</button>{folder.split('\\').filter(Boolean).map((part, i) => <span key={i}><ChevronRight size={13} /><button onClick={() => { setFolder(folder.split('\\').slice(0, i + 1).join('\\')); setSearch(''); }}>{part}</button></span>)}</nav>
          {search.trim() || kind ? <div className="ar-search-results" data-testid="archive-search-results">{searching && <p role="status">Ищем во всех архивах…</p>}{searchError && <p role="alert">{searchError}</p>}{results && <><p>Найдено {num(results.total)}{results.capped && ` · показаны первые ${num(results.hits.length)}, уточните запрос`}</p>{resultGroups.map(([id, hits]) => <section key={id}><h3>{hits[0].archive} <span>· {list.archives.find(r => r.id === id)?.origin} · {num(hits.length)}</span></h3>{hits.map(hit => <button key={hit.ref} aria-pressed={focused?.ref === hit.ref} onClick={() => focusHit(hit)}><File size={14} /><span>{hit.path}</span></button>)}</section>)}{!results.hits.length && <p>Совпадений нет. Попробуйте другой путь или имя.</p>}</>}</div> : archive.format === 'ba2' ? <p className="ar-notice">{loadReason(archive)}</p> : <ArchiveFiles key={`${archive.id}:${folder}:${sort}:${list.generation}`} archive={archive} folder={folder} focused={focused} selected={selected} sort={sort} onSort={setSort} onToggle={entry => setSelected(old => { const next = new Set(old); if (next.has(entry.path)) next.delete(entry.path); else next.add(entry.path); return next; })} onOpen={path => { setFolder(path); setFocused(null); }} onFocus={setFocused} />}
          <div className="ar-selection"><span>Выбрано: {num(selected.size)}</span><button className="button small-button" disabled={!selected.size || busy || archive.format === 'ba2'} onClick={() => setSelection({ paths: [...selected] })}>Распаковать выбранное</button>{!!selected.size && <button aria-label="Снять выделение" onClick={() => setSelected(new Set())}><X size={15} /></button>}</div>
        </div>{focused ? <EntryPreview key={focused.ref} entry={focused} onData={path => onData?.(path)} /> : <aside className="ar-preview ar-preview-empty"><File size={30} /><h3>Загляните внутрь</h3><p>Выберите файл: здесь появятся его содержимое, размеры и роль в игре.</p><p>Архив можно просматривать, даже если он не загружается.</p></aside>}</div>
      </> : <div className="ar-empty">{list.building ? 'Собираем список архивов…' : 'В этом профиле архивов нет.'}</div>}</main>
    </div>}
    {list && list.generation >= 0 && !!list.missingInIni.length && <details className="ar-missing"><summary>В INI указаны отсутствующие архивы · {list.missingInIni.length}</summary>{list.missingInIni.map(name => <p key={name}>В списке архивов INI есть «{name}», но такого файла нет — игра его пропускает</p>)}</details>}
    {selection && archive && <ExtractionDialog archive={archive} selection={selection} onClose={() => setSelection(null)} onExtract={target => { const current = selection; setSelection(null); void start(async () => setResult(await api.extractArchive(archive.id, current, target))); }} />}
    {checks && <Modal title={checks.length ? checks.some(c => !c.summary.ok) ? 'Проверка: найдены ошибки' : 'Архив цел' : 'Проверка остановлена'} subtitle="ЦЕЛОСТНОСТЬ АРХИВА" className="ar-dialog" onClose={() => setChecks(null)}>{checks.map(c => <section key={c.archiveId}><h3>{list?.archives.find(r => r.id === c.archiveId)?.name}</h3><p>{c.summary.ok ? `Архив цел: ${num(c.entries)} ${plural(c.entries, 'файл распакован', 'файла распакованы', 'файлов распакованы')} без ошибок, контрольные суммы сходятся (${num(c.checksums)}).` : `Ошибок: ${num(c.summary.errors)} · проверено ${num(c.entries)} ${plural(c.entries, 'файл', 'файла', 'файлов')}.`}</p>{[...c.problems].sort((a, b) => ({ error: 0, warning: 1, info: 2 }[a.severity] - { error: 0, warning: 1, info: 2 }[b.severity])).map((p, i) => <p className={p.severity === 'error' ? 'ar-blocked' : 'ar-notice'} key={i}>{p.text}</p>)}</section>)}<footer><button className="button" onClick={() => void run(async () => { await navigator.clipboard.writeText(checks.map(c => `${list?.archives.find(r => r.id === c.archiveId)?.name}\n${c.summary.ok ? 'Архив цел' : `Ошибок: ${c.summary.errors}`}\nФайлов: ${c.entries}; контрольных сумм: ${c.checksums}\n${c.problems.map(p => `[${p.severity}] ${p.path ?? ''}: ${p.text}`).join('\n')}`).join('\n\n')); setToast('Отчёт скопирован'); })}>Скопировать отчёт</button><button className="button" onClick={() => setChecks(null)}>Закрыть</button></footer></Modal>}
    {result && <Modal title={result.cancelled ? 'Распаковка остановлена' : 'Распаковка завершена'} subtitle="РЕЗУЛЬТАТ" className="ar-dialog" onClose={() => setResult(null)}><div data-testid="archive-extract-result"><p>{result.cancelled ? result.message : `Распаковано ${num(result.files)} ${plural(result.files, 'файл', 'файла', 'файлов')}, ${size(result.bytes)} за ${(result.ms / 1000).toLocaleString('ru-RU')} с.`}</p>{!result.cancelled && <><p>{result.message}</p><code>{result.path}</code>{result.skipped.length > 0 && <p>Пропущено {num(result.skipped.length)}:</p>}{result.skipped.map(s => <p className="ar-notice" key={s.path}>{s.path} — {s.reason}</p>)}</>}</div><footer>{!!result.path && <button className="button" onClick={() => void run(async () => { const status = await openLocalPath(result.path); if (status === 'demo') setToast('Демо: папка создана только в памяти'); })}>Открыть папку</button>}{result.modId !== null && <button className="button" onClick={() => { onShowMod?.(result.modId!); setResult(null); }}>Показать в списке модов</button>}<button className="button" onClick={() => setResult(null)}>Закрыть</button></footer></Modal>}
  </section>;
}
