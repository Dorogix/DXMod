import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { AlertTriangle, Check, FolderOpen, LoaderCircle, Play, Shirt, Trash2 } from 'lucide-react';
import { api, openLocalPath } from '../api';
import type { ModRow, TryOnHistoryItem, TryOnKeepPlan, TryOnPlan, TryOnResult, TryOnSource, TryOnState } from '../api/contract';
import { idleTryOn, tryOnDuration, tryOnReason, tryOnRole, tryOnUnavailable } from '../api/tryOnCompat';
import { dedupGB } from '../api/dedupCompat';
import { countText } from '../format';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import { UpdateDiff } from './UpdateDiff';
import '../TryOn.css';

type TryOnContextValue = { state: TryOnState; open: (source: TryOnSource) => void; decide: () => void; launch: () => void; launchPending: boolean; destination: 'Примерочная' | 'Вылеты' | null; navigate: (tab: 'Примерочная' | 'Вылеты' | null) => void; installer: string | null; setInstaller: (path: string | null) => void; error: string };
const Context = createContext<TryOnContextValue>(null!);
export const useTryOn = () => useContext(Context);
const busyPhase = (s: TryOnState) => ['preparing', 'launching', 'running', 'keeping', 'discarding', 'recovering'].includes(s.phase);
const phases: Record<TryOnState['phase'], string> = { idle: 'Нет активной примерки', preparing: 'Подготовка', ready: 'Можно играть', launching: 'Запуск игры', running: 'Идёт примерка', deciding: 'Ждёт вашего решения', keeping: 'Оставляем мод', discarding: 'Выбрасываем примерку', recovering: 'Восстановление после прерывания' };
export function TryOnProvider({ children }: { children: ReactNode }) {
  const app = useApp();
  const [state, setState] = useState<TryOnState>(idleTryOn);
  const [source, setSource] = useState<TryOnSource | null>(null);
  const [decision, setDecision] = useState(false);
  const [result, setResult] = useState<TryOnResult | null>(null);
  const [destination, navigate] = useState<TryOnContextValue['destination']>(null);
  const [installer, setInstaller] = useState<string | null>(null);
  const [error, setError] = useState('');
  const [launchPending, setLaunchPending] = useState(false);
  const launchRequest = useRef({ pending: false, waiting: false, state });
  const latest = useRef('');
  useEffect(() => {
    setSource(null); setDecision(false); setResult(null); setError(''); setState(idleTryOn()); latest.current = '';
    launchRequest.current = { pending: false, waiting: false, state: idleTryOn() }; setLaunchPending(false);
    if (!app.instance) return;
    return api.onTryOn(s => {
      const request = launchRequest.current;
      if (request.waiting && (busyPhase(s) || s.phase === 'idle' || s.id !== request.state.id || s.runs.length !== request.state.runs.length)) { request.pending = false; request.waiting = false; setLaunchPending(false); }
      request.state = s;
      setState(s); const token = `${s.id}:${s.phase}:${s.runs.length}`; if (s.phase === 'deciding' && token !== latest.current) setDecision(true); latest.current = token;
    });
  }, [app.instance?.path, app.instance?.activeProfile]);
  const launch = () => {
    const request = launchRequest.current;
    if (request.pending || busyPhase(request.state)) return;
    const before = request.state;
    const awaitingState = () => !busyPhase(request.state) && request.state.phase !== 'idle' && request.state.id === before.id && request.state.runs.length === before.runs.length;
    request.pending = true; setLaunchPending(true);
    void api.tryOnLaunch().then(() => { request.waiting = awaitingState(); }).catch(e => {
      const message = String(e instanceof Error ? e.message : e);
      if (/примерка уже запускается/i.test(message)) request.waiting = awaitingState();
      else app.setError(message);
    }).finally(() => {
      if (!request.waiting) { request.pending = false; if (launchRequest.current === request) setLaunchPending(false); }
    });
  };
  const closePlan = () => { if (source && source.kind !== 'mod' && source.fomodSession) void api.fomodCancel(source.fomodSession).catch(e => app.setError(String(e))); setSource(null); };
  const open = useCallback((s: TryOnSource) => { setResult(null); setSource(s); }, []);
  return <Context.Provider value={{ state, open, decide: () => setDecision(true), launch, launchPending, destination, navigate, installer, setInstaller, error }}>
    {children}
    {source && <TryOnStart key={JSON.stringify(source)} source={source} onClose={closePlan} onStarted={() => { setSource(null); navigate('Примерочная'); }} />}
    {decision && state.active && <TryOnDecision state={state} onClose={() => setDecision(false)} onResult={r => { setResult(r); setDecision(false); navigate('Примерочная'); }} onCrash={() => { setDecision(false); navigate('Вылеты'); }} />}
    {result && <Modal title={result.ok ? 'Примерка завершена' : 'Решение не применено'} subtitle="ПРИМЕРОЧНАЯ" onClose={() => setResult(null)} className="to-modal"><div className="to-result" data-testid="tryon-result"><Check size={28} /><p>{result.message}</p>{result.archived && <button className="button" onClick={() => void app.run(() => openLocalPath(result.archived!))}><FolderOpen size={16} />Открыть папку</button>}<button className="button primary" onClick={() => setResult(null)}>Готово</button></div></Modal>}
  </Context.Provider>;
}

