import { useEffect, useId, useRef, useState, type CSSProperties } from 'react';
import { AlertTriangle, ArrowRight, Check, ChevronDown, FileText, FolderOpen, Info, RefreshCw, Search, ShieldCheck, ShieldAlert, Sparkles, X } from 'lucide-react';
import { api, apiMode, demoMarks, openLocalPath } from '../api';
import type { RegenTool, PreflightCategory, PreflightIssue, PreflightItem, PreflightMode } from '../api/contract';
import { usesLegacyPreflight } from '../api/preflightCompat';
import { useApp } from '../state/store';
import { countText } from '../format';
import '../Preflight.css';
import { openIniKey, iniTargetForItem } from '../state/iniNavigation';
import { openSmartPatches } from '../state/smartPatchesNavigation';
import { openWorldMap } from '../state/worldMapNavigation';

export const preflightCategories: Record<PreflightCategory, string> = {
  game: 'Игра', skse: 'SKSE', plugins: 'Плагины', requirements: 'Зависимости', distributions: 'Дистрибуции',
  animations: 'Анимации', meshes: 'Модели', generators: 'Генераторы', ini: 'INI', environment: 'Окружение',
};
const severity = { error: { label: 'Ошибка', Icon: ShieldAlert, rank: 0 }, warning: { label: 'Предупреждение', Icon: AlertTriangle, rank: 1 }, info: { label: 'Заметка', Icon: Info, rank: 2 } };
const modes: { value: PreflightMode; title: string; detail: string }[] = [
  { value: 'off', title: 'Не проверять', detail: 'Запускать сразу, без предполётного диалога.' },
  { value: 'warn', title: 'Предупреждать', detail: 'Показывать результат и оставлять решение о запуске вам.' },
  { value: 'block', title: 'Не запускать при ошибках', detail: 'Запуск доступен после устранения ошибок; предупреждения ему не мешают.' },
];
export function PreflightModeSelector() {
  const { preflightMode, preflightBusy, setPreflightMode, run } = useApp();
  const id = useId();
  return <fieldset className="pf-modes" disabled={preflightBusy !== null || preflightMode === null}>
    <legend>Проверка перед запуском</legend>
    {modes.map(mode => <label key={mode.value} className={mode.value === preflightMode ? 'selected' : ''}>
      <input type="radio" name={id} value={mode.value} checked={preflightMode === mode.value} onChange={() => void run(() => setPreflightMode(mode.value))} />
      <span><b>{mode.title}</b><small>{mode.detail}</small></span>
    </label>)}
    {preflightMode === null && <p role="status">Получаем режим проверки…</p>}
  </fieldset>;
}

function Verdict() {
  const { preflightReport: report, preflightChecking } = useApp();
  const errors = report?.issues.filter(row => row.severity === 'error').length ?? 0;
  const warnings = report?.issues.filter(row => row.severity === 'warning').length ?? 0;
  const notes = report?.issues.filter(row => row.severity === 'info').length ?? 0;
  const scanning = report?.scanning || preflightChecking;
  const state = errors ? 'error' : warnings ? 'warning' : scanning || !report ? 'scanning' : 'ready';
  const Icon = errors ? ShieldAlert : warnings ? AlertTriangle : scanning ? Search : Check;
  const verdict = errors ? 'Есть ошибки' : warnings ? 'Есть предупреждения' : scanning || !report ? 'Проверяем сборку' : 'Можно играть';
  return <div className={`pf-verdict pf-${state}`} aria-live="polite">
    <div className="pf-ring"><svg viewBox="0 0 64 64" aria-hidden="true"><circle cx="32" cy="32" r="28" /><circle className="pf-ring-fill" cx="32" cy="32" r="28" pathLength="100" style={{ strokeDashoffset: scanning ? 100 - (report?.scanProgress ?? 0) * 100 : 0 }} /></svg><Icon size={25} strokeWidth={1.8} /></div>
    <div className="pf-verdict-copy"><span className="pf-kicker">ПРЕДПОЛЁТНАЯ ПРОВЕРКА{demoMarks && <> <i>демо</i></>}</span><h3>{verdict}</h3>
      <div className="pf-counts"><span className={errors ? 'error' : ''}>{countText(errors, 'ошибка', 'ошибки', 'ошибок')}</span><span className={warnings ? 'warning' : ''}>{countText(warnings, 'предупреждение', 'предупреждения', 'предупреждений')}</span><span>{countText(notes, 'заметка', 'заметки', 'заметок')}</span></div>
    </div><ShieldCheck className="pf-verdict-watermark" size={70} strokeWidth={.8} />
    {scanning && <div className="pf-scanning"><div><span>Проверка продолжается…</span><b>{report?.scanProgress == null ? '…' : `${Math.round(report.scanProgress * 100)}%`}</b></div><div className="pf-progress" role="progressbar" aria-label="Проверка сборки" aria-valuemin={0} aria-valuemax={100} aria-valuenow={report?.scanProgress == null ? undefined : Math.round(report.scanProgress * 100)}><i style={{ width: `${(report?.scanProgress ?? .04) * 100}%` }} /></div></div>}
  </div>;
}

