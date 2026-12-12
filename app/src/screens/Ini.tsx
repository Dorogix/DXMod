import { memo, useEffect, useMemo, useRef, useState } from 'react';
import { plural } from '../format';
import { useVirtualizer } from '@tanstack/react-virtual';
import { FileCog, Search, Save, RotateCcw, ExternalLink, ChevronDown, FileText } from 'lucide-react';
import { api, apiMode, demoMarks } from '../api';
import type { IniDocument, IniEdit, IniEntry, IniFileGroups, IniFileRow, IniPresetDiff, IniSavePlan } from '../api/contract';
import { iniNumber as num, iniUnavailable, sameIniValue } from '../api/iniCompat';
import { useApp } from '../state/store';
import { IniUndoButton } from '../components/IniUndo';
import { Modal } from '../components/Dialogs';
import { openIniTimeline, type IniTarget } from '../state/iniNavigation';
import { openKeyMap } from '../state/keymapNavigation';
import '../Ini.css';

const idOf = (e: { section: string; key: string }) => `${e.section}\0${e.key}`;
const message = (e: unknown) => e instanceof Error ? e.message : String(e);
const tags = { performance: 'производительность', graphics: 'графика', gameplay: 'игровой процесс', interface: 'интерфейс', audio: 'звук', stability: 'стабильность' };
const entryIssues = (e: IniEntry) => e.issues.filter(issue =>
  !(['custom-wins', 'plugin-overrides'].includes(issue.kind) && e.effective && sameIniValue(e.effective.value, e.value)));
const decidedElsewhere = (e: IniEntry, fileName: string) => e.effective?.chain.some(link => link.wins && link.file !== fileName) ?? false;

function EffectiveValue({ entry: e, fileName }: { entry: IniEntry; fileName: string }) {
  if (!e.effective) return null;
  const same = sameIniValue(e.effective.value, e.value), sameFromElsewhere = same && decidedElsewhere(e, fileName);
  return <p className={`ini-effective${sameFromElsewhere ? ' same-value' : ''}`}>{sameFromElsewhere ? `Действует то же значение · решает ${e.effective.decidedBy}.` : <>Действует: <b>{e.effective.value}</b> · решает {e.effective.decidedBy}.{!same && ` Значение здесь (${e.value}) игра не использует.`}</>}</p>;
}

function FileList({ files, selected, onPick }: { files: IniFileRow[]; selected?: string; onPick: (file: IniFileRow) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: files.length, getScrollElement: () => ref.current, estimateSize: () => 89, overscan: 3 });
  useEffect(() => { virtual.scrollToOffset(0); }, [files, virtual]);
  return <div className="ini-file-list" ref={ref} tabIndex={0} role="list" aria-label="Файлы группы" data-testid="ini-files" data-count={files.length} onKeyDown={e => { if (e.target !== e.currentTarget) return; if (e.key === 'End' || e.key === 'Home') { e.preventDefault(); virtual.scrollToIndex(e.key === 'End' ? files.length - 1 : 0, { align: 'end' }); } }}>
    <div style={{ height: virtual.getTotalSize(), position: 'relative' }}>{virtual.getVirtualItems().map(item => { const file = files[item.index]; return <button role="listitem" className="ini-file" key={file.id} aria-pressed={selected === file.id} style={{ transform: `translateY(${item.start}px)` }} onClick={() => onPick(file)} title={file.path}>
      <strong>{file.name}</strong><span>{file.modName || 'INI профиля'} · {num(file.keys)} {plural(file.keys, 'ключ', 'ключа', 'ключей')}</span><span className="ini-badges">{file.overriddenBy && <i>перекрыт</i>}{file.rewrittenByGame && <i>переписывается игрой</i>}{file.encoding === 'utf-16' && <i>UTF-16</i>}</span>
    </button>; })}</div>
  </div>;
}

