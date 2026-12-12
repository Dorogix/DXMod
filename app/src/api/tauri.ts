/**
 * `DxApi` over Tauri: requests go to the Rust core with `invoke`, push events arrive
 * through `listen`. Command names are the snake_case forms of the `DxApi` methods
 * (app/src-tauri/src/commands); Tauri maps the camelCase argument names below to the
 * Rust parameters. Event names: `tasks`, `game-state`, `mods-changed`, `close-deferred`,
 * `sort-status`, `starter-progress`, `download-jobs`, `downloads-changed`, `nxm-link`, `timeline`.
 */
import { invoke, type InvokeArgs } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import type {
  ArchiveList, ArchivePage, ArchiveSearchResult, ArchivePreview, ArchiveCheck, ExtractPlan, ExtractResult,
  TryOnPlan, TryOnState, TryOnKeepPlan, TryOnResult, TryOnHistoryItem,
  DedupStatus, DedupScan, DedupPlan, DedupGroup, DedupResult, DedupChange,
  VDataStatus, VDataPage, VDataSearchResult, FileOrigins, TexturePreview, ConflictPreview, MeshPreview,
  RegenReport, RegenPlan, RegenResult, RegenStatus, RegenSettings,
  CrashSummary,
  DxApi,
  Executable,
  ProgramEntry,
  NexusMarkResult,
  GameInstall,
  NewInstanceCheck,
  ModPluginFile,
  PluginMoveResult,
  GameState,
  InstanceSummary,
  ModConflicts,
  ModRow,
  PluginLimits,
  PluginRow,
  PreflightIssue, PreflightReport, PreflightFixResult, PreflightMode,
  SortMode,
  SortPreview,
  SortApplyResult,
  SortRule,
  SortStatus,
  MasterlistInfo,
  FolderLink,
  StarterModRow,
  StarterPlan, StarterProgress,
  TaskInfo,
  DownloadRow, InstallAnalysis, FomodNext, FomodStep, InstallResult, Requirement, AutoSectionsSettings,
  NexusAccount, NxmHandlerState, DownloadJob, NexusModInfo, ModUpdate,
  ToolInfo, ToolRunResult, DotnetSdkPlan,
  TimelineEvent, SnapshotDiff, RestorePlan,
  CrashReport, CrashGroup, SaveSummary, HuntState,
  SaveInfo, SaveDiagnosis, SaveCleanPlan, SaveCleanResult, LevelUpPlan,
  PulseState, PulseSessionSummary, PulseSessionDetail, PapyrusLogging, PapyrusLoggingPlan,
} from './contract';

import { PREFLIGHT_BLOCKED } from './contract';
import { legacyReport, isMissingCommand, markLegacyPreflight } from './preflightCompat';
import { idleHunt, crashExplainUnavailable } from './crashCompat';
import type { CrashBaseResult, CrashExplainSettings } from './contract';
import { emptyRegen, regenDefaults } from './regenCompat';
import { emptyPulse, pulseUnavailable, unknownLogging } from './pulseCompat';
import { unavailableVData } from './vdataCompat';
import { unavailableDedup } from './dedupCompat';
import { tryOnUnavailable, unavailableTryOn } from './tryOnCompat';
import { archivesUnavailable, unavailableArchives } from './archivesCompat';
import { iniUnavailable, unavailableIni } from './iniCompat';
import { keymapUnavailable, unavailableKeyMap } from './keymapCompat';
import { loadLocalHelperSettings, saveLocalHelperSettings, unavailableFetchPlan, unavailableInstallHints } from './installHelperCompat';
import type { KeyMap, InstallHints, InstallHelperSettings, ModCard, FetchPlan } from './contract';
import type { IniFileGroups, IniDocument, IniSavePlan, IniPresetDiff } from './contract';
import type { RuRadarReport, RuMenuCopyPlan, RuInstallPlan, RuNamesPlan, InstallResult as RuInstallResult, LootAdvice, PairPatchSearch, WorldList, WorldMap, WorldCellDetail, RemoveModsResult, ModEditResult, ModInfoEdit, ModUpdatePlan, UpdateBatch, ProfileInfo, OverwriteInfo, OverwriteResult, CategoryInfo, ExecutableEdit } from './contract';
import { lootAdviceUnavailable, pairPatchesUnavailable, unavailableLootAdvice } from './lootAdviceCompat';
import { unavailableWorldList, worldMapUnavailable } from './worldMapCompat';
import type { BuildCompare, CompareSources, RecipeCheck, RecipeExportPlan, RecipeExportResult, RecipeInstallPlan, RecipeInstallRun, RecipeVerify, CollectionInfo, CollectionImport } from './contract';
import { recipesUnavailable } from './recipesCompat';
import { ruInstallUnavailable, ruNamesUnavailable, ruRadarUnavailable, ruSearchUnavailable, unavailableRuRadar, withSearchFields } from './ruRadarCompat';