function ItemRow({ item, ini = false }: { item: PreflightItem; ini?: boolean }) {
  const { mods, instance, setToast, run } = useApp();
  const open = (kind: 'mod' | 'file') => void run(async () => {
    if (apiMode === 'mock') { setToast(`Демо · ${kind === 'mod' ? 'Папка' : 'Файл'}: ${kind === 'mod' ? item.mod : item.path}`); return; }
    if (kind === 'file' && item.path && await openLocalPath(item.path) === 'revealed') setToast('Файл выбран в Проводнике — откройте его двойным щелчком.');
    if (kind === 'mod' && item.mod) {
      const mod = mods.find(row => row.name === item.mod);
      if (mod) await api.openModFolder(mod.id);
      else if (instance && await openLocalPath(`${instance.path}\\mods\\${item.mod}`) === 'revealed') setToast('Папка мода выбрана в Проводнике.');
    }
  });
  return <li className="pf-item"><FileText size={15} /><div><b>{item.label}</b>{item.mod && <span>{item.mod}</span>}{item.note && <p>{item.note}</p>}
    <div className="pf-item-actions">{ini && <button onClick={() => openIniKey(iniTargetForItem(item))}>Открыть ключ в INI</button>}{item.mod && <button onClick={() => open('mod')} title={item.mod}><FolderOpen size={13} />Открыть папку</button>}{item.path && <button onClick={() => open('file')} title={item.path}><FileText size={13} />Открыть файл</button>}</div>
  </div></li>;
}
function IssueRow({ issue, index, onFix, onRegen, regenLabel = "Пересобрать", resolved = false, hidden = false, search = '' }: {
  issue: PreflightIssue; index: number; onRegen?: (tool: RegenTool) => void; regenLabel?: string; onFix: (issue: PreflightIssue) => void; resolved?: boolean; hidden?: boolean; search?: string;
}) {
  const { preflightBusy, ignorePreflight, run } = useApp();
  const [expanded, setExpanded] = useState(false);
  const listId = useId();
  const { Icon, label } = severity[issue.severity];
  useEffect(() => setExpanded(!!search), [search]);
  const open = expanded;
  return <article data-issue-id={issue.id} className={`pf-issue pf-severity-${issue.severity} ${resolved ? 'pf-resolved' : ''}`} style={{ '--pf-delay': `${Math.min(index, 8) * 35}ms` } as CSSProperties}>
    <div className="pf-issue-top"><span className="pf-severity-icon" title={label}>{resolved ? <Check size={17} /> : <Icon size={17} />}</span><div className="pf-issue-copy"><div className="pf-issue-label">{resolved ? 'Исправлено' : label}</div><h4>{issue.title}</h4><p>{issue.detail}</p></div></div>
    {!resolved && <>
      <div className="pf-issue-actions">{issue.itemCount > 0 && <button className="pf-expand" aria-expanded={open} aria-controls={listId} onClick={() => setExpanded(!expanded)}><ChevronDown size={14} className={open ? 'pf-rotated' : ''} />{countText(issue.itemCount, 'объект', 'объекта', 'объектов')}</button>}
        <span className="pf-action-spacer" />{hidden ? <button className="button small-button" disabled={preflightBusy !== null} onClick={() => void run(() => ignorePreflight(issue.id, false))}>Показывать снова</button> : <>
          {issue.ignorable && <button className="pf-hide" disabled={preflightBusy !== null} onClick={() => void run(() => ignorePreflight(issue.id, true))}>Не показывать</button>}
          {issue.regenTool && onRegen && <button className="button small-button" disabled={preflightBusy !== null} onClick={() => onRegen(issue.regenTool!)}>{regenLabel}</button>}
          {issue.id === 'loot-advice' && <button className="button small-button" onClick={openSmartPatches}>Открыть «Умные патчи»</button>}
          {issue.id === 'world-map' && <button className="button small-button" onClick={openWorldMap}>Открыть «Карту мира»</button>}
          {issue.fixLabel && <button className="button small-button pf-fix" disabled={preflightBusy !== null} onClick={() => onFix(issue)}>{preflightBusy === issue.id ? 'Исправляем…' : issue.fixLabel}</button>}
        </>}
      </div>
      {open && issue.itemCount > 0 && <div className="pf-items" id={listId}><ul>{issue.items.map((item, index) => <ItemRow ini={issue.category === "ini"} key={`${item.label}:${index}`} item={item} />)}</ul>{issue.itemCount > issue.items.length && <p className="pf-more-items">и ещё {issue.itemCount - issue.items.length}</p>}</div>}
    </>}
    {resolved && <span className="pf-check-burst" aria-hidden="true">✦</span>}
  </article>;
}

