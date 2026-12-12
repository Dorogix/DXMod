import { useCallback, useEffect, useRef, useState } from "react";
import { X, Check, AlertTriangle } from "lucide-react";
import "./Installer.css";
import { SortPreview } from "./components/SortPreview";
import { AppProvider, useApp } from "./state/store";
import { api, apiMode, demoMarks, openExternal } from "./api";
import { Navigation, StatusStrip, WorkspaceHeader, type Tab } from "./components/Chrome";
import { MoonSeal } from "./components/MoonSeal";
import { Stage } from "./components/Stage";
import { Features } from "./components/Features";
import { Inspector, Modal, Preflight } from "./components/Dialogs";
import { FirstRun, NewInstanceLink, OpenInstance } from "./components/OpenInstance";
import { NewInstanceDialog } from "./components/NewInstanceDialog";
import { ModsScreen } from "./screens/Mods";
import { PluginsScreen } from "./screens/Plugins";
import { SecondaryScreen, SettingsScreen, ToolsScreen } from "./screens/Secondary";
import { PREFLIGHT_BLOCKED } from "./api/contract";
import { version as appVersion } from "../package.json";
import { PreflightScreen } from "./components/Preflight";
import { StarterScreen } from "./screens/Starter";
import { DownloadsScreen } from "./screens/Downloads";
import { InstallDialog } from "./components/Installer";
import { ArchiveDrop } from "./components/ArchiveDrop";
import { NexusProvider, useNexus } from './components/NexusContext';
import './Nexus.css';
import { TimelineScreen } from './screens/Timeline';
import { CrashesScreen, type TimelineTarget, type CrashOpenTarget } from './screens/Crashes';
import { useHunt } from './state/useHunt';
import { SavesScreen } from './screens/Saves';
import { RebuildDialog } from "./components/Regen";
import { PulseScreen } from './screens/Pulse';

import { VDataScreen, type VDataTarget } from './screens/VData';
import { VDataCompareModal } from './components/VDataPreview';
import { DedupScreen } from './screens/Dedup';
import { oldDedupCore } from './api/dedupCompat';
import { DedupLaunchGuard, isInPlaceWriter } from './components/DedupLaunchGuard';

import { TryOnProvider, TryOnScreen, useTryOn } from './components/TryOn';
import { iniNavigationEvent, iniTimelineEvent, type IniTarget } from './state/iniNavigation';
import { archiveNavigationEvent, type ArchiveTarget } from './state/archiveNavigation';
import { keymapNavigationEvent, type KeyMapTarget } from './state/keymapNavigation';
import { KeyMapScreen } from './screens/KeyMap';
import { RuRadarTab } from './screens/RuRadar';
import { SmartPatchesTab } from './screens/SmartPatches';
import { WorldMapScreen } from './components/worldMap/WorldMapScreen';
import { RecipesScreen } from './components/recipes/RecipesScreen';
import { CollectionDialog } from './components/CollectionDialog';
import { smartPatchesNavigationEvent } from './state/smartPatchesNavigation';
import { worldMapNavigationEvent } from './state/worldMapNavigation';