function TryOnStart({ source, onClose, onStarted }: { source: TryOnSource; onClose: () => void; onStarted: () => void }) {
  const app = useApp(); const ctx = useTryOn();
  const [plan, setPlan] = useState<TryOnPlan | null>(null), [error, setError] = useState(''), [working, setWorking] = useState(false);
  const starting = useRef(false);
  const [ticks, setTicks] = useState<number[]>([]), [save, setSave] = useState<string | null>(null), [pandora, setPandora] = useState(false);
  // «Безопасное обновление» part 4: an update's try-on shows «Что изменится»; a risky one starts only after «Понимаю».
  const [updateOk, setUpdateOk] = useState(source.kind !== 'update');   // an update waits for the card's answer
  useEffect(() => { let active = true; void api.planTryOn(source).then(p => { if (active) { setPlan(p); setTicks(p.suggestions.filter(s => s.checked).map(s => s.modId)); setSave(p.defaultSave); } }).catch(e => { if (active) setError(String(e.message || e)); }); return () => { active = false; }; }, [source]);
  const requiredOff = plan?.suggestions.some(s => s.role === 'requirement' && !ticks.includes(s.modId));
  const fullSlots = (plan?.slots.full ?? 0) + (plan?.suggestions.reduce((total, s) => {
    const count = plan.items.find(i => i.modId === s.modId)?.plugins.filter(p => !p.light).length ?? 0;
    return total + (Number(ticks.includes(s.modId)) - Number(s.checked)) * (s.role === 'instead' ? -count : count);
  }, 0) ?? 0);
  const start = async () => { if (!plan || starting.current || !updateOk) return; starting.current = true; setWorking(true); setError(''); try { await api.startTryOn({ source, save, requirements: plan.suggestions.filter(s => s.role === 'requirement' && ticks.includes(s.modId)).map(s => s.modId), instead: plan.suggestions.filter(s => s.role === 'instead' && ticks.includes(s.modId)).map(s => s.modId), pandora }); onStarted(); } catch (e) { setError(String(e instanceof Error ? e.message : e)); } finally { starting.current = false; setWorking(false); } };
  return <Modal title={plan ? `Примерить «${plan.title}»` : 'Готовим план примерки'} subtitle="ОТДЕЛЬНЫЙ ПРОФИЛЬ · ВАШ ВЫБОР ПОСЛЕ ИГРЫ" onClose={() => { if (!working) onClose(); }} wide className="to-modal">
    <div className="to-dialog-body">
      <p className="to-explain">DXMod создаст отдельный профиль «DXMod — Примерочная» — копию «{app.instance?.activeProfile}» с этим модом. Ваш профиль, сохранения, INI, файлы модов и Overwrite не меняются: игра увидит копию Overwrite, а всё, что она запишет, останется в примерочной.</p>
      <p className="to-shared">Журналы SKSE и Papyrus общие; настройки, которые моды пишут прямо в «Мои документы» (например, OStim), DXMod сохраняет перед игрой и возвращает после. Не запускайте эту примерку из MO2.</p>
      {error && <p className="to-banner" role="alert">{error}</p>}
      {!plan && !error && <p role="status">Читаем набор, сохранения и проверяем ограничения…</p>}
      {plan && <>
        {requiredOff && <p className="to-banner" role="alert">Мод не работает без выбранных требований — включите их на время примерки.</p>}
        {plan.warnings.map(w => <p className="to-banner" key={w}>{w}</p>)}
        {plan.blocked && <p className="to-banner" role="alert"><AlertTriangle size={18} />{plan.blocked}</p>}
        {plan.update && source.kind === 'update' && <>
          <p className="to-banner" data-testid="tryon-update">Примерка обновления: новая версия встанет вместо «{plan.update.displayName ?? plan.update.name}»{plan.update.versionFrom || plan.update.versionTo ? ` (${plan.update.versionFrom ?? 'версия не указана'} → ${plan.update.versionTo ?? 'версия не указана'})` : ''} только в примерочной. Ваш профиль не меняется, пока вы не нажмёте «Оставить обновление».</p>
          <UpdateDiff archive={source.archive} modId={plan.update.modId} modName={plan.update.displayName ?? plan.update.name} fomodSession={source.fomodSession} onReady={setUpdateOk} />
        </>}
        {plan.installedAs && <div className="to-banner">Этот архив, похоже, уже установлен как «{plan.installedAs.name}» (тот же мод Nexus, версия {plan.installedAs.version}).<button className="button" disabled={plan.installedAs.enabled} onClick={() => ctx.open({ kind: 'mod', modId: plan.installedAs!.modId })}>Примерить установленный мод</button>{source.kind === 'archive' && <button className="button" data-testid="tryon-as-update" onClick={() => ctx.open({ kind: 'update', archive: source.archive, fomodSession: source.fomodSession, modId: plan.installedAs!.modId })}>Примерить как обновление</button>}{plan.installedAs.enabled && <span>Мод уже включён — примерять нечего.</span>}</div>}
        <div className="to-plan-grid"><section><h3>Набор примерки</h3>{plan.items.filter(i => i.role === 'tried').map(i => <article className="to-set" key={`${i.role}:${i.name}`}><Shirt size={20} /><div><b>{i.displayName}</b><p>{i.placement}</p><small>{i.plugins.map(p => `${p.name} · ${p.light ? 'ESL' : 'полный'}`).join(' · ') || 'Без плагинов'}</small></div></article>)}{plan.items.filter(i => i.role === 'instead' && !plan.suggestions.some(s => s.modId === i.modId)).map(i => <p className="to-fixed-instead" key={`fixed:${i.name}`}>Выключен на время примерки: «{i.displayName}» — новая версия занимает его место.</p>)}{plan.suggestions.map(s => <label className="to-check" key={`${s.role}:${s.modId}`}><input type="checkbox" checked={ticks.includes(s.modId)} disabled={working} onChange={e => setTicks(v => e.target.checked ? [...v, s.modId] : v.filter(id => id !== s.modId))} /><span><b>{s.role === 'requirement' ? 'Нужен для работы' : 'Вместо'}: «{s.name}»</b><small>{s.reason} · {s.role === 'instead' ? 'выключить' : 'включить'} на время примерки</small></span></label>)}</section>
          <section className="to-slots"><h3>Место для плагинов</h3><b>Полных плагинов будет {fullSlots} из {plan.slots.fullMax}</b><div role="meter" aria-label="Полные плагины" aria-valuenow={fullSlots} aria-valuemax={254} className={fullSlots > 254 ? 'over' : ''}><i style={{ width: `${Math.min(100, fullSlots / 254 * 100)}%` }} /></div><p>Лёгких: {plan.slots.light.toLocaleString('ru-RU')} из 4 096</p><small>В вашем профиле занято {app.limits?.full ?? "—"} из {plan.slots.fullMax} полных слотов. Игра не загрузит лишние.</small></section></div>
        {plan.issues.map(issue => <article key={issue.id} className={`to-issue ${issue.severity}`}><b>{issue.severity === 'error' ? 'Ошибка' : issue.severity === 'warning' ? 'Предупреждение' : 'Заметка'} · {issue.title}</b><p>{issue.detail}</p></article>)}
        {plan.generators.map(g => <article className="to-generator" key={g.tool}><h3>{g.tool === 'pandora' ? 'Pandora' : g.tool}</h3><p>{g.text}</p>{g.build && <label className="to-check"><input type="checkbox" checked={pandora} disabled={working || !!g.build.blocked} onChange={e => setPandora(e.target.checked)} /><span>Собрать Pandora для примерки (≈ {g.build.estimateSec ?? 50} с)<small>{g.build.blocked || 'Вывод основного профиля не меняется. Сборка начнётся при подготовке примерки.'}</small></span></label>}</article>)}
        <h3>Играть с сохранения</h3><p>DXMod положит в примерочную копию выбранного сейва.</p><div className="to-save-list" role="radiogroup" aria-label="Сохранение для примерки"><label className={`to-save ${save === null ? 'selected' : ''}`}><input type="radio" name="tryon-save" checked={save === null} disabled={working} onChange={() => setSave(null)} /><b>Новая игра</b><small>Начать с пустой папкой сейвов</small></label>{plan.saves.map(s => <label key={s.file} className={`to-save ${save === s.file ? 'selected' : ''}`}><input type="radio" name="tryon-save" checked={save === s.file} disabled={working} onChange={() => setSave(s.file)} /><b>{s.name} · {s.character ?? 'Герой'}</b><span>ур. {s.level ?? '—'} · {s.location ?? 'Место неизвестно'}</span><small>{new Date(s.time).toLocaleString('ru-RU')} · {dedupGB(s.sizeBytes)}</small></label>)}</div>
        <p className="to-cost">Подготовка: копия Overwrite и сохранения{source.kind !== 'mod' ? ', распаковка архива' : ''}. Нужно {dedupGB(plan.needsBytes)}, свободно {dedupGB(plan.freeBytes)}.</p>
      </>}
      {working && <TryOnProgress state={ctx.state} />}
    </div><footer><button className="button" disabled={working} onClick={onClose}>Отмена</button><button className="button primary" disabled={working || !plan || !!plan.blocked || !!plan.installedAs || !updateOk || requiredOff || fullSlots > 254 || plan.slots.light > 4096 || plan.issues.some(i => i.severity === 'error')} aria-busy={working} onClick={() => void start()}>{working ? <LoaderCircle className="to-spinner" size={16} /> : <Shirt size={16} />}{working ? 'Готовим примерку…' : plan?.update ? 'Примерить обновление' : 'Начать примерку'}</button></footer>
  </Modal>;
}

