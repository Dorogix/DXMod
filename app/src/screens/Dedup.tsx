import { useEffect, useRef, useState } from 'react';
import { plural } from '../format';
import { useVirtualizer } from '@tanstack/react-virtual';
import { AlertTriangle, ArrowUpRight, Boxes, Check, Link2, Search, ShieldCheck, Unlink, X } from 'lucide-react';
import { api, demoMarks } from '../api';
import type { DedupChange, DedupGroup, DedupKind, DedupPlan, DedupPlanOptions, DedupResult } from '../api/contract';
import { dedupGB as gb, dedupNumber as num, dedupKinds, dedupReasons, dedupWarning, oldDedupCore } from '../api/dedupCompat';
import { isMissingCommand } from '../api/preflightCompat';
import { Modal } from '../components/Dialogs';
import { useApp } from '../state/store';
import '../Dedup.css';

const states = { candidate: 'Можно связать', linked: 'Связаны', partial: 'Частично', changed: 'Изменены на месте', split: 'Разделены' };
const stamp = (s: string) => new Date(s).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' });
const message = (e: unknown) => isMissingCommand(e) ? 'Старое ядро: это действие ещё недоступно. Обновите ядро DXMod.' : e instanceof Error ? e.message : String(e);
type Confirm = { [K in 'apply' | 'split']: { op: K; target: string[] | 'all'; bytes: number; files: number; groups: number; opts: DedupPlanOptions; modCount: number } }['apply' | 'split'] |
  { op: 'protect' } | { op: 'change'; change: DedupChange; action: 'restore-from-archive' | 'keep-new' | 'split' };

function ModSavings({ rows, selected, onSelect }: { rows: DedupPlan['byMod']; selected: number | null; onSelect: (id: number | null) => void }) {
  const viewport = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => viewport.current, estimateSize: () => 54, overscan: 3 });
  return <><div className="ds-section-title"><h3>По модам</h3><span>первые {num(rows.length)}</span></div>
    <p className="ds-muted">Экономия поделена поровну между копиями.</p>
    <div className="ds-mods" ref={viewport} data-testid="dedup-mods" role="list" aria-label="Экономия по модам">
      <div style={{ height: virtual.getTotalSize(), position: 'relative' }}>{virtual.getVirtualItems().map(v => {
        const row = rows[v.index]; return <button role="listitem" key={`${row.modId}:${v.index}`} className="ds-mod" aria-pressed={selected !== null && selected === row.modId} style={{ transform: `translateY(${v.start}px)`, height: v.size }} disabled={row.modId === null} onClick={() => onSelect(selected === row.modId ? null : row.modId)} title={row.mod}><span>{row.mod}<small>{num(row.files)} {plural(row.files, 'файл', 'файла', 'файлов')}</small></span><b>{gb(row.savingBytes)}</b></button>;
      })}</div>
    </div></>;
}

