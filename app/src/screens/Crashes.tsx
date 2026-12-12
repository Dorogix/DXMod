import { useCallback, useEffect, useRef, useState, type CSSProperties } from 'react';
import { plural } from '../format';
import { ArrowLeft, ArrowRight, Check, Crosshair, FileText, History, Play, RotateCcw, Search, ShieldCheck, Sparkles, X } from 'lucide-react';
import { api, apiMode, openLocalPath } from '../api';
import type { CrashGroup, CrashReport, CrashSummary, CrashSuspect, HuntOptions, HuntOutcome, HuntState, SaveSummary, TimelineEvent } from '../api/contract';
import { isMissingCommand } from '../api/preflightCompat';
import { Modal } from '../components/Dialogs';
import { useApp } from '../state/store';
import '../Crashes.css';
import { PulseBadge } from '../components/PulseBadge';
import type { CrashAction, CrashBaseResult, FolderKind } from '../api/contract';
import { CrashExplainCard } from '../components/crashExplain/CrashExplainCard';
import '../CrashExplain.css';

export type TimelineTarget = { eventId: string; restore: boolean };
/** «Разбор вылета»: actions that leave this screen (the app knows where each screen lives). */
export type CrashOpenTarget = { kind: CrashAction['kind']; target: string | null };
const stamp = (value: string) => new Date(value).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' });
const message = (error: unknown) => error instanceof Error ? error.message : String(error);
const unique = (rows: string[]) => [...new Set(rows)];
const changedMods = (diff: Awaited<ReturnType<typeof api.diffSnapshots>>) => unique([...diff.modsAdded, ...diff.modsEnabled, ...diff.modsDisabled, ...diff.modsUpdated.map(row => row.mod)]);

function Weight({ suspect }: { suspect: CrashSuspect }) {
  return <span className="ch-weight" title={`Вес зацепки: ${Math.round(suspect.weight * 100)}%`} aria-label={`Вес зацепки ${Math.round(suspect.weight * 100)}%`}><i style={{ width: `${Math.max(0, Math.min(1, suspect.weight)) * 100}%` }} /></span>;
}
function SuspectChip({ suspect }: { suspect: CrashSuspect }) {
  return <span className="ch-suspect-chip"><b>{suspect.mod || suspect.name}</b>{suspect.mod && <code>{suspect.name.split('\\').pop()}</code>}<Weight suspect={suspect} /></span>;
}