export function TryOnProgress({ state }: { state: TryOnState }) {
  const { tasks } = useApp(); const task = tasks.find(t => /примероч|примерк/i.test(t.title) && !t.outcome);
  const match = state.message.match(/(\d+)\s*%/);
  const progress = task?.progress ?? (match ? Number(match[1]) / 100 : null);
  return <div className="to-progress" role="status"><LoaderCircle size={18} /><div><b>{phases[state.phase]}</b><p>{task?.detail || state.message}</p><progress aria-label="Подготовка примерки" max={1} {...(progress === null ? {} : { value: progress })} /></div></div>;
}

function TryOnDecision({ state: s, onClose, onResult, onCrash }: { state: TryOnState; onClose: () => void; onResult: (r: TryOnResult) => void; onCrash: () => void }) {
  const ctx = useTryOn();
  const [plan, setPlan] = useState<TryOnKeepPlan | null>(null), [error, setError] = useState(''), [working, setWorking] = useState<'keep' | 'discard' | null>(null);
  const finishing = useRef(false), replay = useRef(false);
  const disabled = !!working || ctx.launchPending || busyPhase(s);
  useEffect(() => { if (replay.current && (s.phase === 'launching' || s.phase === 'running')) onClose(); }, [s.phase, onClose]);
  const [saves, setSaves] = useState<string[]>([]), [files, setFiles] = useState<string[]>([]), [name, setName] = useState(''), [section, setSection] = useState('');
  useEffect(() => { let active = true; if (busyPhase(s)) return; void api.planKeepTryOn().then(p => { if (active) { setPlan(p); setName(p.name ?? ''); setSection(p.section ?? ''); setFiles(p.files.filter(f => f.suggested && !f.changed).map(f => f.path)); } }).catch(e => { if (active) setError(String(e.message || e)); }); return () => { active = false; }; }, [s.id, s.phase]);
  const finish = async (keep: boolean) => { if (finishing.current || disabled) return; finishing.current = true; setWorking(keep ? 'keep' : 'discard'); setError(''); try { onResult(keep ? await api.keepTryOn({ copySaves: saves, carryFiles: files, ...(plan?.name !== null ? { name: name.trim(), section: section.trim() || null } : {}) }) : await api.discardTryOn()); } catch (e) { setError(String(e instanceof Error ? e.message : e)); } finally { finishing.current = false; setWorking(null); } };
  const toggle = (v: string, rows: string[], set: (v: string[]) => void) => set(rows.includes(v) ? rows.filter(f => f !== v) : [...rows, v]);
  return <Modal title={`Примерка «${s.title}»: что решаем?`} subtitle="ПОСЛЕ ИГРЫ" onClose={() => { if (!disabled) onClose(); }} wide className="to-modal">
    <div className="to-dialog-body"><div className="to-summary"><Shirt size={24} /><p>{countText(s.runs.length, 'запуск', 'запуска', 'запусков')} · {tryOnDuration(s.playedMs)} · {s.crash ? 'был вылет' : 'без вылетов'}. Новых сохранений: {s.newSaves.length}. Новых файлов: {s.files.filter(f => !f.changed).length}{s.filesTotal > s.files.length ? ` (показано ${s.files.length} из ${s.filesTotal})` : ''}.</p></div>
      {s.recovery && <p className="to-banner">{s.recovery}</p>}
      {s.crash && <section className="to-crash"><h3><AlertTriangle size={18} />Игра вылетела в {new Date(s.crash.time).toLocaleTimeString('ru-RU')}</h3><p>{s.crash.probableCause}</p>{s.crash.suspects.length ? s.crash.suspects.map(c => <p key={c.name}>«{c.mod || c.name}» · {Math.round(c.weight * 100)} % — {c.evidence}</p>) : <p>Подозреваемых модов в журнале нет.</p>}{s.crash.setSuspected && <b>Среди подозреваемых есть мод из набора примерки.</b>}{s.crash.seenBefore && <p>Такой же вылет уже был без примерки: {s.crash.seenBefore.count} раз(а), последний {new Date(s.crash.seenBefore.last).toLocaleString('ru-RU')}. Связь с примеряемым модом не доказана.</p>}<button className="button" onClick={onCrash}>Открыть во «Вылетах»</button></section>}
      {s.guardNotes.map(note => <p className="to-guard" key={note}>{note}</p>)}
      {error && <p className="to-banner" role="alert">{error}</p>}
      {busyPhase(s) ? <TryOnProgress state={s} /> : <div className={`to-decisions ${s.crash?.setSuspected ? 'discard-first' : ''}`}>
        <section className="to-keep"><h3><Check size={18} />{s.update ? 'Оставить обновление' : 'Оставить'}</h3>{!plan && !error && <p>Сверяем с текущим профилем…</p>}{plan && <>{plan.changes.map(c => <p key={c}>{c}</p>)}{s.items.map(i => <p key={`${i.role}:${i.name}`}>{i.displayName} · {i.placement}{i.plugins.length ? ` · Плагины: ${i.plugins.map(p => p.name).join(', ')}` : ''}</p>)}{plan.warnings.map(w => <p className="to-banner" key={w}>{w}</p>)}{plan.blocked && <p className="to-banner">{plan.blocked}</p>}{plan.name !== null && <div className="to-fields"><label>Имя мода<input value={name} disabled={disabled} onChange={e => setName(e.target.value)} /></label><label>Раздел<input value={section} disabled={disabled} onChange={e => setSection(e.target.value)} /></label>{plan.nameTaken && name.trim() === plan.name && <p role="alert">Мод с таким именем уже есть. Выберите другое имя.</p>}</div>}
          <h4>Перенести сохранения примерки</h4><p>В них уже записан этот мод. Занятые номера DXMod поменяет; файлы .skse переносятся вместе с сейвами.</p>{plan.saves.map(save => <label className="to-check" key={save.file}><input type="checkbox" disabled={disabled} checked={saves.includes(save.file)} onChange={() => toggle(save.file, saves, setSaves)} /><span>{save.file.split(/[\\/]/).pop()}<small>→ {save.target.split(/[\\/]/).pop()}</small></span></label>)}
          <h4>Перенести новые настройки и файлы</h4><p>Существующие файлы не заменяются. Выберите, что нужно перенести.</p>{plan.files.filter(f => !f.changed).map(f => <label className="to-check" key={f.path}><input type="checkbox" disabled={disabled} checked={files.includes(f.path)} onChange={() => toggle(f.path, files, setFiles)} /><span>{f.path}<small>{({ settings: 'Настройки', cache: 'Кэш', log: 'Журнал', 'save-data': 'Данные персонажа', other: 'Другой файл' })[f.kind]} · {dedupGB(f.bytes)}</small></span></label>)}{s.files.filter(f => f.changed).map(f => <p className="to-shared" key={f.path}>Изменён: {f.path} — остаётся в архиве примерки, перенос недоступен.</p>)}</>}
          <button className="button primary" disabled={disabled || !plan || !!plan.blocked || (plan.name !== null && (!name.trim() || (plan.nameTaken && name.trim() === plan.name)))} aria-busy={working === 'keep'} onClick={() => void finish(true)}>{working === 'keep' && <LoaderCircle className="to-spinner" size={16} />}{s.update ? 'Оставить обновление' : 'Оставить'}</button></section>
        <section className="to-discard"><h3><Trash2 size={18} />Выбросить</h3><p>Профиль «{s.realProfile}» не менялся и не изменится. Сохранения примерки DXMod не переносит: в них записаны скрипты и данные мода, и без него такие сохранения могут сломаться.</p><p>Они и новые файлы остаются в <code>dxmod\replaced\tryon\{s.id}</code> — на всякий случай.</p>{s.items.some(i => i.staged) && <p>Распакованные файлы удаляются; архив остаётся в Загрузках.</p>}<p>Копия Overwrite и временный профиль убираются.</p><button className="button" disabled={disabled || !!plan?.blocked} aria-busy={working === 'discard'} onClick={() => void finish(false)}>{working === 'discard' && <LoaderCircle className="to-spinner" size={16} />}Выбросить</button></section>
      </div>}
    </div><footer><button className="button" disabled={disabled} onClick={onClose}>Решить позже</button><button className="button" disabled={disabled || !!plan?.blocked} aria-busy={ctx.launchPending} onClick={() => { replay.current = true; ctx.launch(); }}>{ctx.launchPending ? <LoaderCircle className="to-spinner" size={15} /> : <Play size={15} />}Сыграть ещё раз</button></footer>
  </Modal>;
}

