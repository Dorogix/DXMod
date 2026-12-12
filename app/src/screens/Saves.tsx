import { useEffect, useRef, useState } from 'react';
import { Activity, ArrowLeft, ArrowRight, Check, ChevronRight, FolderOpen, HeartPulse, LoaderCircle, RotateCcw, ShieldCheck, Trash2, TriangleAlert } from 'lucide-react';
import { api, apiMode, demoMarks } from '../api';
import type { LevelUpPlan, SaveCleanPlan, SaveCleanResult, SaveCounts, SaveDiagnosis, SaveFix, SaveInfo, SaveSummary } from '../api/contract';
import { isMissingCommand } from '../api/preflightCompat';
import { Modal } from '../components/Dialogs';
import { SaveLevelEditor } from '../components/SaveLevelEditor';
import { useApp } from '../state/store';
import { plural } from '../format';
import '../Saves.css';

const errorText = (error: unknown) => isMissingCommand(error) ? 'Эта версия ядра ещё не поддерживает действие. Обновите ядро DXMod, чтобы пользоваться Доктором сейвов.' : error instanceof Error ? error.message : String(error);
const mb = (bytes: number) => `${(bytes / 1024 / 1024).toLocaleString('ru-RU', { minimumFractionDigits: 1, maximumFractionDigits: 1 })} МБ`;
const stamp = (value: string) => new Date(value).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', year: 'numeric', hour: '2-digit', minute: '2-digit' });
const signed = (value: number) => `${value > 0 ? '+' : value < 0 ? '−' : ''}${Math.abs(value).toLocaleString('ru-RU')}`;
const saveLabel = (save: SaveInfo) => {
  const number = save.name.match(/^Save(\d+)_/i)?.[1] ?? save.number;
  return number === null ? save.name : `Save${number}`;
};
const levelTarget = (save: SaveInfo) => save.levelUp?.targetLevel ?? save.name.match(/_DXModLv(\d+)$/i)?.[1];
const title = (save: SaveInfo) => `${saveLabel(save)} · ${save.character || 'Неизвестный персонаж'} · ур. ${save.level ?? '—'}`;
const levelSaveNote = (save: SaveInfo) => `Создан редактором уровня: игра предложит повысить уровень до ${levelTarget(save)} в меню навыков. В меню загрузки игры выглядит ${save.number === null ? 'как исходный сейв.' : `как «Сохранение ${save.number}» — по номеру из сейва.`}`;
const newest = (rows: SaveInfo[]) => [...rows].sort((a, b) => Date.parse(b.time) - Date.parse(a.time));
const planContents = ({ file, fixes, threadScripts, warnings }: SaveCleanPlan) => JSON.stringify({ file, fixes, threadScripts: [...threadScripts].sort(), warnings });
const legacyInfo = (row: SaveSummary): SaveInfo => ({ ...row, number: null, race: null, gameDate: null, screenshot: null, coSaveBytes: null, plugins: null, health: 'unknown', healthNote: 'Здоровье не проверено: требуется новое ядро.', hasBackup: false });
const countLabels: [keyof SaveCounts, string][] = [
  ['scriptInstances', 'Экземпляры скриптов'], ['unattachedInstances', 'Без привязки'], ['activeThreads', 'Активные потоки'],
  ['suspendedStacks', 'Приостановленные'], ['functionMessages', 'Сообщения функций'], ['undefinedScripts', 'Скрипты удалённых модов'],
];
const fixes: { id: SaveFix; label: string; note: string }[] = [
  { id: 'zero-threads', label: 'Обнулить выполняющиеся потоки', note: 'Только у выбранных скриптов. Приостановленные стеки сохраняются.' },
  { id: 'remove-unattached', label: 'Убрать экземпляры без привязки', note: 'Скрипты, у которых больше нет объекта владельца.' },
  { id: 'remove-undefined', label: 'Убрать скрипты удалённых модов', note: 'Экземпляры, для которых в текущей Data нет скрипта .pex.' },
];

