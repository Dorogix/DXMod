import { useEffect, useMemo, useRef, useState } from 'react';
import { plural } from '../format';
import { Activity, ArrowLeft, ArrowUpRight, FileText, History, RefreshCw, ShieldCheck } from 'lucide-react';
import { api, apiMode } from '../api';
import type { PapyrusLogging, PapyrusLoggingPlan, PulseMinute, PulseScript, PulseSessionDetail, PulseSessionSummary, PulseSignal, PulseSnapshot, PulseState } from '../api/contract';
import { isMissingCommand } from '../api/preflightCompat';
import { emptyPulse, pulseUnavailable, unknownLogging } from '../api/pulseCompat';
import { PulseBadge, pulseLevels, pulseNumber as num } from '../components/PulseBadge';
import { Modal } from '../components/Dialogs';
import { useApp } from '../state/store';
import type { TimelineTarget } from './Crashes';
import '../Pulse.css';

const stamp = (s: string) => new Date(s).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' });
const time = (s: string) => new Date(s).toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit' });
const filename = (s: string) => s.split(/[\\/]/).pop() ?? s;
const scriptName = (s: { script: string; event: string | null }) => [s.script, s.event].filter(Boolean).join('.');
const message = (e: unknown) => isMissingCommand(e) ? pulseUnavailable : e instanceof Error ? e.message : String(e);
const phases = { idle: 'перед запуском', 'waiting-log': 'ждём журнал', 'main-menu': 'главное меню', loading: 'загрузка сейва', saving: 'сохранение', playing: 'игра', ended: 'закончена' };
const signalLevels = { info: 'Заметка', warning: 'Внимание', danger: 'Опасность' };
const health = { ok: 'В порядке', warning: 'Есть замечания', bad: 'Нужна проверка', unknown: 'Не проверен' };
const PAGE = 6;

/** Constant DOM size: three paths and three mark paths even for 1 440 minutes. */
export function MinuteStrip({ minutes }: { minutes: PulseMinute[] }) {
  const [point, setPoint] = useState<number | null>(null);
  const data = useMemo(() => {
    const rows = minutes.slice(-1440), keys = ['lines', 'errors', 'dumps'] as const;
    const width = Math.max(1, rows.length - 1);
    return { rows, paths: keys.map((key, band) => {
      const max = Math.max(1, ...rows.map(row => row[key]));
      return { key, max, d: rows.map((row, i) => `${i ? 'L' : 'M'}${(i * 1000 / width).toFixed(1)},${(band * 36 + 29 - row[key] / max * 25).toFixed(1)}`).join(' ') };
    }), marks: (['load', 'save', 'crash'] as const).map(mark => ({ mark, d: rows.flatMap((row, i) => row.marks.includes(mark) ? [`M${(i * 1000 / width).toFixed(1)},0v108`] : []).join(' ') })) };
  }, [minutes]);
  const index = point === null ? data.rows.length - 1 : Math.min(point, data.rows.length - 1), selected = data.rows[index];
  if (!selected) return <p className="pp-muted">Минуты появятся после начала журнала этой игры.</p>;
  return <figure className="pp-strip" data-testid="pulse-minutes"><figcaption><b>По минутам</b><span>Отдельная шкала для каждого ряда · последние {data.rows.length} мин</span></figcaption>
    <div className="pp-strip-labels"><span>Строки <b>{num(data.paths[0].max)}</b></span><span>Ошибки в игре <b>{num(data.paths[1].max)}</b></span><span>Дампы <b>{num(data.paths[2].max)}</b></span></div>
    <svg viewBox="0 0 1000 108" preserveAspectRatio="none" role="img" aria-label={`Строки, ошибки и дампы за ${data.rows.length} минут; метки загрузок, сохранений и вылета`} onPointerMove={e => { const rect = e.currentTarget.getBoundingClientRect(); setPoint(Math.max(0, Math.min(data.rows.length - 1, Math.round((e.clientX - rect.left) / rect.width * (data.rows.length - 1))))); }}>
      {[29, 65, 101].map(y => <path key={y} d={`M0,${y}H1000`} className="pp-strip-grid" />)}
      {data.marks.map(({ mark, d }) => <path key={mark} d={d} className={`pp-mark pp-mark-${mark}`} />)}
      {data.paths.map(({ key, d }) => <path key={key} d={d} className={`pp-line pp-line-${key}`} />)}
    </svg>
    <input type="range" aria-label="Минута журнала" min="0" max={data.rows.length - 1} value={index} onChange={e => setPoint(Number(e.target.value))} />
    <div className="pp-strip-times"><time>{stamp(data.rows[0].at)}</time><time>{stamp(data.rows[data.rows.length - 1].at)}</time></div>
    <div className="pp-minute-readout"><b>{time(selected.at)}</b><span>{num(selected.lines)} {plural(selected.lines, 'строка', 'строки', 'строк')} · {num(selected.errors)} {plural(selected.errors, 'ошибка', 'ошибки', 'ошибок')} · {num(selected.dumps)} {plural(selected.dumps, 'дамп', 'дампа', 'дампов')}</span><span>{selected.marks.map(mark => ({ load: '↓ загрузка', save: '↑ сохранение', crash: '× вылет' })[mark]).join(' · ')}</span></div>
    <div className="pp-legend"><span className="pp-load">↓ Загрузка</span><span className="pp-save">↑ Сохранение</span><span className="pp-crash">× Вылет</span></div>
  </figure>;
}