/** MO2 parity part 1 commands: an older core without them says so in Russian. */
async function partOne<T>(pending: Promise<T>): Promise<T> {
  try { return await pending; }
  catch (error) { if (isMissingCommand(error)) throw new Error('Старое ядро: это действие со списком модов ещё недоступно. Нужна новая версия ядра DXMod.'); throw error; }
}
async function ruCall<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try { return await call<T>(cmd, args); }
  catch (error) { if (isMissingCommand(error)) throw new Error(ruRadarUnavailable); throw error; }
}
async function ruReport(cmd: string, args?: InvokeArgs): Promise<RuRadarReport> {
  return withSearchFields(await ruCall<RuRadarReport>(cmd, args));
}
async function ruSearchCall<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try { return await call<T>(cmd, args); }
  catch (error) { if (isMissingCommand(error)) throw new Error(ruSearchUnavailable); throw error; }
}
async function ruInstallCall<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try { return await call<T>(cmd, args); }
  catch (error) { if (isMissingCommand(error)) throw new Error(ruInstallUnavailable); throw error; }
}
async function ruNamesCall<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try { return await call<T>(cmd, args); }
  catch (error) { if (isMissingCommand(error)) throw new Error(ruNamesUnavailable); throw error; }
}
async function getRuRadar(): Promise<RuRadarReport> {
  try { return withSearchFields(await call<RuRadarReport>('get_ru_radar')); }
  catch (error) { if (isMissingCommand(error)) return unavailableRuRadar(); throw error; }
}

async function iniCall<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try { return await call<T>(cmd, args); }
  catch (error) { if (isMissingCommand(error)) throw new Error(iniUnavailable); throw error; }
}

async function keymapCall<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try { return await call<T>(cmd, args); }
  catch (error) { if (isMissingCommand(error)) throw new Error(keymapUnavailable); throw error; }
}
async function getKeyMap(): Promise<KeyMap> {
  try { return await call<KeyMap>('get_key_map'); }
  catch (error) { if (isMissingCommand(error)) return unavailableKeyMap(); throw error; }
}

async function getInstallHints(archive: string, fomodSession: string | null): Promise<InstallHints> {
  try { return await call<InstallHints>('get_install_hints', { archive, fomodSession }); }
  catch (error) { if (isMissingCommand(error)) return unavailableInstallHints(archive, fomodSession); throw error; }
}
async function getInstallHelperSettings(): Promise<InstallHelperSettings> {
  try { return await call<InstallHelperSettings>('get_install_helper_settings'); }
  catch (error) { if (isMissingCommand(error)) return loadLocalHelperSettings(); throw error; }
}

async function archiveCall<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try { return await call<T>(cmd, args); }
  catch (error) { if (isMissingCommand(error)) throw new Error(archivesUnavailable); throw error; }
}

async function listArchives(): Promise<ArchiveList> {
  try { return await call<ArchiveList>('list_archives'); }
  catch (error) { if (isMissingCommand(error)) return unavailableArchives(); throw error; }
}

async function tryOnCall<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try { return await call<T>(cmd, args); }
  catch (error) { if (isMissingCommand(error)) throw new Error(tryOnUnavailable); throw error; }
}

async function getTryOn(): Promise<TryOnState> {
  try { return await call<TryOnState>('get_try_on'); }
  catch (error) { if (isMissingCommand(error)) return unavailableTryOn(); throw error; }
}

/** The core rejects with a Russian message string; the UI expects `Error` objects. */
async function call<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    if (e instanceof Error) throw e;
    throw new Error(typeof e === 'string' ? e : JSON.stringify(e));
  }
}

/**
 * Subscribes to a core event and returns a synchronous unsubscribe function.
 * `listen` resolves asynchronously, so an unsubscribe that happens first is remembered
 * and the listener is removed as soon as it is registered. With `snapshot`, the current
 * value is delivered once on subscribe (like the mock), unless a live event came first.
 */
function subscribe<T>(
  event: string,
  cb: (payload: T) => void,
  snapshot?: () => Promise<T>,
): () => void {
  let active = true;
  let sawEvent = false;
  let unlisten: UnlistenFn | null = null;
  listen<T>(event, (e) => {
    if (!active) return;
    sawEvent = true;
    cb(e.payload);
  })
    .then((fn) => {
      if (active) unlisten = fn;
      else fn();
    })
    .catch((err) => console.error(`DXMod: cannot listen to "${event}"`, err));
  if (snapshot) {
    snapshot()
      .then((value) => {
        if (active && !sawEvent) cb(value);
      })
      .catch((err) =>
        console.error(`DXMod: cannot read the current "${event}" state`, err),
      );
  }
  return () => {
    if (!active) return;
    active = false;
    if (unlisten) {
      unlisten();
      unlisten = null;
    }
  };
}

async function getRegenStatus(): Promise<RegenReport> {
  try { return await call<RegenReport>('get_regen_status'); }
  catch (error) { if (isMissingCommand(error)) return emptyRegen(); throw error; }
}

// Compatibility with the owner's already running v0 core. Only missing commands fall back.
async function listTools(): Promise<ToolInfo[]> {
  try { return await call<ToolInfo[]>('list_tools'); }
  catch (error) { if (isMissingCommand(error)) return []; throw error; }
}

async function getHunt(): Promise<HuntState> {
  try { return await call<HuntState>('get_hunt'); }
  catch (error) { if (isMissingCommand(error)) return idleHunt(); throw error; }
}

async function getPulse(): Promise<PulseState> {
  try { return await call<PulseState>('get_pulse'); }
  catch (error) { if (isMissingCommand(error)) return emptyPulse(pulseUnavailable); throw error; }
}

async function preflightReport(): Promise<PreflightReport> {
  try { return await call<PreflightReport>('preflight_report'); }
  catch (error) {
    if (!isMissingCommand(error)) throw error;
    markLegacyPreflight();
    const report = legacyReport(await call<PreflightIssue[]>('preflight'));
    report.blocking = await getPreflightMode() === 'block' && report.issues.some(row => row.severity === 'error');
    return report;
  }
}
async function modeKey() {
  const instance = await call<InstanceSummary | null>('get_instance');
  return `dx-preflight-mode:${instance?.path ?? 'none'}`;
}
async function getPreflightMode(): Promise<PreflightMode> {
  try { return await call<PreflightMode>('get_preflight_mode'); }
  catch (error) {
    if (!isMissingCommand(error)) throw error;
    const value = localStorage.getItem(await modeKey());
    return value === 'off' || value === 'block' ? value : 'warn';
  }
}