const KeyRow = memo(function KeyRow({ entry: e, fileName, value, selected, editable, onSelect, onEdit }: { entry: IniEntry; fileName: string; value: string; selected: boolean; editable: boolean; onSelect: () => void; onEdit: (value: string) => void }) {
  const type = e.hint?.type ?? ({ b: 'bool', i: 'int', u: 'uint', f: 'float', s: 'string' }[e.key[0]] || 'string');
  const disabled = !editable || !!e.protected, range = e.hint?.range;
  const issues = entryIssues(e);
  return <article className={`ini-key ${selected ? 'selected' : ''} ${value !== e.value ? 'edited' : ''}`} data-key={e.key} onClick={onSelect}>
    <div className="ini-key-top"><button className="ini-key-name" aria-pressed={selected} onClick={onSelect}>{e.key}</button>
      {type === 'bool' ? <button className="ini-switch" role="switch" aria-checked={value === '1'} aria-label={e.key} disabled={disabled} onClick={() => onEdit(value === '1' ? '0' : '1')}><i />{value === '1' ? 'Вкл' : 'Выкл'}</button> : <input aria-label={e.key} type={type === 'string' ? 'text' : 'number'} value={value} min={range?.min ?? (type === 'uint' ? 0 : undefined)} max={range?.max} step={type === 'float' ? 'any' : 1} disabled={disabled} onFocus={onSelect} onChange={event => onEdit(event.target.value)} />}
    </div>
    <p className="ini-default">{e.default ? `стандарт: ${e.default.value} · ${e.default.source}` : 'стандарт неизвестен'}{range && ` · диапазон ${num(range.min)}–${num(range.max)}`}</p>
    {e.keyBindingId && <button className="ini-keymap-link" onClick={event => { event.stopPropagation(); openKeyMap(e.keyBindingId!); }}>Открыть на карте клавиш</button>}
    <EffectiveValue entry={e} fileName={fileName} />
    {!!issues.length && <div className="ini-issues">{issues.map((issue, i) => <span key={i} title={issue.text}>{issue.kind === 'duplicate' ? `${e.occurrences} места · раздел повторяется` : issue.kind === 'custom-wins' ? 'перекрыто SkyrimCustom.ini' : issue.kind === 'plugin-overrides' ? 'перекрыто INI плагина' : issue.kind === 'prefs-wins' ? 'по описанию STEP, не проверено' : issue.text}</span>)}</div>}
  </article>;
});