function FixConfirmation({ issue, onCancel, onConfirm }: { issue: PreflightIssue; onCancel: () => void; onConfirm: () => void }) {
  const cancel = useRef<HTMLButtonElement>(null);
  const last = useRef<HTMLButtonElement>(null);
  const previous = useRef(document.activeElement as HTMLElement | null);
  const titleId = useId();
  useEffect(() => {
    cancel.current?.focus();
    const key = (event: KeyboardEvent) => {
      if (event.key === 'Escape') { event.stopImmediatePropagation(); event.preventDefault(); onCancel(); }
      if (event.key === 'Tab') {
        event.preventDefault();
        (document.activeElement === cancel.current ? last : cancel).current?.focus();
        event.stopImmediatePropagation();
      }
    };
    document.addEventListener('keydown', key, true);
    return () => { document.removeEventListener('keydown', key, true); previous.current?.focus(); };
  }, [onCancel]);
  return <div className="pf-confirm-backdrop"><section className="pf-confirm" role="alertdialog" aria-modal="true" aria-labelledby={titleId}>
    <span className="pf-confirm-icon"><FolderOpen size={26} /></span><span className="pf-kicker">ИЗМЕНЕНИЕ ФАЙЛОВ</span><h3 id={titleId}>{issue.fixLabel}?</h3><p>{issue.detail}</p>
    {!!issue.items.length && <ul>{issue.items.slice(0, 3).map((item, index) => <li key={index}>{item.mod && <b>{item.mod} · </b>}{item.label}</li>)}</ul>}
    <div className="pf-backup-note"><ShieldCheck size={18} /><span>Перед изменением будет создана резервная копия файлов.</span></div>
    <footer><button ref={cancel} className="button" onClick={onCancel}>Отмена</button><button ref={last} className="button primary" onClick={onConfirm}>Подтвердить</button></footer>
  </section></div>;
}