export const tauri: DxApi = {
  getKeyMap,
  planRebind: (bindingId, chord) => keymapCall('plan_rebind', { bindingId, chord }),
  rebindKey: (bindingId, chord, sha256) => keymapCall('rebind_key', { bindingId, chord, sha256 }),
  suggestFreeKeys: (bindingId, opts) => keymapCall('suggest_free_keys', { bindingId, opts }),
  setKeyConflictIgnored: (conflictId, ignored) => keymapCall('set_key_conflict_ignored', { conflictId, ignored }),
  confirmPossibleKey: (bindingId, codeSystem) => keymapCall('confirm_possible_key', { bindingId, codeSystem }),
  onKeyMap: cb => subscribe<KeyMap>('keymap', cb, getKeyMap),
  getInstallHints,
  async getModCard(modId) {
    try { return await call<ModCard | null>('get_mod_card', { modId }); }
    catch (error) { if (isMissingCommand(error)) return null; throw error; }
  },
  getInstallHelperSettings,
  async setInstallHelperSettings(s) {
    try { return await call<InstallHelperSettings>('set_install_helper_settings', { s }); }
    catch (error) { if (isMissingCommand(error)) return saveLocalHelperSettings(s); throw error; }
  },
  onInstallHints: cb => subscribe<InstallHints>('install-hints', cb),
  async planFetchMissing(archive, fomodSession) {
    try { return await call<FetchPlan>('plan_fetch_missing', { archive, fomodSession }); }
    catch (error) { if (isMissingCommand(error)) return unavailableFetchPlan(archive, fomodSession); throw error; }
  },
  getRuRadar,
  async scanRuRadar() {
    try { return withSearchFields(await call<RuRadarReport>('scan_ru_radar')); }
    catch (error) { if (isMissingCommand(error)) return unavailableRuRadar(); throw error; }
  },
  setRuRadarHidden: (modIds, hidden) => ruReport('set_ru_radar_hidden', { modIds, hidden }),
  planRussianMenus: bases => ruCall<RuMenuCopyPlan>('plan_russian_menus', { bases }),
  makeRussianMenus: bases => ruCall<RuInstallResult>('make_russian_menus', { bases }),
  removeRussianMenus: bases => ruReport('remove_russian_menus', { bases }),
  findTranslations: async (modIds, refresh) => withSearchFields(await ruSearchCall<RuRadarReport>('find_translations', { modIds, refresh })),
  stopTranslationSearch: () => ruSearchCall<void>('stop_translation_search'),
  planTranslationInstall: (archive, forModId, name, fomodSession) => ruInstallCall<RuInstallPlan>('plan_translation_install', { archive, forModId, name: name ?? null, fomodSession: fomodSession ?? null }),
  installTranslation: req => ruInstallCall<RuInstallResult>('install_translation', { req }),
  removeTranslation: async modName => withSearchFields(await ruInstallCall<RuRadarReport>('remove_translation', { modName })),
  async getLootAdvice(refresh) {
    try { return await call<LootAdvice>('get_loot_advice', { refresh }); }
    catch (error) { if (isMissingCommand(error)) return unavailableLootAdvice(); throw error; }
  },
  async hideLootAdvice(id, hidden) {
    try { return await call<LootAdvice>('hide_loot_advice', { id, hidden }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(lootAdviceUnavailable); throw error; }
  },
  async applyLootAdvice(id) {
    try { return await call<LootAdvice>('apply_loot_advice', { id }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(lootAdviceUnavailable); throw error; }
  },
  async findPairPatches(nexusModId, refresh) {
    try { return await call<PairPatchSearch>('find_pair_patches', { nexusModId, refresh }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(pairPatchesUnavailable); throw error; }
  },
  async listWorlds(refresh) {
    try { return await call<WorldList>('list_worlds', { refresh }); }
    catch (error) { if (isMissingCommand(error)) return unavailableWorldList(); throw error; }
  },
  async getWorldMap(key) {
    try { return await call<WorldMap>('get_world_map', { key }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(worldMapUnavailable); throw error; }
  },
  async getWorldCell(key, x, y) {
    try { return await call<WorldCellDetail>('get_world_cell', { key, x, y }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(worldMapUnavailable); throw error; }
  },
  async listCompareSources() {
    try { return await call<CompareSources>('list_compare_sources'); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async planRecipeExport(opts) {
    try { return await call<RecipeExportPlan>('plan_recipe_export', { opts }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async pickRecipeSavePath(suggestedName) {
    try { return await call<string | null>('pick_recipe_save_path', { suggestedName }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async exportRecipe(opts, path) {
    try { return await call<RecipeExportResult>('export_recipe', { opts, path }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async getRecipeCheck(opts) {
    try { return await call<RecipeCheck>('get_recipe_check', { opts }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async checkRecipe(opts, refresh) {
    try { return await call<RecipeCheck>('check_recipe', { opts, refresh }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async pickRecipeFile() {
    try { return await call<string | null>('pick_recipe_file'); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async planRecipeInstall(opts) {
    try { return await call<RecipeInstallPlan>('plan_recipe_install', { opts }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async openRecipeLink(url) {
    try { await call<void>('open_recipe_link', { url }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async installRecipe(opts) {
    try { return await call<RecipeInstallRun>('install_recipe', { opts }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async getRecipeInstall(path) {
    try { return await call<RecipeInstallRun | null>('get_recipe_install', { path }); }
    catch (error) { if (isMissingCommand(error)) return null; throw error; }
  },
  async resumeRecipeInstall(id) {
    try { return await call<RecipeInstallRun>('resume_recipe_install', { id }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async stopRecipeInstall() {
    try { await call<void>('stop_recipe_install'); }
    catch (error) { if (isMissingCommand(error)) return; throw error; }
  },
  async verifyRecipeInstall(path) {
    try { return await call<RecipeVerify>('verify_recipe_install', { path }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  // «Коллекции Nexus» E1
  async getCollectionInfo(link) {
    try { return await call<CollectionInfo>('get_collection_info', { link }); }
    catch (error) { if (isMissingCommand(error)) throw new Error('Коллекции Nexus недоступны: окно и ядро DXMod разных версий. Переустановите DXMod.'); throw error; }
  },
  async importCollection(opts) {
    try { return await call<CollectionImport>('import_collection', { opts }); }
    catch (error) { if (isMissingCommand(error)) throw new Error('Коллекции Nexus недоступны: окно и ядро DXMod разных версий. Переустановите DXMod.'); throw error; }
  },
  async cancelCollectionImport() {
    try { await call<void>('cancel_collection_import'); }
    catch (error) { if (isMissingCommand(error)) return; throw error; }
  },
  async openRecipeFetchPage() {
    try { await call<void>('open_recipe_fetch_page'); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async skipRecipeFetchFile() {
    try { await call<void>('skip_recipe_fetch_file'); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async undoRecipeInstall(id) {
    try { return await call<RecipeInstallRun>('undo_recipe_install', { id }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  async stopRecipeCheck() {
    try { await call<void>('stop_recipe_check'); }
    catch (error) { if (isMissingCommand(error)) return; throw error; }
  },
  async cancelRecipeExport() {
    try { await call<void>('cancel_recipe_export'); }
    catch (error) { if (isMissingCommand(error)) return; throw error; }
  },
  async compareBuilds(left, right) {
    try { return await call<BuildCompare>('compare_builds', { left, right }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(recipesUnavailable); throw error; }
  },
  planRussianNames: excluded => ruNamesCall<RuNamesPlan>('plan_russian_names', { excluded }),
  buildRussianNames: excluded => ruNamesCall<RuInstallResult>('build_russian_names', { excluded }),
  removeRussianNames: async () => withSearchFields(await ruNamesCall<RuRadarReport>('remove_russian_names')),
  onRuRadar: cb => subscribe<RuRadarReport>('ru-radar', r => cb(withSearchFields(r)), getRuRadar),
  async listIniFiles() {
    try { return await call<IniFileGroups>('list_ini_files'); }
    catch (error) { if (isMissingCommand(error)) return unavailableIni(); throw error; }
  },
  getIniFile: fileId => iniCall<IniDocument>('get_ini_file', { fileId }),
  searchIni: (query, opts) => iniCall('search_ini', { query, opts }),
  planIniEdits: (fileId, sha256, edits) => iniCall<IniSavePlan>('plan_ini_edits', { fileId, sha256, edits }),
  saveIniEdits: (fileId, sha256, edits) => iniCall<IniDocument>('save_ini_edits', { fileId, sha256, edits }),
  undoIniEdit: (eventId, file) => iniCall<IniDocument>('undo_ini_edit', { eventId, file }),
  compareIniPreset: preset => iniCall<IniPresetDiff>('compare_ini_preset', { preset }),
  openIniExternally: fileId => iniCall<void>('open_ini_externally', { fileId }),
  listArchives,
  listArchive: (archiveId, folder, opts) => archiveCall<ArchivePage>('list_archive', { archiveId, folder, opts }),
  searchArchives: (query, opts) => archiveCall<ArchiveSearchResult>('search_archives', { query, opts }),
  previewArchiveEntry: (ref, size, opts) => archiveCall<ArchivePreview>('preview_archive_entry', { ref, size, opts: opts ?? {} }),
  checkArchive: archiveId => archiveCall<ArchiveCheck[]>('check_archive', { archiveId }),
  planExtract: (archiveId, selection, target) => archiveCall<ExtractPlan>('plan_extract', { archiveId, selection, target }),
  extractArchive: (archiveId, selection, target) => archiveCall<ExtractResult>('extract_archive', { archiveId, selection, target }),
  cancelArchiveTask: () => archiveCall<void>('cancel_archive_task'),
  pickExtractFolder: () => archiveCall<string | null>('pick_extract_folder'),
  revealArchive: archiveId => archiveCall<void>('reveal_archive', { archiveId }),
  onArchives: cb => subscribe<ArchiveList>('archives', cb, listArchives),
  planTryOn: source => tryOnCall<TryOnPlan>('plan_try_on', { source }),
  startTryOn: opts => tryOnCall<TryOnState>('start_try_on', { opts }),
  buildTryOnPandora: () => tryOnCall<TryOnState>('build_try_on_pandora'),
  tryOnLaunch: () => tryOnCall<void>('try_on_launch'),
  getTryOn,
  planKeepTryOn: () => tryOnCall<TryOnKeepPlan>('plan_keep_try_on'),
  keepTryOn: opts => tryOnCall<TryOnResult>('keep_try_on', { opts }),
  discardTryOn: () => tryOnCall<TryOnResult>('discard_try_on'),
  listTryOnHistory: async () => { try { return await call<TryOnHistoryItem[]>('list_try_on_history'); } catch (error) { if (isMissingCommand(error)) return []; throw error; } },
  onTryOn: cb => subscribe<TryOnState>('tryon', cb, getTryOn),
  getDedupStatus: async () => {
    try { return await call<DedupStatus>('get_dedup_status'); }
    catch (error) { if (isMissingCommand(error)) return unavailableDedup(); throw error; }
  },
  scanDuplicates: () => call<DedupScan>('scan_duplicates'),
  cancelDedupScan: () => call<void>('cancel_dedup_scan'),
  getDedupPlan: opts => call<DedupPlan>('get_dedup_plan', { opts: opts ?? {} }),
  getDedupGroup: id => call<DedupGroup>('get_dedup_group', { id }),
  applyDedup: (target, opts) => call<DedupResult>('apply_dedup', { target, opts: opts ?? {} }),
  splitLinks: target => call<DedupResult>('split_links', { target }),
  checkLinks: opts => call<DedupStatus>('check_links', { opts: opts ?? {} }),
  getDedupChanges: () => call<DedupChange[]>('get_dedup_changes'),
  resolveDedupChange: (groupId, action) => call<DedupResult>('resolve_dedup_change', { groupId, action }),
  setDedupSettings: s => call<DedupStatus>('set_dedup_settings', { s }),
  onDedup: cb => subscribe<DedupStatus>('dedup', cb, () => tauri.getDedupStatus()),
  getVDataStatus: async () => {
    try { return await call<VDataStatus>('get_vdata_status'); }
    catch (error) { if (isMissingCommand(error)) return unavailableVData(); throw error; }
  },
  listVData: (path, opts) => call<VDataPage>('list_vdata', { path, opts }),
  searchVData: (query, opts) => call<VDataSearchResult>('search_vdata', { query, opts }),
  getFileOrigins: path => call<FileOrigins>('get_file_origins', { path }),
  compareOrigins: path => call<FileOrigins>('compare_origins', { path }),
  getTexturePreview: (path, origin, size, opts) => call<TexturePreview>('get_texture_preview', { path, origin, size, opts: opts ?? {} }),
  getConflictPreview: (path, a, b, size) => call<ConflictPreview>('get_conflict_preview', { path, a, b, size }),
  getMeshPreview: (path, origin) => call<MeshPreview>('get_mesh_preview', { path, origin }),
  revealVDataFile: (path, origin) => call<void>('reveal_vdata_file', { path, origin }),
  onVData: cb => subscribe<VDataStatus>('vdata', cb, () => tauri.getVDataStatus()),
  // instance & profiles
  getInstance: () => call<InstanceSummary | null>('get_instance'),
  openInstance: (path) => call<InstanceSummary>('open_instance', { path }),
  setActiveProfile: (profile) => call<void>('set_active_profile', { profile }),
  setBuildName: (title, subtitle) =>
    call<InstanceSummary>('set_build_name', { title, subtitle }),

  // mods
  listMods: () => call<ModRow[]>('list_mods'),
  setModsEnabled: (ids, enabled) =>
    call<void>('set_mods_enabled', { ids, enabled }),
  moveMods: (ids, targetPriority) =>
    call<void>('move_mods', { ids, targetPriority }),
  setModLocked: (ids, locked) => call<void>('set_mod_locked', { ids, locked }),
  async removeMods(ids) {
    try { return await call<RemoveModsResult>('remove_mods', { ids }); }
    catch (error) { if (isMissingCommand(error)) throw new Error('Старое ядро: удаление мода ещё недоступно. Нужна новая версия ядра DXMod.'); throw error; }
  },
  renameMod: (id, name) => partOne(call<ModEditResult>('rename_mod', { id, name })),
  createSeparator: (name, at, color) => partOne(call<ModEditResult>('create_separator', { name, at, color })),
  renameSeparator: (id, name) => partOne(call<ModEditResult>('rename_separator', { id, name })),
  setSeparatorColor: (id, color) => partOne(call<void>('set_separator_color', { id, color })),
  removeSeparator: (id) => partOne(call<RemoveModsResult>('remove_separator', { id })),
  createEmptyMod: (name, at) => partOne(call<ModEditResult>('create_empty_mod', { name, at })),
  setModNotes: (id, comments, notes) => partOne(call<void>('set_mod_notes', { id, comments, notes })),
  getModInfo: (id) => partOne(call<ModInfoEdit>('get_mod_info', { id })),
  setModInfo: (id, info) => partOne(call<void>('set_mod_info', { id, info })),
  setUpdateIgnored: (ids, ignored) => partOne(call<void>('set_update_ignored', { ids, ignored })),
  backupMod: (id) => partOne(call<ModEditResult>('backup_mod', { id })),
  restoreModBackup: (backupId) => partOne(call<ModEditResult>('restore_mod_backup', { backupId })),
  getModListText: (format, enabledOnly) => partOne(call<string>('get_mod_list_text', { format, enabledOnly })),
  saveModList: (format, enabledOnly) => partOne(call<string | null>('save_mod_list', { format, enabledOnly })),
  async planModUpdate(archive, modId, fomodSession, bainPackages) {
    try { return await call<ModUpdatePlan>('plan_mod_update', { archive, modId, fomodSession, bainPackages: bainPackages ?? null }); }
    catch (error) { if (isMissingCommand(error)) throw new Error('Старое ядро: «Что изменится» ещё недоступно. Нужна новая версия ядра DXMod.'); throw error; }
  },
  listProfiles: () => partOne(call<ProfileInfo[]>('list_profiles')),
  createProfile: (opts) => partOne(call<ProfileInfo>('create_profile', { opts })),
  renameProfile: (name, newName) => partOne(call<ProfileInfo>('rename_profile', { name, newName })),
  removeProfile: (name) => partOne(call<string>('remove_profile', { name })),
  setProfileOptions: (name, opts) => partOne(call<ProfileInfo>('set_profile_options', { name, opts })),
  getOverwrite: () => partOne(call<OverwriteInfo>('get_overwrite')),
  createModFromOverwrite: (name, paths, at) => partOne(call<OverwriteResult>('create_mod_from_overwrite', { name, paths, at })),
  moveOverwriteToMods: (paths) => partOne(call<OverwriteResult>('move_overwrite_to_mods', { paths })),
  clearOverwrite: (paths) => partOne(call<OverwriteResult>('clear_overwrite', { paths })),
  openOverwriteFolder: () => partOne(call<void>('open_overwrite_folder')),
  listCategories: () => partOne(call<CategoryInfo[]>('list_categories')),
  setModCategories: (ids, categoryIds) => partOne(call<void>('set_mod_categories', { ids, categoryIds })),
  addExecutable: (e) => partOne(call<Executable[]>('add_executable', { e })),
  updateExecutable: (title, e) => partOne(call<Executable[]>('update_executable', { title, e })),
  removeExecutable: (title) => partOne(call<Executable[]>('remove_executable', { title })),
  getExecutable: (title) => partOne(call<ExecutableEdit>('get_executable', { title })),
  pickProgram: () => partOne(call<string | null>('pick_program')),
  setFilesHidden: (items, hidden) => partOne(call<{ changed: number; skipped: string[]; message: string }>('set_files_hidden', { items, hidden })),
  listHiddenFiles: (modId) => partOne(call<string[]>('list_hidden_files', { modId })),
  setNexusMark: (ids, action) => partOne(call<NexusMarkResult>('set_nexus_mark', { ids, action })),
  syncNexusMarks: () => partOne(call<NexusMarkResult>('sync_nexus_marks')),
  setModColor: (ids, color) => partOne(call<void>('set_mod_color', { ids, color })),
  findGameInstalls: () => partOne(call<GameInstall[]>('find_game_installs')),
  pickFolder: (title, start) => partOne(call<string | null>('pick_folder', { title, start: start ?? null })),
  suggestInstanceFolder: (name) => partOne(call<string>('suggest_instance_folder', { name })),
  checkNewInstance: (opts) => partOne(call<NewInstanceCheck>('check_new_instance', { opts })),
  createInstance: (opts) => partOne(call<InstanceSummary>('create_instance', { opts })),
  listModPlugins: (modId) => partOne(call<ModPluginFile[]>('list_mod_plugins', { modId })),
  setPluginOptional: (modId, path, optional) => partOne(call<PluginMoveResult>('set_plugin_optional', { modId, path, optional })),
  async getBainChoice(name) {
    try { return await call<string[] | null>('get_bain_choice', { name }); }
    catch (error) { if (isMissingCommand(error)) return null; throw error; }
  },
  async getUpdateBatch() {
    try { return await call<UpdateBatch | null>('get_update_batch'); }
    catch (error) { if (isMissingCommand(error)) return null; throw error; }
  },
  getModConflicts: (id) => call<ModConflicts>('get_mod_conflicts', { id }),
  openModFolder: (modId) => call<void>('open_mod_folder', { id: modId }),

  // plugins
  listPlugins: () => call<PluginRow[]>('list_plugins'),
  getPluginLimits: () => call<PluginLimits>('get_plugin_limits'),
  setPluginsEnabled: (names, enabled) =>
    call<void>('set_plugins_enabled', { names, enabled }),
  movePlugins: (names, targetIndex) =>
    call<void>('move_plugins', { names, targetIndex }),

  setPluginLocked: (names, locked) =>
    call<void>('set_plugin_locked', { names, locked }),

  // smart sort
  getSortMode: () => call<SortMode>('get_sort_mode'),
  setSortMode: (mode) => call<void>('set_sort_mode', { mode }),
  previewSort: (scope, pluginStyle) =>
    call<SortPreview>('preview_sort', { scope, pluginStyle }),
  applySort: (moves) => call<SortApplyResult>('apply_sort', { moves }),
  canUndoSort: () => call<boolean>('can_undo_sort'),
  undoSort: () => call<void>('undo_sort'),
  listSortRules: () => call<SortRule[]>('list_sort_rules'),
  addSortRule: (rule) => call<SortRule>('add_sort_rule', { rule }),
  removeSortRule: (id) => call<void>('remove_sort_rule', { id }),
  getMasterlistInfo: () => call<MasterlistInfo>('get_masterlist_info'),
  updateMasterlist: () => call<MasterlistInfo>('update_masterlist'),
  listDownloads: () => call<DownloadRow[]>('list_downloads'),
  pickArchive: () => call<string | null>('pick_archive'),
  analyzeArchive: (path) => call<InstallAnalysis>('analyze_archive', { path }),
  fomodStart: (path, previousOf) => call<FomodNext>('fomod_start', previousOf ? { path, previousOf } : { path }),
  fomodNext: (session, selections) => call<FomodNext>('fomod_next', { session, selections }),
  fomodBack: (session) => call<FomodStep>('fomod_back', { session }),
  fomodCancel: (session) => call<void>('fomod_cancel', { session }),
  installMod: (req) => call<InstallResult>('install_mod', { req }),
  cancelInstall: () => call<void>('cancel_install'),
  getModRequirements: (id) => call<Requirement[]>('get_mod_requirements', { id }),
  getAutoSections: () => call<AutoSectionsSettings>('get_auto_sections'),
  setAutoSections: (settings) => call<void>('set_auto_sections', { settings }),
  getNexusAccount: () => call<NexusAccount>('get_nexus_account'),
  setNexusApiKey: (key) => call<NexusAccount>('set_nexus_api_key', { key }),
  forgetNexusApiKey: () => call<void>('forget_nexus_api_key'),
  openNexusApiKeyPage: () => call<void>('open_nexus_api_key_page'),
  getNxmHandler: () => call<NxmHandlerState>('get_nxm_handler'),
  setNxmHandler: (enabled) => call<NxmHandlerState>('set_nxm_handler', { enabled }),
  listDownloadJobs: () => call<DownloadJob[]>('list_download_jobs'),
  startNxmDownload: (url) => call<DownloadJob>('start_nxm_download', { url }),
  getNexusMod: (modIdOrUrl) => call<NexusModInfo>('get_nexus_mod', { modIdOrUrl }),
  downloadNexusFile: (modId, fileId) => call<DownloadJob>('download_nexus_file', { modId, fileId }),
  openNexusPage: (modId, filesTab) => call<void>('open_nexus_page', { modId, filesTab }),
  pauseDownload: (id) => call<void>('pause_download', { id }),
  resumeDownload: (id) => call<void>('resume_download', { id }),
  cancelDownload: (id) => call<void>('cancel_download', { id }),
  retryDownload: (id) => call<void>('retry_download', { id }),
  removeDownloadJob: (id, deleteFile) => call<void>('remove_download_job', { id, deleteFile }),
  checkModUpdates: () => call<ModUpdate[]>('check_mod_updates'),
  planStarterPack: () => call<StarterPlan>('plan_starter_pack'),
  runStarterPack: (ids) => call<void>('run_starter_pack', { ids }),
  cancelStarterPack: () => call<void>('cancel_starter_pack'),
  getStarterProgress: () => call<StarterProgress>('get_starter_progress'),
  listFolders: () => call<FolderLink[]>('list_folders'),
  openFolder: (kind) => call<void>('open_folder', { kind }),

  // launch
  listExecutables: () => call<Executable[]>('list_executables'),
  listProgramEntries: () => partOne(call<ProgramEntry[]>('list_program_entries')),
  listTools,
  installTool: (id) => call<void>('install_tool', { id }),
  runTool: (id, unattended) => call<ToolRunResult>('run_tool', { id, unattended: unattended ?? false }),
  setToolOutputMod: (id, mod) => call<ToolInfo>('set_tool_output_mod', { id, mod }),
  setToolPath: (id, exePath) => call<ToolInfo>('set_tool_path', { id, exePath }),
  installDotnetSdk: () => call<void>('install_dotnet_sdk'),
  getDotnetSdkPlan: () => call<DotnetSdkPlan>('get_dotnet_sdk_plan'),
  prepareSynthesis: () => call<ToolRunResult>('prepare_synthesis'),
  preflight: () => call<PreflightIssue[]>('preflight'),
  preflightReport,
  fixPreflight: async (issueId) => {
    const result = await call<PreflightFixResult | void>('fix_preflight', { issueId });
    return result ?? { message: 'Исправление выполнено. Базовая проверка обновлена.', backup: null, report: await preflightReport() };
  },
  fixAllSafePreflight: () => call<PreflightFixResult>('fix_all_safe_preflight'),
  ignorePreflight: (issueId, ignore) => call<PreflightReport>('ignore_preflight', { issueId, ignore }),
  getPreflightMode,
  setPreflightMode: async (mode) => {
    try { await call<void>('set_preflight_mode', { mode }); }
    catch (error) {
      if (!isMissingCommand(error)) throw error;
      localStorage.setItem(await modeKey(), mode);
    }
  },
  launch: async (title) => {
    if (await getPreflightMode() === 'block' && (await preflightReport()).issues.some(row => row.severity === 'error')) throw new Error(PREFLIGHT_BLOCKED);
    await call<void>('launch', { title });
  },

  // Generator status: missing read commands mean an older core, never mock data.
  getRegenStatus,
  planRebuild: tool => call<RegenPlan>('plan_rebuild', { tool }),
  rebuildOutput: (tool, unattended, opts) => call<RegenResult>('rebuild_output', { tool, unattended, opts: opts ?? {} }),
  cancelRebuild: () => call<void>('cancel_rebuild'),
  undoRebuild: tool => call<RegenResult>('undo_rebuild', { tool }),
  setRegenOutputMod: (tool, mod, isOutput) => call<RegenStatus>('set_regen_output_mod', { tool, mod, isOutput }),
  getRegenSettings: async () => {
    try { return await call<RegenSettings>('get_regen_settings'); }
    catch (error) { if (isMissingCommand(error)) return { ...regenDefaults }; throw error; }
  },
  setRegenSettings: s => call<RegenSettings>('set_regen_settings', { s }),
  onRegen: cb => subscribe<RegenReport>('regen', cb, getRegenStatus),

  // misc screens
  getPulse,
  listPulseSessions: opts => call<PulseSessionSummary[]>('list_pulse_sessions', { opts }),
  getPulseSession: id => call<PulseSessionDetail>('get_pulse_session', { id }),
  openPulseLog: id => call<void>('open_pulse_log', { id }),
  getPapyrusLogging: async () => {
    try { return await call<PapyrusLogging>('get_papyrus_logging'); }
    catch (error) { if (isMissingCommand(error)) return unknownLogging(); throw error; }
  },
  planPapyrusLogging: (logging, trace) => call<PapyrusLoggingPlan>('plan_papyrus_logging', { logging, trace }),
  setPapyrusLogging: (logging, trace) => call<PapyrusLogging>('set_papyrus_logging', { logging, trace }),
  listTimeline: (opts) => call<TimelineEvent[]>('list_timeline', { opts }),
  diffSnapshots: (from, to) => call<SnapshotDiff>('diff_snapshots', { from, to }),
  planRestore: (snapshotId) => call<RestorePlan>('plan_restore', { snapshotId }),
  restoreSnapshot: (snapshotId) => call<TimelineEvent>('restore_snapshot', { snapshotId }),
  pinSnapshot: (eventId, pinned, label) => call<TimelineEvent>('pin_snapshot', { eventId, pinned, label }),
  markSnapshot: (label) => call<TimelineEvent>('mark_snapshot', { label }),
  listCrashes: () => call<CrashSummary[]>('list_crashes'),
  listCrashReports: () => call<CrashReport[]>('list_crash_reports'),
  getCrashGroups: () => call<CrashGroup[]>('get_crash_groups'),
  async explainCrash(crashId) {
    try { return await call<CrashBaseResult>('explain_crash', { crashId }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(crashExplainUnavailable); throw error; }
  },
  async getCrashExplainSettings() {
    try { return await call<CrashExplainSettings>('get_crash_explain_settings'); }
    catch (error) { if (isMissingCommand(error)) return { source: 'base' }; throw error; }
  },
  async setCrashExplainSettings(s) {
    try { return await call<CrashExplainSettings>('set_crash_explain_settings', { s }); }
    catch (error) { if (isMissingCommand(error)) throw new Error(crashExplainUnavailable); throw error; }
  },
  listSaves: () => call<SaveSummary[]>('list_saves'),
  listSaveInfos: () => call<SaveInfo[]>('list_save_infos'),
  diagnoseSave: file => call<SaveDiagnosis>('diagnose_save', { file }),
  planSaveClean: (file, fixes, threadScripts) => call<SaveCleanPlan>('plan_save_clean', { file, fixes, threadScripts }),
  cleanSave: (file, fixes, threadScripts) => call<SaveCleanResult>('clean_save', { file, fixes, threadScripts }),
  restoreSaveBackup: file => call<void>('restore_save_backup', { file }),
  trashSave: file => call<void>('trash_save', { file }),
  planLevelUp: (file, targetLevel) => call<LevelUpPlan>('plan_level_up', { file, targetLevel }),
  applyLevelUp: (file, targetLevel) => call<SaveInfo>('apply_level_up', { file, targetLevel }),
  getHunt,
  startHunt: opts => call<HuntState>('start_hunt', { opts }),
  huntLaunch: () => call<void>('hunt_launch'),
  huntAnswer: outcome => call<HuntState>('hunt_answer', { outcome }),
  stopHunt: keepProfile => call<HuntState>('stop_hunt', { keepProfile }),
  listStarterPack: () => call<StarterModRow[]>('list_starter_pack'),

  // push events
  onPulse: cb => subscribe<PulseState>('pulse', cb, getPulse),
  onSaves: cb => subscribe<SaveInfo[]>('saves', cb, async () => {
    try { return await call<SaveInfo[]>('list_save_infos'); }
    catch (error) { if (isMissingCommand(error)) return []; throw error; }
  }),
  onTimeline: (cb) => subscribe<TimelineEvent>('timeline', cb),
  onHunt: cb => subscribe<HuntState>('hunt', cb, getHunt),
  onTasks: (cb) =>
    subscribe<TaskInfo[]>('tasks', cb, () => call<TaskInfo[]>('current_tasks')),
  onGameState: (cb) =>
    subscribe<GameState>('game-state', cb, () =>
      call<GameState>('current_game_state'),
    ),
  onPreflight: (cb) => subscribe<PreflightReport>('preflight', cb, preflightReport),
  onTools: (cb) => subscribe<ToolInfo[]>('tools', cb, listTools),
  onModsChanged: (cb) => subscribe<null>('mods-changed', () => cb()),
  onSortStatus: (cb) =>
    subscribe<SortStatus>('sort-status', cb, () =>
      call<SortStatus>('current_sort_status'),
    ),
  onCloseDeferred: (cb) => subscribe<void>('close-deferred', () => cb()),
  onDownloadJobs: (cb) => subscribe<DownloadJob[]>('download-jobs', cb, () => call<DownloadJob[]>('list_download_jobs')),
  onNxmLink: (cb) => subscribe<string>('nxm-link', cb),
  onStarterProgress: (cb) => subscribe<StarterProgress>('starter-progress', cb, () => call<StarterProgress>('get_starter_progress')),
};

export default tauri;

/** Optional core notification; a job reaching done is also handled by the UI. */
export const onDownloadsChanged = (cb: () => void) => subscribe<void>('downloads-changed', cb);

/** Native webview drops carry absolute paths, including archives outside downloads. */
export function onArchiveDrag(cb: (event: { type: 'enter' | 'over' | 'drop' | 'leave'; paths?: string[] }) => void, onError: (error: unknown) => void) {
  let active = true;
  let unsubscribe: UnlistenFn | undefined;
  void getCurrentWebview().onDragDropEvent(event => {
    if (active) cb(event.payload);
  }).then(fn => { if (active) unsubscribe = fn; else fn(); }).catch(onError);
  return () => { active = false; unsubscribe?.(); };
}