export function TryOnModChip({ mod }: { mod: ModRow }) {
  const { state } = useTryOn(); const role = mod.tryOn ?? (state.active ? state.items.find(i => i.modId === mod.id)?.role : null);
  return role ? <span className={`to-role ${role}`}>{tryOnRole[role]}</span> : null;
}
export function TryOnModButton({ mod, before }: { mod: ModRow; before?: () => void }) {
  const ctx = useTryOn(); const { tools } = useApp(); if (tryOnReason(mod, tools?.flatMap(t => t.outputMod ? [t.outputMod] : []) ?? [])) return null;
  return <button className="button small-button to-mod-action" onPointerDown={e => e.stopPropagation()} onClick={e => { e.stopPropagation(); before?.(); ctx.open({ kind: 'mod', modId: mod.id }); }}><Shirt size={14} />Примерить</button>;
}
export function TryOnStage() {
  const { state: s, launch, launchPending, decide } = useTryOn(); const [now, setNow] = useState(Date.now());
  useEffect(() => { if (s.phase !== 'running') return; setNow(Date.now()); const timer = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(timer); }, [s.phase]);
  if (!s.active) return null;
  return <div className="to-stage"><b><Shirt size={14} />ПРИМЕРКА · «{s.title}»</b><p>{s.phase === 'running' ? `Идёт примерка «${s.title}» · ${tryOnDuration(now - Date.parse(s.runs[s.runs.length - 1]?.at ?? s.startedAt!))}. Сохраняться можно: сейвы останутся в примерочной.` : 'Ваш профиль не меняется. Сохранения примерки — отдельно.'}</p><div><button disabled={launchPending || busyPhase(s)} aria-busy={launchPending || s.phase === 'launching'} onClick={launch}>{(launchPending || s.phase === 'launching') && <LoaderCircle className="to-spinner" size={14} />}Играть в примерке</button><button disabled={launchPending || busyPhase(s)} onClick={decide}>Оставить или выбросить…</button></div></div>;
}

