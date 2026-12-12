import { useEffect, useRef, useState } from 'react';
import { ArrowUpRight, RefreshCw, RotateCcw } from 'lucide-react';
import { api } from '../api';
import type { RegenPlan, RegenTool, TimelineEvent } from '../api/contract';
import { regenBadge, regenBasis, regenNames, oldRegenCore } from '../api/regenCompat';
import { isMissingCommand } from '../api/preflightCompat';
import { useApp } from '../state/store';
import type { RebuildRequest } from '../state/useRegen';
import { Modal } from './Dialogs';
import { formatBytes, plural } from '../format';
import '../Regen.css';

const errorText = (e: unknown) => isMissingCommand(e) ? oldRegenCore : e instanceof Error ? e.message : String(e);
const phaseNames = { queued: 'В очереди', preparing: 'Подготовка', running: 'Сборка', verifying: 'Проверка', merging: 'Перенос вывода', done: 'Готово', failed: 'Ошибка', interrupted: 'Прервано' };

export function RegenActivity() {
  const { regen, regenError, regenUnavailable, run, refreshRegen } = useApp();
  const [pending, setPending] = useState(false);
  return <div className="regen-activity">
    {regenUnavailable && <p className="regen-banner" role="status">{oldRegenCore} Программы по-прежнему можно запускать вручную.</p>}
    {regenError && <p className="regen-banner" role="alert">{regenError}<button className="button small-button" onClick={() => void refreshRegen()}>Повторить</button></p>}
    {regen?.scanning && <p className="regen-hint" role="status">Проверяем входные данные генераторов…</p>}
    {regen?.recovery && <p className="regen-banner" role="status"><RotateCcw size={16} />{regen.recovery}</p>}
    {[regen?.running, regen?.queued].map((r, i) => r && <div className="regen-run" data-testid={i ? 'regen-queued' : 'regen-running'} key={`${i}:${r.tool}`} role="status"><RefreshCw size={17} /><div><b>{regenNames[r.tool]} · {phaseNames[r.phase]}</b><p>{r.detail}</p></div></div>)}
    {(regen?.running || regen?.queued) && <button className="button small-button" disabled={pending} onClick={() => { setPending(true); void run(async () => { try { await api.cancelRebuild(); await refreshRegen(); } finally { setPending(false); } }); }}>Отменить{regen.queued ? ' очередь' : ''}</button>}
  </div>;
}