export function CrashesScreen({ hunt, setHunt, onTimeline, onShowMod, onOpen }: { hunt: HuntState; setHunt: (state: HuntState) => void; onTimeline: (target: TimelineTarget) => void; onShowMod: (name: string) => void; onOpen?: (target: CrashOpenTarget) => void }) {
  const { instance, setToast, run } = useApp();
  // «Разбор вылета»: which crash is explained (one card at a time), its result and state.
  const [explainFor, setExplainFor] = useState<string | null>(null);
  const [explained, setExplained] = useState<CrashBaseResult | null>(null);
  const [explaining, setExplaining] = useState(false);
  const [explainError, setExplainError] = useState<string | null>(null);
  const explainRequest = useRef<string | null>(null);
  const explain = (crashId: string) => {
    explainRequest.current = crashId;
    setExplainFor(crashId); setExplained(null); setExplainError(null); setExplaining(true);
    // Only the latest click wins: an older answer arriving late is dropped.
    void api.explainCrash(crashId)
      .then(result => { if (explainRequest.current === crashId) setExplained(result); })
      .catch(failure => { if (explainRequest.current === crashId) setExplainError(message(failure)); })
      .finally(() => { if (explainRequest.current === crashId) setExplaining(false); });
  };
  const explainAction = (action: CrashAction) => {
    if (action.kind === 'hunt') { setWizard(true); return; }
    if ((action.kind === 'show-mod' || action.kind === 'update-mod' || action.kind === 'reinstall-mod') && action.target) { onShowMod(action.target); return; }
    // The core passes only a known folder kind (instance, mods, myGames, skseLogs, crashLogs).
    if (action.kind === 'folders') { void run(() => api.openFolder((action.target ?? 'crashLogs') as FolderKind)); return; }
    if (onOpen) onOpen({ kind: action.kind, target: action.target });
    else setToast('Этот переход откроется из главного окна DXMod.');
  };
  // «Объяснить тот вылет»: the earlier log of the same event is usually in another group (a
  // truncated log has its own signature), so open its group first; the card then sits there.
  const explainOther = (crashId: string) => {
    const owner = groups.find(row => row.crashIds.includes(crashId));
    if (!owner) { setToast('Тот вылет уже не в списке — обновите вкладку «Вылеты».'); return; }
    setSelected(owner.signature);
    explain(crashId);
    requestAnimationFrame(() => requestAnimationFrame(() => document.querySelector('.ch-screen .cx-card')?.scrollIntoView({ block: 'nearest' })));
  };
  const explainCard = (crashId: string) => explainFor === crashId && <CrashExplainCard result={explained} loading={explaining} error={explainError} onAction={explainAction} onExplainOther={explainOther} onClose={() => { setExplainFor(null); setExplained(null); setExplainError(null); }} disabled={explaining} />;
  const [groups, setGroups] = useState<CrashGroup[]>([]);
  const [reports, setReports] = useState<CrashReport[]>([]);
  const [legacy, setLegacy] = useState<CrashSummary[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [wizard, setWizard] = useState(false);
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    let active = true;
    setLoading(true); setError(''); setGroups([]); setReports([]); setLegacy(null); setSelected(null);
    void (async () => {
      try {
        const result = await Promise.allSettled([api.getCrashGroups(), api.listCrashReports()]);
        const failed = result.find(row => row.status === 'rejected');
        if (failed?.status === 'rejected') throw failed.reason;
        if (!active) return;
        setGroups((result[0] as PromiseFulfilledResult<CrashGroup[]>).value.map(row => ({ ...row, suspects: [...row.suspects].sort((a, b) => b.weight - a.weight) })).sort((a, b) => Date.parse(b.last) - Date.parse(a.last)));
        setReports((result[1] as PromiseFulfilledResult<CrashReport[]>).value);
      } catch (failure) {
        if (isMissingCommand(failure)) {
          try { const rows = await api.listCrashes(); if (active) setLegacy(rows); }
          catch (oldError) { if (active) setError(message(oldError)); }
        } else if (active) setError(message(failure));
      } finally { if (active) setLoading(false); }
    })();
    return () => { active = false; };
  }, [instance?.path, instance?.activeProfile, revision]);
  const group = groups.find(row => row.signature === selected);
  const openLog = (file: string) => void run(async () => {
    const result = await openLocalPath(file);
    if (result === 'demo') setToast('Демо: лог откроется в настольной версии DXMod.');
  });
  return <section className="ch-screen" aria-label="Охотник на вылеты">
    <div className="ch-toolbar"><div><span className="ch-eyebrow">СЛЕД ВЕДЁТ К ПРИЧИНЕ</span><p>Логи, изменения сборки и проверка подозреваемых.</p></div><button className="button primary" disabled={loading || legacy !== null || !!error} onClick={() => setWizard(true)}><Crosshair size={16} />{hunt.active ? 'Продолжить охоту' : 'Найти виновника'}</button></div>
    {hunt.active && <button className="ch-active" onClick={() => setWizard(true)}><Crosshair size={19} /><span><b>{hunt.culprit ? 'Результат охоты готов' : `Охота: шаг ${hunt.step}`}</b><small>{hunt.profile} · {hunt.candidates.length} кандидатов</small></span><ArrowRight size={17} /></button>}
    <div className="ch-scroll">
      {loading && <p className="ch-note" role="status">Читаем отчёты о вылетах…</p>}
      {error && <div className="ch-error" role="alert">{error}<button className="button" onClick={() => setRevision(value => value + 1)}>Повторить</button></div>}
      {legacy !== null ? <><div className="ch-note ch-legacy"><History size={21} /><div><b>Разбор и охота недоступны: окно и ядро DXMod разных версий</b><p>Доступны только отчёты о вылетах. Переустановите DXMod, чтобы вернуть разбор и охоту.</p></div></div>{legacy.map(crash => <article className="ch-card" key={crash.file}><time>{stamp(crash.time)}</time><h3>{crash.probableCause}</h3><code>{crash.file}</code><details><summary>Краткий отчёт</summary><p>Возможные участники: {crash.suspects.join(', ') || 'не определены'}.</p></details><button className="button" onClick={() => /^(?:[A-Za-z]:[\\/]|\\\\)/.test(crash.file) ? openLog(crash.file) : void run(() => api.openFolder('crashLogs'))}><FileText size={14} />Открыть лог{!/[\\/]/.test(crash.file) && ' · папка'}</button></article>)}{!legacy.length && <p className="ch-note">Отчётов о вылетах пока нет.</p>}</> : group ? <>
        <button className="ch-back" onClick={() => setSelected(null)}><ArrowLeft size={15} />Все группы вылетов</button>
        <div className="ch-detail-title"><code>{group.signature}</code><span>×{group.count}</span></div><p className="ch-cause">{group.probableCause || 'Причина пока не определена'}</p>
        {group.crashIds[0] && <div className="ch-actions"><button className="button" disabled={explaining && explainFor === group.crashIds[0]} onClick={() => explain(group.crashIds[0])}><Sparkles size={14} />Объяснить</button></div>}
        {group.crashIds[0] && explainCard(group.crashIds[0])}
        {group.startedAfter[0] ? <article className="ch-after" data-testid="started-after"><div className="ch-after-icon"><History size={24} /></div><div><span className="ch-eyebrow">ВЫЛЕТЫ НАЧАЛИСЬ ПОСЛЕ…</span><h3>{group.startedAfter[0].title}</h3><time>{stamp(group.startedAfter[0].at)}</time><p>{group.startedAfter[0].mods.join(' · ')}</p><p>{group.startedAfter[0].reason}</p><small>Связь по истории — зацепка для проверки.</small><div className="ch-actions"><button className="button" onClick={() => onTimeline({ eventId: group.startedAfter[0].eventId, restore: false })}><History size={14} />Показать в Машине времени</button>{group.lastGoodEventId && <button className="button" onClick={() => onTimeline({ eventId: group.lastGoodEventId!, restore: true })}><RotateCcw size={14} />Откатить на последнюю рабочую сборку</button>}</div></div></article> : <div className="ch-note" data-testid="history-note"><History size={22} /><p>{group.historyNote || 'Для этого вылета пока нет связанных изменений в истории.'}</p></div>}
        <h3 className="ch-section-title">Все подозреваемые <span>{group.suspects.length}</span></h3><p className="ch-helper">Вес показывает силу зацепки в логах. Причину проверяем запуском игры.</p>
        <div className="ch-suspects">{group.suspects.map(suspect => <article key={`${suspect.kind}:${suspect.name}`}><div><code>{suspect.name}</code><Weight suspect={suspect} /></div>{suspect.mod && <button className="ch-link" onClick={() => onShowMod(suspect.mod!)}>{suspect.mod}<ArrowRight size={12} /></button>}<p>{suspect.evidence}</p></article>)}</div>
        <h3 className="ch-section-title">Вылеты этой группы <span>{group.count}</span></h3>{reports.filter(report => group.crashIds.includes(report.id)).sort((a, b) => Date.parse(b.time) - Date.parse(a.time)).map(report => <article className="ch-report" key={report.id}><div className="ch-report-heading"><div><time>{stamp(report.time)}</time><code>{report.exception || 'Исключение не определено'}</code></div><span className="ch-report-buttons"><button className="button" disabled={explaining && explainFor === report.id} onClick={() => explain(report.id)}><Sparkles size={14} />Объяснить</button><button className="button" onClick={() => openLog(report.file)}><FileText size={14} />Открыть лог</button></span></div>{report.id !== group.crashIds[0] && explainCard(report.id)}{report.tryOn && <p className="to-role">Во время примерки «{report.tryOn.title}»</p>}{report.pulse && <PulseBadge badge={report.pulse} />}<details><summary>Краткий отчёт</summary><p>{report.probableCause}</p><p>Skyrim {report.gameVersion || '—'} · <code>{report.signature}</code></p><ul>{report.suspects.map(suspect => <li key={suspect.name}>{suspect.name} — {suspect.evidence}</li>)}</ul><code className="ch-path">{report.file}</code>{report.timelineEventId && <button className="ch-link" onClick={() => onTimeline({ eventId: report.timelineEventId!, restore: false })}>Сеанс в Машине времени<ArrowRight size={12} /></button>}</details></article>)}
      </> : <><div className="ch-list-heading"><b>Повторяющиеся вылеты</b><span>{groups.length} {plural(groups.length, 'группа', 'группы', 'групп')} · новые сверху</span></div><div className="ch-groups">{groups.map((row, index) => <article className="ch-card ch-group" key={row.signature} style={{ '--ch-delay': `${index * 65}ms` } as CSSProperties} data-signature={row.signature}><button className="ch-group-open" onClick={() => setSelected(row.signature)} aria-label={`Разобрать ${row.signature}`}><div className="ch-signature"><code>{row.signature}</code><strong>×{row.count}</strong></div><div className="ch-times"><span>Первый · {stamp(row.first)}</span><span>Последний · {stamp(row.last)}</span></div><h3>{row.probableCause || 'Причина пока не определена'}</h3><span className="ch-top-suspects">{row.suspects.slice(0, 3).map(suspect => <SuspectChip key={suspect.name} suspect={suspect} />)}</span><span className="ch-card-footer"><span>{row.startedAfter.length ? 'Есть связь с изменениями сборки' : 'До начала истории DXMod'}</span><b>Разобрать<ArrowRight size={14} /></b></span></button></article>)}</div>{!loading && !error && !groups.length && <div className="ch-empty"><ShieldCheck size={34} /><h3>Логи вылетов пока не найдены</h3><p>Когда появится отчёт Crash Logger, DXMod соберёт зацепки здесь.</p></div>}</>}
    </div>
    {wizard && <HuntWizard key={`${instance?.path}:${instance?.activeProfile}`} hunt={hunt} setHunt={setHunt} groups={groups} initialSignature={selected} onClose={() => setWizard(false)} onShowMod={onShowMod} />}
  </section>;
}