function tryOnArchivePath(message: string) {
  return message.match(/[A-Z]:[\\/][^\r\n<>"«»]*?[\\/]replaced[\\/]tryon(?:[\\/][^\r\n<>"«»]*?)?(?=[.;,](?:\s|$)|\s+[—–]|["»]|$)/i)?.[0].trim() ?? null;
}

export function TryOnScreen() {
  const { state: s, launch, launchPending, decide, open, setInstaller } = useTryOn(); const app = useApp();
  const [query, setQuery] = useState(''), [filter, setFilter] = useState('all');
  const [history, setHistory] = useState<TryOnHistoryItem[]>([]), [downloads, setDownloads] = useState<Awaited<ReturnType<typeof api.listDownloads>>>([]), [error, setError] = useState('');
  useEffect(() => { let live = true; void Promise.all([api.listTryOnHistory(), api.listDownloads()]).then(([h, d]) => { if (live) { setHistory(h); setDownloads(d); } }).catch(e => { if (live) setError(String(e.message || e)); }); return () => { live = false; }; }, [s.active, app.instance?.path, app.instance?.activeProfile]);
  const mods = app.mods.filter(m => !m.isSeparator && !m.enabled && `${m.name} ${m.displayName}`.toLowerCase().includes(query.toLowerCase()) && (filter === 'all' || filter === 'plugin' && m.hasPlugins > 0 || filter === 'root' && m.hasRoot || filter === 'skse' && /SKSE|Fix|Conf|Lifecast/i.test(m.name) || filter === 'animation' && /ANIM|A-Pose|Pandora/i.test(m.name) || filter === 'variant' && /\d+X\d+|ENB/i.test(m.name)));
  const known = (d: typeof downloads[number]) => d.installedAs || (d.nexusModId !== null ? app.mods.find(m => m.nexusId === d.nexusModId)?.displayName : null);
  const unavailable = s.message === tryOnUnavailable;
  const idleTitle = 'Сейчас ничего не примеряется';
  const message = s.message.trim();
  const idleSummary = message.replace(/^Сейчас ничего не примеряется\s*(?:\.\s*|$)/, '');
  const idleMessage = !s.active && s.phase === 'idle' && !unavailable && idleSummary && message !== s.recovery?.trim() && idleSummary !== s.recovery?.trim() ? idleSummary : null;
  const recoveryPath = tryOnArchivePath(s.recovery ?? '');
  const messagePath = tryOnArchivePath(idleMessage ?? '');
  const outputs = app.tools?.flatMap(t => t.outputMod ? [t.outputMod] : []) ?? [];
  const reason = (mod: ModRow) => tryOnReason(mod, outputs);
  return <section className="tryon-screen"><div className="to-intro"><span className="to-eyebrow">СНАЧАЛА ПОПРОБОВАТЬ</span><h2>Новый мод. Ваш мир.</h2><p>Запусти игру с модом, не меняя свой профиль. После игры реши: оставить мод или выбросить.</p></div>
    {(error || unavailable || s.recovery) && <div className="to-banner" role="alert"><AlertTriangle size={20} />{error || s.recovery || s.message}{!error && recoveryPath && <button className="button small-button" onClick={() => void app.run(() => openLocalPath(recoveryPath))}><FolderOpen size={14} />Открыть папку</button>}</div>}
    <article className="to-active"><Shirt size={28} /><div><span className="to-eyebrow">{phases[s.phase]}</span><h3>{s.active ? s.title : idleTitle}</h3><p>{s.active ? `${countText(s.runs.length, 'запуск', 'запуска', 'запусков')} · ${tryOnDuration(s.playedMs)}${s.crash ? ' · был вылет' : ''}` : 'Выберите выключенный мод или новый архив из Загрузок.'}</p>{s.active && <p>{s.message}</p>}{idleMessage && <div className="to-idle-message" role="status"><p>{idleMessage}</p>{messagePath && <button className="button small-button" onClick={() => void app.run(() => openLocalPath(messagePath))}><FolderOpen size={14} />Открыть папку</button>}</div>}</div>{s.active && <div className="to-actions"><button className="button primary" disabled={launchPending || busyPhase(s)} aria-busy={launchPending || s.phase === 'launching'} onClick={launch}>{launchPending || s.phase === 'launching' ? <LoaderCircle className="to-spinner" size={15} /> : <Play size={15} />}Играть в примерке</button><button className="button" disabled={launchPending || busyPhase(s)} onClick={decide}>Оставить или выбросить…</button></div>}</article>
    {busyPhase(s) && <TryOnProgress state={s} />}
    {s.generators.filter(g => g.build && !g.built).map(g => <article className="to-generator" key={g.tool}><p>{g.text}</p><button className="button" disabled={busyPhase(s) || !!g.build?.blocked} onClick={() => void app.run(() => api.buildTryOnPandora())}>Собрать Pandora для примерки (≈ {g.build?.estimateSec ?? 50} с)</button></article>)}
    <div className="to-columns"><div><div className="to-section-heading"><h3>Можно примерить <span>{mods.length}</span></h3><small>Выключенные моды вашего профиля</small></div><div className="to-filters"><input aria-label="Найти мод для примерки" placeholder="Название мода…" value={query} onChange={e => setQuery(e.target.value)} /><select aria-label="Тип мода для примерки" value={filter} onChange={e => setFilter(e.target.value)}><option value="all">Все моды</option><option value="plugin">С плагином</option><option value="skse">SKSE</option><option value="animation">Анимации</option><option value="root">Root</option><option value="variant">Варианты</option></select></div>
      <div className="to-candidates">{mods.map(m => <article className={`to-candidate ${reason(m) ? 'unavailable' : ''}`} key={m.id}><div><b>{m.displayName}</b><p>{reason(m) || [m.hasPlugins ? `${m.hasPlugins} плагин(а)` : 'Без плагинов', m.hasRoot ? 'Root' : m.category, dedupGB(m.sizeBytes ?? 0)].filter(Boolean).join(' · ')}</p><TryOnModChip mod={m} /></div><button className="button small-button" disabled={unavailable || !!reason(m) || s.active} title={reason(m) ?? undefined} onClick={() => open({ kind: 'mod', modId: m.id })}><Shirt size={14} />Примерить</button></article>)}{!mods.length && <p className="to-empty">По этому запросу модов нет.</p>}</div>
      <h3>Из Загрузок</h3><div className="to-archives">{downloads.filter(d => !d.installed && !known(d)).map(d => <article className="to-candidate" key={d.path}><div><b>{d.name || d.file}</b><p>{dedupGB(d.sizeBytes)} · {d.file.includes('FOMOD') ? 'Мастер FOMOD' : 'Архив'}</p></div><button className="button small-button" disabled={unavailable || s.active} onClick={() => setInstaller(d.path)}><Shirt size={14} />Примерить</button></article>)}</div><details className="to-installed"><summary>Уже есть в сборке · {downloads.filter(d => known(d) || d.installed).length}</summary>{downloads.filter(d => known(d) || d.installed).map(d => <p key={d.path}>{d.name || d.file} — уже установлен как «{known(d) || 'мод сборки'}»</p>)}</details>
    </div><aside className="to-history"><h3>История примерок</h3>{history.map(h => <article key={h.id}><span className={`to-history-decision ${h.decision}`}>{h.decision === 'kept' ? 'Оставлен' : h.decision === 'discarded' ? 'Выброшен' : 'Прервано при подготовке'}</span><h4>{h.title}</h4><p>{new Date(h.startedAt).toLocaleString('ru-RU')}</p><p>{countText(h.runs, 'запуск', 'запуска', 'запусков')} · {tryOnDuration(h.playedMs)} · {countText(h.crashes, 'вылет', 'вылета', 'вылетов')}</p>{h.archived && <button className="button small-button" onClick={() => void app.run(() => openLocalPath(h.archived!))}><FolderOpen size={14} />Открыть папку</button>}</article>)}{!history.length && <p>Здесь появятся решения после примерок.</p>}</aside></div>
  </section>;
}