function Group({ group, disabled, onApply, onSplit, onData }: { group: DedupGroup; disabled: boolean; onApply: (g: DedupGroup) => void; onSplit: (g: DedupGroup) => void; onData: (g: DedupGroup) => void }) {
  const [full, setFull] = useState<DedupGroup | null>(null), [error, setError] = useState(''), [loading, setLoading] = useState(false);
  const active = useRef(true);
  const requestVersion = useRef(0);
  useEffect(() => { active.current = true; requestVersion.current++; setFull(null); setLoading(false); return () => { active.current = false; requestVersion.current++; }; }, [group]);
  const load = () => {
    if (loading || full) return;
    setLoading(true); setError(''); const version = ++requestVersion.current;
    void api.getDedupGroup(group.id).then(g => { if (active.current && version === requestVersion.current) setFull(g); }).catch(e => { if (active.current && version === requestVersion.current) setError(message(e)); }).finally(() => { if (active.current && version === requestVersion.current) setLoading(false); });
  };
  const g = full ?? group;
  return <article className="ds-group" data-group={g.id}>
    <details onToggle={e => { if (e.currentTarget.open) load(); }}>
      <summary><Link2 size={17} /><span><strong>{gb(g.sizeBytes)} × {num(g.copies)} копий</strong><small>{dedupKinds[g.kind]} · {g.samePath ? 'Одинаковый путь' : 'Разные пути'}{g.insideOneMod ? ' · внутри одного мода' : ''}</small></span><span className={`ds-state ds-${g.state}`}>{states[g.state]}</span><b>{gb(g.savingBytes)}</b></summary>
      <div className="ds-group-body">
        {loading && <p role="status">Читаем всех участников…</p>}{error && <p role="alert">{error} <button className="button" onClick={load}>Повторить</button></p>}
        <ul className="ds-members">{g.members.map((m, i) => <li key={i} className={m.enabled ? '' : 'ds-disabled-mod'}><div><strong>{m.mod}</strong><span>{m.wins && <em>побеждает</em>}{m.keeper && <em>хранитель</em>}{!m.enabled && <em>отключён</em>}{m.linked && <em>связан</em>}</span></div><code>{m.path}</code></li>)}</ul>
        {g.members.length < g.membersTotal && <p className="ds-muted">Показано {num(g.members.length)} из {num(g.membersTotal)} участников. {error && <button onClick={load}>Загрузить всех</button>}</p>}
        {g.note && <p className="ds-risk"><AlertTriangle size={15} />{g.note}</p>}
        {g.skipped.map((s, i) => <p className="ds-risk" key={i}>{s.mod} · {s.path}: {dedupReasons[s.reason]}</p>)}
      </div>
    </details>
    <div className="ds-group-actions"><code title={g.members[0]?.path}>{g.members[0]?.path}</code><button className="button small-button" disabled={disabled || g.savingBytes <= 0 || g.state === 'changed'} onClick={() => onApply(g)}>Связать</button><button className="button small-button" disabled={disabled || !g.members.some(m => m.linked)} onClick={() => onSplit(g)}>Разделить</button><button className="ds-data" onClick={() => onData(g)}>Показать в «Данных»<ArrowUpRight size={13} /></button></div>
  </article>;
}

