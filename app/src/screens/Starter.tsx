import { useCallback, useEffect, useRef, useState, type CSSProperties } from 'react';
import { ArrowDown, ArrowRight, ArrowUpRight, Check, CheckCheck, CircleAlert, Download, ExternalLink, Info, Layers3, Link2, LoaderCircle, PackageCheck, RefreshCw, ShieldCheck, Square, X } from 'lucide-react';
import { api, demoMarks, openExternal } from '../api';
import type { StarterPlan, StarterPlanItem, StarterProgress, StarterStepState } from '../api/contract';
import { starterMockControls } from '../api/mock';
import { useNexus } from '../components/NexusContext';
import { useApp } from '../state/store';
import { formatBytes, plural } from '../format';
import '../Starter.css';

const tiers = [ ['required', 'Обязательные'], ['recommended', 'Рекомендуемые'], ['optional', 'По желанию'] ] as const;
const stateNames: Record<StarterStepState, string> = { waiting: 'В очереди', 'needs-link': 'Нужна ссылка с Nexus', downloading: 'Скачивание', installing: 'Установка', done: 'Установлено', skipped: 'Пропущено', failed: 'Не установлено' };
const emptyProgress: StarterProgress = { running: false, cancelled: false, items: [], done: 0, total: 0, error: null };
const applicable = (item: StarterPlanItem) => item.state !== 'unavailable';
function unavailableNote(items: StarterPlanItem[], runtime: StarterPlan['runtime']) {
  const outside = items.filter(item => !applicable(item));
  if (!outside.length) return '';
  const unnecessary = outside.every(item => /не нужен|не требуется/i.test(item.reason));
  return `ещё ${outside.length} ${unnecessary ? plural(outside.length, 'не нужен', 'не нужны', 'не нужны') : plural(outside.length, 'недоступен', 'недоступны', 'недоступны')} для ${runtime === 'unknown' ? 'вашей версии' : runtime}`;
}
const selectable = (item: StarterPlanItem) => !['installed', 'unavailable'].includes(item.state);
/** In the build and working: installed or with an update, in an enabled mod. */
const present = (item: StarterPlanItem) => (item.state === 'installed' || item.state === 'update') && !item.disabled;
/** DXMod adds a requirement by itself only while it is still to install (installed / update are in the build; unverified is the user's choice). */
const addable = (item: StarterPlanItem) => item.state === 'install';
const messageOf = (error: unknown) => error instanceof Error ? error.message : String(error);

/** Dependency closure as runStarterPack builds it: the chosen items plus, transitively, requirements still to install. Cycle-safe. */
function withRequirements(ids: Iterable<string>, items: StarterPlanItem[]) {
  const byId = new Map(items.map(row => [row.id, row] as const));
  const selected = new Set<string>();
  const visit = (id: string, chosen: boolean) => {
    const item = byId.get(id);
    if (!item || selected.has(id) || !selectable(item) || (!chosen && !addable(item))) return;
    selected.add(id); item.requires.forEach(dependency => visit(dependency, false));
  };
  for (const id of ids) visit(id, true);
  return selected;
}