function ScriptLists({ holders, errors, compare }: { holders: PulseScript[]; errors: PulseScript[]; compare: boolean }) {
  return <div className="pp-columns"><section className="pp-panel"><h3>Что держит Papyrus <span>{holders.length}</span></h3>
    {!holders.length && <p className="pp-muted">Держатели не обнаружены в доступных дампах и сейвах.</p>}
    {holders.slice(0, 50).map((row, i) => <article className={`pp-script ${i === 0 ? 'pp-biggest' : ''}`} key={`${row.script}:${row.event}`}>
      <div className="pp-row"><code>{scriptName(row)}</code>{i === 0 && <b className="pp-tag">Главный в очереди</b>}</div><p>{row.mod || 'Мод не определён'}</p>
      <div className="pp-script-stats"><b>{num(row.dumps)} дампов · {Math.round(row.dumpShare * 100)} %</b><span>В последнем сейве: {row.suspended === null ? 'нет данных' : `${num(row.suspended)} приостановлено`}</span></div>
      <div className="pp-share" aria-hidden="true"><i style={{ width: `${Math.max(0, Math.min(1, row.dumpShare)) * 100}%` }} /></div>
    </article>)}
  </section><section className="pp-panel"><h3>Ошибки скриптов <span>{errors.length}</span></h3>
    {!errors.length && <p className="pp-muted">Повторяющихся ошибок в игре пока нет.</p>}
    {errors.slice(0, 50).map((row, i) => <article className="pp-script" key={`${row.script}:${row.event}:${i}`}><div className="pp-row"><code>{scriptName(row)}</code>{compare && row.isNew && <b className="pp-tag">Новое</b>}</div>
      <p>{row.mod || 'Мод не определён'}</p><p>Плагин объекта: {row.plugin || 'не определён'}</p><div className="pp-script-stats"><b>{num(row.errors)} {plural(row.errors, 'ошибка', 'ошибки', 'ошибок')}</b>{row.everySec !== null && <span>каждые ~{num(row.everySec)} с</span>}</div>{row.sample && <code className="pp-sample">{row.sample}</code>}
    </article>)}<p className="pp-hint">Больше всего ошибок — не значит больше всего нагрузки. Нагрузку показывают дампы стеков и сейвы.</p>
  </section></div>;
}