function Health({ save, legacy = false }: { save: SaveInfo; legacy?: boolean }) {
  return <span className={`sv-health sv-health-${save.health}`}>{save.health === 'unknown' && !legacy ? <LoaderCircle className="sv-spin" size={12} /> : <i />}{({ ok: 'В порядке', warning: 'Есть замечания', bad: 'Нужна проверка', unknown: legacy ? 'Не проверен' : 'проверяется…' })[save.health]}</span>;
}

function SaveLevelTag({ save }: { save: SaveInfo }) {
  const target = levelTarget(save);
  return target ? <span className="sv-level-tag" title={levelSaveNote(save)}>DXMod: опыт до ур. {target}</span> : null;
}

function Trend({ rows }: { rows: SaveInfo[] }) {
  const points = newest(rows).slice(0, 12).reverse();
  if (points.length < 2) return <span className="sv-muted">Для графика нужен ещё один сейв</span>;
  const values = points.map(row => row.sizeBytes), min = Math.min(...values), max = Math.max(...values), span = Math.max(max - min, 100_000);
  const coordinates = points.map((row, i) => `${4 + i * 142 / (points.length - 1)},${34 - (row.sizeBytes - min) / span * 27}`).join(' ');
  const delta = points[points.length - 1].sizeBytes - points[0].sizeBytes;
  return <div className="sv-trend"><svg viewBox="0 0 150 42" role="img" aria-label={`Размер последних ${points.length} сейвов: от ${mb(values[0])} до ${mb(values[values.length - 1])}`}><path d="M4 35H146" stroke="currentColor" opacity=".15" /><polyline points={coordinates} fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round" /><circle cx="146" cy={34 - (values[values.length - 1] - min) / span * 27} r="3" fill="currentColor" /></svg><span>Последние {points.length}<b>{delta < 0 ? '−' : '+'}{mb(Math.abs(delta))}</b></span></div>;
}