export function DedupScreen({ onData }: { onData: (request: { path?: string; modId?: number }) => void }) {
  const { dedup: s, dedupError, refreshDedup, game, toolRunning, refreshMods, instance } = useApp();
  const [plan, setPlan] = useState<DedupPlan | null>(null), [error, setError] = useState(''), [planError, setPlanError] = useState('');
  const [opts, setOpts] = useState<DedupPlanOptions>({ minSizeBytes: 65536, includeDisabledMods: true });
  const [modRows, setModRows] = useState<DedupPlan['byMod']>([]);
  const [pathFilter, setPathFilter] = useState('all'), [stateFilter, setStateFilter] = useState('all');
  const [changes, setChanges] = useState<DedupChange[]>([]), [changesError, setChangesError] = useState('');
  const [changesLoading, setChangesLoading] = useState(true);
  const [confirm, setConfirm] = useState<Confirm | null>(null), [result, setResult] = useState<DedupResult | null>(null), [busy, setBusy] = useState(false);
  const [retry, setRetry] = useState(0), [changesRetry, setChangesRetry] = useState(0);
  const operation = useRef(false), alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  const legacy = oldDedupCore(s);
  const scanActive = s?.scan?.state === 'scanning' || s?.scan?.state === 'paused';
  const blocked = !s || legacy || busy || s.state !== 'idle' || s.journalPending || game.state === 'running' || game.state === 'preparing' || toolRunning;
  const canReadPlan = !!s?.lastScanAt && !legacy;
  useEffect(() => {
    let active = true; setPlan(null); setPlanError('');
    if (!canReadPlan) return;
    void api.getDedupPlan(opts).then(p => { if (active) { setPlan(p); if (!opts.mods?.length) setModRows(p.byMod); } }).catch(e => { if (active) setPlanError(message(e)); });
    return () => { active = false; };
  }, [canReadPlan, opts, s?.lastScanAt, s?.savedBytes, s?.changes, retry]);
  useEffect(() => {
    let active = true; setChangesError(''); setChangesLoading(true);
    if (!s || legacy) { setChanges([]); return; }
    void api.getDedupChanges().then(rows => { if (active) setChanges(rows); }).catch(e => { if (active) setChangesError(message(e)); }).finally(() => { if (active) setChangesLoading(false); });
    return () => { active = false; };
  }, [s?.changes, s?.lastCheckAt, legacy, changesRetry]);
  const act = async (fn: () => Promise<void | DedupResult>) => {
    if (operation.current) return;
    operation.current = true; setBusy(true); setError(''); setResult(null);
    try { const r = await fn(); if (alive.current && r) setResult(r); }
    catch (e) { if (alive.current) setError(message(e)); }
    finally {
      operation.current = false;
      if (alive.current) { setBusy(false); setConfirm(null); setRetry(v => v + 1); setChangesRetry(v => v + 1); }
      await refreshDedup(); await refreshMods();
    }
  };
  const request = async (op: 'apply' | 'split', g?: DedupGroup) => {
    if (!plan || blocked) return;
    try {
      // A plan can contain only 50 members, and a partial group may have independent
      // copies. Read the full group before quoting the split cost to the owner.
      if (g) g = await api.getDedupGroup(g.id);
      if (!alive.current) return;
      const bytes = op === 'apply' ? g?.savingBytes ?? plan.savingBytes : g ? Math.max(0, g.members.filter(m => m.linked).length - 1) * g.sizeBytes : s!.savedBytes;
      setConfirm({ op, target: g ? [g.id] : 'all', bytes, files: g?.membersTotal ?? (op === 'apply' ? plan.files : s!.linkedFiles), groups: g ? 1 : op === 'apply' ? plan.groups : s!.linkedGroups, opts: structuredClone(plan.options), modCount: g ? new Set(g.members.map(m => m.mod)).size : plan.byMod.length }); setError('');
    } catch (e) { if (alive.current) setError(message(e)); }
  };
  const execute = () => {
    if (!confirm || blocked) return;
    void act(async () => {
      if (confirm.op === 'protect') { await api.setDedupSettings({ protect: false }); return; }
      if (confirm.op === 'change') return api.resolveDedupChange(confirm.change.groupId, confirm.action);
      if (confirm.op === 'apply') {
        // Applying always honours the reviewed read-only promise, even if the owner
        // had disabled protection earlier. The core still validates the plan and guard.
        await api.setDedupSettings({ protect: true });
        return api.applyDedup(confirm.target, confirm.opts);
      }
      return api.splitLinks(confirm.target);
    });
  };
  const shown = plan?.top.filter(g => (pathFilter === 'all' || (pathFilter === 'same') === g.samePath) && (stateFilter === 'all' || g.state === stateFilter)) ?? [];
  const allLinked = !!s && s.availableBytes === 0 && s.savedBytes > 0;
  const hasFilter = !!opts.kinds?.length || (opts.minSizeBytes ?? 65536) !== 65536 || opts.includeDisabledMods === false || !!opts.mods?.length || pathFilter !== 'all' || stateFilter !== 'all';
  const nothingFound = !hasFilter && !!s?.lastScanAt && s.availableBytes === 0 && s.savedBytes === 0;
  const emptyPlan = plan?.savingBytes === 0;
  const emptyHeadline = nothingFound ? 'Одинаковых файлов не найдено' : emptyPlan ? 'В выбранном фильтре нечего связывать' : undefined;
  const noWorkReason = allLinked ? 'Нечего связывать: всё уже связано' : emptyHeadline;
  const applyTitle = blocked ? s?.blockedReason ?? (game.state === 'running' || game.state === 'preparing' || toolRunning ? 'Сначала закройте игру или инструмент — DXMod не меняет открытые файлы модов.' : 'Дождитесь завершения работы склада.') : !plan?.savingBytes ? noWorkReason : undefined;
  const scannedAt = s?.lastScanAt ?? plan?.scannedAt;
  return <section className="screen-panel dedup-screen" aria-label="Склад без дублей">
    <div className="ds-top"><div className="ds-symbol"><Boxes size={24} /></div><div><span className="eyebrow">СКЛАД БЕЗ ДУБЛЕЙ {demoMarks ? '· ДЕМО' : ''}</span><h2>{allLinked ? <>Освобождено <strong>{gb(s.savedBytes)}</strong></> : emptyHeadline ?? (plan ? <>Можно освободить <strong>{gb(plan.savingBytes)}</strong></> : legacy ? 'Нужна новая версия ядра' : s?.lastScanAt ? 'Получаем план…' : 'Найдите одинаковые файлы')}</h2><p data-testid="dedup-summary">{allLinked ? `Все найденные одинаковые файлы связаны · общих файлов ${num(s.linkedFiles)}${scannedAt ? ` · поиск ${stamp(scannedAt)}` : ''}` : nothingFound && scannedAt ? `Поиск ${stamp(scannedAt)} · 0 групп` : plan ? `${num(plan.files)} ${plural(plan.files, 'файл', 'файла', 'файлов')} · ${num(plan.groups)} ${plural(plan.groups, 'группа', 'группы', 'групп')} · поиск ${stamp(plan.scannedAt)}` : legacy ? s?.blockedReason : 'Поиск только читает файлы. Связи появятся после вашего подтверждения.'}</p></div></div>
    {s?.savedBytes && !allLinked ? <p className="ds-saved"><Check size={16} />Уже освобождено {gb(s.savedBytes)} · общих файлов {num(s.linkedFiles)}</p> : null}
    {demoMarks && !legacy && <p className="ds-muted">Демо по исследованию TrueAE: 473,0 ГБ модов · 49,4 ГБ одинаковых копий до исключений. Изменения только в памяти.</p>}
    <div className="ds-toolbar"><button className="button" disabled={blocked} onClick={() => void act(async () => { await api.scanDuplicates(); })}><Search size={15} />Найти одинаковые</button>{scanActive && <button className="button" disabled={busy} onClick={() => void act(() => api.cancelDedupScan())}>Остановить</button>}<button className="button primary" disabled={blocked || !plan?.savingBytes} title={applyTitle} onClick={() => request('apply')}><Link2 size={15} />Связать всё</button><button className="button" disabled={blocked || !plan || !s?.linkedFiles} onClick={() => request('split')}><Unlink size={15} />Разделить всё</button><button className="ds-text-button" disabled={busy || legacy || !s || !['idle', 'blocked'].includes(s.state)} onClick={() => void act(async () => { await api.checkLinks({ content: true }); })}>Проверить содержимое</button></div>
    <label className="ds-protection"><input type="checkbox" role="switch" checked={s?.protect ?? true} disabled={blocked} onChange={e => { if (!e.target.checked) setConfirm({ op: 'protect' }); else void act(async () => { await api.setDedupSettings({ protect: true }); }); }} /><ShieldCheck size={16} /><span>Защита от записи (только чтение)</span>{s && !s.protect && <b>Защита выключена</b>}</label>
    <aside className="ds-warning"><AlertTriangle size={19} /><div><strong>Связанные файлы — один файл на диске под несколькими именами.</strong><p>Моды и игра видят их как раньше. {dedupWarning}</p></div></aside>
    {(s?.state === 'recovering' || s?.state === 'blocked') && !legacy && <div className="ds-banner" role="alert"><ShieldCheck size={20} /><div><strong>{s.state === 'recovering' ? 'Восстановление склада' : 'Операции заблокированы'}</strong><p>{s.blockedReason ?? 'Дождитесь окончания восстановления журнала.'}</p></div></div>}
    {(game.state === 'running' || game.state === 'preparing' || toolRunning) && <p className="ds-banner" role="status">Сначала закройте игру или инструмент — DXMod не меняет открытые файлы модов.</p>}
    {(scanActive || busy || s && ['applying', 'splitting', 'checking'].includes(s.state)) && <div className="ds-progress" role="status"><strong>{scanActive ? s?.scan?.state === 'paused' ? 'Поиск приостановлен' : 'Ищем одинаковые файлы' : s?.state === 'splitting' ? 'Разделяем связи' : s?.state === 'applying' ? 'Связываем копии' : 'Проверяем склад'}</strong>{scanActive ? <><progress max={1} value={s?.scan?.progress ?? undefined} aria-label="Ход поиска" /><span>{s?.scan?.progress == null ? '…' : `${Math.round(s.scan.progress * 100)}%`} · просмотрено {num(s?.scan?.filesSeen ?? 0)} · хешировано {num(s?.scan?.filesHashed ?? 0)} · прочитано {gb(s?.scan?.bytesRead ?? 0)}</span></> : <><progress aria-label="Операция склада" /><span>Точный процент ядро не передаёт. Общих файлов сейчас: {num(s?.linkedFiles ?? 0)}.</span></>}</div>}
    {s?.scan?.message && <p className="ds-muted" role="status">{s.scan.message}</p>}
    {(error || dedupError) && <p className="ds-error" role="alert">{error || dedupError}<button className="button small-button" onClick={() => void refreshDedup()}>Обновить состояние</button></p>}
    {result && <section className="ds-result" data-testid="dedup-result" role="status"><div className="ds-section-title"><h3>{result.interrupted ? 'Операция прервана' : 'Готово'}</h3><button className="icon-button" aria-label="Скрыть результат" onClick={() => setResult(null)}><X size={16} /></button></div><p>{result.op === 'apply' ? 'Связано' : 'Разделено'} {num(result.files)} {plural(result.files, 'файл', 'файла', 'файлов')} · {num(result.groups)} {plural(result.groups, 'группа', 'группы', 'групп')} · {result.op === 'apply' ? 'освобождено' : 'снова занято'} {gb(result.bytes)}</p><p>{result.message}</p>{result.interrupted && <p>Уже выполненные изменения сохранены. Обновите план перед повтором.</p>}<p>Пропущено: {num(result.skipped.length)} · {Math.round(result.durationMs / 1000)} с</p>{result.skipped.map((r, i) => <p key={i}>{dedupReasons[r.reason]} · {r.mod} · <code>{r.path}</code> · {r.detail}</p>)}</section>}
    {!legacy && <section className="ds-changes"><div className="ds-section-title"><h3>Изменения <span>{s?.changes ?? 0}</span></h3><button className="ds-text-button" onClick={() => setChangesRetry(v => v + 1)}>Обновить</button></div>{changesLoading ? <p className="ds-muted" role="status">Получаем список изменений…</p> : changesError ? <p role="alert">{changesError}<button onClick={() => setChangesRetry(v => v + 1)}>Повторить</button></p> : changes.length === 0 ? <p className="ds-muted">В журнале нет перезаписей общего файла{ s?.lastCheckAt ? ` · проверка ${stamp(s.lastCheckAt)}` : ''}.</p> : changes.map(c => <article className="ds-change" key={c.groupId}><h4>Связанный файл изменился «на месте»</h4><code>{c.path}</code><p>Изменились все {num(c.members.length)} копий: {Array.from(new Set(c.members.map(m => m.mod))).join(', ')}.</p><p>{c.writtenVia ? `${c.writtenVia.how === 'tool' ? 'Инструмент / мод' : 'Похоже, запись через мод'}: «${c.writtenVia.mod}» · ${c.writtenVia.path}` : 'Неизвестно, через какой мод или инструмент.'}</p><p className="ds-muted">Обнаружено {stamp(c.detectedAt)} · {gb(c.sizeBefore)} → {gb(c.sizeAfter)}</p>{c.restorable.length ? <p>Прежнее содержимое проверено по хешу в архиве: {c.restorable.map(r => r.archive).join(', ')}.</p> : <p>Проверенного архива с прежним содержимым нет. Разделение сохраняет новое содержимое.</p>}<div className="ds-actions">{c.restorable.length > 0 && <button className="button" disabled={blocked} onClick={() => setConfirm({ op: 'change', change: c, action: 'restore-from-archive' })}>Вернуть из архива</button>}<button className="button" disabled={blocked} onClick={() => setConfirm({ op: 'change', change: c, action: 'keep-new' })}>Оставить новый</button><button className="button" disabled={blocked} onClick={() => setConfirm({ op: 'change', change: c, action: 'split' })}>Разделить</button></div></article>)}</section>}
    {!legacy && <><div className="ds-filters"><label>Тип<select aria-label="Тип файлов" value={opts.kinds?.[0] ?? 'all'} disabled={busy} onChange={e => setOpts(v => ({ ...v, kinds: e.target.value === 'all' ? undefined : [e.target.value as DedupKind] }))}><option value="all">Все типы</option>{Object.entries(dedupKinds).map(([value, text]) => <option key={value} value={value}>{text}</option>)}</select></label><label>Не меньше<select aria-label="Минимальный размер" value={opts.minSizeBytes} disabled={busy} onChange={e => setOpts(v => ({ ...v, minSizeBytes: Number(e.target.value) }))}>{[[4096, '4 КБ'], [65536, '64 КБ'], [1048576, '1 МБ'], [16777216, '16 МБ']].map(([value, text]) => <option key={value} value={value}>{text}</option>)}</select></label><label>Пути<select aria-label="Пути групп" value={pathFilter} onChange={e => setPathFilter(e.target.value)}><option value="all">Все</option><option value="same">Одинаковые</option><option value="different">Разные</option></select></label><label>Состояние<select aria-label="Состояние групп" value={stateFilter} onChange={e => setStateFilter(e.target.value)}><option value="all">Все</option>{Object.entries(states).map(([value, text]) => <option key={value} value={value}>{text}</option>)}</select></label><label className="ds-check"><input type="checkbox" checked={opts.includeDisabledMods ?? true} disabled={busy} onChange={e => setOpts(v => ({ ...v, includeDisabledMods: e.target.checked }))} />С отключёнными модами</label>{opts.mods?.length ? <button className="button small-button" onClick={() => setOpts(v => ({ ...v, mods: null }))}>Все моды ×</button> : null}</div>
    {opts.kinds?.includes('bodyslide') && <p className="ds-risk">Заготовки BodySlide — только по вашему выбору. Outfit Studio сохраняет проекты «на месте»: перед работой разделите связи.</p>}
    {planError && <p className="ds-error" role="alert">{planError}<button className="button" onClick={() => setRetry(v => v + 1)}>Повторить план</button></p>}
    {canReadPlan && !plan && !planError && <p role="status">Обновляем план…</p>}
    {plan && <><div className="ds-columns"><aside className="ds-sidebar"><div className="ds-section-title"><h3>По типам</h3><span>можно освободить</span></div>{plan.byKind.filter(k => k.groups > 0).map(k => <div className="ds-kind" key={k.kind}><div><span>{dedupKinds[k.kind]}</span><b>{gb(k.savingBytes)}</b></div><meter min={0} max={Math.max(plan.savingBytes, 1)} value={k.savingBytes} aria-label={dedupKinds[k.kind]} /></div>)}<dl className="ds-totals"><div><dt>Одинаковый путь</dt><dd>{gb(plan.samePathBytes)}</dd></div><div><dt>Разные пути</dt><dd>{gb(plan.differentPathBytes)}</dd></div><div><dt>Внутри одного мода</dt><dd>{gb(plan.insideOneModBytes)}</dd></div><div><dt>Свободно на {plan.volume}</dt><dd>{gb(plan.freeSpaceBytes)}</dd></div></dl><ModSavings rows={modRows} selected={opts.mods?.[0] ?? null} onSelect={id => setOpts(v => ({ ...v, mods: id === null ? null : [id] }))} /></aside><div className="ds-groups"><div className="ds-section-title"><h3>Группы</h3><span>показано {num(shown.length)} из первых {num(plan.top.length)}</span></div><p className="ds-muted">План: {num(plan.groups)} групп. Здесь до 200 крупнейших; пути и состояние фильтруют этот список. «Связать всё» применяет весь план по типу, размеру и моду.</p>{shown.map(g => <Group group={g} key={g.id} disabled={blocked} onApply={g => request('apply', g)} onSplit={g => request('split', g)} onData={g => { const member = g.members.find(m => m.wins) ?? g.members[0]; if (member) onData({ path: member.path }); }} />)}{!shown.length && <p className="ds-empty">В этом списке нет подходящих групп. Измените фильтры.</p>}</div></div>
    <section className="ds-leftout"><h3>Не связываются</h3><p>Выводы генераторов — {gb(plan.leftOut.find(r => r.reason === 'generator-output')?.bytes ?? 0)}. BodySlide, Pandora, DynDOLOD, TexGen и кэш травы пересоздают эти файлы; их копии должны оставаться независимыми.</p><div>{plan.leftOut.map(r => <p key={r.reason}><span>{dedupReasons[r.reason]}</span><b>{gb(r.bytes)}</b><small>{num(r.files)} {plural(r.files, 'файл', 'файла', 'файлов')}</small></p>)}</div>{plan.warnings.map((w, i) => <p className="ds-muted" key={i}>{w}</p>)}</section></>}
    </>}
    {confirm && <Modal title={confirm.op === 'apply' ? 'Связать одинаковые файлы?' : confirm.op === 'split' ? 'Разделить связи?' : confirm.op === 'protect' ? 'Выключить защиту от записи?' : confirm.action === 'restore-from-archive' ? 'Вернуть из архива?' : 'Оставить новое содержимое?'} subtitle="ФАЙЛЫ МОДОВ НА ДИСКЕ" className="ds-dialog" onClose={() => { if (!busy) setConfirm(null); }}>
      {(confirm.op === 'apply' || confirm.op === 'split') && <><div className="ds-confirm-amount"><strong>{gb(confirm.bytes)}</strong><span>{num(confirm.files)} {plural(confirm.files, 'файл', 'файла', 'файлов')} · {num(confirm.groups)} {plural(confirm.groups, 'группа', 'группы', 'групп')}</span></div>{confirm.op === 'apply' ? <><p>Копии внутри <code>{instance?.path}\mods</code> будут заменены жёсткими ссылками на один общий файл. Освободится {gb(confirm.bytes)}. Перед заменой ядро проверяет файлы побайтно.</p><p>Связанные файлы станут <strong>«только чтение»</strong>. Защита будет включена для всего склада.</p><p><strong>«Разделить» отменяет связывание в любое время</strong>: каждая копия снова станет отдельным файлом с прежними датами и атрибутами. Понадобится столько же свободного места — {gb(confirm.bytes)}.</p><p className="ds-warning">{dedupWarning}</p></> : <><p>Каждая копия снова станет отдельным файлом с прежними датами и атрибутами. Будет снова занято {gb(confirm.bytes)}. Разделение сохраняет текущее содержимое, прежнюю версию после перезаписи можно вернуть только из архива.</p><p>Свободно: {gb(plan?.freeSpaceBytes ?? 0)}.{confirm.bytes > (plan?.freeSpaceBytes ?? 0) && <strong> Недостаточно места для разделения.</strong>}</p></>}<p>DXMod откажет, пока запущены игра, MO2 или инструмент, а также пока не завершено восстановление журнала. Во время работы не запускайте их отдельно.</p></>}
      {confirm.op === 'protect' && <><p>Программа сможет переписать общий файл сразу у всех модов. Прежнее содержимое останется только в архиве загрузки.</p><p>Перед запуском Outfit Studio, Cathedral Assets Optimizer или texconv используйте «Разделить».</p></>}
      {confirm.op === 'change' && <><code>{confirm.change.path}</code><p>{confirm.action === 'restore-from-archive' ? 'Ядро вернёт прежнее содержимое из архива с проверенным хешем.' : 'Новое содержимое останется у всех участников. Прежнее содержимое этим действием не возвращается.'}</p><p>Связи будут разделены, чтобы следующая запись затронула только одну копию. Нужно свободное место для независимых копий. Игра, MO2 и инструменты должны быть закрыты.</p></>}
      {(error || blocked && !busy) && <p role="alert" className="ds-error">{error || s?.blockedReason || 'Действие сейчас недоступно. Закройте игру или инструмент.'}</p>}
      {busy && <div className="ds-progress" role="status"><p>Выполняем операцию. Дождитесь результата.</p><progress aria-label="Операция склада" /></div>}
      <footer><button className="button" disabled={busy} onClick={() => setConfirm(null)}>Отмена</button><button className="button primary" disabled={blocked || confirm.op === 'split' && confirm.bytes > (plan?.freeSpaceBytes ?? 0)} onClick={execute}>{confirm.op === 'apply' ? 'Связать файлы' : confirm.op === 'split' ? 'Разделить файлы' : confirm.op === 'protect' ? 'Выключить защиту' : confirm.action === 'restore-from-archive' ? 'Вернуть из архива' : confirm.action === 'keep-new' ? 'Оставить новый и разделить' : 'Разделить файлы'}</button></footer>
    </Modal>}
  </section>;
}