export function PreflightContent({ full = false, onLaunch, onDetails, launching = false }: {
  full?: boolean; onLaunch?: () => void; onDetails?: () => void; launching?: boolean;
}) {
  const state = useApp();
  const { preflightReport: report, preflightMode: mode, preflightBusy, preflightChecking, preflightResolved, preflightError, refreshPreflight, fixPreflight, run } = state;
  const [category, setCategory] = useState<PreflightCategory | 'all'>('all');
  const [query, setQuery] = useState('');
  const [confirm, setConfirm] = useState<PreflightIssue | null>(null);
  const cancelConfirm = useRef(() => setConfirm(null)).current;
  const order = useRef(new Map<string, number>());
  const search = query.trim().toLocaleLowerCase('ru');
  const matches = (row: PreflightIssue) => (category === 'all' || row.category === category) && (!search ||
    [row.title, row.detail, ...row.items.flatMap(item => [item.label, item.mod, item.path, item.note])].some(text => text?.toLocaleLowerCase('ru').includes(search)));
  const all = [...(report?.issues ?? []), ...preflightResolved];
  all.forEach(row => { if (!order.current.has(row.id)) order.current.set(row.id, order.current.size); });
  const filtered = all.filter(matches);
  const groups = (Object.keys(preflightCategories) as PreflightCategory[]).map(key => ({ key, rows: filtered.filter(row => row.category === key).sort((a, b) => severity[a.severity].rank - severity[b.severity].rank || order.current.get(a.id)! - order.current.get(b.id)!) }))
    .filter(group => group.rows.length).sort((a, b) => Math.min(...a.rows.map(row => severity[row.severity].rank)) - Math.min(...b.rows.map(row => severity[row.severity].rank)));
  const rebuild = (tool: RegenTool) => state.setRegenDialog({ tool, after: onLaunch ? async () => {
    const fresh = await api.preflightReport();
    const launchMode = await api.getPreflightMode();
    if (launchMode === 'block' && (fresh.scanning || fresh.issues.some(i => i.severity === 'error'))) { state.setToast('Пересборка завершена. Устраните остальные ошибки проверки перед запуском.'); return; }
    onLaunch();
  } : undefined });
  const safe = report?.issues.filter(row => row.fixRisk === 'safe' && row.fixLabel).length ?? 0;
  const errors = report?.issues.filter(row => row.severity === 'error').length ?? 0;
  const hasProblems = report?.issues.some(row => row.severity !== 'info');
  const blocked = mode === 'block' && errors > 0;
  const fix = (issue: PreflightIssue) => {
    if (issue.fixRisk === 'changes-files') setConfirm(issue);
    else void run(() => fixPreflight(issue.id));
  };
  const ignored = report?.ignored.filter(matches) ?? [];
  let cascade = 0;
  return <div className={`pf-root ${full ? 'pf-full' : 'pf-dialog-content'}`}>
    <Verdict />
    {apiMode === 'core' && usesLegacyPreflight() && <p className="pf-compat"><Info size={15} />Ядро выполняет только базовую проверку: окно и ядро DXMod разных версий. Переустановите DXMod для полной проверки.</p>}
    {preflightError && <p className="pf-error" role="alert"><AlertTriangle size={16} />{preflightError}<button className="button small-button" onClick={() => void run(refreshPreflight)}>Повторить</button></p>}
    {full && <div className="pf-filters"><label className="search-box"><Search size={17} /><input aria-label="Поиск по проверке" placeholder="Мод, плагин, файл или примечание…" value={query} onChange={event => setQuery(event.target.value)} />{query && <button aria-label="Очистить поиск" onClick={() => setQuery('')}><X size={15} /></button>}</label>
      <div className="pf-chips" aria-label="Категории проверки"><button aria-pressed={category === 'all'} onClick={() => setCategory('all')}>Все <b>{report?.issues.length ?? 0}</b></button>{(Object.keys(preflightCategories) as PreflightCategory[]).map(key => <button key={key} aria-pressed={category === key} onClick={() => setCategory(key)}>{preflightCategories[key]} <b>{report?.issues.filter(row => row.category === key).length ?? 0}</b></button>)}</div>
    </div>}
    <div className="pf-scroll" tabIndex={0} aria-label="Результаты проверки">
      {groups.map(group => <section className="pf-category" key={group.key}><h3><span>{preflightCategories[group.key]}</span><b>{group.rows.length}</b></h3>{group.rows.map(issue => <IssueRow key={issue.id} issue={issue} index={cascade++} onFix={fix} regenLabel={onLaunch ? "Пересобрать и играть" : "Пересобрать"} onRegen={(!onLaunch || state.regenSettings?.offerBeforeLaunch) && !state.regenUnavailable && !state.toolRunning ? rebuild : undefined} resolved={preflightResolved.some(row => row.id === issue.id)} search={full ? search : ''} />)}</section>)}
      {!filtered.length && report && <div className={`pf-empty ${query || category !== 'all' ? 'pf-no-matches' : ''}`}>{query || category !== 'all' ? <Search size={30} /> : <ShieldCheck size={30} />}<h4>{query || category !== 'all' ? ignored.length ? 'В активных замечаниях совпадений нет' : 'Ничего не найдено' : report.scanning ? 'Быстрые проверки пройдены' : 'Замечаний нет'}</h4><p>{query || category !== 'all' ? ignored.length ? 'Совпадения есть в разделе «Не показываются» ниже.' : 'Измените фильтр или поисковый запрос.' : report.scanning ? 'Проверяем DLL, анимации, модели и правила распределения.' : 'Хорошего путешествия по Скайриму.'}</p></div>}
      {full && <details className="pf-ignored"><summary><ChevronDown size={15} />Не показываются <b>{report?.ignored.length ?? 0}</b></summary><p>Замечания, которые вы решили не показывать, не влияют на запуск. При изменении их файлов проверка покажет их снова.</p>{ignored.map((issue, index) => <IssueRow key={issue.id} issue={issue} index={index} onFix={fix} hidden search={search} />)}{!ignored.length && <p>{report?.ignored.length ? 'В этом разделе нет замечаний по текущему фильтру.' : 'Вы ещё не выбрали замечания, которые не нужно показывать.'}</p>}</details>}
    </div>
    {full && <PreflightModeSelector />}
    <div className="pf-footer">
      <div className="pf-footer-actions"><button className="button pf-safe" disabled={!safe || preflightBusy !== null || !report} onClick={() => void run(() => fixPreflight(null))}><Sparkles size={15} />{preflightBusy === 'all' ? 'Исправляем…' : 'Исправить всё безопасное'} <b>{safe}</b></button>
        {full ? <button className="button" disabled={preflightChecking || report?.scanning || preflightBusy !== null} onClick={() => void run(refreshPreflight)}><RefreshCw size={15} />Проверить снова</button> : <button className="pf-details" onClick={onDetails}>Подробнее <ArrowRight size={14} /></button>}
        {onLaunch && <button className="button primary pf-play" disabled={blocked || !report || mode === null || preflightBusy !== null || launching || state.toolRunning || (mode === 'block' && (report.scanning || preflightChecking))} onClick={onLaunch}>{launching ? 'Запуск…' : hasProblems && mode === 'warn' ? 'Всё равно играть' : 'Играть'}<ArrowRight size={15} /></button>}
      </div>
      {blocked ? <p className="pf-block-reason"><ShieldAlert size={14} />Запуск недоступен: сначала устраните ошибки сборки.</p> : mode === 'block' && (report?.scanning || preflightChecking) ? <p className="pf-footnote">Дождитесь завершения проверки перед запуском.</p> : <p className="pf-footnote">{report ? `Проверено ${new Date(report.checkedAt).toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit' })} · ${report.durationMs} мс` : 'Получаем отчёт…'}{!full && (report?.ignored.length ?? 0) > 0 && ` · не показываются: ${report!.ignored.length}`}{mode === 'off' && ' · проверка перед запуском отключена'}</p>}
    </div>
    {confirm && <FixConfirmation issue={confirm} onCancel={cancelConfirm} onConfirm={() => { const issue = confirm; setConfirm(null); void run(() => fixPreflight(issue.id)); }} />}
  </div>;
}

export function PreflightScreen() {
  return <section className="screen-panel pf-screen"><div className="pf-screen-intro"><ShieldCheck size={18} /><p>Зависимости, совместимость файлов и готовность сборки к запуску.</p></div><PreflightContent full /></section>;
}