export function SavesScreen({ targetFile }: { targetFile?: string | null }) {
  const { instance, game, run, setToast } = useApp();
  const [rows, setRows] = useState<SaveInfo[]>([]), [loading, setLoading] = useState(true), [legacy, setLegacy] = useState(false);
  const [error, setError] = useState(''), [revision, setRevision] = useState(0), [onlyProblems, setOnlyProblems] = useState(false);
  const [selected, setSelected] = useState<SaveInfo | null>(null), [diagnosis, setDiagnosis] = useState<SaveDiagnosis | null>(null), [diagnosing, setDiagnosing] = useState(false);
  const [wizard, setWizard] = useState<{ fix?: SaveFix } | null>(null), [confirm, setConfirm] = useState<'restore' | 'trash' | null>(null);
  const [busy, setBusy] = useState(false);
  const [levelBusy, setLevelBusy] = useState(false), [levelResult, setLevelResult] = useState<{ save: SaveInfo; plan: LevelUpPlan; sourceNumber: number | null } | null>(null);
  const [highlightedFile, setHighlightedFile] = useState<string | null>(null);
  const resultRef = useRef<HTMLDivElement>(null);
  const request = useRef(0), alive = useRef(true), lock = useRef(false);
  useEffect(() => { alive.current = true; return () => { alive.current = false; request.current++; }; }, []);
  useEffect(() => {
    request.current++; setSelected(null); setDiagnosis(null); setDiagnosing(false); setLevelResult(null); setHighlightedFile(null); setLevelBusy(false);
  }, [instance?.path, instance?.activeProfile]);
  useEffect(() => { if (levelResult) { resultRef.current?.focus(); resultRef.current?.scrollIntoView({ block: 'start' }); } }, [levelResult]);
  useEffect(() => {
    let active = true, fallback = false, sawEvent = false;
    setLoading(true); setError(''); setLegacy(false);
    const off = api.onSaves(result => { if (active && !fallback) { sawEvent = true; setRows(newest(result)); } });
    void api.listSaveInfos().then(result => { if (active && !sawEvent) setRows(newest(result)); }).catch(async failure => {
      if (!active) return;
      if (isMissingCommand(failure)) {
        fallback = true; setLegacy(true);
        try { const old = await api.listSaves(); if (active) setRows(newest(old.map(legacyInfo))); }
        catch (error) { if (active) setError(errorText(error)); }
      } else setError(errorText(failure));
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; off(); };
  }, [instance?.path, instance?.activeProfile, revision]);

  const open = async (save: SaveInfo) => {
    const id = ++request.current; setSelected(save); setDiagnosis(null); setDiagnosing(true); setError('');
    try { const d = await api.diagnoseSave(save.file); if (alive.current && request.current === id) setDiagnosis(d); }
    catch (failure) { if (alive.current && request.current === id) setError(errorText(failure)); }
    finally { if (alive.current && request.current === id) setDiagnosing(false); }
  };
  const openedTarget = useRef<string | null>(null);
  useEffect(() => {
    if (!targetFile || loading || openedTarget.current === targetFile) return;
    openedTarget.current = targetFile;
    const save = rows.find(row => row.file.toLocaleLowerCase() === targetFile.toLocaleLowerCase());
    if (save) void open(save);
    else setError(`Связанный сейв «${targetFile.split(/[\\/]/).pop()}» не найден в этом профиле.`);
  }, [targetFile, loading, rows]);
  const back = () => { request.current++; setSelected(null); setDiagnosis(null); setDiagnosing(false); setError(''); };
  const reloadDiagnosis = async () => {
    if (!selected) return;
    const result = await Promise.allSettled([api.listSaveInfos(), api.diagnoseSave(selected.file)]);
    if (!alive.current) return;
    if (result[0].status === 'fulfilled') setRows(newest(result[0].value));
    if (result[1].status === 'fulfilled') setDiagnosis(result[1].value);
    const failed = result.find(r => r.status === 'rejected');
    if (failed?.status === 'rejected') setError(`Действие выполнено, но данные не обновились. ${errorText(failed.reason)}`);
  };
  const mutate = async () => {
    if (!selected || !confirm || lock.current) return;
    lock.current = true; setBusy(true); setError('');
    try {
      if (confirm === 'restore') { await api.restoreSaveBackup(selected.file); if (alive.current) { setToast('Оригинал восстановлен. Очищенная версия сохранена в резервной папке.'); setConfirm(null); await reloadDiagnosis(); } }
      else { await api.trashSave(selected.file); if (alive.current) { setRows(current => current.filter(row => row.file !== selected.file)); setConfirm(null); back(); setToast('Сейв и co-save перенесены в dxmod\\replaced\\saves.'); } }
    } catch (failure) { if (alive.current) setError(errorText(failure)); }
    finally { lock.current = false; if (alive.current) setBusy(false); }
  };
  const current = rows.find(row => row.file === selected?.file) ?? selected;
  const scanning = !legacy && rows.some(row => row.health === 'unknown');
  const problematic = rows.filter(row => row.health === 'bad' || row.health === 'warning');
  const characters = [...new Set(rows.map(row => row.character || 'Неизвестный персонаж'))];
  const writeBlock = instance?.mo2Running ? 'Закройте MO2 перед изменением сейва.' : game.state === 'running' || game.state === 'preparing' ? 'Закройте Skyrim перед изменением сейва.' : null;
  const canMutate = !legacy && !writeBlock && !levelBusy;
  const openSavesFolder = () => void run(async () => { await api.openFolder('saves'); if (apiMode === 'mock') setToast('Демо: папка сейвов откроется в настольной версии.'); });
  const levelCreated = (save: SaveInfo, plan: LevelUpPlan) => {
    setRows(rows => newest([save, ...rows.filter(row => row.file !== save.file)]));
    setOnlyProblems(false); setHighlightedFile(save.file); back(); setLevelResult({ save, plan, sourceNumber: current?.number ?? null });
  };
  return <section className="sv-screen" aria-label="Сейвы">
    <div className="sv-toolbar"><div><span className="sv-eyebrow">ВАША ИСТОРИЯ В СКАЙРИМЕ</span><p>Каждое приключение заслуживает здорового сейва.</p></div><button className="button" onClick={openSavesFolder}><FolderOpen size={15} />Открыть папку сейвов</button></div>
    <div className="sv-scroll">
      {legacy && <div className="sv-note sv-legacy" data-testid="saves-legacy"><HeartPulse size={23} /><div><b>Доктор сейвов недоступен: окно и ядро DXMod разных версий</b><p>Доступен список из текущей версии DXMod. Здоровье и наличие оригиналов пока не проверены; диагностика и очистка недоступны.</p></div></div>}
      {error && !confirm && <div className="sv-error" role="alert">{error}<button className="button" onClick={() => selected ? void open(selected) : setRevision(n => n + 1)}>Повторить</button></div>}
      {selected && current ? <>
        <button className="sv-back" disabled={levelBusy} onClick={back}><ArrowLeft size={15} />Все сейвы</button>
        <div className="sv-detail-head"><div><span className="sv-eyebrow">ДОКТОР СЕЙВОВ</span><h3>{title(current)}</h3><SaveLevelTag save={current} />{levelTarget(current) && <p>{levelSaveNote(current)}</p>}<p>{current.location || 'Локация не прочитана'} · {stamp(current.time)}</p></div><Health save={current} legacy={legacy} /></div>
        <SaveLevelEditor key={`${instance?.path}:${instance?.activeProfile}:${current.file}`} save={current} writeBlock={writeBlock || (busy ? 'Дождитесь завершения действия с сейвом.' : null)} onCreated={levelCreated} onBusy={setLevelBusy} />
        {diagnosing ? <div className="sv-note" role="status"><LoaderCircle className="sv-spin" size={20} />Читаем Papyrus и проверяем скрипты…</div> : diagnosis && <>
          <div className="sv-counts">{countLabels.map(([key, label]) => <div key={key} className={diagnosis.counts[key] > 0 && ['unattachedInstances', 'undefinedScripts'].includes(key) || key === 'activeThreads' && diagnosis.counts[key] > 100 ? 'sv-count-warn' : ''}><strong>{diagnosis.counts[key].toLocaleString('ru-RU')}</strong><span>{label}</span></div>)}</div>
          <div className="sv-growth"><Activity size={17} /><div><b>{diagnosis.growth ? `${diagnosis.growth.sizeDelta < 0 ? '−' : '+'}${mb(Math.abs(diagnosis.growth.sizeDelta))}, ${signed(diagnosis.growth.threadsDelta)} ${plural(Math.abs(diagnosis.growth.threadsDelta), 'поток', 'потока', 'потоков')}` : 'Первый сейв персонажа'}</b><span>{diagnosis.growth ? `Относительно ${diagnosis.growth.prevFile.split(/[\\/]/).pop()} · ${signed(diagnosis.growth.instancesDelta)} экземпляров скриптов` : 'Пока нет предыдущего сейва для сравнения'}</span></div><span>{mb(diagnosis.sizeBytes)}<small>Papyrus · {mb(diagnosis.papyrusBytes)}</small></span></div>
          <div className="sv-detail-actions"><button className="button primary" disabled={!canMutate} onClick={() => setWizard({})}><HeartPulse size={15} />Выбрать очистку</button>{current.hasBackup && <button className="button" disabled={!canMutate} onClick={() => { setError(''); setConfirm('restore'); }}><RotateCcw size={15} />Вернуть оригинал</button>}<button className="button sv-trash" disabled={!canMutate} onClick={() => { setError(''); setConfirm('trash'); }}><Trash2 size={15} />Убрать сейв</button></div>
          {writeBlock && <p className="sv-note">{writeBlock}</p>}
          <h3 className="sv-section-title">Что заметил доктор <span>{diagnosis.problems.length}</span></h3>
          {diagnosis.problems.length ? diagnosis.problems.map(problem => <article className={`sv-problem sv-problem-${problem.severity}`} key={problem.id}><TriangleAlert size={17} /><div><h4>{problem.title}</h4><p>{problem.detail}</p></div>{problem.fix && <button className="button" disabled={!canMutate} onClick={() => setWizard({ fix: problem.fix! })}>Выбрать исправление<ChevronRight size={14} /></button>}</article>) : <p className="sv-note sv-good"><ShieldCheck size={20} />По текущему анализу проблем не найдено.</p>}
          <h3 className="sv-section-title">Потоки Papyrus <span>{diagnosis.threadGroups.length} групп</span></h3>
          <div className="sv-table-wrap"><table className="sv-table"><thead><tr><th>Скрипт / событие</th><th>Потоки</th><th>Приост.</th><th>Мод</th></tr></thead><tbody>{[...diagnosis.threadGroups].sort((a, b) => b.count - a.count).map(group => <tr key={`${group.script}:${group.event}`} className={group.count >= 50 && group.suspended > 0 ? 'sv-stuck' : ''}><td><code>{group.script}</code><small>{group.event || 'Без события'}</small></td><td><b>×{group.count}</b></td><td>{group.suspended}</td><td>{group.mod || 'Не определён'}</td></tr>)}</tbody></table>{!diagnosis.threadGroups.length && <p className="sv-muted">Активных потоков нет.</p>}</div>
          <div className="sv-missing"><section><h3 className="sv-section-title">Скрипты удалённых модов</h3>{diagnosis.undefinedScripts.length ? diagnosis.undefinedScripts.map(row => <div key={row.script}><code>{row.script}</code><b>×{row.instances}</b></div>) : <p>Не обнаружены</p>}</section><section><h3 className="sv-section-title">Отсутствующие плагины</h3>{diagnosis.missingPlugins.length ? diagnosis.missingPlugins.map(plugin => <code key={plugin}>{plugin}</code>) : <p>Не обнаружены</p>}</section></div>
        </>}
      </> : <>
        {levelResult && <div className="sv-level-success" ref={resultRef} tabIndex={-1} data-testid="save-level-success"><div className="sv-level-success-icon"><Check size={23} /></div><div><span className="sv-eyebrow">Новый сейв готов</span><h3>Опыт добавлен — повысьте уровень в игре</h3><code>{levelResult.save.file.split(/[\\/]/).pop()}</code><p>+{levelResult.plan.xpToAdd.toLocaleString('ru-RU')} опыта · {levelResult.plan.levelUps} {plural(levelResult.plan.levelUps, 'повышение', 'повышения', 'повышений')} через Tab → Навыки. После выбора характеристик сохранитесь в новую ячейку.</p><p>В меню загрузки он выглядит {levelResult.sourceNumber === null ? 'как исходный сейв' : `как «Сохранение ${levelResult.sourceNumber}»`}: тот же уровень, место и время, что у исходного. Узнать его можно по предложению повысить уровень в меню навыков.</p><button className="button" onClick={openSavesFolder}><FolderOpen size={15} />Открыть папку сейвов</button></div></div>}
        <div className="sv-overview"><div className="sv-overview-icon"><HeartPulse size={26} strokeWidth={1.5} /></div><div><span className="sv-eyebrow">ДОКТОР СЕЙВОВ{demoMarks ? ' · ДЕМО' : ''}</span><h3>{loading ? 'Собираем историю…' : `${rows.length} ${plural(rows.length, 'сейв', 'сейва', 'сейвов')} под присмотром`}</h3><p>{legacy ? 'Диагностика требует нового ядра' : scanning ? `Проверено ${rows.filter(row => row.health !== 'unknown').length} из ${rows.length}. Остальные проверяются в фоне.` : `${rows.filter(row => row.health === 'ok').length} в порядке · ${problematic.length} с замечаниями`}</p></div><span className={`sv-scan-mark ${scanning ? 'scanning' : ''}`} role="status">{scanning ? <><LoaderCircle className="sv-spin" size={15} />Проверка в фоне</> : legacy ? 'Без диагностики' : <><Check size={15} />Проверка завершена</>}</span></div>
        <div className="sv-list-heading"><span>Новые сверху · по персонажам</span><label><input type="checkbox" checked={onlyProblems} onChange={e => setOnlyProblems(e.target.checked)} />Только с проблемами{!legacy && ` · ${problematic.length}`}</label></div>
        {characters.map(character => {
          const all = rows.filter(row => (row.character || 'Неизвестный персонаж') === character), visible = all.filter(row => !onlyProblems || row.health === 'bad' || row.health === 'warning');
          return visible.length ? <section className="sv-character" key={character}><header><div><h3>{character}</h3><span>{all.length} {plural(all.length, 'сейв', 'сейва', 'сейвов')} · {all[0].race || 'раса не прочитана'}</span></div><Trend rows={all} /></header><div className="sv-grid">{visible.map(save => <article className={`sv-card ${save.file === highlightedFile ? 'sv-card-selected' : ''}`} key={save.file} data-save={save.name} data-health={save.health} data-selected={save.file === highlightedFile}><button className="sv-card-open" aria-current={save.file === highlightedFile ? 'true' : undefined} disabled={legacy} aria-label={`Диагностика ${save.name}`} onClick={() => void open(save)}><div className={`sv-thumbnail ${!save.screenshot ? 'sv-thumbnail-empty' : ''}`}>{save.screenshot ? <img src={save.screenshot} alt={`Место сохранения: ${save.location || save.name}`} loading="lazy" /> : <HeartPulse size={30} strokeWidth={1} />}<Health save={save} legacy={legacy} /><span className="sv-thumb-location">{save.location || 'Локация не прочитана'}</span></div><div className="sv-card-body">{save.file === highlightedFile && <span className="sv-created-mark"><Check size={13} />Новый сейв с добавленным опытом</span>}<h4>{title(save)}</h4><SaveLevelTag save={save} /><p>{save.gameDate || 'Игровая дата не прочитана'}</p><time dateTime={save.time}>{stamp(save.time)}</time><div className="sv-sizes"><b>{mb(save.sizeBytes)}</b><span>co-save · {save.coSaveBytes === null ? 'нет данных' : mb(save.coSaveBytes)}</span></div><p className={`sv-health-note ${save.health === 'bad' ? 'bad' : ''}`}>{save.healthNote || 'Ожидает фоновой проверки Papyrus'}</p><span className="sv-card-bottom">{save.hasBackup ? <span className="sv-original"><ShieldCheck size={13} />есть оригинал</span> : <span>{legacy ? 'Нет данных о резервной копии' : 'Оригинал будет сохранён при очистке'}</span>}<ChevronRight size={16} /></span></div></button></article>)}</div></section> : null;
        })}
        {!loading && (!rows.length || onlyProblems && !problematic.length) && <div className="sv-empty"><ShieldCheck size={32} /><h3>{onlyProblems ? scanning ? 'Проверка ещё идёт' : legacy ? 'Здоровье пока не проверено' : 'Сейвов с проблемами нет' : 'Сохранения пока не найдены'}</h3><p>{scanning ? 'Сейвы с замечаниями появятся здесь по мере проверки.' : onlyProblems ? 'Отключите фильтр, чтобы увидеть все сохранения.' : 'Проверьте папку сейвов активного профиля.'}</p></div>}
      </>}
    </div>
    {wizard && current && diagnosis && <CleanWizard save={current} diagnosis={diagnosis} initialFix={wizard.fix} onClose={() => setWizard(null)} onCleaned={reloadDiagnosis} />}
    {confirm && current && <Modal title={confirm === 'restore' ? 'Вернуть оригинал?' : 'Убрать сейв?'} subtitle={current.name} className="sv-dialog sv-confirm" onClose={() => { if (!busy) { setConfirm(null); setError(''); } }}>
      {confirm === 'restore' ? <><RotateCcw size={28} /><p>Оригинал <b>{current.name}</b> из <code>dxmod\saves-backup</code> займёт место очищенного сейва.</p><p>Очищенная версия останется в резервной папке. Закройте игру перед восстановлением.</p></> : <><Trash2 size={28} /><p><b>{current.name}</b> вместе с co-save переносится в <code>dxmod\replaced\saves</code>, не удаляется.</p><p>Он исчезнет из списка сохранений игры. Оригинал в резервной папке сохранится.</p></>}
      {writeBlock && <p className="sv-error" role="alert">{writeBlock}</p>}{error && <p className="sv-error" role="alert">{error}</p>}<footer><button className="button" disabled={busy} onClick={() => { setConfirm(null); setError(''); }}>Отмена</button><button className="button primary" disabled={busy || !!writeBlock} onClick={() => void mutate()}>{busy ? 'Выполняем…' : confirm === 'restore' ? 'Да, вернуть оригинал' : 'Перенести сейв'}</button></footer>
    </Modal>}
  </section>;
}

function CleanGuidance() {
  return <div className="sv-guidance"><ShieldCheck size={20} /><div><b>Оригинал можно вернуть одним нажатием</b><p>Оригинал попадёт в <code>dxmod\saves-backup</code>. Кнопка «Вернуть оригинал» поставит его обратно.</p><p>Очистка останавливает текущую работу выбранных скриптов — это то же действие, что выполняет ReSaver.</p><p><strong>Загрузите очищенный сейв, подождите минуту и сохранитесь в НОВЫЙ слот.</strong></p></div></div>;
}

function CleanWizard({ save, diagnosis, initialFix, onClose, onCleaned }: { save: SaveInfo; diagnosis: SaveDiagnosis; initialFix?: SaveFix; onClose: () => void; onCleaned: () => Promise<void> }) {
  const { instance, game } = useApp();
  const [step, setStep] = useState<'choose' | 'preview' | 'result'>('choose');
  const [selected, setSelected] = useState<SaveFix[]>(initialFix ? [initialFix] : []), [scripts, setScripts] = useState<string[]>([]);
  const [plan, setPlan] = useState<SaveCleanPlan | null>(null), [result, setResult] = useState<SaveCleanResult | null>(null);
  const [busy, setBusy] = useState(false), [error, setError] = useState(''), [unsupported, setUnsupported] = useState(false);
  const alive = useRef(true), lock = useRef(false);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  const close = () => { if (!lock.current) onClose(); };
  const toggleFix = (fix: SaveFix) => { setSelected(rows => rows.includes(fix) ? rows.filter(row => row !== fix) : [...rows, fix]); setError(''); };
  const threadScripts = selected.includes('zero-threads') ? scripts : [];
  const groups = [...new Set(diagnosis.threadGroups.map(g => g.script))].map(script => {
    const rows = diagnosis.threadGroups.filter(g => g.script === script);
    return { script, running: rows.reduce((n, g) => n + Math.max(0, g.count - g.suspended), 0), suspended: rows.reduce((n, g) => n + g.suspended, 0), events: rows.map(g => `${g.event || 'без события'} ×${g.count}`).join(' · '), mod: rows[0].mod };
  }).sort((a, b) => b.suspended + b.running - a.suspended - a.running);
  const localBlock = instance?.mo2Running ? 'MO2 запущен. Закройте MO2 перед изменением сейва.' : game.state === 'running' || game.state === 'preparing' ? 'Игра запущена. Закройте Skyrim перед изменением сейва.' : null;
  const action = async (clean: boolean) => {
    if (lock.current) return;
    lock.current = true; setBusy(true); setError('');
    try {
      if (clean) {
        // Recheck immediately before writing: the game may have started after preview.
        const fresh = await api.planSaveClean(save.file, selected, threadScripts);
        if (!alive.current) return;
        setPlan(fresh);
        if (fresh.blocked) return;
        if (!plan || planContents(fresh) !== planContents(plan)) { setError('План изменился после предпросмотра. Проверьте обновлённые действия и подтвердите очистку ещё раз.'); return; }
        const cleaned = await api.cleanSave(save.file, selected, threadScripts);
        if (alive.current) { setResult(cleaned); setStep('result'); await onCleaned(); }
      } else { const preview = await api.planSaveClean(save.file, selected, threadScripts); if (alive.current) { setPlan(preview); setStep('preview'); } }
    } catch (failure) { if (alive.current) { setError(errorText(failure)); if (isMissingCommand(failure)) setUnsupported(true); } }
    finally { lock.current = false; if (alive.current) setBusy(false); }
  };
  return <Modal title={step === 'result' ? 'Очистка завершена' : 'Очистка сейва'} subtitle={`${save.name} · ДОКТОР СЕЙВОВ`} className="sv-dialog" onClose={close}>
    <ol className="sv-steps" aria-label="Этапы очистки">{['Выбор', 'Предпросмотр', 'Результат'].map((label, i) => <li key={label} aria-current={i === ['choose', 'preview', 'result'].indexOf(step) ? 'step' : undefined}><span>{i + 1}</span>{label}</li>)}</ol>
    {error && <p className="sv-error" role="alert">{error}</p>}
    {step === 'choose' && <div data-testid="save-clean-choose"><p className="sv-dialog-intro">Выберите действия. Сначала доктор покажет точный объём изменений.</p><fieldset className="sv-fix-options" disabled={busy}><legend>Что очистить</legend>{fixes.map(fix => {
      const count = fix.id === 'remove-unattached' ? diagnosis.counts.unattachedInstances : fix.id === 'remove-undefined' ? diagnosis.counts.undefinedScripts : groups.reduce((n, g) => n + g.running, 0);
      return <label key={fix.id} className={selected.includes(fix.id) ? 'selected' : ''}><input type="checkbox" checked={selected.includes(fix.id)} disabled={count === 0} onChange={() => toggleFix(fix.id)} /><span><b>{fix.label}</b><small>{fix.note}</small></span><strong>{count}</strong></label>;
    })}</fieldset>{selected.includes('zero-threads') && <fieldset className="sv-thread-options" disabled={busy}><legend>У каких скриптов остановить текущую работу</legend><div className="sv-thread-grid">{groups.map(group => <label key={group.script}><input type="checkbox" checked={scripts.includes(group.script)} disabled={!group.running} aria-label={`Обнулить ${group.script}`} onChange={() => setScripts(rows => rows.includes(group.script) ? rows.filter(row => row !== group.script) : [...rows, group.script])} /><span><b><code>{group.script}</code><small>{group.mod || 'Мод не определён'}</small></b><small>{group.events}</small><small>{group.running} выполняется · {group.suspended} приостановлено</small></span></label>)}</div><p className="sv-muted">Выбирается скрипт целиком, во всех событиях. Выбрано выполняющихся потоков: <b>{groups.filter(group => scripts.includes(group.script)).reduce((n, group) => n + group.running, 0)}</b>.</p></fieldset>}<CleanGuidance /></div>}
    {step === 'preview' && plan && <div data-testid="save-clean-preview"><h3 className="sv-preview-title">Будет изменено в {save.name}</h3><div className="sv-plan-items">{plan.fixes.map(fix => <article key={fix.fix}><div><b>{fixes.find(row => row.id === fix.fix)?.label || fix.fix}</b><p>{fix.detail}</p></div><strong>{fix.count}</strong></article>)}</div>{plan.threadScripts.length > 0 && <p className="sv-muted">Выбранные скрипты: {plan.threadScripts.join(', ')}</p>}{plan.warnings.map((warning, i) => <p className="sv-warning" key={i}><TriangleAlert size={16} />{warning}</p>)}{(plan.blocked || localBlock) && <p className="sv-error" role="alert" data-testid="save-clean-blocked">{plan.blocked || localBlock}</p>}<CleanGuidance /></div>}
    {step === 'result' && result && <div className="sv-result" data-testid="save-clean-result"><div className="sv-result-icon"><Check size={28} /></div><h3>Оригинал в сохранности</h3><p>{result.message}</p><div className="sv-table-wrap"><table className="sv-table"><thead><tr><th>Показатель</th><th>До</th><th /><th>После</th></tr></thead><tbody>{countLabels.map(([key, label]) => <tr key={key} className={result.before[key] !== result.after[key] ? 'sv-changed' : ''}><td>{label}</td><td>{result.before[key].toLocaleString('ru-RU')}</td><td><ArrowRight size={14} /></td><td><b>{result.after[key].toLocaleString('ru-RU')}</b></td></tr>)}</tbody></table></div><p className="sv-backup-path">Оригинал: <code>{result.backup}</code></p><CleanGuidance /></div>}
    <footer>{step === 'choose' ? <><button className="button" disabled={busy} onClick={close}>Отмена</button><button className="button primary" disabled={busy || unsupported || !selected.length || selected.includes('zero-threads') && !scripts.length} onClick={() => void action(false)}>{busy ? 'Готовим план…' : 'Предпросмотр'}<ArrowRight size={15} /></button></> : step === 'preview' ? <><button className="button" disabled={busy} onClick={() => { setStep('choose'); setPlan(null); setError(''); }}>Назад к выбору</button><button className="button primary" disabled={busy || unsupported || !!plan?.blocked || !!localBlock || !plan?.fixes.some(fix => fix.count > 0)} onClick={() => void action(true)}>{busy ? 'Очищаем…' : 'Очистить с резервной копией'}</button></> : <button className="button primary" disabled={busy} onClick={close}>К диагностике сейва</button>}</footer>
  </Modal>;
}