export function GeneratorRegen({ tool, onShowMod }: { tool: RegenTool; onShowMod: (mod: string) => void }) {
  const { regen, regenUnavailable, setRegenDialog, game, instance, regenBusy, run, setToast, refreshRegen, mods } = useApp();
  const [mod, setMod] = useState('');
  const [pending, setPending] = useState(false);
  const status = regen?.items.find(s => s.tool === tool);
  if (regenUnavailable) return <p className="regen-hint">Проверка вывода: старое ядро</p>;
  if (!status) return <p className="regen-hint">{regen?.scanning || !regen ? 'Проверяем вывод…' : 'Нет данных о выводе в этом профиле.'}</p>;
  const badge = regenBadge(status), output = status.output;
  const undo = status.undo ?? { available: false, builtAt: null, reason: 'Ядро DXMod не сообщает о прежнем выводе.' };
  const hideUndo = !undo.available && ['texgen', 'dyndolod', 'xlodgen'].includes(tool) && /DXMod.*не пересобирал/i.test(undo.reason ?? '');
  const locked = game.state === 'running' || game.state === 'preparing' || !!instance?.mo2Running || regenBusy || pending;
  const act = (action: () => Promise<unknown>) => { if (pending) return; setPending(true); void run(async () => { try { await action(); await refreshRegen(); } catch (e) { throw new Error(errorText(e)); } finally { setPending(false); } }); };
  return <section className="regen-card" data-regen-tool={tool}>
    <details><summary><span className={`regen-badge verdict-${badge.verdict}`}>{badge.label}</span><span className="regen-basis">{regenBasis[status.basis]}</span><span className="regen-details-link">Подробнее</span></summary>
      <div className="regen-details">
        <h4>Вывод {regenNames[tool]}</h4>
        {output ? <dl><dt>Мод</dt><dd><button className="regen-link" onClick={() => onShowMod(output.mod)}>{output.mod}<ArrowUpRight size={12} /></button>{!output.enabled && ' · выключен'}</dd>
          <dt>Собран</dt><dd>{output.builtAt ? new Date(output.builtAt).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' }) : 'Когда — неизвестно'} · {({ dxmod: 'по записи DXMod', 'tool-log': 'по журналу инструмента', 'selection-file': 'по файлу выбора патчей', 'install-time': 'по времени установки, не дата сборки', unknown: 'дата сборки неизвестна' })[output.builtAtSource]}</dd>
          <dt>Кем</dt><dd>{({ dxmod: 'DXMod', 'other-on-this-pc': 'на этом ПК', elsewhere: 'у автора сборки', unknown: 'неизвестно' })[output.builtBy]}</dd>
          <dt>Другие профили</dt><dd>{output.sharedWithProfiles.join(', ') || 'Только этот профиль'}</dd><dt>Размер</dt><dd>{formatBytes(output.bytes)} · {output.files.toLocaleString('ru-RU')} {plural(output.files, 'файл', 'файла', 'файлов')}</dd></dl> : <p>Папка вывода не найдена.</p>}
        <h4>Причины · {status.reasonCount}</h4>
        {status.reasons.length ? <ul className="regen-reasons">{status.reasons.map(r => <li key={r.id}><span className={`regen-certainty certainty-${r.certainty}`}>{({ exact: 'точно', likely: 'вероятно', maybe: 'возможно' })[r.certainty]}</span><p>{r.text}</p>{r.mods.map(name => <button className="regen-link" key={name} onClick={() => onShowMod(name)} title={name}>Показать в списке модов<ArrowUpRight size={12} /></button>)}</li>)}</ul> : <p className="regen-hint">Причин устаревания не найдено.{status.basis !== 'record' && ' Это проверка без точной записи входных файлов DXMod.'}</p>}
        {!!status.notes.length && <section className="regen-notes"><h4>Заметки — не причины</h4><ul>{status.notes.map(n => <li key={n}>{n}</li>)}</ul></section>}
        <p className="regen-hint">DXMod считает только то, что инструмент действительно читает. Настройки и журналы, которые игра пишет в моды, не в счёт.</p>
        {!hideUndo && <div className="regen-undo">{undo.available ? <>
          <button className="button small-button" disabled={locked} onClick={() => act(async () => { const result = await api.undoRebuild(tool); setToast(result.message); })}><RotateCcw size={14} />Вернуть прежний вывод</button>
          <p className="regen-hint">Прежний вывод собран {undo.builtAt ? new Date(undo.builtAt).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' }) : '— дата неизвестна'}</p>
        </> : <p className="regen-hint">{undo.reason ?? 'Прежний вывод недоступен.'}</p>}</div>}
        <form className="regen-declare" onSubmit={e => { e.preventDefault(); act(() => api.setRegenOutputMod(tool, mod, true)); }}><label>Отметить мод как вывод<input aria-label={`Папка вывода ${regenNames[tool]}`} list={`regen-mods-${tool}`} placeholder={tool === 'bodyslide' ? 'Cinematic - BodySlide Character Parts' : 'Название мода'} value={mod} onChange={e => setMod(e.target.value)} /></label><datalist id={`regen-mods-${tool}`}>{mods.filter(m => !m.isSeparator && `${m.name} ${m.displayName}`.toLowerCase().includes(mod.toLowerCase())).slice(0, 50).map(m => <option key={m.id} value={m.name} />)}</datalist><button className="button small-button" disabled={locked || !mod.trim()}>Это папка вывода</button></form>
      </div>
    </details>
    <div className="regen-actions">{status.rebuild.mode === 'unattended' && <button className="button small-button primary" disabled={locked || !badge.canRebuild} onClick={() => setRegenDialog({ tool })}><RefreshCw size={14} />Пересобрать<span>{status.rebuild.estimateText}</span></button>}
      <button className="regen-link" disabled={locked || status.rebuild.mode === 'none'} onClick={() => setRegenDialog({ tool, windowMode: true })}>Открыть с настройками<ArrowUpRight size={14} /></button></div>
    {status.rebuild.blocked && <p className="regen-hint">{status.rebuild.blocked}</p>}
  </section>;
}

export function RebuildDialog({ request, onClose }: { request: RebuildRequest; onClose: () => void }) {
  const { instance, game, regen, refreshRegen, refreshPreflight, refreshMods, setToast } = useApp();
  const [plan, setPlan] = useState<RegenPlan | null>(null), [error, setError] = useState('');
  const [ticks, setTicks] = useState<string[]>([]), [preset, setPreset] = useState(''), [outputMod, setOutputMod] = useState('');
  const [mode, setMode] = useState(request.windowMode ? 'window' : 'unattended');
  const [pending, setPending] = useState(false);
  const submitted = useRef(false), live = useRef(true);
  const after = useRef(request.after);
  useEffect(() => { live.current = true; void api.planRebuild(request.tool).then(p => { if (live.current) { setPlan(p); setPreset(p.preset ?? ''); if (p.mode !== 'unattended') setMode(p.mode); } }).catch(e => { if (live.current) setError(errorText(e)); }); return () => { live.current = false; }; }, [request.tool]);
  const blocked = plan?.blocked || (instance?.mo2Running ? 'MO2 запущен.' : game.state === 'running' || game.state === 'preparing' ? 'Игра запущена.' : regen?.recovery);
  const submit = async () => {
    if (submitted.current || !plan || blocked) return;
    submitted.current = true; setPending(true); setError('');
    try {
      const result = await api.rebuildOutput(request.tool, mode === 'unattended', { tickPatches: ticks, preset: preset || null, outputMod: outputMod || null });
      if (!live.current) return;
      await Promise.all([refreshRegen(), refreshPreflight(), refreshMods()]);
      if (!live.current) return;
      setToast(result.message);
      if (!result.ok) { setError(result.message); return; }
      onClose(); if (after.current) await after.current();
    } catch (e) { if (live.current) setError(errorText(e)); }
    finally { submitted.current = false; if (live.current) setPending(false); }
  };
  return <Modal title={`Пересборка ${regenNames[request.tool]}`} subtitle="ПЛАН ПЕРЕСБОРКИ" className="regen-dialog" onClose={onClose}>
    {!plan && !error && <p role="status">Получаем план из ядра…</p>}
    {plan && <><div className="regen-plan-heading"><RefreshCw size={24} /><div><b>{mode === 'unattended' ? 'Без окна' : mode === 'window' ? 'С окном инструмента' : 'Пересборка недоступна'}</b><p>{plan.estimateText}</p></div></div>
      {plan.mode === 'unattended' && <label className="regen-field">Режим<select aria-label="Режим пересборки" disabled={pending} value={mode} onChange={e => setMode(e.target.value)}><option value="unattended">Без окна</option><option value="window">Открыть с настройками</option></select></label>}
      {mode === 'window' && <p className="regen-hint">{request.tool === 'synthesis' ? 'В окне Synthesis нажмите Run. DXMod дождётся закрытия окна и проверит результат.' : ['texgen', 'dyndolod', 'xlodgen'].includes(request.tool) ? 'Проверьте настройки и нажмите Generate в окне инструмента. DXMod дождётся завершения; прежний вывод останется в dxmod\replaced.' : 'Проверьте настройки и запустите сборку в окне инструмента. После завершения закройте окно — DXMod проверит результат.'}</p>}
      {!!plan.newPatches.length && <fieldset className="regen-patches" disabled={pending}><legend>Включить в сборку поведения</legend><p>Pandora оставляет новые патчи выключенными, пока вы их не выберете. Неотмеченные патчи не войдут в сборку; прежний выбор сохранится.</p>{plan.newPatches.map(p => <label key={p.code}><input type="checkbox" checked={ticks.includes(p.code)} onChange={e => setTicks(v => e.target.checked ? [...v, p.code] : v.filter(c => c !== p.code))} /><span><b>{p.name}</b> <code>{p.code}</code><small>{p.mod}</small></span></label>)}</fieldset>}
      {request.tool === 'bodyslide' && <><label className="regen-field">Пресет<select aria-label="Пресет BodySlide" value={preset} disabled={pending} onChange={e => setPreset(e.target.value)}><option value="">Выберите пресет — прежний неизвестен</option>{plan.presets.map(p => <option key={p}>{p}</option>)}</select></label><p>Комплектов: {plan.outfits?.toLocaleString('ru-RU') ?? 'уточнит инструмент'}</p><label className="regen-field">Вывод для новых моделей<input aria-label="Мод вывода BodySlide" value={outputMod} disabled={pending} placeholder={regen?.items.find(s => s.tool === 'bodyslide')?.output?.mod ?? 'Мод по плану ядра'} onChange={e => setOutputMod(e.target.value)} /></label></>}
      <p className="regen-space">Нужно свободного места: <b>{plan.needsBytes === null ? 'ядро не указало' : formatBytes(plan.needsBytes)}</b></p>
      {!!plan.warnings.length && <ul className="regen-warnings">{plan.warnings.map(w => <li key={w}>{w}</li>)}</ul>}
      {blocked && <p role="alert" className="regen-banner">{blocked}</p>}
      {pending && <RegenActivity />}
    </>}
    {error && <p role="alert" className="regen-banner">{error}</p>}
    <footer className="regen-dialog-actions"><button className="button" onClick={onClose}>{pending ? 'Скрыть' : 'Отмена'}</button><button className="button primary" disabled={!plan || pending || !!blocked || plan.mode === 'none' || (mode === 'unattended' && request.tool === 'bodyslide' && !preset)} onClick={() => void submit()}>{pending ? 'Пересборка…' : mode === 'window' ? 'Открыть с настройками' : request.after ? 'Пересобрать и играть' : 'Пересобрать'}</button></footer>
  </Modal>;
}

export function RegenLaunchChip() {
  const { regen, game, setRegenDialog, regenBusy } = useApp();
  if (game.state === 'running' || game.state === 'preparing' || regenBusy) return null;
  const items = regen?.items.filter(s => ['pandora', 'bodyslide'].includes(s.tool) && ['stale', 'likely-stale'].includes(s.verdict)) ?? [];
  return <div className="regen-launch-chips">{items.map(s => <button className="regen-launch-chip" key={s.tool} onClick={() => setRegenDialog({ tool: s.tool })}>{regenNames[s.tool]} {s.verdict === 'likely-stale' ? 'вероятно устарел' : s.tool === 'pandora' ? 'устарела' : 'устарел'} — пересобрать?</button>)}</div>;
}

export function RegenSettingsCard() {
  const { regenSettings: s, saveRegenSettings, regenPending, regenUnavailable, regenError } = useApp();
  return <div className="settings-card glass regen-settings" data-testid="regen-settings"><h3>Автоперегенерация</h3><p>Проверка вывода по входным данным инструментов.</p>{regenUnavailable && <p className="regen-hint">{oldRegenCore}</p>}{regenError && <p role="alert">{regenError}</p>}<fieldset disabled={!s || regenPending || regenUnavailable}>
    {([['autoPandora', 'Пересобирать Pandora автоматически'], ['toast', 'Уведомлять, когда вывод устарел'], ['offerBeforeLaunch', 'Предлагать пересборку перед игрой']] as const).map(([key, text]) => <label key={key}><input type="checkbox" checked={s?.[key] ?? (key !== 'autoPandora')} onChange={e => { if (s) void saveRegenSettings({ ...s, [key]: e.target.checked }); }} /><span>{text}</span></label>)}
    </fieldset><p className="regen-hint">Автоматическая Pandora по умолчанию выключена. При включении DXMod пересобирает её после 10 с без изменений и перед игрой, только если нет новых неотмеченных патчей. При запущенной игре или MO2 пересборка не идёт. Остальные инструменты запускаются по вашему выбору.</p></div>;
}

export function TimelineRegenBadge({ badge }: { badge: NonNullable<TimelineEvent['regen']> }) {
  return <span className={`regen-timeline regen-result-${badge.result}`}><RefreshCw size={13} />{regenNames[badge.tool]} · {({ ok: 'пересобрано', failed: 'ошибка', interrupted: 'прервано' })[badge.result]} · причин: {badge.reasons}</span>;
}