type Item = { section: string; entry?: IniEntry; duplicate?: boolean };
function KeyList({ doc, entries, collapsed, toggle, selected, drafts, onSelect, onEdit }: { doc: IniDocument; entries: IniEntry[]; collapsed: Set<string>; toggle: (section: string) => void; selected: string; drafts: Record<string, string>; onSelect: (id: string) => void; onEdit: (e: IniEntry, value: string) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const items = useMemo(() => doc.sections.flatMap(section => { const keys = entries.filter(e => e.section === section.name); return keys.length ? [{ section: section.name, duplicate: section.duplicate }, ...(!collapsed.has(section.name) ? keys.map(entry => ({ section: section.name, entry })) : [])] as Item[] : []; }), [doc.sections, entries, collapsed]);
  const virtual = useVirtualizer({ count: items.length, getScrollElement: () => ref.current, estimateSize: i => items[i].entry ? 150 : 44, overscan: 3 });
  useEffect(() => { const index = items.findIndex(item => item.entry && idOf(item.entry) === selected); if (index >= 0) virtual.scrollToIndex(index, { align: 'auto' }); }, [selected, items, virtual]);
  return <div className="ini-key-list" data-testid="ini-keys" data-count={entries.length} ref={ref} tabIndex={0} aria-label="Разделы и ключи INI" onKeyDown={e => { if (e.target !== e.currentTarget) return; if (e.key === 'End' || e.key === 'Home') { e.preventDefault(); virtual.scrollToIndex(e.key === 'End' ? items.length - 1 : 0, { align: 'end' }); } }}>
    <div style={{ height: virtual.getTotalSize(), position: 'relative' }}>{virtual.getVirtualItems().map(item => { const row = items[item.index]; return <div key={row.entry ? idOf(row.entry) : row.section} data-index={item.index} ref={virtual.measureElement} style={{ position: 'absolute', top: 0, left: 0, width: '100%', transform: `translateY(${item.start}px)` }}>
      {row.entry ? <KeyRow entry={row.entry} fileName={doc.file.name} value={drafts[idOf(row.entry)] ?? row.entry.value} selected={selected === idOf(row.entry)} editable={doc.file.editable} onSelect={() => onSelect(idOf(row.entry!))} onEdit={value => onEdit(row.entry!, value)} /> : <button className="ini-section" aria-expanded={!collapsed.has(row.section)} onClick={() => toggle(row.section)}><ChevronDown size={15} />[{row.section}] {row.duplicate && <span>раздел повторяется</span>}</button>}
    </div>; })}</div>{!entries.length && <p className="ini-empty">Подходящих ключей нет.</p>}
  </div>;
}

export function IniScreen({ target }: { target?: IniTarget | null }) {
  const { instance, setToast, preflightReport } = useApp();
  const [groups, setGroups] = useState<IniFileGroups | null>(null), [doc, setDoc] = useState<IniDocument | null>(null);
  const [groupKind, setGroupKind] = useState('profile'), [fileQuery, setFileQuery] = useState(''), [query, setQuery] = useState('');
  const [hits, setHits] = useState<Awaited<ReturnType<typeof api.searchIni>>>([]), [searching, setSearching] = useState(false);
  const [drafts, setDrafts] = useState<Record<string, Record<string, string>>>({}), [selected, setSelected] = useState('');
  const [filters, setFilters] = useState<string[]>([]), [collapsed, setCollapsed] = useState(new Set<string>());
  const [error, setError] = useState(''), [loading, setLoading] = useState(true), [busy, setBusy] = useState(false);
  const [plan, setPlan] = useState<IniSavePlan | null>(null), [pending, setPending] = useState<IniEdit[]>([]), [conflictDoc, setConflictDoc] = useState<IniDocument | null>(null);
  const [preset, setPreset] = useState<IniPresetDiff | null>(null), [presetName, setPresetName] = useState<IniPresetDiff['preset']>('ultra');
  const [full, setFull] = useState(false), [lastEvent, setLastEvent] = useState(''), [notice, setNotice] = useState('');
  const [lastBefore, setLastBefore] = useState<IniDocument | undefined>();
  const [discardTarget, setDiscardTarget] = useState<IniFileRow | null>(null);
  const version = useRef(0), searchVersion = useRef(0), alive = useRef(true), lock = useRef(false);
  const current = doc ? drafts[doc.file.id] ?? {} : {}, count = Object.values(drafts).reduce((n, d) => n + Object.keys(d).length, 0);
  const selectedEntry = doc?.entries.find(e => idOf(e) === selected);
  const edits: IniEdit[] = doc ? doc.entries.filter(e => current[idOf(e)] !== undefined).map(e => ({ op: 'set', section: e.section, key: e.key, value: current[idOf(e)] })) : [];
  const pick = async (file: IniFileRow, key?: { section: string; key: string }) => {
    const request = ++version.current; setLoading(true); setError('');
    try { const value = await api.getIniFile(file.id); if (alive.current && request === version.current) { setDoc(value); const match = key && value.entries.find(e => e.key === key.key && (!key.section || e.section === key.section)); setSelected(match ? idOf(match) : value.entries[0] ? idOf(value.entries[0]) : ''); setCollapsed(new Set()); setGroupKind(['game', 'prefs', 'custom'].includes(file.kind) ? 'profile' : file.kind); } }
    catch (e) { if (alive.current && request === version.current) setError(message(e)); }
    finally { if (alive.current && request === version.current) setLoading(false); }
  };
  useEffect(() => {
    alive.current = true; let active = true;
    setLoading(true); setDoc(null); setGroups(null); setDrafts({}); setLastEvent(''); setNotice(''); setError('');
    void api.listIniFiles().then(value => { if (!active) return; setGroups(value); const first = value.groups[0]?.files[0]; if (first) void pick(first); else setLoading(false); }).catch(e => { if (active) { setError(message(e)); setLoading(false); } });
    return () => { active = false; alive.current = false; version.current++; };
  }, [instance?.path, instance?.activeProfile]);
  useEffect(() => { if (!groups || !target) return; let active = true; void (async () => {
    let file = groups.groups.flatMap(g => g.files).find(f => target.file && [f.id, f.name.toLowerCase(), f.path.toLowerCase()].includes(target.file.toLowerCase()));
    if (!file && (target.key || target.query)) { const result = await api.searchIni(target.key || target.query || '', { limit: 100 }); const hit = result.find(h => !target.section || h.section === target.section) || result[0]; if (hit) { file = groups.groups.flatMap(g => g.files).find(f => f.id === hit.fileId); if (file && active) { await pick(file, hit); return; } } }
    if (file && active) await pick(file, target.key ? { key: target.key, section: target.section || '' } : undefined);
  })().catch(e => { if (active) setError(message(e)); }); return () => { active = false; }; }, [target, groups]);
  useEffect(() => { const request = ++searchVersion.current; if (!query.trim()) { setHits([]); setSearching(false); return; } setSearching(true); const timer = setTimeout(() => void api.searchIni(query, { kinds: ['game', 'prefs', 'custom'], limit: 100 }).then(result => { if (request === searchVersion.current) setHits(result); }).catch(e => { if (request === searchVersion.current) setError(message(e)); }).finally(() => { if (request === searchVersion.current) setSearching(false); }), 180); return () => { clearTimeout(timer); searchVersion.current++; }; }, [query]);
  const perform = async (action: () => Promise<void>) => { if (lock.current) return; lock.current = true; setBusy(true); setError(''); try { await action(); } catch (e) { if (alive.current) setError(message(e)); } finally { lock.current = false; if (alive.current) setBusy(false); } };
  const edit = (e: IniEntry, value: string) => { if (!doc || !doc.file.editable || e.protected) return; setDrafts(all => { const values = { ...(all[doc.file.id] ?? {}) }; if (value === e.value) delete values[idOf(e)]; else values[idOf(e)] = value; return { ...all, [doc.file.id]: values }; }); };
  const prepare = () => perform(async () => { if (!doc) return; const p = await api.planIniEdits(doc.file.id, doc.sha256, edits); setPending(edits); setPlan(p); setConflictDoc(p.changedOnDisk ? await api.getIniFile(doc.file.id) : null); });
  const save = () => perform(async () => {
    if (!doc || !plan) return;
    try {
      setLastBefore(doc); const saved = await api.saveIniEdits(doc.file.id, doc.sha256, pending); setDoc(saved); setDrafts(all => ({ ...all, [saved.file.id]: {} })); setPlan(null); setNotice('Сохранено. «Машина времени» записала правку — её можно отменить.');
      try { const events = await api.listTimeline({ limit: 30, before: null }); const found = events.find(e => e.kind === 'ini' && (e.fileEdits?.some(f => f.path === saved.file.path) || e.title.includes(saved.file.name))); setLastEvent(found?.id ?? ''); } catch { setLastEvent(''); }
    } catch (e) { if (!message(e).startsWith('INI_CHANGED: ')) throw e; const p = await api.planIniEdits(doc.file.id, doc.sha256, pending); setPlan(p); setConflictDoc(await api.getIniFile(doc.file.id)); }
  });
  const allFiles = useMemo(() => groups?.groups.flatMap(g => g.files) ?? [], [groups]);
  const group = groups?.groups.find(g => g.kind === groupKind);
  const files = useMemo(() => group?.files.filter(f => `${f.name} ${f.modName ?? ''} ${f.relPath}`.toLowerCase().includes(fileQuery.toLowerCase())) ?? [], [group, fileQuery]);
  const visible = useMemo(() => doc?.entries.filter(e => filters.every(f => f === 'Отличается от стандартного' ? e.default && !sameIniValue(e.value, e.default.value) : f === 'Перекрыто' ? decidedElsewhere(e, doc.file.name) && e.effective && !sameIniValue(e.effective.value, e.value) : f === 'С замечаниями' ? entryIssues(e).length > 0 : !!e.hint)) ?? [], [doc, filters]);
  if (groups?.generation === -1) return <section className="ini-screen ini-empty" data-testid="ini-legacy"><FileCog size={32} /><h2>INI</h2><p>{iniUnavailable}</p></section>;
  return <section className="ini-screen" aria-label="Редактор INI">
    <header className="ini-intro"><FileCog size={24} /><div><h2>INI {demoMarks && <span className="ini-version">v1 · демо</span>}</h2><p>Настройки сборки — значение, которое действует, и файл, который его задаёт.</p></div><span>{num(allFiles.length)} {plural(allFiles.length, 'файл', 'файла', 'файлов')}</span></header>
    {error && <div className="ini-error" role="alert">{error}<button aria-label="Скрыть ошибку INI" onClick={() => setError('')}>×</button></div>}
    {notice && <div className="ini-toast" role="status"><span>{notice}</span>{lastEvent && <><IniUndoButton eventId={lastEvent} file={lastBefore?.file.path} before={lastBefore} disabled={busy} label="Отменить" onError={setError} onRestored={restored => { setDoc(restored); setGroupKind(['game', 'prefs', 'custom'].includes(restored.file.kind) ? 'profile' : restored.file.kind); setSelected(restored.entries[0] ? idOf(restored.entries[0]) : ''); setNotice(`Вернул ${restored.file.name} к версии до правки.`); setLastEvent(''); }} /><button onClick={() => openIniTimeline(lastEvent)}>Открыть в «Машине времени»</button></>}<button aria-label="Скрыть уведомление INI" onClick={() => setNotice('')}>×</button></div>}
    <div className="ini-layout"><aside className="ini-sidebar"><nav aria-label="Группы INI">{groups?.groups.map(g => <button key={g.kind} aria-pressed={groupKind === g.kind} onClick={() => { setGroupKind(g.kind); setFileQuery(''); }}><span>{g.title}</span><b>{num(g.files.length)}</b></button>)}</nav>
      <label className="ini-search"><Search size={15} /><input aria-label={groupKind === 'skse' ? 'Поиск в настройках SKSE-плагинов' : 'Поиск файлов INI'} placeholder="Найти файл в группе…" value={fileQuery} onChange={e => setFileQuery(e.target.value)} /></label>
      <FileList files={files} selected={doc?.file.id} onPick={file => { if (!busy) void pick(file); }} />
    </aside><main className="ini-centre">
      <div className="ini-tools"><label className="ini-search"><Search size={15} /><input aria-label="Поиск по ключам всех INI профиля" placeholder="Поиск по ключам всех INI профиля…" value={query} onChange={e => setQuery(e.target.value)} /></label><button className="button" disabled={busy} onClick={() => perform(async () => setPreset(await api.compareIniPreset(presetName)))}>Сравнить с пресетом игры</button></div>
      {query.trim() && <div className="ini-hits" data-testid="ini-search-results">{searching ? <p role="status">Ищем ключи…</p> : <><p>Найдено: {num(hits.length)}{hits.length === 100 && ' · показаны первые 100'}</p>{hits.map(hit => <button key={`${hit.fileId}:${idOf(hit)}`} onClick={() => { const file = allFiles.find(f => f.id === hit.fileId); if (file) { void pick(file, hit); setQuery(''); } }}>{allFiles.find(f => f.id === hit.fileId)?.name} · [{hit.section}] {hit.key} = {hit.value}</button>)}</>}</div>}
      {!groups?.localSettings && groups && <p className="ini-notice">INI в «Документах» — общие для всех профилей без своих INI</p>}
      {doc && <><header className="ini-document"><div><h3>{doc.file.name}</h3><p>{doc.file.modName || `Профиль «${groups?.profile}»`} · {doc.file.encoding.toUpperCase()} · {doc.file.lineEnd.toUpperCase()} · {num(doc.entries.length)} {plural(doc.entries.length, 'ключ', 'ключа', 'ключей')}</p></div><button title={doc.file.path} aria-label="Открыть в Проводнике" onClick={() => perform(async () => { await api.openIniExternally(doc.file.id); if (apiMode === 'mock') setToast(`Демо: ${doc.file.name} выбран в Проводнике.`); })}><ExternalLink size={17} /></button></header>
        {!doc.file.editable && <p className="ini-notice" data-testid="ini-readonly">{doc.file.readOnlyReason}{doc.file.overriddenBy && allFiles.some(f => f.relPath === doc.file.relPath && f.modName === doc.file.overriddenBy) && <button className="ini-winner-link" onClick={() => { const winner = allFiles.find(f => f.relPath === doc.file.relPath && f.modName === doc.file.overriddenBy); if (winner) void pick(winner); }}>Открыть действующую копию</button>}</p>}{doc.file.rewrittenByGame && <p className="ini-notice">Мод переписывает этот файл при запуске игры. Правьте его, когда игра закрыта.</p>}
        {!!preflightReport?.issues.filter(i => i.category === 'ini').length && <details className="ini-preflight"><summary>Замечания проверки сборки · INI</summary>{preflightReport.issues.filter(i => i.category === 'ini').map(i => <p key={i.id}>{i.title}</p>)}</details>}
        <div className="ini-filters" role="group" aria-label="Фильтры ключей">{['Отличается от стандартного', 'Перекрыто', 'С замечаниями', 'С подсказкой'].map(f => <button key={f} aria-pressed={filters.includes(f)} onClick={() => setFilters(v => v.includes(f) ? v.filter(x => x !== f) : [...v, f])}>{f}</button>)}</div>
        <div className="ini-list-status">{loading ? 'Читаем файл…' : `Показано ключей: ${num(visible.length)}`}<button onClick={() => setFull(true)}><FileText size={13} />Показать файл целиком</button></div>
        {!loading && <KeyList key={doc.file.id} doc={doc} entries={visible} selected={selected} drafts={current} collapsed={collapsed} toggle={s => setCollapsed(old => { const value = new Set(old); if (value.has(s)) value.delete(s); else value.add(s); return value; })} onSelect={setSelected} onEdit={edit} />}
      </>}{!doc && <p className="ini-empty" role="status">{loading ? 'Читаем INI…' : 'Выберите файл.'}</p>}
    </main><aside className="ini-hint" aria-label="Подсказка ключа">{selectedEntry ? <><span className="ini-eyebrow">О ВЫБРАННОМ КЛЮЧЕ</span><h3>{selectedEntry.hint?.title || selectedEntry.key}</h3><code>[{selectedEntry.section}] {selectedEntry.key}</code>
      {selectedEntry.hint ? <><p>{selectedEntry.hint.text}</p><div className="ini-tags">{selectedEntry.hint.tags.map(tag => <span key={tag}>{tags[tag]}</span>)}</div>{selectedEntry.hint.caution && <p className="ini-notice">{selectedEntry.hint.caution}</p>}<h4>Источники</h4>{selectedEntry.hint.sources.map(source => /^https?:\/\//i.test(source.url) ? <a key={source.url} href={source.url} target="_blank" rel="noreferrer">{source.title} ↗</a> : <span key={source.url}>{source.title}</span>)}<p className="ini-checked">проверено {new Date(selectedEntry.hint.checkedOn).toLocaleDateString('ru-RU')}</p></> : selectedEntry.authorComment ? <><h4>Комментарий автора мода:</h4><p className="ini-author">{selectedEntry.authorComment}</p></> : <p>Описания нет: DXMod показывает только проверенные подсказки.</p>}
      {selectedEntry.protected && <p className="ini-notice">{selectedEntry.protected}</p>}{entryIssues(selectedEntry).map((issue, i) => <p className="ini-notice" key={i}>{issue.text}</p>)}
      {selectedEntry.effective && <><h4>Кто задаёт значение</h4><EffectiveValue entry={selectedEntry} fileName={doc!.file.name} /><ol className="ini-chain">{selectedEntry.effective.chain.map((link, i) => <li key={`${link.file}:${i}`} className={link.wins ? 'wins' : ''}><b>{link.file} <span>{link.value}</span></b><p>{link.source}</p>{link.wins && <span>действует</span>}{link.uncertain && <p>по описанию STEP, не проверено</p>}</li>)}</ol></>}
      {selectedEntry.default && <p className="ini-default">Стандартное значение игры: {selectedEntry.default.value} ({selectedEntry.default.source})</p>}<button className="button" disabled={!doc?.file.editable || !!selectedEntry.protected || !selectedEntry.default || busy} onClick={() => edit(selectedEntry, selectedEntry.default!.value)}><RotateCcw size={14} />Сбросить к стандартному</button>
    </> : <p>Выберите ключ, чтобы увидеть описание и цепочку значений.</p>}</aside></div>
    <footer className="ini-bottom"><span>Изменено ключей: <b>{num(count)}</b>{count !== edits.length && ` · в этом файле ${num(edits.length)}`}</span><button className="button" disabled={!count || busy} onClick={() => setDiscardTarget(doc?.file ?? null)}>Отменить правки</button><button className="button primary" disabled={!edits.length || busy || loading} onClick={prepare}><Save size={15} />Сохранить ({num(edits.length)})</button></footer>
    {discardTarget && <Modal title="Отменить правки?" onClose={() => setDiscardTarget(null)} className="ini-dialog"><p>Будут отменены все несохранённые правки: {num(count)}. Файлы на диске не изменятся.</p><footer><button className="button" onClick={() => setDiscardTarget(null)}>Продолжить редактирование</button><button className="button primary" onClick={() => { setDrafts({}); setDiscardTarget(null); }}>Отменить правки</button></footer></Modal>}
    {plan && <Modal title={plan.changedOnDisk ? 'Файл изменился на диске' : 'План сохранения INI'} onClose={() => { if (!busy) setPlan(null); }} className="ini-dialog" wide>
      {plan.changedOnDisk ? <><p>Файл изменился после того, как вы его открыли (MO2, игра или другой редактор). Ваши правки ({num(pending.length)}) DXMod наложил на новую версию — проверьте отмеченные ключи и сохраните ещё раз.</p><table><thead><tr><th>Ключ</th><th>На диске (theirs)</th><th>Ваше (yours)</th></tr></thead><tbody>{plan.rebased.map(row => <tr key={idOf(row)}><td>[{row.section}] {row.key}</td><td>{row.theirs}</td><td>{row.yours}</td></tr>)}</tbody></table></> : <><p>{doc?.file.name} · {plan.undo}</p><table><thead><tr><th>Ключ</th><th>Было</th><th>Будет</th></tr></thead><tbody>{plan.changes.map(row => <tr key={idOf(row)}><td>[{row.section}] {row.key}</td><td>{row.from ?? '—'}</td><td>{row.to}</td></tr>)}</tbody></table>{plan.noEffect.map(text => <p className="ini-notice" key={text}>{text}</p>)}</>}
      {plan.warnings.map(text => <p className="ini-notice" key={text}>{text}</p>)}{plan.blocked && <p className="ini-error" role="alert">{plan.blocked}</p>}{error && <p className="ini-error" role="alert">{error}</p>}
      <footer><button className="button" disabled={busy} onClick={() => setPlan(null)}>Назад к правкам</button>{plan.changedOnDisk ? <button className="button primary" disabled={busy || !conflictDoc || !!plan.blocked} onClick={() => { if (conflictDoc) { setDoc(conflictDoc); setPlan(null); setNotice('Новая версия загружена. Ваши правки сохранены в редакторе — проверьте и сохраните ещё раз.'); } }}>Проверить наложенные правки</button> : <button className="button primary" disabled={busy || !!plan.blocked} onClick={save}>{busy ? 'Сохраняем…' : 'Сохранить'}</button>}</footer>
    </Modal>}
    {full && doc && <Modal title={doc.file.name} subtitle="ТОЛЬКО ЧТЕНИЕ" onClose={() => setFull(false)} wide className="ini-dialog"><div className="ini-full" data-testid="ini-full">{doc.text === null ? <p>Текст файла недоступен: превышен предел просмотра.</p> : doc.text.split(/\r?\n/).map((line, i) => <div key={i}><span>{num(i + 1)}</span><code>{line || ' '}</code></div>)}</div></Modal>}
    {preset && <Modal title="Сравнить с пресетом игры" onClose={() => setPreset(null)} wide className="ini-dialog"><label>Пресет игры <select aria-label="Пресет игры" value={presetName} disabled={busy} onChange={e => { const name = e.target.value as IniPresetDiff['preset']; setPresetName(name); void perform(async () => setPreset(await api.compareIniPreset(name))); }}>{(['low', 'medium', 'high', 'ultra'] as const).map(p => <option key={p} value={p}>{p[0].toUpperCase() + p.slice(1)}</option>)}</select></label><p>Сравнение со значениями из файлов игры. {preset.preset} · только чтение.</p><table><thead><tr><th>Ключ</th><th>Сейчас / действует</th><th>Пресет</th></tr></thead><tbody>{preset.rows.map(row => <tr key={idOf(row)}><td>[{row.section}] {row.key}</td><td>{row.current ?? '—'} / {row.effective ?? '—'}</td><td>{row.preset}</td></tr>)}</tbody></table></Modal>}
  </section>;
}