function Signals({ signals, onSave }: { signals: PulseSignal[]; onSave: (file: string) => void }) {
  return <section className="pp-panel pp-signals"><h3>Сигналы <span>{signals.length}</span></h3>{!signals.length && <p className="pp-muted">Новых сигналов нет.</p>}
    {[...signals].sort((a, b) => Date.parse(b.at) - Date.parse(a.at)).slice(0, 50).map((signal, i) => <article key={`${signal.id}:${signal.at}:${i}`} className={`pp-signal pp-signal-${signal.level}`} data-signal={signal.id}>
      <div className="pp-row"><b>{signalLevels[signal.level]}</b><time>{stamp(signal.at)}</time></div><h4>{signal.title}</h4><p>{signal.detail}</p>
      {signal.scripts.length > 0 && <div className="pp-signal-scripts">{signal.scripts.map(s => <code key={s}>{s}</code>)}</div>}
      {signal.save && <button className="pp-link" onClick={() => onSave(signal.save!)}>Открыть в «Докторе сейвов» <ArrowUpRight size={14} /></button>}
    </article>)}
  </section>;
}

function Snapshots({ snapshots, onSave }: { snapshots: PulseSnapshot[]; onSave: (file: string) => void }) {
  const ordered = [...snapshots].sort((a, b) => Date.parse(a.at) - Date.parse(b.at));
  return <section className="pp-panel"><h3>Снимки сейвов <span>{ordered.length}</span></h3>{!ordered.length && <p className="pp-muted">В этой игре ещё нет прочитанных сейвов.</p>}
    <div className="pp-snapshots">{ordered.map((row, i) => {
      const previous = ordered[i - 1], same = previous?.top && row.top && scriptName(previous.top) === scriptName(row.top);
      const delta = same ? row.top!.count - previous.top!.count : null;
      return <article className="pp-snapshot" key={`${row.file}:${row.at}`}><div className="pp-row"><button className="pp-link" title={row.file} onClick={() => onSave(row.file)}>{filename(row.file).split('_')[0]}<ArrowUpRight size={14} /></button><b className={`pp-health pp-health-${row.health}`}>{health[row.health]}</b></div><time>{stamp(row.at)}</time>
        <div className="pp-snapshot-counts"><span><b>{num(row.threads)}</b> потоков</span><span><b>{num(row.suspended)}</b> приостановлено</span></div>
        {row.top ? <><code>{scriptName(row.top)} ×{num(row.top.count)}</code><p>{row.top.mod || 'Мод не определён'}</p></> : <p className="pp-muted">Зависшая очередь не обнаружена</p>}
        <p className={delta !== null && delta > 0 ? 'pp-trend-up' : 'pp-muted'}>{delta === null ? 'Начальная точка сравнения' : `Очередь: ×${previous.top!.count} → ×${row.top!.count} (${delta > 0 ? '+' : ''}${delta})`}</p>
      </article>;
    })}</div>
  </section>;
}

