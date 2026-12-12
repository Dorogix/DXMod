import { useEffect, useState } from 'react';
import { ArrowRight, ArrowUpRight, Boxes, Check, ChevronRight, Clock3, Download, FolderOutput, Layers3, Mountain, Play, ShieldCheck, WandSparkles, Workflow, Wrench } from 'lucide-react';
import { api, openExternal } from '../api';
import type { DotnetSdkPlan, Executable, ToolId, ToolInfo, RegenTool } from '../api/contract';
import { isMissingCommand } from '../api/preflightCompat';
import { useApp } from '../state/store';
import { useNexus } from '../components/NexusContext';
import { Dropdown } from '../components/Dropdown';
import { ExecutableIcon } from '../components/ExecutableIcon';
import { Features } from '../components/Features';
import { Modal } from '../components/Dialogs';
import { ProgramsDialog } from '../components/ProgramsDialog';
import { formatBytes } from '../format';
import '../Tools.css';
import { GeneratorRegen, RegenActivity } from '../components/Regen';

const order: ToolId[] = ['xedit', 'bodyslide', 'pandora', 'dyndolod', 'xlodgen', 'synthesis'];
const names: Partial<Record<ToolId, string>> = { xedit: 'xEdit', pandora: 'Pandora' };
const icons = { xedit: Layers3, bodyslide: Boxes, pandora: WandSparkles, dyndolod: Mountain, xlodgen: Mountain, synthesis: Workflow };
const sourceNames = { mo2: 'Программа MO2', tools: 'Папка tools сборки', mod: 'Мод сборки', dxmod: 'Установлен DXMod', user: 'Указан вручную' };
const timer = (seconds: number) => `${String(Math.floor(seconds / 60)).padStart(2, '0')}:${String(seconds % 60).padStart(2, '0')}`;

function Elapsed({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const id = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(id); }, []);
  return <time>{timer(Math.max(0, Math.floor((now - since) / 1000)))}</time>;
}

function SdkConfirmation({ blocked, onClose, onInstall }: { blocked: boolean; onClose: () => void; onInstall: () => void }) {
  const { instance } = useApp();
  const [plan, setPlan] = useState<DotnetSdkPlan | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let active = true;
    setPlan(null); setError(null);
    api.getDotnetSdkPlan().then(value => { if (active) setPlan(value); }).catch(error => {
      if (active) setError(isMissingCommand(error)
        ? 'Эта версия ядра не сообщает план установки .NET SDK. Обновите ядро DXMod.'
        : error instanceof Error ? error.message : String(error));
    });
    return () => { active = false; };
  }, [instance?.path, attempt]);
  return <Modal title={plan?.installed ? '.NET SDK уже установлен' : 'Установить .NET SDK'} subtitle="ДЛЯ SYNTHESIS" className="workshop-confirm" onClose={onClose}>
    <div className="workshop-confirm-symbol"><Workflow size={27} /></div>
    {!plan && !error && <p role="status">Получаем план установки из ядра…</p>}
    {error && <p className="workshop-error" role="alert">{error}</p>}
    {plan && <div className="workshop-sdk-copy">
      <p>Минимальная версия .NET SDK для Synthesis: <b>{plan.minSdk}</b>.</p>
      <dl><dt>.NET SDK</dt><dd>{plan.sdkVersion ?? 'Версия не указана ядром'}</dd>
        <dt>Среды .NET</dt><dd>{plan.runtimes.length ? plan.runtimes.join(', ') : 'Дополнительные среды не требуются'}</dd>
        <dt>Скачивание</dt><dd>{plan.totalBytes === null ? 'Размер не указан ядром' : `${(plan.totalBytes / 1024 ** 2).toLocaleString('ru-RU', { maximumFractionDigits: 1 })} МБ`}</dd>
        <dt>Папка</dt><dd><code>{plan.folder}</code></dd></dl>
      {plan.touchesC.length ? <><p>Что может затронуть диск C:</p><ul>{plan.touchesC.map((line, index) => <li key={index}>{line}</li>)}</ul></>
        : <p>На диске C: ничего не меняется</p>}
    </div>}
    <div className="workshop-confirm-actions"><button className="button" onClick={onClose}>{plan?.installed ? 'Закрыть' : 'Отмена'}</button>
      {error && <button className="button" onClick={() => setAttempt(value => value + 1)}>Повторить</button>}
      {plan && !plan.installed && <button className="button primary" disabled={blocked} onClick={onInstall}><Download size={15} />Установить на диск сборки</button>}
    </div>
  </Modal>;
}