function HuntWizard({ hunt, setHunt, groups, initialSignature, onClose, onShowMod }: { hunt: HuntState; setHunt: (state: HuntState) => void; groups: CrashGroup[]; initialSignature: string | null; onClose: () => void; onShowMod: (name: string) => void }) {
  const { mods, instance, game, refreshMods, setToast, toolRunning } = useApp();
  const [signature, setSignature] = useState(initialSignature || '');
  const [source, setSource] = useState<HuntOptions['candidates']>('since-last-good');
  const [saves, setSaves] = useState<SaveSummary[]>([]);
  const [save, setSave] = useState('');
  const [since, setSince] = useState<string[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [countError, setCountError] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [waiting, setWaiting] = useState(false);
  const [issued, setIssued] = useState(false);
  const [answer, setAnswer] = useState<HuntOutcome | null>(null);
  const [confirm, setConfirm] = useState<'abort' | 'disable' | null>(null);
  const [disabled, setDisabled] = useState(false);
  const alive = useRef(true);
  const lock = useRef(false);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  useEffect(() => {
    setAnswer(hunt.current?.detected === 'crash' ? 'crash' : null);
    if (hunt.current?.detected || hunt.culprit) setWaiting(false);
  }, [hunt.step, hunt.current?.detected, hunt.culprit]);
  useEffect(() => { if (issued && game.state === 'exited') setWaiting(false); }, [issued, game.state]);
  useEffect(() => {
    let active = true;
    void api.listSaves().then(rows => { if (active) { setSaves(rows); setSave(rows[0]?.file || ''); } }).catch(failure => { if (active) setError(message(failure)); }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, []);
  useEffect(() => {
    if (hunt.active) return;
    let active = true;
    setSince(null); setCountError('');
    const group = groups.find(row => signature ? row.signature === signature : row.lastGoodEventId);
    if (!group?.lastGoodEventId) { setSince([]); return; }
    void (async () => {
      let before: string | null = null;
      let target: TimelineEvent | undefined;
      const seen = new Set<string>();
      do {
        const rows = await api.listTimeline({ limit: 100, before });
        if (!active) return;
        target = rows.find(event => event.id === group.lastGoodEventId);
        const next = rows[rows.length - 1]?.id;
        if (target || !next || seen.has(next)) break;
        seen.add(next); before = next;
      } while (active);
      if (!target?.snapshotId) { if (active) setSince([]); return; }
      const diff = await api.diffSnapshots(target.snapshotId, 'current');
      if (active) setSince(changedMods(diff));
    })().catch(failure => { if (active) { setSince([]); setCountError(isMissingCommand(failure) ? 'Для подсчёта изменений нужно обновить ядро Машины времени.' : message(failure)); } });
    return () => { active = false; };
  }, [signature, groups, hunt.active]);
  const logNames = unique(groups.filter(group => !signature || group.signature === signature).flatMap(group => group.suspects.flatMap(suspect => suspect.mod ? [suspect.mod] : [])));
  const counts = { 'since-last-good': since?.length ?? null, suspects: logNames.length, 'all-enabled': mods.filter(mod => mod.enabled && !mod.isSeparator).length };
  const act = useCallback(async (operation: () => Promise<void>) => {
    if (lock.current) return;
    lock.current = true; setBusy(true); setError('');
    try { await operation(); }
    catch (failure) { if (alive.current) setError(isMissingCommand(failure) ? 'Эта команда недоступна: окно и ядро DXMod разных версий. Переустановите DXMod.' : message(failure)); }
    finally { lock.current = false; if (alive.current) setBusy(false); }
  }, []);
  const finish = (keep: boolean) => void act(async () => { const state = await api.stopHunt(keep); setHunt(state); setToast(keep ? 'Тестовый профиль сохранён.' : 'Охота завершена. Основной профиль на месте.'); onClose(); });
  const gameBusy = game.state === 'running' || game.state === 'preparing';
  const canAnswer = !!hunt.current && !gameBusy && !waiting && (hunt.current.detected !== null || issued && game.state === 'exited');
  const total = hunt.candidates.length + hunt.cleared.length;
  const culpritMods = mods.filter(mod => hunt.culprit?.includes(mod.name));
  const close = () => { if (!busy) onClose(); };
  return <Modal title={confirm === 'abort' ? 'Прервать охоту?' : confirm === 'disable' ? 'Выключить в основном профиле?' : hunt.culprit ? 'Круг замкнулся' : hunt.active ? `Охота · шаг ${hunt.step}` : 'Найти виновника'} subtitle="ОХОТНИК НА ВЫЛЕТЫ" onClose={close} className="ch-dialog">
    {error && <p className="ch-error" role="alert">{error}</p>}
    {confirm === 'abort' ? <div className="ch-confirm"><Crosshair size={32} /><h3>Завершить проверку на этом шаге?</h3><p>DXMod вернёт основной профиль. Тестовый профиль можно сохранить для ручной проверки или убрать в dxmod\replaced.</p><div className="ch-actions"><button className="button" disabled={busy} onClick={() => setConfirm(null)}>Продолжить охоту</button><button className="button" disabled={busy} onClick={() => finish(true)}>Прервать и сохранить профиль</button><button className="button danger" disabled={busy} onClick={() => finish(false)}>Прервать охоту</button></div></div> : confirm === 'disable' ? <div className="ch-confirm"><h3>Основной профиль: {instance?.activeProfile}</h3><p>Будут выключены: {culpritMods.filter(mod => mod.enabled).map(mod => mod.displayName).join(', ')}.</p><p>Изменение пройдёт через обычный список модов. Файлы модов останутся в сборке.</p><div className="ch-actions"><button className="button" disabled={busy} onClick={() => setConfirm(null)}>Отмена</button><button className="button primary" disabled={busy || gameBusy} onClick={() => void act(async () => { await api.setModsEnabled(culpritMods.filter(mod => mod.enabled).map(mod => mod.id), false); await refreshMods(); setDisabled(true); setConfirm(null); })}>Подтвердить выключение</button></div></div> : !hunt.active && !hunt.culprit ? <>
      <div className="ch-wizard-intro"><Search size={25} /><div><h3>От сотни зацепок — к одному моду</h3><p>Отключаем половину кандидатов, вы проверяете игру. Для 100 модов нужно около 7 запусков.</p></div></div>
      <label className="ch-field">Какой вылет ищем<select aria-label="Группа вылетов" value={signature} onChange={event => setSignature(event.target.value)}><option value="">Любой вылет</option>{groups.map(group => <option key={group.signature} value={group.signature}>{group.signature} · ×{group.count}</option>)}</select></label>
      <fieldset className="ch-sources"><legend>Кандидаты для проверки</legend>{([['since-last-good', 'Изменения с последней рабочей сборки'], ['suspects', 'Подозреваемые из логов'], ['all-enabled', 'Все включённые моды']] as const).map(([value, label]) => <label key={value} className={source === value ? 'selected' : ''}><input type="radio" name="candidates" value={value} checked={source === value} onChange={() => setSource(value)} /><span>{label}</span><b>{counts[value] ?? '…'}</b></label>)}</fieldset>
      {countError && <p className="ch-helper" role="status">{countError}</p>}
      <label className="ch-field">Тестовое сохранение<select aria-label="Тестовое сохранение" disabled={loading} value={save} onChange={event => setSave(event.target.value)}><option value="">Без сохранения · новая игра</option>{saves.map(row => <option key={row.file} value={row.file}>{row.character || 'Неизвестный герой'} · ур. {row.level ?? '—'} · {row.location || 'Место неизвестно'} · {stamp(row.time)} · {row.name}</option>)}</select></label>
      <div className="ch-safety"><ShieldCheck size={21} /><div><b>Отдельный тестовый профиль</b><p>Основной профиль и настоящие сохранения не затрагиваются. Выбранный сейв копируется для теста. <strong>Не сохраняйтесь во время тестовых запусков.</strong></p></div></div>
      {apiMode === 'mock' && <p className="ch-helper">Демонстрация: тестовый запуск длится около 3 секунд.</p>}
      <footer><button className="button" onClick={close}>Отмена</button><button className="button primary" disabled={busy || loading || !counts[source] || gameBusy || toolRunning} onClick={() => void act(async () => setHunt(await api.startHunt({ signature: signature || null, candidates: source, save: save || null })))}><Crosshair size={16} />Начать охоту</button></footer>
    </> : hunt.culprit ? <div className="ch-result"><span className="ch-burst" aria-hidden="true">✦<i>✦</i><i>✦</i><i>✦</i></span><span className="ch-eyebrow">ПРОВЕРКА ЗАВЕРШЕНА</span><h3>{hunt.culprit.length > 1 ? 'Найдена связка модов' : 'Найден вероятный виновник'}</h3>{hunt.culprit.map(name => <article key={name}><Sparkles size={22} /><b>{name}</b><button className="button" onClick={() => { onClose(); onShowMod(name); }}>Показать мод<ArrowRight size={14} /></button></article>)}<p>{hunt.message}</p><small>{hunt.history.length} {plural(hunt.history.length, 'проверка', 'проверки', 'проверок')} · {hunt.cleared.length} {plural(hunt.cleared.length, 'мод исключён', 'мода исключено', 'модов исключено')}</small>{(disabled || culpritMods.length > 0 && culpritMods.every(mod => !mod.enabled)) ? <p className="ch-success"><Check size={16} />Уже выключено в основном профиле</p> : <button className="button" disabled={busy || gameBusy || !culpritMods.some(mod => mod.enabled)} onClick={() => setConfirm('disable')}>Выключить в основном профиле</button>}<footer><button className="button" disabled={busy} onClick={() => finish(true)}>Сохранить тестовый профиль</button><button className="button primary" disabled={busy} onClick={() => finish(false)}>Завершить</button></footer></div> : <>
      <div className="ch-step-top"><span className="ch-eyebrow">Шаг {hunt.step} · осталось примерно {hunt.stepsLeftEstimate} запусков</span><span>{hunt.profile}</span></div>
      <div className="ch-candidate-count"><div><strong>{hunt.candidates.length}</strong><span>кандидатов осталось</span></div><div><strong>{hunt.cleared.length}</strong><span>исключено</span></div><Crosshair size={30} /></div>
      <div className="ch-candidate-bar" role="meter" aria-label="Кандидатов осталось" aria-valuenow={hunt.candidates.length} aria-valuemin={0} aria-valuemax={total || 1}><i style={{ width: `${total ? hunt.candidates.length / total * 100 : 0}%` }} /></div>
      <p className="ch-hunt-message" role="status">{hunt.message}</p>
      {hunt.current && <details key={hunt.step} className="ch-disabled"><summary>Выключены на этом шаге · {hunt.current.disabled.length}</summary><ul>{hunt.current.disabled.map(name => <li key={name}>{name}</li>)}</ul></details>}
      <p className="ch-helper">Только тестовый профиль · не сохраняйтесь во время проверки.</p>
      {canAnswer ? <div className="ch-answer"><div className="ch-detected" data-testid="hunt-detected"><FileText size={18} /><div><b>{hunt.current?.detected === 'crash' ? 'Найден вылет с той же сигнатурой' : hunt.current?.detected === 'no-crash' ? 'Новый лог вылета не найден' : 'Автоматический результат не определён'}</b><p>Это подсказка. Подтвердите, удалось ли воспроизвести сбой.</p></div></div><div className="ch-answer-options" role="group" aria-label="Результат проверки">{([['crash', 'Вылет повторился'], ['no-crash', 'Вылета не было'], ['unsure', 'Не уверен']] as const).map(([value, label]) => <button key={value} aria-pressed={answer === value} disabled={busy} className={answer === value ? 'selected' : ''} onClick={() => setAnswer(value)}>{answer === value && <Check size={14} />}{label}</button>)}</div><button className="button primary ch-launch" disabled={!answer || busy} onClick={() => void act(async () => { const state = await api.huntAnswer(answer!); setIssued(false); setAnswer(null); setHunt(state); })}>Подтвердить результат<ArrowRight size={16} /></button></div> : <button className="button primary ch-launch" disabled={busy || waiting || gameBusy || toolRunning} onClick={() => void act(async () => { setIssued(true); setWaiting(true); try { await api.huntLaunch(); } catch (failure) { setIssued(false); setWaiting(false); throw failure; } })}><Play size={19} />{waiting || gameBusy ? 'Идёт тестовый запуск…' : 'Запустить игру для проверки'}</button>}
      <footer className="ch-step-footer"><button className="ch-link" disabled={busy} onClick={() => setConfirm('abort')}><X size={14} />Прервать охоту</button><button className="button" disabled={busy} onClick={close}>Свернуть мастер</button></footer>
    </>}
  </Modal>;
}