function Interface() {
  const state = useApp();
  const tryOn = useTryOn();
  const { receivedLink, receivedCollection } = useNexus();
  const [tab, setTab] = useState<Tab>("Моды");
  useEffect(() => { if (tryOn.destination) { setShowcase(false); setTab(tryOn.destination); tryOn.navigate(null); } }, [tryOn.destination]);
  useEffect(() => { if (tryOn.installer) { setArchive(tryOn.installer); tryOn.setInstaller(null); } }, [tryOn.installer]);
  const { hunt, setHunt } = useHunt(`${state.instance?.path}:${state.instance?.activeProfile}`);
  const [timelineTarget, setTimelineTarget] = useState<TimelineTarget | null>(null);
  const [saveTarget, setSaveTarget] = useState<string | null>(null);
  useEffect(() => { if (tab !== 'Сейвы') setSaveTarget(null); }, [tab]);
  useEffect(() => { if (tab !== 'Машина времени') setTimelineTarget(null); }, [tab]);
  const [vdataTarget, setVdataTarget] = useState<VDataTarget | null>(null);
  const [iniTarget, setIniTarget] = useState<IniTarget | null>(null);
  const [keymapTarget, setKeymapTarget] = useState<KeyMapTarget | null>(null);
  useEffect(() => {
    const navigate = (event: Event) => { setKeymapTarget((event as CustomEvent<KeyMapTarget>).detail); setShowcase(false); setPreflightOpen(false); setTab('Карта клавиш'); };
    window.addEventListener(keymapNavigationEvent, navigate);
    return () => window.removeEventListener(keymapNavigationEvent, navigate);
  }, []);
  useEffect(() => setKeymapTarget(null), [state.instance?.path, state.instance?.activeProfile]);
  useEffect(() => {
    const open = () => { setShowcase(false); setPreflightOpen(false); setTab('Умные патчи'); };
    window.addEventListener(smartPatchesNavigationEvent, open);
    return () => window.removeEventListener(smartPatchesNavigationEvent, open);
  }, []);
  useEffect(() => {
    const open = () => { setShowcase(false); setPreflightOpen(false); setTab('Карта мира'); };
    window.addEventListener(worldMapNavigationEvent, open);
    return () => window.removeEventListener(worldMapNavigationEvent, open);
  }, []);
  useEffect(() => {
    const open = (event: Event) => { setIniTarget((event as CustomEvent<IniTarget>).detail); setPreflightOpen(false); setShowcase(false); setTab('INI'); };
    const timeline = (event: Event) => { setTimelineTarget({ eventId: (event as CustomEvent<string>).detail, restore: false }); setTab('Машина времени'); };
    window.addEventListener(iniNavigationEvent, open); window.addEventListener(iniTimelineEvent, timeline);
    return () => { window.removeEventListener(iniNavigationEvent, open); window.removeEventListener(iniTimelineEvent, timeline); };
  }, []);
  useEffect(() => setIniTarget(null), [state.instance?.path, state.instance?.activeProfile]);
  const [archiveTarget, setArchiveTarget] = useState<ArchiveTarget | null>(null);
  useEffect(() => {
    const navigate = (event: Event) => { setArchiveTarget((event as CustomEvent<ArchiveTarget>).detail); setComparePath(null); setShowcase(false); setTab('BSA/BA2'); };
    window.addEventListener(archiveNavigationEvent, navigate);
    return () => window.removeEventListener(archiveNavigationEvent, navigate);
  }, []);
  useEffect(() => setArchiveTarget(null), [state.instance?.path, state.instance?.activeProfile]);
  const [comparePath, setComparePath] = useState<string | null>(null);
  const openData = (request: { path?: string; modId?: number }) => { setInspectId(null); setComparePath(null); setVdataTarget({ ...request, nonce: Date.now() }); setTab('Данные'); };
  const showDataMod = (name: string) => { setComparePath(null); state.setFocusModName(name); setTab('Моды'); };
  const [target, setTarget] = useState("");
  const [hidden, setHidden] = useState(() => document.hidden);
  const [sort, setSort] = useState<"mod" | "plugin" | null>(null);
  const [inspectId, setInspectId] = useState<number | null>(null);
  const [preflightOpen, setPreflightOpen] = useState(false);
  const [pendingLaunch, setPendingLaunch] = useState("");
  const [launching, setLaunching] = useState(false);
  const [writer, setWriter] = useState<string | null>(null);
  const [openingInstance, setOpeningInstance] = useState(false);
  // MO2 parity part 3 stage 4: «Новая сборка».
  const [newInstance, setNewInstance] = useState(false);
  // «Коллекции Nexus» E1: the window (link from «Add to Vortex» or typed) and the recipe it hands to «Рецепты».
  const [collection, setCollection] = useState<{ link: string | null } | null>(null);
  const [recipeToOpen, setRecipeToOpen] = useState<{ path: string; nonce: number } | null>(null);
  useEffect(() => { if (receivedCollection) setCollection({ link: receivedCollection.link }); }, [receivedCollection]);
  const [showcase, setShowcase] = useState(false);
  const [archive, setArchive] = useState<string | null>(null);
  const [picking, setPicking] = useState(false);
  const [downloadQuery, setDownloadQuery] = useState("");
  const starterRunning = useRef(false);
  const updateStarterRunning = useCallback((running: boolean) => { starterRunning.current = running; }, []);
  useEffect(() => {
    if (receivedLink && !(tab === "Стартовый пакет" && starterRunning.current) && !document.querySelector('[role="dialog"]')) setTab('Загрузки');
  }, [receivedLink]);
  useEffect(() => setVdataTarget(null), [state.instance?.path]);
  const closeInstaller = useCallback(() => setArchive(null), []);
  const openInstaller = useCallback((path: string) => {
    if (!state.instance) { state.setError("Сначала откройте сборку."); return; }
    if (archive) { state.setToast("Завершите текущую установку, затем откройте следующий архив."); return; }
    setArchive(path);
  }, [archive, state.instance, state.setError, state.setToast]);
  const pickArchive = () => void state.run(async () => {
    setPicking(true);
    try { const path = await api.pickArchive(); if (path) openInstaller(path); } finally { setPicking(false); }
  });
  const closeOpenInstance = useCallback(() => setOpeningInstance(false), []);
  const closeIssues = useCallback(() => setPreflightOpen(false), []);
  const openPreflight = () => { setPreflightOpen(false); setShowcase(false); setTab("Проверка сборки"); };
  /** «Разбор вылета»: a «Что сделать в DXMod» button that leaves the crash screen. */
  const openCrashAction = ({ kind, target }: CrashOpenTarget) => {
    switch (kind) {
      case 'pulse': setTab('Пульс'); break;
      case 'save-doctor': setTab('Сейвы'); break;
      case 'preflight': openPreflight(); break;
      case 'rebuild-pandora': case 'rebuild-bodyslide': setTab('Инструменты'); break;
      case 'vdata': openData(target ? { path: target } : {}); break;
      case 'ini': { const [section, key] = (target ?? '').split('|'); setIniTarget({ section: section || undefined, key: key || undefined, nonce: Date.now() }); setTab('INI'); break; }
      case 'keymap': setTab('Карта клавиш'); break;
      case 'try-on-without': if (target) { state.setFocusModName(target); setTab('Моды'); } break;
      case 'open-url': if (target && /^https:\/\//.test(target)) void state.run(() => openExternal(target)); break;
      default: break;
    }
  };
  const closeSort = useCallback(() => setSort(null), []);
  const closeInspector = useCallback(() => setInspectId(null), []);
  const closeShowcase = useCallback(() => setShowcase(false), []);
  useEffect(() => {
    const visibility = () => setHidden(document.hidden);
    document.addEventListener("visibilitychange", visibility);
    return () => document.removeEventListener("visibilitychange", visibility);
  }, []);
  useEffect(() => {
    const media = matchMedia("(prefers-reduced-motion: reduce)");
    const update = () => state.setSystemReduced(media.matches);
    update(); media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, [state.setSystemReduced]);
  useEffect(() => { setTarget((state.executables.find(exe => exe.isPrimary) || state.executables[0])?.title || ""); }, [state.instance?.path, state.executables]);
  useEffect(() => {
    document.body.dataset.motion = hidden ? "paused" : state.effects === "off" || state.reduced ? "static" : "active";
    document.documentElement.dataset.theme = state.theme;
    if (state.effects === "off" || state.reduced) document.getAnimations().forEach(animation => { if (!("animationName" in animation)) animation.finish(); });
  }, [state.effects, state.reduced, hidden, state.theme]);
  useEffect(() => { setPreflightOpen(false); setSort(null); setInspectId(null); setComparePath(null); }, [state.instance?.path, state.instance?.activeProfile]);
  const launch = (title: string, writerReviewed = false) => void state.run(async () => {
    if (state.dedupLocked) { state.setToast('Склад занят: дождитесь завершения операции или восстановления.'); return; }
    if (state.toolRunning) { state.setToast("Игра не запустится, пока инструмент открыт"); return; }
    if (!writerReviewed && state.dedup?.linkedFiles && isInPlaceWriter(title, state.executables.find(e => e.title === title)?.binary)) { setPreflightOpen(false); setWriter(title); return; }
    setLaunching(true);
    try { await api.launch(title); setPreflightOpen(false); }
    catch (error) {
      if (error instanceof Error && error.message.includes(PREFLIGHT_BLOCKED)) {
        setPendingLaunch(title); setPreflightOpen(true); await state.refreshPreflight(); state.setToast(PREFLIGHT_BLOCKED);
      } else throw error;
    } finally { setLaunching(false); }
  });
  const play = () => void state.run(async () => {
    if (state.dedupLocked) { state.setToast('Склад занят: дождитесь завершения операции или восстановления.'); return; }
    if (state.toolRunning) { state.setToast("Игра не запустится, пока инструмент открыт"); return; }
    const mode = state.preflightMode ?? await api.getPreflightMode();
    if (mode === "off") { launch(target); return; }
    setPendingLaunch(target); setPreflightOpen(true);
    await state.refreshPreflight();
  });
  const selectedMod = state.mods.find(m => m.id === inspectId);
  return <div className={`dx-app theme-${state.theme} effects-${state.effects} ${state.reduced ? "reduce-motion" : ""} ${hidden ? "window-hidden" : ""} ${state.game.state === "preparing" ? "preparing" : ""} ${state.game.state === "running" ? "game-running" : ""}`}>
    <main className="light-workspace">
      <Navigation current={tab} onChange={setTab} onShowcase={() => setShowcase(true)} />
      {state.instanceLoading || !state.instance ? <FirstRun onNew={() => setNewInstance(true)} /> : <>
        <WorkspaceHeader tab={tab} />
        {state.dedup && !oldDedupCore(state.dedup) && (state.dedupLocked || state.dedup.state === 'blocked') && tab !== 'Склад' && <div className="ds-banner ds-global" role="alert"><AlertTriangle size={18} /><span>{state.dedup.blockedReason ?? 'Склад занят. Дождитесь завершения операции перед изменениями и запуском.'}</span><button onClick={() => setTab('Склад')}>Открыть склад</button></div>}
        {tryOn.state.phase === 'recovering' && tab !== 'Примерочная' && <div className="to-banner to-global" role="alert"><AlertTriangle size={18} /><span>{tryOn.state.recovery || tryOn.state.message}</span><button onClick={() => setTab('Примерочная')}>Открыть примерочную</button></div>}
        <div className="instance-content" key={state.instance.path} inert={state.dedupLocked && tab !== 'Склад'}>
          {tab === "Моды" ? <ModsScreen onData={openData} onCompare={setComparePath} onInspect={setInspectId} onSort={() => setSort("mod")} onLaunch={launch} onInstall={pickArchive} onStarter={() => setTab("Стартовый пакет")} /> :
           tab === 'Рецепты' ? <RecipesScreen key={`${state.instance.path}:${state.instance.activeProfile}`} draftKey={`${state.instance.path}:${state.instance.activeProfile}`} onShowMod={name => { state.setFocusModName(name); setTab('Моды'); }} openRecipe={recipeToOpen} onCollection={() => setCollection({ link: null })} /> :
           tab === 'Карта мира' ? <WorldMapScreen key={`${state.instance.path}:${state.instance.activeProfile}`} onShowMod={name => { state.setFocusModName(name); setTab('Моды'); }} onRegen={() => setTab('Инструменты')} onRebuild={tool => state.setRegenDialog({ tool })} /> :
           tab === 'Умные патчи' ? <SmartPatchesTab key={`${state.instance.path}:${state.instance.activeProfile}`} onShowMod={name => { state.setFocusModName(name); setTab('Моды'); }} onOpenInstaller={openInstaller} /> :
           tab === 'Русификатор' ? <RuRadarTab key={`${state.instance.path}:${state.instance.activeProfile}`} onShowMod={name => { state.setFocusModName(name); setTab('Моды'); }} onRebuild={() => setTab('Инструменты')} onSettings={() => setTab('Настройки')} onOpenInstaller={openInstaller} /> :
           tab === 'Карта клавиш' ? <KeyMapScreen key={`${state.instance.path}:${state.instance.activeProfile}`} target={keymapTarget} onData={path => openData({ path })} /> :
           tab === 'Примерочная' ? <TryOnScreen /> :
           tab === 'Склад' ? <DedupScreen key={`${state.instance.path}:${state.instance.activeProfile}`} onData={openData} /> :
           tab === "Данные" ? <VDataScreen key={state.instance.path} target={vdataTarget} onShowMod={showDataMod} /> :
           tab === "Плагины" ? <PluginsScreen onSort={() => setSort("plugin")} /> :
           tab === "Сейвы" ? <SavesScreen key={`${state.instance.path}:${state.instance.activeProfile}`} targetFile={saveTarget} /> :
           tab === "Пульс" ? <PulseScreen key={`${state.instance.path}:${state.instance.activeProfile}`} onSave={file => { setSaveTarget(file); setTab('Сейвы'); }} onTimeline={target => { setTimelineTarget(target); setTab('Машина времени'); }} /> :
           tab === "Инструменты" ? <ToolsScreen onDedup={() => setTab("Склад")} onData={() => setTab("Данные")} onPulse={() => setTab("Пульс")} onSaves={() => setTab('Сейвы')} onHunt={() => setTab("Вылеты")} onLaunch={launch} onPreflight={openPreflight} onTimeline={() => setTab('Машина времени')} onShowMod={name => { state.setFocusModName(name); setTab("Моды"); }} /> :
           tab === "Стартовый пакет" ? <StarterScreen onSettings={() => setTab("Настройки")} onMods={() => setTab("Моды")} onDownloads={file => { setDownloadQuery(file ?? ""); setTab("Загрузки"); }} onRunningChange={updateStarterRunning} /> :
           tab === "Вылеты" ? <CrashesScreen key={`${state.instance.path}:${state.instance.activeProfile}`} hunt={hunt} setHunt={setHunt} onTimeline={target => { setTimelineTarget(target); setTab("Машина времени"); }} onShowMod={name => { state.setFocusModName(name); setTab("Моды"); }} onOpen={openCrashAction} /> : tab === "Машина времени" ? <TimelineScreen key={`${state.instance.path}:${state.instance.activeProfile}`} target={timelineTarget} /> : tab === "Проверка сборки" ? <PreflightScreen /> : tab === "Настройки" ? <SettingsScreen key={archive || "settings"} /> : tab === "Загрузки" ? <DownloadsScreen initialQuery={downloadQuery} onInstall={openInstaller} onPick={pickArchive} picking={picking} /> : <SecondaryScreen key={`${state.instance.path}:${state.instance.activeProfile}:${tab}`} tab={tab} iniTarget={iniTarget} archiveTarget={archiveTarget} onArchiveData={path => openData({ path })} onArchiveMod={id => { const mod = state.mods.find(m => m.id === id); if (mod) showDataMod(mod.name); else state.setToast(apiMode === 'mock' ? 'Демо: новый выключенный мод создан только в памяти' : 'Мод создан, но список модов ещё не обновился. Откройте «Моды» через пару секунд.'); }} />}
        </div>
      </>}
      <footer className="app-footer"><StatusStrip onDownloads={() => setTab("Загрузки")} onArchives={() => setTab('BSA/BA2')} /><div className="footer-meta"><span>{demoMarks ? "Mock · изменения в памяти" : "Изменения пишутся в сборку"}</span><b>DXMod <i>{appVersion}</i></b></div></footer>
    </main>
    <Stage onOpenInstance={() => setOpeningInstance(true)}>{state.instance && <MoonSeal hunt={hunt} onHunt={() => setTab("Вылеты")} target={target} setTarget={setTarget} onPlay={play} checking={launching} />}</Stage>
    {openingInstance && <Modal title="Открыть другую сборку" subtitle="MOD ORGANIZER 2" onClose={closeOpenInstance} wide><OpenInstance onOpened={closeOpenInstance} /><NewInstanceLink onNew={() => { setOpeningInstance(false); setNewInstance(true); }} /></Modal>}
    {collection && <CollectionDialog initialLink={collection.link} onClose={() => setCollection(null)} onOpenRecipe={path => { setCollection(null); setRecipeToOpen({ path, nonce: Date.now() }); setTab('Рецепты'); }} />}
    {newInstance && <NewInstanceDialog onClose={() => setNewInstance(false)} onCreated={async () => { await state.refreshInstance(); setTab("Моды"); }} onNext={next => { setNewInstance(false); if (next === "starter") setTab("Стартовый пакет"); else void pickArchive(); }} />}
    {showcase && <Modal title="Фишки DXMod" subtitle="ВАШ МИР МОЖЕТ БОЛЬШЕ" onClose={closeShowcase} wide><Features onKeymap={() => { setShowcase(false); setTab("Карта клавиш"); }} onRuRadar={() => { setShowcase(false); setTab("Русификатор"); }} onSmartPatches={() => { setShowcase(false); setTab("Умные патчи"); }} onWorldMap={() => { setShowcase(false); setTab("Карта мира"); }} onRecipes={() => { setShowcase(false); setTab("Рецепты"); }} onDedup={() => { setShowcase(false); setTab("Склад"); }} onData={() => { setShowcase(false); setTab("Данные"); }} onRegen={() => { setShowcase(false); setTab("Инструменты"); }} onPulse={() => { setShowcase(false); setTab("Пульс"); }} onSaves={() => { setShowcase(false); setTab('Сейвы'); }} onHunt={() => { setShowcase(false); setTab("Вылеты"); }} onPreflight={openPreflight} onTimeline={() => { setShowcase(false); setTab('Машина времени'); }} /></Modal>}
    {sort && <SortPreview kind={sort} onClose={closeSort} />}
    {preflightOpen && <Preflight onClose={closeIssues} onLaunch={() => launch(pendingLaunch)} onDetails={openPreflight} launching={launching} />}
    {selectedMod && <Inspector onData={() => openData({ modId: selectedMod.id })} mod={selectedMod} onClose={closeInspector} />}
    {comparePath && <VDataCompareModal key={`${comparePath}:${state.instance?.activeProfile}`} path={comparePath} onClose={() => setComparePath(null)} onShowMod={showDataMod} />}
    {state.regenDialog && <RebuildDialog key={`${state.instance?.path}:${state.instance?.activeProfile}:${state.regenDialog.tool}`} request={state.regenDialog} onClose={() => state.setRegenDialog(null)} />}
    {archive && <InstallDialog key={archive} path={archive} onClose={closeInstaller} onSettings={() => setTab("Настройки")} onShowMod={name => { setArchive(null); state.setFocusModName(name); setTab("Моды"); }} onRegen={() => { setArchive(null); setTab("Инструменты"); }} onPreflight={() => { setArchive(null); openPreflight(); }} onSaves={() => { setArchive(null); setTab("Сейвы"); }} />}
    <ArchiveDrop onArchive={openInstaller} />
    {writer && <DedupLaunchGuard title={writer} onClose={() => setWriter(null)} onRun={() => { setWriter(null); launch(writer, true); }} />}
    {state.toast && <div key={state.toast} className={`toast ${state.toastKind === "crash" ? "crash-notification" : ""}`} role="status">{state.toastKind === "crash" ? <AlertTriangle size={17} /> : <Check size={17} />}<span>{state.toast}</span>{state.toastAction && <button className="button small-button" onClick={state.toastAction.action}>{state.toastAction.label}</button>}<button className="icon-button" aria-label="Скрыть уведомление" onClick={() => state.setToast("")}><X size={15} /></button></div>}
    {state.error && <div className="toast error-toast" role="alert"><AlertTriangle size={17} /><span>{state.error}</span><button className="icon-button" aria-label="Закрыть ошибку" onClick={() => state.setError("")}><X size={15} /></button></div>}
  </div>;
}
export default function App() { return <AppProvider><NexusProvider><TryOnProvider><Interface /></TryOnProvider></NexusProvider></AppProvider>; }