function LoggingBlock() {
  const { instance, game, setToast } = useApp();
  const [value, setValue] = useState<PapyrusLogging | null>(null), [error, setError] = useState(''), [revision, setRevision] = useState(0);
  const [plan, setPlan] = useState<PapyrusLoggingPlan | null>(null), [busy, setBusy] = useState(false), [trace, setTrace] = useState('keep');
  const lock = useRef(false), alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  useEffect(() => { let active = true; setError(''); void api.getPapyrusLogging().then(row => { if (active) setValue(row); }).catch(e => { if (active) { if (isMissingCommand(e)) setValue(unknownLogging()); else setError(message(e)); } }); return () => { active = false; }; }, [revision]);
  const prepare = async (logging: boolean) => {
    if (lock.current) return;
    lock.current = true; setBusy(true); setError('');
    try { const p = await api.planPapyrusLogging(logging, trace === 'keep' ? null : trace === 'on'); if (alive.current) setPlan(p); }
    catch (e) { if (alive.current) setError(message(e)); }
    finally { lock.current = false; if (alive.current) setBusy(false); }
  };
  const confirm = async () => {
    if (!plan || plan.blocked || lock.current) return;
    lock.current = true; setBusy(true); setError('');
    try {
      const fresh = await api.planPapyrusLogging(plan.want.logging, plan.want.trace);
      if (!alive.current) return;
      if (JSON.stringify(fresh) !== JSON.stringify(plan)) { setPlan(fresh); setError('План изменился. Проверьте его и подтвердите ещё раз.'); return; }
      const updated = await api.setPapyrusLogging(plan.want.logging, plan.want.trace);
      if (alive.current) { setValue(updated); setPlan(null); setToast(apiMode === 'mock' ? 'Демо: состояние журнала изменено в памяти.' : 'Настройка журнала Papyrus сохранена.'); }
    } catch (e) { if (alive.current) setError(message(e)); }
    finally { lock.current = false; if (alive.current) setBusy(false); }
  };
  const blocked = game.state === 'running' || game.state === 'preparing' || instance?.mo2Running;
  const errorView = error && <div className="pp-error" role="alert">{error}<button className="pp-link" disabled={busy} onClick={() => { setError(''); setRevision(n => n + 1); }}>Повторить чтение</button></div>;
  return <section className="pp-panel pp-logging" data-testid="papyrus-logging"><div className="pp-row"><h3>Журнал Papyrus</h3><ShieldCheck size={18} /></div>
    {value ? <><div className="pp-row"><b className="pp-logging-state">{value.logging === null ? 'Состояние неизвестно' : value.logging ? 'Включён' : 'Выключен'}</b><span className="pp-muted">Trace: {value.trace === null ? 'неизвестно' : value.trace ? 'включён' : 'выключен'}</span></div>
      <p>{value.note}</p>{value.decidedBy && <p>Определяет: <b>{value.decidedBy}</b></p>}
      {value.chain.length > 0 && <details><summary>Цепочка настроек · {value.chain.length}</summary><ol className="pp-chain">{value.chain.map((link, i) => <li key={`${link.file}:${i}`}><b>{link.mod || ({ profile: 'Профиль', 'my-games': 'My Games', 'plugin-ini': 'INI плагина', 'papyrus-tweaks': 'Papyrus Tweaks' })[link.kind]}</b><code>{link.file}</code><p>{Object.entries(link.values).map(([key, v]) => `${key}=${v}`).join(' · ')}</p></li>)}</ol></details>}
      {value.logDir && <p className="pp-path">{value.logDir}</p>}
      <div className="pp-logging-actions"><label>Debug.Trace<select aria-label="Debug.Trace" disabled={busy} value={trace} onChange={e => setTrace(e.target.value)}><option value="keep">Не менять</option><option value="on">Включить</option><option value="off">Выключить</option></select></label>
        <button className="button" disabled={busy || value.logging === null} onClick={() => void prepare(true)}>Включить</button><button className="button" disabled={busy || value.logging === null} onClick={() => void prepare(false)}>Выключить</button></div>
      <p className="pp-muted">Сначала покажем план и резервную копию. Изменения — только после вашего подтверждения.</p></> : !error && <p role="status">Читаем цепочку настроек…</p>}
    {!plan && errorView}
    {plan && <Modal title="Изменить журнал Papyrus?" subtitle="ПЛАН ИЗМЕНЕНИЯ" onClose={() => { if (!busy) { setPlan(null); setError(''); } }} className="pp-plan-dialog"><div className="pp-plan" data-testid="papyrus-logging-plan">
      <h3>{plan.want.logging ? 'Включить журнал' : 'Выключить журнал'}</h3><p>Trace: {plan.want.trace === null ? 'не менять' : plan.want.trace ? 'включить' : 'выключить'}</p>
      <dl><dt>Действие</dt><dd>{({ 'profile-ini': 'Изменить INI профиля', 'my-games-ini': 'Изменить INI в My Games', 'override-mod': 'Создать свой мод DXMod с копией INI', nothing: 'Изменения не нужны' })[plan.action]}</dd><dt>Файл</dt><dd><code>{plan.file || 'Не изменяется'}</code></dd><dt>Резервная копия</dt><dd>{plan.backup || 'Не требуется'}</dd></dl>
      {plan.warnings.length > 0 && <ul>{plan.warnings.map((w, i) => <li key={i}>{w}</li>)}</ul>}
      {(plan.blocked || blocked) && <p className="pp-error" role="status">{plan.blocked || 'Закройте Skyrim и MO2 перед изменением журнала.'}</p>}{errorView}
    </div><footer><button className="button" disabled={busy} onClick={() => { setPlan(null); setError(''); }}>Отмена</button><button className="button primary" disabled={busy || !!plan.blocked || !!blocked || plan.action === 'nothing'} onClick={() => void confirm()}>{busy ? 'Проверяем…' : 'Подтвердить изменение'}</button></footer></Modal>}
  </section>;
}