function ProgramList({ executables, onLaunch, blocked }: { executables: Executable[]; onLaunch: (title: string) => void; blocked: boolean }) {
  return <div className="workshop-programs">
    {executables.map(exe => <div className="workshop-program" key={exe.title}>
      <ExecutableIcon exe={exe} /><div><b>{exe.title}</b><code title={exe.binary}>{exe.binary}</code></div>
      <button className="icon-button" title={exe.missing ? 'Файл программы не найден' : blocked ? 'Дождитесь завершения игры или инструмента' : 'Запустить через VFS'}
        aria-label={`Запустить ${exe.title} через VFS`} disabled={exe.missing || blocked} onClick={() => onLaunch(exe.title)}><ArrowUpRight size={18} /></button>
    </div>)}
    {!executables.length && <p className="workshop-note">Других программ в сборке нет.</p>}
  </div>;
}

function ToolCard({ primary, onDownload, onSdk, onShowMod }: { primary: ToolInfo; onDownload: (tool: ToolInfo) => void; onSdk: () => void; onShowMod: (name: string) => void }) {
  const { tools, mods, instance, game, toolRunning, toolStarted, toolOperations, toolErrors, toolResults, toolResultAt, runBuiltInTool, prepareSynthesisPatchers, setToolOutput, setToolExe } = useApp();
  const { jobs } = useNexus();
  const [step, setStep] = useState<ToolId>('texgen');
  const [editingPath, setEditingPath] = useState(false);
  const [path, setPath] = useState('');
  const [outputSearch, setOutputSearch] = useState('');
  const [confirmPrepare, setConfirmPrepare] = useState(false);
  const tool = primary.id === 'dyndolod' ? tools?.find(row => row.id === step) ?? primary : primary;
  const companionId = primary.id === 'xedit' ? 'xedit-autoclean' : primary.id === 'bodyslide' ? 'outfitstudio' : null;
  const companion = tools?.find(row => row.id === companionId);
  const companionRunning = !!companion && (companion.state === 'running' || toolOperations[companion.id] === 'run');
  const active = companionRunning ? companion! : tool;
  const preparing = toolOperations[active.id] === 'prepare';
  const running = active.state === 'running' || toolOperations[active.id] === 'run' || preparing;
  const operation = toolOperations[tool.id];
  const job = jobs.find(row => row.fileName === tool.download?.fileName && !['done', 'canceled'].includes(row.state));
  const busy = !!operation || running || (!!job && job.state !== 'failed') || (primary.id === 'synthesis' && !!toolOperations.dotnet);
  const gameBusy = game.state === 'preparing' || game.state === 'running';
  const locked = busy || gameBusy || toolRunning;
  const canRun = preparing || ['ready', 'update'].includes(tool.state);
  const canPrepare = tool.needsPrepare && !!tool.path && !locked;
  const resultId = [tool, companion].filter((row): row is ToolInfo => !!row && !!toolResults[row.id])
    .sort((a, b) => (toolResultAt[b.id] ?? 0) - (toolResultAt[a.id] ?? 0))[0]?.id;
  const result = resultId ? toolResults[resultId] : null;
  const error = toolErrors[tool.id] ?? (companionId ? toolErrors[companionId] : null) ?? (primary.id === 'synthesis' ? toolErrors.dotnet : null);
  const Icon = icons[primary.id as keyof typeof icons] ?? Wrench;
  const badge = preparing ? 'Собираем патчеры…' : running ? 'Работает…' : tool.state === 'update' ? `Есть обновление ${tool.latest ?? tool.download?.version ?? ''}` :
    tool.state === 'missing' ? 'Не найден' : tool.state === 'needs-setup' ? 'Нужна настройка' : 'Готов';
  const outputMods = mods.filter(row => !row.isSeparator);
  const filteredMods = outputMods.filter(row => `${row.name} ${row.displayName}`.toLocaleLowerCase().includes(outputSearch.toLocaleLowerCase()))
    .sort((a, b) => Number(/output/i.test(b.name)) - Number(/output/i.test(a.name)) || a.displayName.localeCompare(b.displayName, 'ru'));
  const knownOutput = !!tool.outputMod && outputMods.some(row => row.name === tool.outputMod);
  const options = [
    { value: '', label: 'В Overwrite', hint: 'Файлы без отдельного мода', group: 'destination' },
    ...(!tool.suggestedOutputMod || outputMods.some(row => row.name === tool.suggestedOutputMod) ? [] : [{ value: tool.suggestedOutputMod, label: `Создать «${tool.suggestedOutputMod}»`, group: 'destination' }]),
    ...(!tool.outputMod || knownOutput || tool.outputMod === tool.suggestedOutputMod ? [] : [{ value: tool.outputMod, label: tool.outputMod, group: 'mods' }]),
    ...filteredMods.slice(0, 80).map(row => ({ value: row.name, label: row.displayName, group: 'mods' })),
  ];
  if (tool.outputMod && !options.some(option => option.value === tool.outputMod)) options.push({ value: tool.outputMod, label: tool.outputMod, group: 'mods' });
  return <article className={`workshop-card ${running ? 'is-running' : ''}`} data-tool-id={primary.id}>
    <header className="workshop-card-heading"><span className="workshop-symbol"><Icon size={24} strokeWidth={1.6} /></span>
      <div><h3>{names[primary.id] ?? primary.name}</h3><span className="workshop-version">{tool.version ? `v${tool.version}` : tool.state === 'missing' ? 'Не установлен' : 'Версия неизвестна'}</span></div>
      <span className={`workshop-badge state-${running ? 'running' : tool.state}`}><i />{badge}{running && <Elapsed since={toolStarted[active.id] ?? Date.now()} />}</span>
    </header>
    {(['pandora', 'bodyslide', 'synthesis', 'texgen', 'dyndolod', 'xlodgen'] as string[]).includes(tool.id) && <GeneratorRegen key={tool.id} tool={tool.id as RegenTool} onShowMod={onShowMod} />}
    <p className="workshop-purpose">{primary.purpose}</p>
    {['dyndolod', 'xlodgen'].includes(primary.id) && <p className="workshop-note">Перед новым запуском прошлый вывод откладывается в dxmod\replaced, чтобы старые и новые LOD не смешались</p>}
    {primary.id === 'dyndolod' && <div className="workshop-flow" aria-label="Порядок генерации LOD">
      {(['texgen', 'dyndolod'] as const).map((id, index) => <div key={id}>
        {index > 0 && <ArrowRight size={15} />}<button aria-pressed={tool.id === id} disabled={running} onClick={() => { setStep(id); setEditingPath(false); setOutputSearch(''); }}><span>{index + 1}</span>{id === 'texgen' ? 'TexGen' : 'DynDOLOD'}</button>
      </div>)}
    </div>}
    <div className="workshop-location"><span>{tool.source ? sourceNames[tool.source] : 'Расположение не найдено'}</span>
      <code>{tool.path ?? 'Укажите exe или скачайте инструмент'}</code>
    </div>
    {!!tool.requires.length && <div className="workshop-requires">{tool.requires.filter(requirement => !tool.problems.some(problem => problem.toLocaleLowerCase().includes(requirement.toLocaleLowerCase())))
      .map(requirement => <span key={requirement}>{requirement}</span>)}</div>}
    {!!tool.problems.length && <div className="workshop-problems">{tool.problems.map(problem => <p key={problem}>{problem}</p>)}
      {primary.id === 'synthesis' && tool.problems.some(problem => /\.net.*sdk|sdk.*\.net/i.test(problem)) &&
        <button className="workshop-text-button" disabled={locked} onClick={onSdk}><Download size={14} />Установить .NET SDK на диск сборки</button>}
    </div>}
    <div className="workshop-output"><span className="workshop-output-label"><FolderOutput size={14} />Файлы инструмента</span>
      <Dropdown label={`Выходной мод · ${tool.name}`} value={tool.outputMod ?? ''} options={options} disabled={locked}
        search={{ value: outputSearch, onChange: setOutputSearch, hint: filteredMods.length > 80 ? `Первые 80 из ${filteredMods.length} · уточните поиск` : `Найдено модов: ${filteredMods.length}` }}
        className="workshop-output-picker" onChange={value => { void setToolOutput(tool.id, value || null); setOutputSearch(''); }} />
    </div>
    <details className="workshop-config"><summary>Data и аргументы<ChevronRight size={13} /></summary>
      <dl><dt>Data игры</dt><dd><code>{instance?.gamePath}\Data</code></dd><dt>Аргументы {tool.name}</dt><dd><code>{tool.arguments || 'Без дополнительных аргументов'}</code></dd>
        {companion && <><dt>Аргументы {companion.name}</dt><dd><code>{companion.arguments || 'Без дополнительных аргументов'}</code></dd></>}
      </dl>
    </details>
    {running && <div className="workshop-running" role="status"><Clock3 size={16} /><span>{active.name} · {preparing ? 'Подготовка патчеров…' : 'Игра не запустится, пока инструмент открыт'}</span></div>}
    {!running && result && <div className="workshop-result" role="status"><Check size={17} /><div><p>{result.message}</p>
      <span>Новых файлов: <b>{result.newFiles}</b> · Изменено: <b>{result.changedFiles}</b> · {timer(Math.floor(result.durationMs / 1000))}</span>
      {result.outputMod && <button className="workshop-text-button" onClick={() => onShowMod(result.outputMod!)}>Показать мод<ArrowUpRight size={13} /></button>}
    </div></div>}
    {error && <p className="workshop-error" role="alert">{error}</p>}
    {job && <div className="workshop-download-progress" role="status"><span>{job.state === 'failed' ? job.error : job.state === 'paused' ? 'Загрузка приостановлена' : `Скачивание · ${job.sizeBytes ? Math.round(job.doneBytes / job.sizeBytes * 100) : '…'}%`}</span>
      <progress max={job.sizeBytes ?? 1} value={job.doneBytes} /></div>}
    <footer className="workshop-actions">
      {canRun && <button className="button primary" disabled={locked} onClick={() => void runBuiltInTool(tool.id)}><Play size={14} />Запустить</button>}
      {primary.id === 'synthesis' && tool.needsPrepare && <button className="button" disabled={!canPrepare} onClick={() => setConfirmPrepare(true)}><Wrench size={14} />Подготовить патчеры</button>}
      {tool.download && <button className={`button ${canRun ? '' : 'primary'}`} disabled={locked} onClick={() => onDownload(tool)}><Download size={14} />{tool.state === 'update' ? 'Обновить' : 'Скачать'}</button>}
      <button className="workshop-text-button workshop-path-action" disabled={locked} onClick={() => { setPath(tool.path ?? ''); setEditingPath(!editingPath); }}>Указать exe…</button>
    </footer>
    {primary.id === 'synthesis' && tool.needsPrepare && <ol className="workshop-note workshop-steps" aria-label="Подготовка и запуск Synthesis">
      <li>Нажмите «Подготовить патчеры» — DXMod откроет Synthesis вне VFS.</li>
      <li>Дождитесь, пока Synthesis сам соберёт патчеры в своём окне.</li>
      <li>Когда сборка у всех патчеров закончится без ошибок, закройте окно Synthesis.</li>
      <li>Нажмите «Запустить».</li>
    </ol>}
    {primary.id === 'synthesis' && tool.needsPrepare && confirmPrepare && <Modal title="Подготовить патчеры" subtitle="SYNTHESIS" className="workshop-confirm" onClose={() => setConfirmPrepare(false)}>
      <div className="workshop-confirm-symbol"><Wrench size={27} /></div>
      <div className="workshop-sdk-copy">
        <p>DXMod откроет Synthesis вне VFS. Synthesis сам соберёт патчеры в своём окне.</p>
        <p><b>В этом окне ничего не запускайте — только дождитесь сборки и закройте его</b></p>
        <p>Когда сборка у всех патчеров закончится без ошибок, закройте окно Synthesis. Затем нажмите «Запустить» в DXMod.</p>
      </div>
      <div className="workshop-confirm-actions"><button className="button" onClick={() => setConfirmPrepare(false)}>Отмена</button>
        <button className="button primary" disabled={!canPrepare} onClick={() => { setConfirmPrepare(false); void prepareSynthesisPatchers(); }}><ArrowUpRight size={15} />Открыть Synthesis</button>
      </div>
    </Modal>}
    {companion && <div className="workshop-secondary"><button className="workshop-text-button" disabled={locked || !['ready', 'update'].includes(companion.state)} onClick={() => void runBuiltInTool(companion.id)}><ArrowUpRight size={14} />{companion.name}</button><span>через VFS</span></div>}
    {editingPath && <form className="workshop-path-form" onSubmit={event => { event.preventDefault(); void setToolExe(tool.id, path); }}>
      <label htmlFor={`tool-path-${tool.id}`}>Полный путь к exe</label><input autoFocus id={`tool-path-${tool.id}`} value={path} onChange={event => setPath(event.target.value)} placeholder="D:\Tools\Tool.exe" required disabled={busy} />
      <div><button className="button small-button" type="submit" disabled={busy || !path.trim()}>Сохранить путь</button><button className="workshop-text-button" type="button" onClick={() => setEditingPath(false)}>Закрыть</button></div>
    </form>}
    {operation === 'install' && !job && <p className="workshop-note" role="status">Установка… Ход выполнения — в задачах и загрузках.</p>}
  </article>;
}