export function StarterScreen({ onSettings, onMods, onDownloads, onRunningChange }: { onSettings: () => void; onMods: () => void; onDownloads: (file?: string) => void; onRunningChange: (running: boolean) => void }) {
  const { instance, setToast, setFocusModName, effects, reduced } = useApp();
  const { account, setAccount, handler, setHandler, accountError, refreshAccount } = useNexus();
  const [plan, setPlan] = useState<StarterPlan | null>(null);
  const [selected, setSelected] = useState(new Set<string>());
  const [progress, setProgress] = useState<StarterProgress>(emptyProgress);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [showPlan, setShowPlan] = useState(false);
  const [demoFrozen, setDemoFrozen] = useState(false);
  const [demoError, setDemoError] = useState('');
  const [revision, setRevision] = useState(0);
  const previousRunning = useRef(false);
  const scroll = useRef<HTMLDivElement>(null);

  // The adapter supplies a snapshot on subscription. Keep the run when switching tabs.
  useEffect(() => {
    setProgress(emptyProgress); setShowPlan(false);
    previousRunning.current = false;
    return api.onStarterProgress(next => {
      if (previousRunning.current && !next.running) setRevision(value => value + 1);
      previousRunning.current = next.running;
      setProgress(next); onRunningChange(next.running);
    });
  }, [instance?.path, instance?.activeProfile, onRunningChange]);
  useEffect(() => {
    let active = true;
    setLoading(true); setError('');
    void api.planStarterPack().then(next => {
      if (!active) return;
      setPlan(next);
      setSelected(withRequirements(next.items.filter(item => item.selected).map(item => item.id), next.items));
    }).catch(error => { if (active) { setPlan(null); setError(messageOf(error)); } }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [instance?.path, instance?.activeProfile, account?.connected, account?.isPremium, revision]);
  const progressVisible = progress.running || (progress.total > 0 && !showPlan);
  useEffect(() => { if (progressVisible) scroll.current?.scrollTo({ top: 0 }); }, [progressVisible]);

  const toggle = (item: StarterPlanItem, checked: boolean) => {
    if (!plan) return;
    const next = new Set(selected);
    if (checked) {
      next.add(item.id);
      const closed = withRequirements(next, plan.items);
      const added = plan.items.filter(row => row.id !== item.id && closed.has(row.id) && !selected.has(row.id));
      if (added.length) setToast(`Добавлены зависимости: ${added.map(row => row.name).join(', ')}`);
      setSelected(closed);
    } else {
      // Remove selected dependants of a requirement still to install: no silent re-selection of an unticked
      // requirement. An outdated (update) or unverified one is optional: its dependants stay.
      next.delete(item.id);
      let changed = true;
      const removed: string[] = [];
      while (changed) {
        changed = false;
        for (const row of plan.items) if (next.has(row.id) && row.requires.some(id => {
          const dependency = plan.items.find(candidate => candidate.id === id);
          return dependency && addable(dependency) && !next.has(id);
        })) { next.delete(row.id); removed.push(row.name); changed = true; }
      }
      setSelected(next);
      if (removed.length) setToast(`Сняты зависимые моды: ${removed.join(', ')}`);
    }
  };
  const start = async (resume = false) => {
    if (!plan || busy || progress.running) return;
    setBusy(true); setError(''); setShowPlan(false);
    try {
      const next = resume ? await api.planStarterPack() : plan;
      const ids = resume
        ? withRequirements(next.items.filter(item => progress.items.some(step => step.id === item.id) && (item.state === 'install' || item.state === 'update')).map(item => item.id), next.items)
        : selected;
      if (resume) { setPlan(next); setSelected(ids); }
      if (!ids.size) { setShowPlan(true); setToast('В этом плане больше нечего устанавливать.'); return; }
      await api.runStarterPack(next.items.filter(item => ids.has(item.id)).map(item => item.id));
    }
    catch (error) { setError(messageOf(error)); }
    finally { setBusy(false); }
  };
  const stop = async () => {
    setStopping(true); setError('');
    try { await api.cancelStarterPack(); }
    catch (error) { setError(messageOf(error)); }
    finally { setStopping(false); }
  };
  const demo = async (action: () => Promise<unknown> | void) => {
    setDemoError('');
    try { await action(); setRevision(value => value + 1); }
    catch (error) { setDemoError(messageOf(error)); }
  };
  const showMods = useCallback(() => {
    setFocusModName(progress.items.find(item => item.state === 'done')?.modName ?? plan?.items.find(item => item.installedAs)?.installedAs ?? null);
    onMods();
  }, [progress.items, plan, setFocusModName, onMods]);

  const chosen = plan?.items.filter(item => selected.has(item.id)) ?? [];
  const bytes = chosen.reduce((sum, item) => sum + (item.file?.sizeBytes ?? 0), 0);
  const size = (bytes / 1024 ** 2).toLocaleString('ru-RU', { maximumFractionDigits: 1 });
  const unknownSizes = chosen.some(item => item.file?.sizeBytes == null);
  // Required items of this game version (BEES is required only on 1.5.97): present = installed or outdated, enabled.
  const required = plan?.items.filter(item => item.tier === 'required' && item.state !== 'unavailable') ?? [];
  const presentRequired = required.filter(present).length;
  const disabledRequired = required.filter(item => item.disabled).length;
  const updates = plan?.items.filter(item => item.state === 'update') ?? [];
  const complete = required.length > 0 && presentRequired === required.length;
  const connected = plan?.connected ?? false;
  const free = connected && !plan?.premium;
  const blocked = chosen.filter(item => item.requires.some(id => {
    const dependency = plan?.items.find(row => row.id === id);
    return !dependency || dependency.state === 'unavailable';
  }));
  const dependencyWarnings = new Map<string, { item: StarterPlanItem; neededBy: Set<string> }>();
  for (const item of chosen) {
    const visited = new Set<string>([item.id]);
    const visit = (id: string) => {
      if (visited.has(id)) return;
      visited.add(id);
      const dependency = plan?.items.find(row => row.id === id);
      if (!dependency) return;
      if (dependency.disabled || (dependency.state === 'unverified' && !selected.has(id))) {
        const warning = dependencyWarnings.get(id) ?? { item: dependency, neededBy: new Set<string>() };
        warning.neededBy.add(item.name); dependencyWarnings.set(id, warning);
      }
      dependency.requires.forEach(visit);
    };
    item.requires.forEach(visit);
  }
  const nexusProblem = accountError || account?.error;
  const runtimeLabel = !plan ? 'Определяем версию…' : plan.runtime === 'unknown' ? 'Версия игры не определена' : plan.runtime === 'gog-1.6.1179' ? 'Skyrim AE 1.6.1179 · GOG' : `Skyrim ${plan.runtime === '1.5.97' ? 'SE' : 'AE'} ${plan.runtime} · ${instance?.variant === 'epic' ? 'Epic' : 'Steam'}`;

  return <section className="starter-screen" aria-label="Стартовый пакет">
    <div className="starter-scroll" ref={scroll}>
      <header className="starter-hero">
        <div className="starter-emblem" aria-hidden="true"><ShieldCheck size={30} strokeWidth={1.4} /><i>✦</i></div>
        <div className="starter-hero-copy"><span className="eyebrow">ХОРОШЕЕ НАЧАЛО БОЛЬШОГО МИРА</span><h2>Основа Skyrim</h2><p>{plan ? `${plan.items.length} ${plural(plan.items.length, 'мод', 'мода', 'модов')}` : 'Моды'}, на которых держится ваша сборка.</p>
          <div className="starter-badges"><span className={`starter-runtime ${plan?.runtime === 'unknown' ? 'warning' : ''}`}>{plan?.runtime === 'unknown' ? <CircleAlert size={14} /> : <Layers3 size={14} />}{runtimeLabel}</span><button className="starter-account" onClick={onSettings}>Nexus {connected ? plan?.premium ? 'Premium' : 'Free' : 'не подключён'}<ArrowUpRight size={13} /><span className="sr-only"> — Настройки Nexus</span></button></div>
        </div>
      </header>
      {plan && <div className="starter-notes">{plan.notes.map((note, i) => <p key={i}><Info size={14} /><span>{note}</span></p>)}</div>}
      {error && <div className="starter-alert" role="alert"><CircleAlert size={17} /><span>{error}</span><button className="button small-button" onClick={() => setRevision(value => value + 1)}>Повторить</button></div>}
      {loading && !plan && <div className="starter-loading" role="status"><LoaderCircle size={22} className="soft-spinner" />Подбираем файлы для вашей версии игры…</div>}
      {progressVisible ? <StarterTimeline progress={progress} plan={plan} stopping={stopping} busy={busy} onResume={() => void start(true)} onStop={() => void stop()} onMods={showMods} onDownloads={onDownloads} onPlan={() => { setShowPlan(true); setRevision(value => value + 1); }} animated={effects !== 'off' && !reduced} /> : plan && <>
        {complete && <div className="starter-complete" data-testid="starter-complete"><div className="starter-complete-icon"><CheckCheck size={27} /></div><div><h3>Основа уже стоит ✓</h3><p>Все обязательные моды найдены в сборке. Можно спокойно продолжать.</p>{updates.length > 0 && <p className="starter-complete-updates" data-testid="starter-updates" title={updates.map(item => item.name).join(', ')}><RefreshCw size={12} />есть обновления: {updates.length}</p>}</div><button className="starter-text-link" onClick={showMods}>К модам<ArrowRight size={15} /></button></div>}
        <div className="starter-plan-caption"><span data-testid="starter-required-count"><PackageCheck size={16} /><span>{presentRequired} из {required.length} нужных установлено{unavailableNote(plan.items.filter(item => item.tier === 'required'), plan.runtime) && <> · {unavailableNote(plan.items.filter(item => item.tier === 'required'), plan.runtime)}</>}{disabledRequired > 0 && <em className="starter-off-note"> · выключено: {disabledRequired}</em>}{!complete && updates.length > 0 && <em> · есть обновления: {updates.length}</em>}</span></span>{progress.total > 0 && <button className="starter-text-link" onClick={() => setShowPlan(false)}>Итоги установки<ArrowRight size={14} /></button>}</div>
        <nav className="starter-tier-nav" aria-label="Уровни пакета">{tiers.map(([tier, title]) => <button key={tier} title={unavailableNote(plan.items.filter(item => item.tier === tier), plan.runtime) || undefined} onClick={() => scroll.current?.querySelector(`#starter-tier-${tier}`)?.scrollIntoView({ behavior: reduced || effects === 'off' ? 'instant' : 'smooth', block: 'start' })}>{title}<span>{plan.items.filter(item => item.tier === tier && applicable(item)).length}</span><ArrowDown size={12} /></button>)}</nav>
        <div className="starter-groups">{tiers.map(([tier, title], index) => { const rows = plan.items.filter(item => item.tier === tier); return <section key={tier} id={`starter-tier-${tier}`} className="starter-group" aria-label={title}>
          <div className="starter-group-title"><span>0{index + 1}</span><h3>{title}</h3><small>{rows.filter(present).length} из {rows.filter(applicable).length} подходящих установлено{unavailableNote(rows, plan.runtime) && <> · {unavailableNote(rows, plan.runtime)}</>}</small></div>
          {rows.map((item, i) => <StarterItem key={item.id} item={item} items={plan.items} checked={selected.has(item.id)} disabled={busy || progress.running} onToggle={checked => toggle(item, checked)} index={i} />)}
        </section>; })}</div>
      </>}
      {import.meta.env.DEV && demoMarks && <details className="starter-demo"><summary>Демо стартового пакета · только разработка</summary><div>
        {['Premium', 'Free'].map(label => <button className="button small-button" key={label} disabled={busy || progress.running} onClick={() => void demo(async () => setAccount(await api.setNexusApiKey(`demo-${label.toLowerCase()}`)))}>{label}</button>)}
        <button className="button small-button" disabled={progress.running} onClick={() => void demo(async () => { await api.forgetNexusApiKey(); await refreshAccount(); })}>Без аккаунта</button>
        <button className="button small-button" disabled={progress.running} onClick={() => void demo(async () => setHandler(await api.setNxmHandler(!handler?.registered)))}>nxm: {handler?.registered ? 'включён' : 'выключен'}</button>
        <button className="button small-button" disabled={progress.running} onClick={() => void demo(() => { starterMockControls.reset(); setDemoFrozen(false); })}>Сбросить план</button>
        <button className="button small-button" disabled={progress.running} onClick={() => void demo(() => starterMockControls.reset(true))}>Основа установлена</button>
        <button className="button small-button" disabled={progress.running} onClick={() => void demo(() => starterMockControls.reset(false, true))}>Неизвестный runtime</button>
        <button className="button small-button" disabled={progress.running} onClick={() => void demo(() => starterMockControls.dependencyRisks())}>Риски зависимостей</button>
        <button className="button small-button" aria-pressed={demoFrozen} onClick={() => { starterMockControls.freeze(!demoFrozen); setDemoFrozen(!demoFrozen); }}>{demoFrozen ? 'Продолжить таймеры' : 'Пауза таймеров'}</button>
        <button className="button small-button" disabled={!progress.items.some(item => item.state === 'needs-link')} onClick={() => starterMockControls.receiveLink()}>Имитировать nxm-ссылку</button>
      </div>{demoError && <p role="alert">{demoError}</p>}</details>}
    </div>
    {!progressVisible && plan && <footer className="starter-summary">
      {free && <p className="starter-free-info"><Link2 size={16} /><span>DXMod откроет страницу каждого файла. Нажмите «Mod Manager Download», и установка продолжится.{!handler?.registered && ' Включите обработчик nxm в Настройках Nexus.'}</span><button className="starter-text-link" onClick={onSettings}>Настройки<ArrowUpRight size={13} /></button></p>}
      {nexusProblem && <p className="starter-inline-warning" role="alert">{nexusProblem}</p>}
      {blocked.length > 0 && <p className="starter-inline-warning" role="alert">Недоступны зависимости: {blocked.map(item => item.name).join(', ')}. Снимите эти моды или проверьте версию игры.</p>}
      {dependencyWarnings.size > 0 && <div className="starter-dependency-warning" role="note"><CircleAlert size={16} /><div><strong>Проверьте зависимости · установка доступна</strong>{[...dependencyWarnings.values()].map(({ item, neededBy }) => <p key={item.id}>«{item.name}»{item.disabled ? `: мод «${item.installedAs ?? item.name}» выключен — включите его в списке модов` : ': не проверен и не выбран — проверьте совместимость'}. Требуется для: {[...neededBy].join(', ')}.</p>)}</div></div>}
      <div className="starter-summary-main"><div><strong>Выбрано {chosen.length}<span> · </span>~{size} МБ</strong><small>{unknownSizes ? 'Размер части файлов уточнится при скачивании' : plan.premium ? 'Premium · скачивание и установка автоматически' : connected ? 'Через Nexus Mods · по одному файлу' : 'Подключите аккаунт Nexus Mods в настройках'}</small></div>
        {!connected ? <button className="button primary" onClick={onSettings}>Подключить Nexus<ArrowRight size={16} /></button> : <button className="button primary" disabled={!chosen.length || busy || loading || progress.running || plan.runtime === 'unknown' || !!nexusProblem || !!blocked.length || (free && !handler?.registered)} onClick={() => void start()}>{busy ? <LoaderCircle size={16} className="soft-spinner" /> : <Download size={16} />}{busy ? 'Запускаем…' : 'Установить выбранное'}</button>}
      </div>
    </footer>}
  </section>;
}

function StarterItem({ item, items, checked, disabled, onToggle, index }: { item: StarterPlanItem; items: StarterPlanItem[]; checked: boolean; disabled: boolean; onToggle: (checked: boolean) => void; index: number }) {
  // In the build, but only in a disabled mod: a warning, not «present».
  const off = !!item.disabled && (item.state === 'installed' || item.state === 'update');
  const badge = item.state === 'installed' ? off ? `Установлен, но выключен: «${item.installedAs ?? item.name}»` : `Установлено как «${item.installedAs ?? item.name}»` : { install: 'Будет установлено', update: off ? 'Есть обновление · мод выключен' : 'Есть обновление', unavailable: 'Нет для вашей версии игры', unverified: 'Не проверено' }[item.state];
  return <article className={`starter-item state-${item.state} ${checked ? 'is-selected' : ''} ${off ? 'is-off' : ''}`} data-starter-id={item.id} style={{ '--starter-delay': `${Math.min(index, 8) * 35}ms` } as CSSProperties}>
    <input id={`starter-${item.id}`} type="checkbox" aria-label={`Выбрать ${item.name}`} checked={item.state === 'installed' || checked} disabled={disabled || !selectable(item)} onChange={event => onToggle(event.target.checked)} />
    <div className="starter-item-body"><div className="starter-item-top"><label htmlFor={`starter-${item.id}`}>{item.name}</label><span className={`starter-state ${item.state} ${off ? 'off' : ''}`}>{off ? <CircleAlert size={12} /> : item.state === 'installed' ? <Check size={13} /> : item.state === 'update' ? <RefreshCw size={12} /> : item.state === 'unavailable' || item.state === 'unverified' ? <CircleAlert size={12} /> : null}{badge}</span></div>
      {item.file && <p className="starter-file"><span>{item.file.name}</span>{item.file.version && <span>v{item.file.version}</span>}{item.file.sizeBytes !== null && <span>{formatBytes(item.file.sizeBytes)}</span>}</p>}
      <p className="starter-reason">{item.reason}</p>
      {(item.fomod || item.rootFiles) && <div className="starter-marks">{item.fomod && <span>FOMOD — опции подберутся автоматически</span>}{item.rootFiles && <span>часть файлов рядом с SkyrimSE.exe (Root)</span>}</div>}
      {item.requires.length > 0 && <div className="starter-requires"><span>Требует</span>{item.requires.map(id => { const dependency = items.find(row => row.id === id); const ok = !!dependency && present(dependency); const off = !!dependency?.disabled; return <span key={id} className={ok ? 'present' : off ? 'off' : ''} title={off ? 'Установлен, но выключен' : undefined}>{ok && <Check size={11} />}{off && <CircleAlert size={11} />}{dependency?.name ?? id}</span>; })}</div>}
    </div>
  </article>;
}

function StarterTimeline({ progress, plan, stopping, busy, onResume, onStop, onMods, onDownloads, onPlan, animated }: { progress: StarterProgress; plan: StarterPlan | null; stopping: boolean; busy: boolean; onResume: () => void; onStop: () => void; onMods: () => void; onDownloads: (file?: string) => void; onPlan: () => void; animated: boolean }) {
  const { run } = useApp();
  const installed = progress.items.filter(item => item.state === 'done').length;
  const skipped = progress.items.filter(item => item.state === 'skipped').length;
  const failed = progress.items.filter(item => item.state === 'failed').length;
  const current = progress.items.find(item => ['downloading', 'installing', 'needs-link'].includes(item.state));
  const fraction = Math.min(1, Math.max(0, (progress.done + (current?.state === 'downloading' ? (current.progress ?? 0) * .8 : current?.state === 'installing' ? .9 : 0)) / Math.max(1, progress.total)));
  const cancelled = !progress.running && progress.cancelled;
  const success = !progress.running && !progress.cancelled && !failed && !progress.error;
  return <div className={`starter-run ${cancelled ? 'is-cancelled' : ''}`}>
    <div className={`starter-run-heading ${success ? 'success' : ''}`}><div><span className="eyebrow">{progress.running ? 'ШАГ ЗА ШАГОМ' : cancelled ? 'УСТАНОВКА ОСТАНОВЛЕНА' : 'УСТАНОВКА ЗАВЕРШЕНА'}</span><h3>{progress.running ? 'Собираем основу' : cancelled || progress.error ? 'Установка остановлена' : failed ? 'Готово, есть что проверить' : 'Всё готово к приключению'}</h3><p>{progress.running ? 'Можно перейти в другой раздел. Установка продолжится.' : cancelled ? 'Установленные моды сохранены. Остальное можно установить позже.' : 'Результат каждого шага сохранён ниже.'}</p></div><div className="starter-run-count"><strong>{progress.done}<span> / {progress.total}</span></strong><small>обработано</small></div></div>
    <div className="starter-overall" role="progressbar" aria-label="Общий прогресс стартового пакета" aria-valuemin={0} aria-valuemax={progress.total} aria-valuenow={progress.done}><i style={{ width: `${fraction * 100}%` }} /></div>
    {progress.running && <div className="starter-run-actions"><span><LoaderCircle size={14} className="soft-spinner" />{current ? `${stateNames[current.state]} · ${current.name}` : 'Подготовка очереди'}</span><button className="button small-button" disabled={stopping} onClick={onStop}><Square size={12} />{stopping ? 'Останавливаем…' : 'Остановить'}</button></div>}
    {!progress.running && <div className={`starter-result ${success ? 'success' : ''}`} role="status">
      {success && animated && <div className="starter-finale" aria-hidden="true">{Array.from({ length: 12 }, (_, i) => <i key={i} style={{ '--petal-i': i } as CSSProperties}>{i % 3 ? '✦' : '❀'}</i>)}</div>}
      <div className="starter-result-stats"><span><Check size={16} /><b>{installed}</b> установлено</span><span><ArrowRight size={15} /><b>{skipped}</b> пропущено{cancelled && ' (не установлено)'}</span><span className={failed ? 'has-failed' : ''}><CircleAlert size={15} /><b>{failed}</b> {cancelled ? 'не удалось установить' : plural(failed, 'ошибка', 'ошибки', 'ошибок')}</span></div>
      {progress.error && <p className="starter-inline-warning">{progress.error}</p>}
      <div className="starter-result-actions">{cancelled && <button className="button primary" disabled={busy} onClick={onResume}>{busy ? <LoaderCircle size={15} className="soft-spinner" /> : <RefreshCw size={15} />}{busy ? 'Обновляем план…' : 'Продолжить установку'}</button>}<button className={`button ${cancelled ? '' : 'primary'}`} onClick={onMods}>Показать в списке модов<ArrowRight size={15} /></button>{failed > 0 && <button className="button" onClick={() => onDownloads(plan?.items.find(item => progress.items.some(step => step.id === item.id && step.state === 'failed'))?.file?.name)}>Открыть в Загрузках<ArrowUpRight size={15} /></button>}<button className="starter-text-link" onClick={onPlan}>Вернуться к плану</button></div>
    </div>}
    <div className="starter-timeline-wrap" style={{ '--starter-line-fill': `${fraction * 100}%` } as CSSProperties}><div className="starter-timeline-line" aria-hidden="true"><i /></div><ol className="starter-timeline">{progress.items.map(item => {
      const data = plan?.items.find(row => row.id === item.id);
      const value = item.progress === null ? null : Math.round(Math.min(1, Math.max(0, item.progress)) * 100);
      return <li key={item.id} data-step-id={item.id} className={`starter-step step-${item.state}`}>
        <span className="starter-step-node" key={item.state} aria-hidden="true">{item.state === 'done' ? <Check size={16} /> : item.state === 'failed' ? <X size={15} /> : item.state === 'needs-link' ? <Link2 size={15} /> : item.state === 'skipped' ? <ArrowRight size={14} /> : item.state === 'downloading' ? <Download size={14} /> : item.state === 'installing' ? <LoaderCircle size={15} className="soft-spinner" /> : <i />}</span>
        <div className="starter-step-copy"><div className="starter-step-top"><h4>{item.name}</h4><span>{stateNames[item.state]}{item.state === 'done' ? ' ✓' : ''}</span></div>
          {item.message && <p>{item.message}</p>}
          {item.state === 'downloading' && <><div className="starter-download-progress" role="progressbar" aria-label={`Скачивание ${item.name}`} {...(value === null ? {} : { 'aria-valuenow': value, 'aria-valuemin': 0, 'aria-valuemax': 100 })}><i style={{ width: `${value ?? 30}%` }} className={value === null ? 'indeterminate' : ''} /></div><small>{value === null ? 'Размер уточняется…' : `${value}%`}{data?.file?.sizeBytes != null && value !== null ? ` · ${formatBytes(data.file.sizeBytes * value / 100)} / ${formatBytes(data.file.sizeBytes)}` : ''}</small></>}
          {item.state === 'needs-link' && <div className="starter-link-help">{!item.message?.includes('Mod Manager Download') && <p>Откройте страницу и нажмите Mod Manager Download</p>}<button className="button small-button" disabled={!item.url} onClick={() => { const url = item.url; if (url) void run(() => openExternal(url)); }}><ExternalLink size={14} />Открыть страницу файла</button><small>DXMod ждёт nxm-ссылку и продолжит автоматически.</small></div>}
          {item.state === 'done' && item.modName && <small>В списке модов: «{item.modName}»</small>}
          {item.state === 'failed' && <button className="starter-text-link" onClick={() => onDownloads(data?.file?.name)}>Открыть в Загрузках<ArrowUpRight size={14} /></button>}
        </div>
      </li>;
    })}</ol></div>
  </div>;
}