export function PulseScreen({ onSave, onTimeline }: { onSave: (file: string) => void; onTimeline: (target: TimelineTarget) => void }) {
  const { instance, run, setToast } = useApp();
  const [state, setState] = useState<PulseState | null>(null), [error, setError] = useState(''), [revision, setRevision] = useState(0);
  const [mode, setMode] = useState<'live' | 'sessions'>('live'), [sessions, setSessions] = useState<PulseSessionSummary[]>([]), [more, setMore] = useState(true), [listing, setListing] = useState(false), [listError, setListError] = useState('');
  const [detail, setDetail] = useState<PulseSessionDetail | null>(null), [detailError, setDetailError] = useState(''), [detailLoading, setDetailLoading] = useState(false), [selectedId, setSelectedId] = useState<string | null>(null), [compare, setCompare] = useState(false);
  const request = useRef(0), listLock = useRef(false), alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; request.current++; }; }, []);
  useEffect(() => {
    let active = true, sawEvent = false; setError('');
    const off = api.onPulse(row => { if (active) { sawEvent = true; setState(row); } });
    void api.getPulse().then(row => { if (active && !sawEvent) setState(row); }).catch(e => { if (active) { if (isMissingCommand(e)) setState(emptyPulse(pulseUnavailable)); else setError(message(e)); } });
    return () => { active = false; off(); };
  }, [revision]);
  const load = async (before: string | null = null) => {
    if (listLock.current) return;
    listLock.current = true; setListing(true); setListError('');
    try { const rows = await api.listPulseSessions({ limit: PAGE, before }); if (alive.current) { setSessions(previous => before ? [...new Map([...previous, ...rows].map(row => [row.id, row])).values()] : rows); setMore(rows.length === PAGE); } }
    catch (e) { if (alive.current) setListError(message(e)); }
    finally { listLock.current = false; if (alive.current) setListing(false); }
  };
  useEffect(() => { void load(); }, []);
  const open = async (id: string) => {
    const ticket = ++request.current; setSelectedId(id); setDetail(null); setDetailLoading(true); setDetailError(''); setCompare(false);
    try { const row = await api.getPulseSession(id); if (alive.current && ticket === request.current) setDetail(row); }
    catch (e) { if (alive.current && ticket === request.current) setDetailError(message(e)); }
    finally { if (alive.current && ticket === request.current) setDetailLoading(false); }
  };
  const old = state?.message === pulseUnavailable;
  return <section className="pp-screen" aria-label="Пульс Papyrus"><div className="pp-toolbar"><div><span className="pp-eyebrow">ДВИЖОК СКРИПТОВ · PAPYRUS</span><p>Нагрузка, очереди и сейвы вашей игры.</p></div><Activity size={24} /></div>
    <div className="pp-tabs" role="tablist" aria-label="Режим Пульса"><button role="tab" aria-selected={mode === 'live'} onClick={() => setMode('live')}><Activity size={15} />Сейчас</button><button role="tab" aria-selected={mode === 'sessions'} onClick={() => setMode('sessions')}><History size={15} />Прошлые игры</button></div>
    <div className="pp-scroll" key={mode}>
      {error && <div className="pp-error" role="alert">{error}<button className="pp-link" onClick={() => setRevision(n => n + 1)}>Повторить</button></div>}
      {old && <div className="pp-panel pp-unavailable" role="status" data-testid="pulse-unavailable"><Activity size={24} /><h3>{pulseUnavailable}</h3><p>Текущая версия ядра ещё не передаёт данные Пульса.</p></div>}
      {mode === 'live' ? <>
        {!state && !error && <p role="status">Читаем Пульс Papyrus…</p>}
        {state && !old && <><section className={`pp-live pp-${state.level}`} data-testid="pulse-live"><div className="pp-row"><span className="pp-eyebrow">{state.phase === 'idle' ? 'ПЕРЕД ИГРОЙ' : state.phase === 'ended' ? 'ПОСЛЕДНЯЯ ИГРА' : 'ТЕКУЩАЯ ИГРА'}</span><span className="pp-phase">{phases[state.phase]}</span></div>
          <h2><i />{pulseLevels[state.level]}</h2><div className="pp-row pp-source"><span>{state.levelSource === 'both' ? 'по журналу и по сейву' : state.levelSource === 'log' ? 'по журналу' : state.levelSource === 'save' ? 'по сейву' : 'источник пока неизвестен'}{state.logging === 'off' && ' · журнал выключен'}</span><span>{state.live ? 'Обновляется во время игры' : state.phase === 'idle' ? 'Оценка перед запуском' : 'Данные после игры'}</span></div>
          <p>{state.message}</p>{state.startedAt && <p className="pp-muted">Начало: {stamp(state.startedAt)} · {instance?.activeProfile}</p>}
          {state.launchedBy === 'other' && <p className="pp-hint">Игра запущена не из DXMod: «Пульс» читает журнал, но не знает, с каким профилем она запущена; моды показаны по текущей сборке.</p>}
          <div className="pp-rates" aria-label="Темп за последние 5 минут"><div><strong>{state.phase === 'idle' || state.phase === 'waiting-log' ? '—' : num(state.rates.linesPerMin)}</strong><span>строк / мин</span></div><div><strong>{state.phase === 'idle' || state.phase === 'waiting-log' ? '—' : num(state.rates.errorsPerMin)}</strong><span>ошибок / мин</span></div><div><strong>{state.phase === 'idle' || state.phase === 'waiting-log' ? '—' : num(state.rates.dumpsPerMin)}</strong><span>дампов / мин</span></div></div><p className="pp-muted">Последние 5 минут · только фаза «игра», без шума загрузки</p>
        </section>
        <Signals signals={state.signals} onSave={onSave} />
        <section className="pp-panel"><MinuteStrip minutes={state.minutes} /></section>
        <ScriptLists holders={state.holders} errors={state.errors} compare={false} />
        <Snapshots snapshots={state.snapshots} onSave={onSave} /></>}
      </> : <>
        <div className="pp-row pp-history-heading"><h3>{selectedId ? 'Подробности игры' : 'История Пульса'}</h3><button className="pp-link" disabled={listing} onClick={() => void load()}><RefreshCw size={14} />Обновить список</button></div>
        {selectedId ? <><button className="pp-link" onClick={() => { request.current++; setSelectedId(null); setDetail(null); setDetailError(''); }}><ArrowLeft size={15} />Все игры</button>
          {detailLoading && <p role="status">Читаем сеанс…</p>}{detailError && <div className="pp-error" role="alert">{detailError}<button className="pp-link" onClick={() => void open(selectedId)}>Повторить</button></div>}
          {detail && <><section className="pp-panel pp-session-detail" data-testid="pulse-session-detail"><div className="pp-row"><h3>{stamp(detail.startedAt)}</h3><b className={`pp-outcome pp-outcome-${detail.outcome}`}>{({ ok: 'Без вылета', crash: 'Вылет', unknown: 'Результат неизвестен' })[detail.outcome]}</b></div><p>{detail.profile || 'Профиль неизвестен'} · {detail.launchedBy === 'other' ? 'запущена не из DXMod' : 'DXMod'} · до {detail.endedAt ? stamp(detail.endedAt) : 'сейчас'}</p>
            <PulseBadge badge={{ sessionId: detail.id, level: detail.level, dumps: detail.dumps, topHolder: detail.topHolder ? `${scriptName(detail.topHolder)} (${detail.topHolder.mod || 'мод неизвестен'})` : null }} />
            <p>{num(detail.lines)} {plural(detail.lines, 'строка', 'строки', 'строк')} · {num(detail.errorCount)} {plural(detail.errorCount, 'ошибка', 'ошибки', 'ошибок')} · {num(detail.loads)} {plural(detail.loads, 'загрузка', 'загрузки', 'загрузок')} · {num(detail.saves)} {plural(detail.saves, 'сохранение', 'сохранения', 'сохранений')} · пик {num(detail.maxDumpsPerMin)} дампов/мин</p>
            <div className="pp-actions"><button className="button" disabled={!detail.logArchived} onClick={() => void run(async () => { await api.openPulseLog(detail.id); if (apiMode === 'mock') setToast('Демо: архивный журнал откроется в настольной версии.'); })}><FileText size={15} />Открыть журнал</button>{detail.timelineEventId && <button className="button" onClick={() => onTimeline({ eventId: detail.timelineEventId!, restore: false })}>Машина времени<ArrowUpRight size={14} /></button>}</div>
            {!detail.logArchived && <p className="pp-muted">Архив журнала недоступен.</p>}
            <label className="pp-compare"><input type="checkbox" checked={compare} onChange={e => setCompare(e.target.checked)} />Сравнить с прошлой игрой</label>{compare && <p className="pp-comparison" data-testid="pulse-comparison">Новых видов ошибок: {detail.newErrorKinds}. {detail.newErrorKinds ? 'Они отмечены «Новое» в списке ошибок.' : 'Новых видов ошибок не обнаружено.'}</p>}
            {detail.loadNoise.map((noise, i) => <p className="pp-hint" key={i}>Загрузка сейва: {num(noise.entries)} строк за {noise.seconds} с — обычный шум загрузки.</p>)}
          </section><section className="pp-panel"><MinuteStrip minutes={detail.minutes} /></section><ScriptLists holders={detail.holders} errors={detail.errors} compare={compare} /><Signals signals={detail.signals} onSave={onSave} /><Snapshots snapshots={detail.snapshots} onSave={onSave} /></>}
        </> : <>
          {listError && <div className="pp-error" role="alert">{listError}<button className="pp-link" onClick={() => void load(sessions[sessions.length - 1]?.startedAt ?? null)}>Повторить</button></div>}
          <div className="pp-sessions">{sessions.map(row => <article key={row.id} className="pp-session-row" data-session={row.id}><button className="pp-session-open" onClick={() => void open(row.id)} aria-label={`Открыть игру ${stamp(row.startedAt)}`}><div className="pp-row"><time>{stamp(row.startedAt)}</time><b className={`pp-outcome pp-outcome-${row.outcome}`}>{({ ok: 'Без вылета', crash: 'Вылет', unknown: 'Неизвестно' })[row.outcome]}</b></div><PulseBadge badge={{ sessionId: row.id, level: row.level, dumps: row.dumps, topHolder: row.topHolder ? `${scriptName(row.topHolder)} (${row.topHolder.mod || 'мод неизвестен'})` : null }} /><span className="pp-muted">{row.profile || 'Профиль неизвестен'} · {num(row.errorCount)} {plural(row.errorCount, 'ошибка', 'ошибки', 'ошибок')} · Подробности <ArrowUpRight size={12} /></span></button>{row.timelineEventId && <button className="pp-link pp-session-timeline" onClick={() => onTimeline({ eventId: row.timelineEventId!, restore: false })}>Событие в «Машине времени»<ArrowUpRight size={13} /></button>}</article>)}</div>
          {listing && <p role="status">Читаем историю…</p>}{!listing && !listError && !sessions.length && <p className="pp-muted">Прошлых игр пока нет.</p>}{more && sessions.length > 0 && <button className="button pp-more" disabled={listing} onClick={() => void load(sessions[sessions.length - 1]!.startedAt)}>Ещё игры</button>}
        </>}
      </>}
      <LoggingBlock />
    </div>
  </section>;
}