export function ToolsScreen({ onDedup, onLaunch, onPreflight, onTimeline, onShowMod, onHunt, onSaves, onPulse, onData }: { onDedup: () => void; onData: () => void; onPulse: () => void; onSaves: () => void; onHunt: () => void; onLaunch: (title: string) => void; onPreflight: () => void; onTimeline: () => void; onShowMod: (name: string) => void }) {
  const { tools, executables, instance, toolRunning, game, installBuiltInTool, installSdk, run } = useApp();
  const { account } = useNexus();
  const [download, setDownload] = useState<ToolInfo | null>(null);
  const [sdk, setSdk] = useState(false);
  const [programs, setPrograms] = useState(false);
  const fallback = tools !== null && !tools.length;
  const recognized = new Set(tools?.map(tool => tool.executableTitle).filter(Boolean));
  const otherPrograms = executables.filter(exe => !exe.isPrimary && (fallback || !recognized.has(exe.title)));
  const blocked = toolRunning || game.state === 'preparing' || game.state === 'running';
  const file = download?.download;
  const free = !!file?.premiumOnly && !account?.isPremium;
  return <section className="screen-panel workshop-screen">
    <div className="screen-heading"><div><span className="eyebrow">МАСТЕРСКАЯ СБОРКИ</span><h2>Инструменты</h2></div><p className="workshop-lead">Всё для сборки — в одном месте<span>Запуск через VFS · файлы в отдельном моде</span></p><button className="button" onClick={onPreflight}><ShieldCheck size={16} />Проверка сборки</button></div>
    <RegenActivity />
    {tools === null && <p className="workshop-note" role="status">Ищем инструменты в сборке…</p>}
    {fallback && <p className="workshop-compat" role="status"><Wrench size={17} />Мастерская недоступна: окно и ядро DXMod разных версий — переустановите DXMod. Программы MO2 запускаются как обычно.</p>}
    {!!tools?.length && <div className="workshop-grid">{order.map(id => {
      const tool = tools.find(row => row.id === id);
      return tool && <ToolCard key={id} primary={tool} onDownload={setDownload} onSdk={() => setSdk(true)} onShowMod={onShowMod} />;
    })}</div>}
    {(fallback || tools !== null) && <section className="workshop-other"><div className="workshop-section-heading"><Wrench size={18} /><h3>Другие программы сборки</h3><span>{otherPrograms.length}</span><button className="button small-button workshop-programs-edit" data-testid="pg-open" onClick={() => setPrograms(true)}>Свои программы…</button></div>
      <ProgramList executables={otherPrograms} onLaunch={onLaunch} blocked={blocked} />
    </section>}
    <div className="features-section-title"><span>✦</span><h2>Фишки DXMod</h2></div><Features onDedup={onDedup} onData={onData} onRegen={() => document.querySelector("[data-regen-tool]")?.scrollIntoView({ block: "start", behavior: "smooth" })} onPulse={onPulse} onSaves={onSaves} onHunt={onHunt} onPreflight={onPreflight} onTimeline={onTimeline} />
    {programs && <ProgramsDialog onClose={() => setPrograms(false)} />}
    {download && file && <Modal title={free ? 'Скачать через Nexus' : download.state === 'update' ? `Обновить ${download.name}` : `Скачать ${download.name}`} subtitle="МАСТЕРСКАЯ СБОРКИ" className="workshop-confirm" onClose={() => setDownload(null)}>
      <div className="workshop-confirm-symbol"><Download size={27} /></div><p>{download.state === 'update' ? `${download.name} ${download.version} → ${file.version ?? 'новая версия'}` : `${download.name} · ${file.version ?? 'версия с сайта'}`}</p>
      <dl><dt>Файл</dt><dd>{file.fileName ?? 'Имя файла уточняется на сайте'}</dd><dt>Сайт</dt><dd><button className="workshop-text-button" onClick={() => void run(() => openExternal(file.url))}>{file.site === 'nexus' ? 'Nexus Mods' : file.site === 'github' ? 'GitHub' : new URL(file.url).hostname}<ArrowUpRight size={13} /></button><span className="workshop-site-url">{file.url}</span></dd>
        <dt>Версия</dt><dd>{file.version ?? 'Будет определена при скачивании'}</dd><dt>Размер</dt><dd>{file.sizeBytes === null ? 'Размер не указан на сайте' : formatBytes(file.sizeBytes)}</dd><dt>Установка</dt><dd>{file.installAs === 'tool' ? 'В папку tools сборки' : 'Как мод'}<code>{instance?.path}\{file.installAs === 'tool' ? 'tools' : 'mods'}</code></dd></dl>
      {free && <div className="workshop-free"><b>Nexus без Premium</b><p>DXMod откроет страницу файла. Нажмите на сайте «Mod Manager Download», чтобы передать скачивание в DXMod.</p><p>Ход скачивания появится в «Загрузках».</p></div>}
      {download.state === 'update' && file.installAs === 'mod' && <p className="workshop-note">Ваши настройки и пресеты (Config.xml, SliderPresets, Settings.json) останутся; заменённые файлы уходят в резервную папку dxmod\replaced</p>}
      <div className="workshop-confirm-actions"><button className="button" onClick={() => setDownload(null)}>Отмена</button><button className="button primary" disabled={blocked || !account} onClick={() => { const id = download.id; setDownload(null); void installBuiltInTool(id); }}>{!account ? 'Проверяем аккаунт…' : free ? 'Открыть страницу файла' : 'Скачать и установить'}{free ? <ArrowUpRight size={15} /> : <Download size={15} />}</button></div>
    </Modal>}
    {sdk && <SdkConfirmation blocked={blocked} onClose={() => setSdk(false)} onInstall={() => { setSdk(false); void installSdk(); }} />}
  </section>;
}
