import names from "./mock-data/real-names.json";
import type {
  BainInfo,
  ModPluginFile,
  ModListExportFormat,
  NexusMarkAction,
  NexusMarkResult,
  OverwriteEntry,
  OverwriteInfo,
  CategoryInfo,
  ProfileInfo,
  ExecutableEdit,
  UpdateBatch,
  RegenTool,
  DxApi,
  ModRow,
  PluginRow,
  GameState,
  SortMode,
  TaskInfo,
  Executable,
  SortPreview,
  SortMove,
  SortRule,
  SortStatus,
  SortScope,
  PluginSortStyle,
  MasterlistInfo,
  FolderLink,
  StarterPlan, StarterPlanItem, StarterProgress,
  DownloadRow, InstallAnalysis, FomodStep, FomodNext, FomodSummary, FomodOption, FomodGroup, Requirement, AutoSectionsSettings,
} from "./contract";
import { preflightMock, preflightMockBlocked, setMockGeneratorIssues } from "./preflightMock";
import { PREFLIGHT_BLOCKED, INSTALL_CANCELLED } from "./contract";
import { createNexusMock } from './nexusMock';
import { createToolsMock } from './toolsMock';
import { createTimelineMock } from './timelineMock';
import { createCrashMock } from './crashMock';
import { createSavesMock } from './savesMock';
import { createRegenMock } from './regenMock';
import { createPulseMock } from './pulseMock';
import { createVDataMock } from './vdataMock';
import { createArchivesMock } from './archivesMock';
import { createIniMock } from './iniMock';
import { createKeymapMock } from './keymapMock';
import { createInstallHelperMock } from './installHelperMock';
import { createCrashExplainMock } from './crashExplainMock';
import { createRuRadarMock } from './ruRadarMock';
import { createLootAdviceMock } from './lootAdviceMock';
import { createPairPatchMock } from './pairPatchMock';
import { createWorldMapMock } from './worldMapMock';
import { createRecipesMock } from './recipesMock';
import { createCollectionsMock } from './collectionsMock';
import { createDedupMock } from './dedupMock';
import { createTryOnMock, tryOnArchives, tryOnArchiveRows } from './tryOnMock';

const clone = <T>(value: T): T => structuredClone(value);
let timelineService: ReturnType<typeof createTimelineMock> | undefined;
const categoryRules: [RegExp, string][] = [
  [/АНИМАЦ|СКЕЛЕТ/i, "Анимации"],
  [/ИНТЕРФЕЙС|МЕНЮ|HUD/i, "Интерфейс"],
  [/ЗВУК|МУЗЫК/i, "Звук"],
  [
    /ГРАФИКА|ЛАНДШАФТ|ПАРАЛЛАКС|ПОГОДА|АРХИТЕКТУРА|ТЕКСТУР|ЛИЦА|ТЕЛА|ТРАВА|ДЕРЕВ|ВОДА/i,
    "Графика",
  ],
  [/БАЗА|БАЗОВЫЕ|SKSE|ФИКСЫ|ИНСТРУМЕНТЫ|CREATION CLUB|DLC/i, "Основа"],
  [/СЮЖЕТ|КВЕСТ|ГЕЙМПЛЕЙ|БРОНЯ|ОРУЖИЕ|БОЕВ|СПУТНИК/i, "Геймплей"],
];
let currentCategory = "Основа";
let sectionId: number | null = null;
let mods: ModRow[] = names.mods.map((entry, priority) => {
  const isSeparator = entry.name.endsWith("_separator");
  if (isSeparator) {
    sectionId = priority;
    currentCategory =
      categoryRules.find(([pattern]) => pattern.test(entry.name))?.[1] ||
      currentCategory;
  }
  return {
    id: priority,
    priority,
    name: entry.name,
    displayName: entry.name
      .replace(/_separator$/, "")
      .replace(/^-+\s*|\s*-+$/g, ""),
    enabled: entry.enabled,
    isSeparator,
    sectionId: isSeparator ? null : sectionId,
    category: isSeparator ? null : currentCategory,
    version: isSeparator
      ? null
      : `${1 + (priority % 4)}.${priority % 9}.${priority % 3}`,
    newestVersion: !isSeparator && priority % 53 === 0 ? "5.2.0" : null,
    nexusId: null,
    url: null,
    author: isSeparator
      ? null
      : ["Community", "powerofthree", "Ersh", "wSkeever"][priority % 4],
    sizeBytes: isSeparator ? null : ((priority % 80) + 1) * 1024 * 1024 * 3.4,
    overwrites:
      entry.name === "Freed Prisoner Uses Items" ? 0 : !isSeparator && entry.enabled && priority % 4 !== 0
        ? (priority * 7) % 137
        : 0,
    overwritten:
      entry.name === "Freed Prisoner Uses Items" ? 1 : !isSeparator && entry.enabled && priority % 3 !== 0
        ? (priority * 3) % 23
        : 0,
    fullyOverwritten: !isSeparator && priority % 113 === 0,
    hasPlugins: isSeparator ? 0 : priority % 3,
    hasRoot: priority % 81 === 0,
    locked: !isSeparator && priority < 20,
    notes: null,
    comments: null,
    color: null,
    updateIgnored: false,
    backupOf: null,
  };
});
// One additional fixture exercises the missing-DLL check on the owner's 3 486-mod build.
for (const mod of mods) {
  if (mod.name === 'БЕСКОНЕЧНАЯ СТАМИНА') Object.assign(mod, { hasPlugins: 1, hasRoot: false, sizeBytes: 788, category: 'Геймплей', nexusId: 70134 });
  if (mod.name === 'СПУТНИК ДАГОТ УР') Object.assign(mod, { hasPlugins: 2, hasRoot: false, category: 'Геймплей' });
  if (mod.name === 'ANIM - FlufyFox Animations for OStim Standalone') Object.assign(mod, { hasPlugins: 0, hasRoot: false, category: 'Анимации' });
  if (mod.name === 'Cinematic - Lifecast Prisma UI') Object.assign(mod, { hasPlugins: 0, hasRoot: false, version: '1.6', nexusId: 189430, category: 'Интерфейс', endorsed: 'yes', tracked: true });
  // «Умные патчи» B demo pages (invented ids; pairPatchMock.ts): found / framework / error.
  if (mod.name === 'Prisma UI') mod.nexusId = 300101;
  if (mod.name === 'Unofficial Skyrim Special Edition Patch') mod.nexusId = 300100;
  if (mod.name === 'SkyUI 6.11') mod.nexusId = 300102;
  if (mod.name === 'Bijin Warmaidens SE') mod.nexusId = 300103;
}
mods.push({ ...clone(mods[mods.length - 1]), id: mods.length, priority: mods.length,
  name: 'S.L.A.C.K.', displayName: 'S.L.A.C.K.', enabled: true, isSeparator: false,
  category: 'Основа', version: '1.0', newestVersion: null, nexusId: null, url: null,
  author: 'Community', sizeBytes: 32768, overwrites: 0, overwritten: 0, fullyOverwritten: false,
  hasPlugins: 0, hasRoot: false, locked: false, notes: null, comments: null, color: null, updateIgnored: false, backupOf: null });
// MO2 parity part 1 demo: coloured sections, short / long notes, one ignored update.
{
  const palette = ['#7c5cff', '#22c3ee', '#f59e0b', '#ef4444', '#10b981'];
  mods.filter(mod => mod.isSeparator).slice(0, 5).forEach((mod, index) => { mod.color = palette[index]; });
  const withNotes = mods.filter(mod => !mod.isSeparator).slice(3, 5);
  if (withNotes[0]) Object.assign(withNotes[0], { comments: 'Не обновлять: новая версия ломает патч', notes: 'Версия 2.1 требует другой патч совместимости.\nДо выхода патча держу эту.' });
  if (withNotes[1]) withNotes[1].comments = 'Своя правка текстур';
  const ignored = mods.find(mod => !mod.isSeparator && mod.newestVersion);
  if (ignored) ignored.updateIgnored = true;
}
// The regeneration research uses a later animation mod than the original name snapshot.
for (const name of ['ANIM - Werewolf and Vampire Lord for OStim (Lirael)', 'GMPL - Estrus - OStim Edition']) {
  if (!mods.some(row => row.name === name)) mods.push({ ...clone(mods[mods.length - 1]), id: mods.length, priority: mods.length,
    name, displayName: name, category: 'Анимации', sizeBytes: 44000000, hasPlugins: 0, enabled: true });
}
const normalizeName = (name: string) =>
  name.toLocaleLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
const providerCandidates = mods
  .filter((mod) => !mod.isSeparator)
  .map((mod) => ({ mod, key: normalizeName(mod.displayName) }));
let plugins: PluginRow[] = names.loadorder.map((name, index) => {
  const key = normalizeName(name.replace(/\.(esp|esm|esl)$/i, ""));
  const provider =
    index < 5 || /^cc/i.test(name)
      ? null
      : providerCandidates.find(
          (candidate) =>
            candidate.key === key ||
            (key.length > 5 &&
              candidate.key.length > 5 &&
              (candidate.key.includes(key) || key.includes(candidate.key))),
        )?.mod;
  return {
    name,
    loadIndex: null,
    enabled: index < 8 || index % 91 !== 0,
    isPrimary: index < 5,
    isMaster: /\.es[ml]$/i.test(name), // .esl files are always master-flagged, as in the real build
    isLight: index >= 247 || /\.esl$/i.test(name),
    lightEligible: index > 20,
    providerModId: provider?.id ?? null,
    providerModName: provider?.displayName ?? null,
    masters: index === 0 ? [] : ["Skyrim.esm"],
    locked: index < 5,
    problems:
      index === 34
        ? [
            {
              kind: "dirty",
              severity: "warning",
              text: "LOOT рекомендует очистить 3 ITM-записи в xEdit.",
            },
          ]
        : [],
  };
});
function indexPlugins() {
  let full = 0,
    light = 0;
  plugins.forEach((p) => {
    p.loadIndex = !p.enabled
      ? null
      : p.isLight
        ? `FE:${(light++).toString(16).toUpperCase().padStart(3, "0")}`
        : (full++).toString(16).toUpperCase().padStart(2, "0");
  });
}
indexPlugins();
const modListeners = new Set<() => void>();
const gameListeners = new Set<(state: GameState) => void>();
const taskListeners = new Set<(tasks: TaskInfo[]) => void>();
let game: GameState = { state: "idle" };
let sortMode: SortMode = "suggest";
let profile = "V5.4 NO-LORE";
let instancePath = "D:\\TrueAE\\TRUEAE_V54_EXT";
/** The owner's own build names, keyed by instance path (the core keeps them in DXMod settings). */
const buildNames = new Map<string, { title: string; subtitle: string | null }>();
/** Part 3 stage 4 demo: builds made by «Новая сборка» (path → game folder) and the game installs «found» on this PC. */
const newBuilds = new Map<string, { gamePath: string; store: 'steam' | 'gog' | 'epic' | 'unknown'; version: string | null }>();
const demoGames = [
  { path: 'D:\\SteamLibrary\\steamapps\\common\\Skyrim Special Edition', store: 'steam' as const, version: '1.6.1170.0', source: 'библиотека Steam', skse: true },
  { path: 'E:\\GOG Games\\Skyrim Anniversary Edition', store: 'gog' as const, version: '1.6.1179.0', source: 'GOG', skse: false },
];
/** Same normalisation as the core: control characters dropped, whitespace runs collapsed, trimmed. */
const oneLine = (value: string | null) =>
  [...(value ?? "")].filter((c) => /\s/.test(c) || !/\p{Cc}/u.test(c)).join("").split(/\s+/).filter(Boolean).join(" ");
let tasks: TaskInfo[] = [
  {
    id: "download",
    title: "Northern Roads — обновление",
    progress: 0.64,
    detail: "164 / 256 МБ · 8,4 МБ/с",
    outcome: null,
  },
];
function placeholderIcon(index: number): string | null {
  if (index % 3 === 1) return null;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 64;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  const fill = ctx.createLinearGradient(0, 0, 64, 64);
  const palette = getComputedStyle(document.documentElement);
  const color = (name: string) => palette.getPropertyValue(`--${name}`).trim() || ({ slate: "#4f4956", charcoal: "#1b1a21", "lavender-grey": "#a299ae", silver: "#e8e2ec" }[name] || "#a299ae");
  fill.addColorStop(0, color("slate"));
  fill.addColorStop(1, color("charcoal"));
  ctx.fillStyle = fill;
  ctx.beginPath();
  ctx.roundRect(1, 1, 62, 62, 12);
  ctx.fill();
  ctx.strokeStyle = color("lavender-grey");
  ctx.lineWidth = 2;
  ctx.strokeRect(15, 15, 34, 34);
  ctx.beginPath();
  ctx.moveTo(20, 20);
  ctx.lineTo(44, 44);
  ctx.moveTo(44, 20);
  ctx.lineTo(20, 44);
  ctx.stroke();
  ctx.fillStyle = color("silver");
  ctx.beginPath();
  ctx.arc(32, 32, 5 + (index % 4), 0, Math.PI * 2);
  ctx.fill();
  return canvas.toDataURL("image/png");
}
const executableTitles = [
  "Skyrim TrueAE V5.4 EXTENDED",
  "BodySlide x64",
  "Wrye Bash",
  "xTranslator",
  "ReSaver",
  "Synthesis",
  "SSEEdit",
  "MatorSmash",
  "Bethini",
  "xLODGenx64",
  "DynDOLODx64",
  "TexGenx64",
  "CAO",
  "DIP",
  "SSE-AT",
  "Creation Kit",
  "VRAMr",
  "PGPatcher",
  "ESLifier",
  "PriOARity",
  "Pandora",
  "LOOT",
];
const executableEdits = new Map<string, ExecutableEdit>();
const executables: Executable[] = executableTitles.map((title, index) => ({
  title,
  binary: `${instancePath}\\${index === 0 ? "Stock Game\\skse64_loader" : `Tools\\${title}\\${title.replace(/ /g, "")}`}.exe`,
  arguments: "",
  icon:
    title === "Pandora" ? "pandora" : title === "LOOT" ? "loot" : index === 0
      ? "game"
      : index === 1
        ? "bodyslide"
        : index === 5
          ? "synthesis"
          : index === 6
            ? "xedit"
            : [9, 10, 11].includes(index)
              ? "dyndolod"
              : "tool",
  isPrimary: index === 0,
  missing: index === 14 || index === 16,
  iconUrl: placeholderIcon(index),
}));
const sortListeners = new Set<(status: SortStatus) => void>();
let sortStatus: SortStatus = {
  mode: sortMode,
  hints: 6,
  busy: false,
  lastAuto: null,
  error: null,
};
let revision = 0;
let latestPreview: { revision: number; preview: SortPreview } | null = null;
let completedMoves = new Set<string>();
let undo: { mods: ModRow[]; plugins: PluginRow[]; completed: string[] } | null =
  null;
const initialMods = clone(mods);
const initialPlugins = clone(plugins);
const modCandidateNames = initialMods
  .filter(
    (mod) => !mod.isSeparator && !mod.locked && /patch|патч/i.test(mod.name),
  )
  .slice(0, 3)
  .map((mod) => mod.name);
const pluginCandidateNames = initialPlugins
  .filter((plugin) => !plugin.locked && /patch/i.test(plugin.name))
  .slice(0, 12)
  .map((plugin) => plugin.name);
const profiles = new Map<
  string,
  {
    mods: ModRow[];
    plugins: PluginRow[];
    mode: SortMode;
    completed: string[];
    rules: SortRule[];
  }
>();
let masterlist: MasterlistInfo = {
  present: true,
  source:
    "https://raw.githubusercontent.com/loot/skyrimse/master/masterlist.yaml",
  updated: "2026-11-13T16:40:00Z",
  revision: "mock-6d1baf",
};
let rules: SortRule[] = [
  {
    id: "builtin-masters",
    kind: "plugin",
    subject: "Зависимые плагины",
    relation: "below",
    target: "Мастер-файлы",
    source: "builtin",
    note: "Мастер-файлы загружаются перед зависимыми плагинами",
  },
  {
    id: "user-nr",
    kind: "mod",
    subject: "Northern Roads - Patch Collection",
    relation: "below",
    target: "Northern Roads",
    source: "user",
    note: "Патчи дорог перекрывают основной мод",
  },
];
const initialRules = clone(rules);
function emitSort(patch: Partial<SortStatus>) {
  sortStatus = { ...sortStatus, ...patch, mode: sortMode };
  // Like the core: only suggest mode checks the order by itself.
  if (sortMode !== "suggest") sortStatus = { ...sortStatus, hints: null, error: null };
  sortListeners.forEach((cb) => cb(clone(sortStatus)));
}
// Suggest mode: a background check 1.5 s after the last change (like the core's debounce).
let checkTimer: ReturnType<typeof setTimeout> | null = null;
const mockHints = () => Math.max(0, 6 - completedMoves.size);
function scheduleCheck(delayMs = 1500) {
  if (checkTimer) clearTimeout(checkTimer);
  checkTimer = null;
  if (sortMode !== "suggest") return;
  emitSort({ busy: true, hints: null, error: null });
  checkTimer = setTimeout(() => {
    checkTimer = null;
    if (sortMode === "suggest")
      emitSort({ busy: false, hints: mockHints(), error: null });
  }, delayMs);
}
function publishTasks() {
  taskListeners.forEach((cb) => cb(clone(tasks)));
}
function finishTask(id: string, outcome: NonNullable<TaskInfo['outcome']>, detail?: string) {
  tasks = tasks.map(task => task.id === id ? { ...task, outcome, progress: outcome === 'done' ? 1 : task.progress, detail: detail ?? task.detail } : task);
  publishTasks();
}

/** Browser-only fixtures for checking footer capacity and terminal notice lifetimes. */
export const taskMockControls = {
  set(next: TaskInfo[]) { tasks = clone(next); publishTasks(); },
};
const delay = (ms: number) =>
  new Promise<void>((resolve) => setTimeout(resolve, ms));
function isModLocked(mod: ModRow) {
  return (
    mod.locked ||
    mods.some((section) => section.id === mod.sectionId && section.locked)
  );
}
function keepPinned<T>(old: T[], next: T[], locked: (item: T) => boolean): T[] {
  const free = next.filter((item) => !locked(item));
  let index = 0;
  return old.map((item) => (locked(item) ? item : free[index++]));
}
const announceMods = () => {
  revision++;
  virtualData.changed();
  timelineService?.recordProfileChange();
  modListeners.forEach((cb) => cb());
  scheduleCheck();
};
const emitGame = (state: GameState) => {
  const previous = game;
  game = state;
  if (state.state === 'running') timelineService?.recordGame({ exe: state.exe, durationMs: null, outcome: 'running', crashLog: null });
  if (state.state === 'exited') timelineService?.recordGame({ exe: state.exe, durationMs: previous.state === 'running' ? Date.now() - previous.sinceMs : null,
    outcome: state.crashed ? 'crash' : state.code === 0 ? 'ok' : 'unknown', crashLog: state.crashed ? `${instancePath}\\logs\\crash-mock.log` : null });
  gameListeners.forEach((cb) => cb(clone(state)));
};
function normalizeMods() {
  let current: number | null = null;
  mods.forEach((mod, priority) => {
    mod.priority = priority;
    if (mod.isSeparator) current = mod.id;
    mod.sectionId = mod.isSeparator ? null : current;
  });
}
function moveMods(ids: number[], target: number) {
  const original = [...mods];
  const selected = new Set(ids);
  const moving = mods.filter(
    (m) => selected.has(m.id) && !m.isSeparator && !m.backupOf && !isModLocked(m),
  );
  const movingIds = new Set(moving.map((m) => m.id));
  const insertion = mods
    .slice(0, target)
    .filter((m) => !movingIds.has(m.id)).length;
  mods = mods.filter((m) => !movingIds.has(m.id));
  mods.splice(insertion, 0, ...moving);
  mods = keepPinned(original, mods, isModLocked);
  normalizeMods();
}
/** MO2 parity part 1: the same name rules as the core (contract «MO2 parity, part 1»). */
function checkListName(raw: string, selfId: number | null, kind: 'mod' | 'separator'): string {
  const name = raw.trim().replace(/\s+/g, ' ');
  if (!name) throw new Error(kind === 'separator' ? 'Введите название раздела' : 'Введите имя мода');
  if ([...name].length > 120) throw new Error('Имя длиннее 120 символов');
  if (/[<>:"/\\|?*\u0000-\u001f]/.test(name)) throw new Error('В имени нельзя использовать символы < > : " / \\ | ? *');
  if (/\.$/.test(name)) throw new Error('Имя не может заканчиваться точкой');
  if (/^(con|prn|aux|nul|com\d|lpt\d)$/i.test(name)) throw new Error('Это имя занято Windows — выберите другое');
  if (/_separator$/i.test(name)) throw new Error('Имя не может заканчиваться на «_separator»');
  const folder = kind === 'separator' ? `${name}_separator` : name;
  // MO2 checks the folder: a section's ends with «_separator», so «…backup» is fine there.
  if (/backup\d*$/.test(folder)) throw new Error('Имя не может заканчиваться на «backup»: MO2 примет папку за копию мода');
  if (mods.some(m => m.id !== selfId && m.name.toLowerCase() === folder.toLowerCase()))
    throw new Error(kind === 'separator' ? `Раздел «${name}» уже есть` : `Мод «${name}» уже есть`);
  return name;
}
function guardListEdit() {
  if (game.state === 'running' || game.state === 'preparing') throw new Error('Игра запущена — закройте её, чтобы менять список модов');
}
/** The Skyrim SE Nexus page of a mod id (null: none). */
const nexusPage = (id: number | null) => (id ? `https://www.nexusmods.com/skyrimspecialedition/mods/${id}` : null);
function listRow(id: number, want: 'mod' | 'separator' | 'any' = 'any'): ModRow {
  const row = mods.find(m => m.id === id);
  if (!row) throw new Error('Мод больше не существует');
  if (want === 'mod' && row.isSeparator) throw new Error('Это разделитель — у него своё меню');
  if (want === 'separator' && !row.isSeparator) throw new Error('Это не разделитель');
  return row;
}
function insertRow(row: ModRow, at: number | null) {
  // Copies (MO2 backups) stay the last rows: «the end of the list» is right above them.
  const firstCopy = mods.findIndex(m => m.backupOf), end = firstCopy < 0 ? mods.length : firstCopy;
  const found = at == null ? -1 : mods.findIndex(m => m.priority === at);
  mods.splice(found < 0 ? end : Math.min(found, end), 0, row);
  normalizeMods();
}
function blankRow(name: string, isSeparator: boolean): ModRow {
  return { id: Math.max(0, ...mods.map(m => m.id)) + 1, priority: 0, name: isSeparator ? `${name}_separator` : name, displayName: name,
    enabled: !isSeparator, isSeparator, sectionId: null, category: null, version: null, newestVersion: null, nexusId: null, url: null,
    author: null, sizeBytes: isSeparator ? null : 0, sharedBytes: 0, overwrites: 0, overwritten: 0, fullyOverwritten: false, hasPlugins: 0,
    hasRoot: false, locked: false, notes: null, comments: null, color: null, updateIgnored: false, backupOf: null };
}
function editDone(id: number | null, message: string, record = true) {
  if (record) timelineService?.recordProfileChange('edit', message);
  announceMods();
  return { id, message, timelineEventId: null };
}
function modListText(format: ModListExportFormat, enabledOnly: boolean): string {
  const rows = mods.filter(m => m.isSeparator || !enabledOnly || m.enabled);
  const sectionOf = (row: ModRow) => (row.sectionId == null ? 'Без раздела' : mods.find(m => m.id === row.sectionId)?.displayName ?? 'Без раздела');
  const link = (row: ModRow) => row.url || (row.nexusId ? `https://www.nexusmods.com/skyrimspecialedition/mods/${row.nexusId}` : '');
  if (format === 'csv') {
    const cell = (value: string | number | null) => { const raw = value == null ? '' : String(value); const text = /^[=+\-@\t\r]/.test(raw) ? `'${raw}` : raw; return /[;"\r\n]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text; };
    const lines = ['Приоритет;Раздел;Мод;Включён;Версия;Автор;Nexus ID;Ссылка;Заметка'];
    for (const row of rows) if (!row.isSeparator) lines.push([row.priority, sectionOf(row), row.name, row.enabled ? 'да' : 'нет', row.version, row.author, row.nexusId, link(row), row.comments].map(cell).join(';'));
    return '\uFEFF' + lines.join('\r\n') + '\r\n';
  }
  const all = mods.filter(m => !m.isSeparator);
  const title = buildNames.get(instancePath)?.title ?? 'Сборка';
  const out = [`${title} · профиль «${profile}» · ${new Date().toLocaleDateString('ru-RU')}`,
    `Модов: ${all.length}, включено: ${all.filter(m => m.enabled).length}`];
  let section: string | null = null;
  let pending: string[] = [];
  const flush = () => { if (pending.length) out.push('', `== ${section ?? 'Без раздела'} ==`, ...pending); pending = []; };
  for (const row of rows) {
    if (row.isSeparator) { flush(); section = row.displayName; continue; }
    const extra = [row.version, link(row)].filter(Boolean).join(' · ');
    pending.push(`${enabledOnly ? '  ' : row.enabled ? '  [x] ' : '  [ ] '}${row.name}${extra ? ` — ${extra}` : ''}`);
  }
  flush();
  return out.join('\r\n') + '\r\n';
}
/** Moves of a mock preview (the same list for the same state). */
function buildMoves(scope: SortScope, pluginStyle: PluginSortStyle): SortMove[] {
  const moves: SortMove[] = [];
  {
    if (scope !== "plugins") {
      const candidates = mods.filter(
        (mod) => modCandidateNames.includes(mod.name) && !isModLocked(mod),
      );
      candidates.forEach((mod, index) => {
        if (completedMoves.has(`mod:${mod.name}`)) return;
        const target = mods[mod.priority + 2];
        if (!target || target.isSeparator || isModLocked(target)) return;
        moves.push({
          kind: "mod",
          name: mod.name,
          fromIndex: mod.priority,
          toIndex: target.priority,
          after: target.name,
          reason:
            index === 0
              ? "Патч должен перекрывать файлы основной модификации"
              : "Совместимость текстур и мешей в разделе",
          confidence: index === 2 ? "low" : "high",
          related: [target.displayName],
          ruleId: index === 0 ? "user-nr" : null,
          selected: index !== 2,
        });
      });
    }
    if (scope !== "mods") {
      plugins
        .filter(
          (plugin) =>
            !plugin.locked &&
            pluginCandidateNames
              .slice(0, pluginStyle === "loot" ? 12 : 3)
              .includes(plugin.name),
        )
        .forEach((plugin, index) => {
          if (completedMoves.has(`plugin:${plugin.name}`)) return;
          const from = plugins.indexOf(plugin);
          const target = plugins[from + 2];
          if (!target || target.locked) return;
          moves.push({
            kind: "plugin",
            name: plugin.name,
            fromIndex: from,
            toIndex: from + 2,
            after: target.name,
            reason: "Правило LOOT · патч загружается после зависимостей",
            confidence: index === 2 ? "low" : index === 1 ? "medium" : "high",
            related: plugin.masters,
            ruleId: null,
            selected: index !== 2,
          });
        });
    }
  }
  for (const rule of rules.filter((rule) => rule.source === "user")) {
    if (
      (scope === "mods" && rule.kind === "plugin") ||
      (scope === "plugins" && rule.kind === "mod")
    )
      continue;
    const rows = rule.kind === "mod" ? mods : plugins;
    const from = rows.findIndex((row) => row.name === rule.subject);
    const targetIndex = rows.findIndex((row) => row.name === rule.target);
    if (
      from < 0 ||
      targetIndex < 0 ||
      (rule.relation === "below" ? from > targetIndex : from < targetIndex)
    )
      continue;
    const source = rows[from];
    if (rule.kind === "mod" ? isModLocked(source as ModRow) : source.locked)
      continue;
    const withoutSource = rows.filter((row) => row.name !== rule.subject);
    const target = withoutSource.findIndex((row) => row.name === rule.target);
    const to = target + (rule.relation === "below" ? 1 : 0);
    const existing = moves.findIndex(
      (move) => move.kind === rule.kind && move.name === rule.subject,
    );
    if (existing >= 0) moves.splice(existing, 1);
    moves.push({
      kind: rule.kind,
      name: rule.subject,
      fromIndex: from,
      toIndex: to,
      after: withoutSource[to - 1]?.name ?? null,
      reason: `По вашему правилу элемент должен стоять ${rule.relation === "below" ? "ниже" : "выше"} ${rule.target}`,
      confidence: "high",
      related: [rule.target],
      ruleId: rule.id,
      selected: true,
    });
  }
  moves.sort(
    (a, b) =>
      Number(a.kind === "plugin") - Number(b.kind === "plugin") ||
      a.toIndex - b.toIndex,
  );
  return moves;
}
// Installer fixtures are intentionally varied, including metadata-free and failed archives.
const downloads: DownloadRow[] = [
  ["Moonlit-Movement-2.1.7z", "Moonlit Movement", "2.1", 187, false],
  ["Nordic-Surfaces-4K.zip", "Nordic Surfaces · 4K", "4.0", 1850, false],
  ["skse64_2_02_06.7z", "SKSE64 · Anniversary Edition", "2.2.6", 3.7, false],
  ["SkyUI-5.2SE.7z", "SkyUI", "5.2", 1.4, true],
  ["Northern-Roads-2.3.rar", "Northern Roads", "2.3", 256, true],
  ["Sakura-Combat-FOMOD.7z", "Sakura Combat · Installer", "3.2", 348, false],
  ["Mystery-Archive.zip", null, null, 12, false],
  ["Engine-Fixes-Mixed.7z", "Engine Fixes · полный пакет", "7.0", 8, false],
  ["Tamriel-8K-Landscapes.7z", "Tamriel Landscapes · 8K", "1.0", 28672, false],
  ["Broken-Archive.rar", "Повреждённый архив · проверка ошибки", null, 25, false],
  ["Immersive-Sounds-3.zip", "Immersive Sounds", "3.0", 824, true],
  ["animation-patch.zip", null, null, 0.8, false],
  // «Помощник установки»: a WIP quest mod with a README, the last plugin slot and a learned name / section.
  ["Vigil-Patrols-WIP-v0.2.7.zip", null, null, 0.18, false],
  // MO2 parity part 3 stage 2: a BAIN package (00 Core + options).
  ["Ruined-Towers-BAIN-1.4.7z", "Ruined Towers · BAIN", "1.4", 96, false],
  // «Докачать недостающее»: a mod that misses requirements (download / choose a file / enable / manual / optional).
  ["Hearth-Camping-1.4.7z", null, null, 4.2, false],
].map((entry, i) => ({
  file: String(entry[0]),
  path: `${instancePath}\\downloads\\${entry[0]}`,
  name: entry[1] as string | null,
  modName: i % 3 && entry[1] ? String(entry[1]).split(" · ")[0] : null,
  version: entry[2] as string | null,
  sizeBytes: Number(entry[3]) * 1024 ** 2,
  modified: new Date(Date.UTC(2026, 10, 14 - i, 10, 24)).toISOString(),
  nexusModId: entry[1] ? 75000 + i * 139 : null,
  nexusFileId: entry[1] ? 510000 + i * 87 : null,
  installed: Boolean(entry[4]),
  installedAs: entry[4] ? String(entry[1]) : null,
}));
const animationRequirements: Requirement[] = [
  {
    id: "skse",
    name: "SKSE64",
    reason: "Расширенные события анимаций",
    status: "ok",
    provider: "SKSE64",
    url: "https://skse.silverlock.org/",
    severity: "required",
  },
  {
    id: "oar",
    name: "Open Animation Replacer",
    reason: "Загрузка наборов из OpenAnimationReplacer",
    status: "missing",
    provider: null,
    url: "https://www.nexusmods.com/skyrimspecialedition/mods/92109",
    severity: "required",
  },
  {
    id: "amr",
    name: "Animation Motion Revolution",
    reason: "Перемещение персонажа во время атаки",
    status: "disabled",
    provider: "Animation Motion Revolution",
    url: null,
    severity: "required",
  },
  {
    id: "pandora",
    name: "Pandora Behaviour Engine",
    reason: "Перегенерируйте поведения после установки",
    status: "unknown",
    provider: null,
    url: null,
    severity: "optional",
  },
];
let autoSections: AutoSectionsSettings = {
  enabled: true,
  createMissing: true,
  map: [
    ["animations", "Анимации"],
    ["textures", "Текстуры"],
    ["armor-weapons", "Броня и оружие"],
    ["ui", "Интерфейс"],
    ["audio", "Звук"],
    ["frameworks", "Библиотеки и инструменты"],
  ].map(([category, title]) => ({ category, title, section: null })),
};
const installedRequirements = new Map<number, Requirement[]>();
function archiveAnalysis(path: string): InstallAnalysis {
  const download = [...tryOnArchives, ...downloads].find(
    (row) => row.path === path || row.file === path.split(/[\\/]/).pop(),
  );
  const file = path.split(/[\\/]/).pop() || path;
  const animation = /Movement|Sakura|animation/i.test(file);
  const layout: InstallAnalysis["layout"] = /FOMOD/i.test(file)
    ? "fomod"
    : /BAIN/i.test(file)
      ? "bain"
    : /skse64/i.test(file)
      ? "root"
      : /Mixed/i.test(file)
        ? "mixed"
        : /Mystery/i.test(file)
          ? "unknown"
          : "data";
  const suggestedName = /Movement/.test(file)
    ? "Moonlit Movement"
    : /BAIN/i.test(file)
      ? "Ruined Towers"
    : /Sakura.*FOMOD/.test(file)
      ? "Sakura Combat"
      : download?.modName ||
        download?.name?.split(" · ")[0] ||
        file.replace(/\.(7z|zip|rar)$/i, "");
  const existingMod =
    mods.find((mod) => !mod.isSeparator && mod.name === suggestedName)?.name ||
    download?.installedAs ||
    null;
  let section: InstallAnalysis["section"] = animation
    ? {
        category: "animations",
        title: "Анимации",
        section: "Анимации",
        exists: mods.some((mod) => mod.isSeparator && mod.displayName === "Анимации"),
        confidence: "high" as const,
        reason: "Найдены анимации OAR в meshes/actors/character/animations/OpenAnimationReplacer",
      }
    : {
        category: "textures",
        title: "Текстуры",
        section: "ГРАФИКА - ОСНОВНОЕ",
        exists: true,
        confidence: "high" as const,
        reason: "Текстуры ландшафта в textures/landscape",
      };
  if (layout === "root" || layout === "mixed")
    section = {
      category: "frameworks",
      title: "Библиотеки и инструменты",
      section: "Библиотеки и инструменты",
      exists: mods.some((mod) => mod.isSeparator && mod.displayName === "Библиотеки и инструменты"),
      confidence: "high",
      reason: "Найдены загрузчик SKSE и нативные библиотеки",
    };
  if (/SkyUI/i.test(file)) {
    const ui = mods.find((mod) => mod.isSeparator && /ИНТЕРФЕЙС/i.test(mod.displayName));
    section = {
      category: "ui",
      title: "Интерфейс",
      section: ui?.displayName || "Интерфейс",
      exists: !!ui,
      confidence: "high",
      reason: "Файлы интерфейса и меню SkyUI",
    };
  }
  if (layout === "unknown" || !autoSections.enabled) section = null;
  const mapped = autoSections.map.find((item) => item.category === section?.category)?.section;
  if (section && mapped)
    section = {
      ...section,
      section: mapped,
      exists: mods.some((mod) => mod.isSeparator && mod.displayName === mapped),
    };
  if (section && !section.exists && !autoSections.createMissing) section = null;
  const preview = animation
    ? [
        "meshes/actors/character/animations/OpenAnimationReplacer/Moonlit/idle.hkx",
        "meshes/actors/character/animations/OpenAnimationReplacer/Moonlit/walkforward.hkx",
        "meshes/actors/character/animations/OpenAnimationReplacer/Moonlit/config.json",
        "MoonlitMovement.esp",
      ]
    : layout === "root"
      ? ["Root/skse64_loader.exe", "Root/skse64_1_6_1170.dll", "scripts/skse.pex"]
      : layout === "mixed"
        ? [
            "Root/d3dx9_42.dll",
            "Root/tbb.dll",
            "SKSE/Plugins/EngineFixes.dll",
            "SKSE/Plugins/EngineFixes.toml",
          ]
        : [
            "textures/landscape/dirt02.dds",
            "textures/landscape/dirt02_n.dds",
            "textures/landscape/grass/grass01.dds",
            "meshes/landscape/rocks/rock01.nif",
            "NordicSurfaces.esp",
          ];
  const bain = layout === "bain" ? bainDemo(existingMod) : null;
  return {
    archive: path,
    suggestedName,
    existingMod,
    layout,
    dataRoot: layout === "fomod" || layout === "unknown" ? null : "",
    rootFiles: preview.filter((p) => p.startsWith("Root/")).length,
    files: animation ? 148 : 1264,
    sizeBytes: (download?.sizeBytes || 48 * 1024 ** 2) * 1.6,
    plugins: animation ? ["MoonlitMovement.esp"] : layout === "data" ? ["NordicSurfaces.esp"] : [],
    preview: bain ? bainMerge(bain.packages.filter((p) => p.checked)) : preview,
    nexus: download
      ? { modId: download.nexusModId, fileId: download.nexusFileId, version: download.version }
      : null,
    warnings:
      layout === "unknown"
        ? [
            "Структура архива не распознана. Проверьте дерево назначения перед установкой.",
            "В архиве присутствует readme.txt, он будет сохранён в папке мода.",
          ]
        : layout === "mixed"
          ? ["Root-файлы будут временно развёрнуты рядом с игрой при запуске."]
          : [],
    requirements: animation ? clone(animationRequirements) : [],
    section,
    bain,
  };
}
/** Part 3 stage 2 demo: the BAIN package «Ruined Towers»; the last chosen packages of a mod (installMod records them). */
const bainChoices = new Map<string, string[]>();
/** The recorded packages of a mod folder (any case), as `getBainChoice`. */
function bainChoiceOf(name: string): string[] | null {
  const key = [...bainChoices.keys()].find((k) => k.toLowerCase() === name.trim().toLowerCase());
  return key === undefined ? null : [...bainChoices.get(key)!];
}
function bainDemo(existingMod: string | null): BainInfo {
  const previous = existingMod ? bainChoices.get(existingMod) : undefined;
  const demo = [
    ["00 Core", 212, 61, ["RuinedTowers.esp"], ["RuinedTowers.esp", "meshes/ruinedtowers/tower01.nif", "meshes/ruinedtowers/tower02.nif", "textures/ruinedtowers/stone.dds"]],
    ["10 Lanterns", 34, 9, [], ["meshes/ruinedtowers/lantern.nif", "textures/ruinedtowers/lantern.dds"]],
    ["20 Patch - Lux", 3, 0.2, ["RuinedTowers - Lux Patch.esp"], ["RuinedTowers - Lux Patch.esp"]],
    ["30 4K Textures", 88, 412, [], ["textures/ruinedtowers/stone.dds", "textures/ruinedtowers/stone_n.dds"]],
  ] as [string, number, number, string[], string[]][];
  // As the core: the last choice is the default only when one of its packages is in this archive, else «00…».
  const names = demo.map(([name]) => name);
  const usePrevious = !!previous?.some((n) => names.includes(n));
  const packages = demo.map(([name, files, mb, plugins, preview]) => ({
    name, files, sizeBytes: Math.round(mb * 1024 ** 2), plugins, preview,
    checked: usePrevious ? previous!.includes(name) : name.startsWith("00"),
    previous: previous ? previous.includes(name) : false,
  }));
  return { packages, ignored: ["docs", "images"], unsure: ["Extras"],
    readme: "Ruined Towers 1.4\n\n00 Core — обязательно.\n10 Lanterns — фонари у башен.\n20 Patch - Lux — патч для Lux.\n30 4K Textures — текстуры 4K (тяжёлые)." };
}
/** As the core's analysis preview: the paths of the chosen packages, one per path ignoring case, sorted ignoring case, ≤ 300. */
function bainMerge(packages: { preview?: string[] }[]): string[] {
  const seen = new Map<string, string>();
  for (const p of packages) for (const path of p.preview ?? []) seen.set(path.toLowerCase(), path);
  return [...seen.values()].sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase())).slice(0, 300);
}
function optionImage(title: string, color: string) {
  const canvas = document.createElement("canvas");
  canvas.width = 720;
  canvas.height = 450;
  const ctx = canvas.getContext("2d")!;
  const gradient = ctx.createLinearGradient(0, 0, 720, 450);
  gradient.addColorStop(0, "#111725");
  gradient.addColorStop(1, color);
  ctx.fillStyle = gradient;
  ctx.fillRect(0, 0, 720, 450);
  ctx.fillStyle = "#e4e0ff";
  ctx.beginPath();
  ctx.arc(535, 115, 49, 0, Math.PI * 2);
  ctx.fill();
  for (let layer = 0; layer < 3; layer++) {
    ctx.fillStyle = ["#555570", "#30394f", "#172536"][layer];
    ctx.beginPath();
    ctx.moveTo(0, 450);
    for (let x = 0; x <= 780; x += 60)
      ctx.lineTo(x, 240 + layer * 45 - Math.sin(x / 110 + layer) * 65 - (x % 120 ? 35 : 0));
    ctx.lineTo(720, 450);
    ctx.fill();
  }
  ctx.fillStyle = "#f3edff";
  ctx.font = "28px sans-serif";
  ctx.fillText(title, 35, 393);
  ctx.fillStyle = "#c5bedb";
  ctx.font = "14px sans-serif";
  ctx.fillText("SAKURA COMBAT  /  SKYRIM SPECIAL EDITION", 36, 420);
  return canvas.toDataURL("image/png");
}
interface MockFomod {
  session: string;
  cursor: number;
  done: boolean;
  steps: FomodStep[];
  selections: Record<string, Record<string, string[]>>;
}
const sessions = new Map<string, MockFomod>();
/** Set by `cancelInstall`; the running mock install / FOMOD preparation stops at its next step. */
let installCancel = false;
function makeWizard(path = ''): MockFomod {
  const session = `fomod-${crypto.randomUUID()}`;
  if (/Inari.*FOMOD/i.test(path)) {
    const module = { name: 'Inari Tails RaceMenu', author: null, version: '1.0', website: null, image: null };
    return { session, cursor: 0, done: false, selections: {}, steps: [{ session, module, index: 0, name: 'Хвост для RaceMenu', canBack: false, isLast: true, groups: [{ id: 'tail', name: 'Текстуры хвоста', type: 'selectExactlyOne', options: ['2K', '4K'].map((name, i) => ({ id: name, name, description: `Текстуры Inari ${name}. Хвост выбирается в RaceMenu.`, type: i === 0 ? 'recommended' : 'optional', selected: i === 0, disabled: false, image: null })) }] }] };
  }
  const module = {
    name: "Sakura Combat",
    author: "Sakura Collective",
    version: "3.2.0",
    website: "https://www.nexusmods.com/skyrimspecialedition",
    image: optionImage("Sakura Combat", "#5e477a"),
  };
  const option = (
    id: string,
    name: string,
    description: string,
    type: FomodOption["type"] = "optional",
    selected = false,
    hints?: FomodOption["hints"],
    pick?: string,
  ): FomodOption => ({
    id,
    name,
    description,
    type,
    selected,
    disabled: type === "required" || type === "notUsable",
    image: optionImage(name, type === "recommended" ? "#394d7b" : "#73556e"),
    ...(hints ? { hints } : {}),
    ...(pick ? { pick } : {}),
  });
  const group = (
    id: string,
    name: string,
    type: FomodGroup["type"],
    options: FomodOption[],
  ): FomodGroup => ({ id, name, type, options });
  const groups = [
    [
      group("edition", "Набор анимаций", "selectExactlyOne", [
        option(
          "classic",
          "Классический",
          "Плавные боевые анимации с привычным темпом игры.",
          "recommended",
          true,
        ),
        option(
          "advanced",
          "Расширенный",
          "Новые стойки и направленные атаки. Открывает дополнительный шаг совместимости.",
        ),
      ]),
    ],
    [
      group("palette", "Атмосфера", "selectAtMostOne", [
        option(
          "moon",
          "Лунный свет",
          "Прохладные оттенки и мягкое свечение стали.",
          "recommended",
          true,
        ),
        option("dawn", "Рассвет", "Тёплый свет на оружии и лёгкий розовый след.", "optional", false,
          [{ severity: "tip", text: "для ваших: ENB Light, Particle Patch", detail: "У вас стоят ENB Light и Particle Patch — этот вариант для них." }],
          "патч для ваших модов: ENB Light и Particle Patch"),
      ]),
      group("extras", "Дополнения", "selectAny", [
        option("trails", "Следы клинков", "Тонкие полупрозрачные следы при силовых атаках.", "optional", false, [
          { severity: "critical", text: "нет мастера: BladeTrails.esm", detail: "Этот вариант ставит плагин, которому нужен BladeTrails.esm, а его в сборке нет — игра не запустится. Выберите вариант, только если сначала поставите Blade Trails." },
        ]),
        option(
          "vr",
          "Поддержка VR",
          "Требуется Skyrim VR. Текущая сборка использует Skyrim AE.",
          "notUsable",
        ),
        option(
          "camera",
          "Патч камеры",
          "Может пригодиться при использовании альтернативной камеры.",
          "couldBeUsable",
          false,
          [{ severity: "tip", text: "для ваших: SmoothCam", detail: "У вас стоит SmoothCam — этот патч для него. Отметьте его." }],
          "патч для вашего мода: SmoothCam",
        ),
      ]),
    ],
    [
      group("compat", "Совместимость расширенного набора", "selectAtLeastOne", [
        option(
          "mco",
          "MCO / ADXP",
          "Направленные атаки для современного боевого набора.",
          "recommended",
        ),
        option("vanilla", "Vanilla combat", "Адаптация стоек для стандартного боя."),
      ]),
    ],
    [
      group("base", "Основные компоненты", "selectAll", [
        option(
          "core",
          "Ядро Sakura Combat",
          "Основные поведения, события и настройки.",
          "required",
          true,
        ),
        option(
          "oar-config",
          "Конфигурация OAR",
          "Правила выбора боевых анимаций.",
          "required",
          true,
        ),
      ]),
      group("patches", "Дополнительные патчи", "selectAny", [
        option("precision", "Precision", "Точные коллизии оружия. Нужен включённый Precision.", "optional", false,
          [{ severity: "tip", text: "для ваших: Precision", detail: "У вас стоит Precision — этот патч для него. Отметьте его." }],
          "патч для ваших модов: Precision и Valhalla Combat"),
        option("sound", "Звуки ударов", "Новые звуки соприкосновения клинков."),
      ]),
    ],
  ];
  return {
    session,
    cursor: 0,
    done: false,
    selections: {},
    steps: groups.map((groups, i) => ({
      session,
      module,
      index: i,
      name: ["Ваш стиль боя", "Визуальные эффекты", "Совместимость", "Компоненты и патчи"][i],
      groups,
      canBack: i > 0,
      isLast: i === 3,
      // «Умные патчи» stage C, as the core: a radio group with exactly one pick → that pick; any groups → defaults + picks.
      recommended: groups.filter((g) => g.options.some((o) => o.pick)).flatMap((g) => {
        const picks = g.options.filter((o) => o.pick).map((o) => o.id);
        const radio = g.type === "selectExactlyOne" || g.type === "selectAtMostOne";
        if (radio) return picks.length === 1 ? [{ groupId: g.id, optionIds: picks }] : [];
        return [{ groupId: g.id, optionIds: [...new Set([...g.options.filter((o) => o.selected || o.type === "required").map((o) => o.id), ...picks])] }];
      }),
    })),
  };
}
function visibleSteps(s: MockFomod) {
  return s.steps.filter((_, i) => i !== 2 || s.selections["0"]?.edition?.includes("advanced"));
}
function currentStep(s: MockFomod): FomodStep {
  const step = clone(visibleSteps(s)[s.cursor]);
  step.index = s.cursor;
  step.canBack = s.cursor > 0;
  // «Безопасное обновление» part 3 demo: «last time» the last option of the step's first group was ticked.
  const first = step.groups[0];
  if (wizardPrevious.get(s.session) && first?.options.length) step.previous = [{ groupId: first.id, optionIds: [first.options[first.options.length - 1].id] }];
  const sourceIndex = s.steps.findIndex((candidate) => candidate.name === step.name);
  const saved = s.selections[String(sourceIndex)];
  if (saved)
    step.groups.forEach((group) =>
      group.options.forEach((option) => {
        option.selected = saved[group.id]?.includes(option.id) || false;
      }),
    );
  return step;
}
/* ── MO2 parity part 2 demo state: profiles, Overwrite, categories, hidden files ── */
const serviceProfiles = ["DXMod — Примерочная", "DXMod — Охотник"];
let profileNames = ["V5.4 NO-LORE", "V5.4 LORE", "V5.4 CLASSIC"];
let mo2Selected = "V5.4 NO-LORE";
const profileOptions = new Map<string, { localSaves: boolean; localSettings: boolean }>([["V5.4 LORE", { localSaves: true, localSettings: false }]]);
let overwriteEntries: OverwriteEntry[] = [
  ["SKSE\\Plugins\\ConsoleUtilSSE.log", 4096, "log", null], ["SKSE\\Plugins\\StorageUtilData\\MCM.json", 1832, "settings", null],
  ["MCM\\Settings\\SkyUI_SE.ini", 912, "settings", "SkyUI 6.11"], ["meshes\\actors\\character\\behaviors\\0_master.hkx", 248576, "generated", null],
  ["Nemesis_Engine\\cache\\animationdata.txt", 1234567, "cache", null], ["textures\\actors\\character\\female\\femalebody_1.dds", 22369749, "generated", null],
  ["CalienteTools\\BodySlide\\SliderPresets\\Мой пресет.xml", 15360, "settings", null], ["SKSE\\Plugins\\Prisma UI\\config.json", 640, "settings", "Prisma UI"],
  ["Scripts\\Source\\TestScript.psc", 2048, "other", null], ["interface\\translations\\SkyUI_SE_russian.txt", 50432, "other", "SkyUI 6.11"],
].map(([path, bytes, kind, owner], i) => ({ path: path as string, bytes: bytes as number, kind: kind as OverwriteEntry['kind'], owner: owner as string | null, modified: new Date(Date.UTC(2026, 10, 30, 20, 59 - i)).toISOString() }));
const categoryList: CategoryInfo[] = [
  [1, 'Animations', 0], [2, 'Armour', 0], [3, 'Sound & Music', 0], [5, 'Clothing', 0], [9, 'Gameplay', 0], [12, 'Immersion', 9], [16, 'Models & Textures', 0],
  [19, 'Patches', 0], [24, 'Quests', 0], [28, 'UI', 0], [29, 'Utilities', 0], [32, 'Visuals', 0], [41, 'Animation - Combat', 1], [42, 'Body, Face, & Hair', 0],
].map(([id, name, parentId]) => ({ id: id as number, name: name as string, parentId: parentId as number, nexusIds: [] }));
const hiddenFiles = new Map<number, Set<string>>();
function profileInfo(name: string): ProfileInfo {
  const options = profileOptions.get(name) ?? { localSaves: false, localSettings: false };
  const own = name === profile ? mods : (profiles.get(`${instancePath}:${name}`)?.mods ?? initialMods);
  return { name, active: name === profile, mo2Selected: name === mo2Selected, test: serviceProfiles.includes(name), ...options, automaticArchiveInvalidation: false,
    enabledMods: own.filter(m => !m.isSeparator && m.enabled).length, activePlugins: plugins.filter(p => p.enabled).length,
    saves: options.localSaves ? 3 : null, modified: new Date(Date.UTC(2026, 10, 30, 18, profileNames.indexOf(name) * 7)).toISOString() };
}
function checkProfileName(raw: string, self: string | null): string {
  const name = raw.trim().replace(/\s+/g, ' ');
  if (!name) throw new Error('Введите имя профиля');
  if ([...name].length > 80) throw new Error('Имя профиля длиннее 80 символов');
  if (/[<>:"/\\|?*\u0000-\u001f]/.test(name)) throw new Error('В имени нельзя использовать символы < > : " / \\ | ? *');
  if (/[. ]$/.test(name)) throw new Error('Имя не может заканчиваться точкой или пробелом');
  if (/^(con|prn|aux|nul|com\d|lpt\d)$/i.test(name)) throw new Error('Это имя занято Windows — выберите другое');
  if (serviceProfiles.some(s => s.toLowerCase() === name.toLowerCase())) throw new Error('Это имя служебного профиля DXMod');
  if (profileNames.some(p => p !== self && p.toLowerCase() === name.toLowerCase())) throw new Error(`Профиль «${name}» уже есть`);
  return name;
}
function guardProfile(name: string) {
  if (serviceProfiles.includes(name)) throw new Error('Это служебный профиль DXMod — его меняет только сама примерочная или «Охотник»');
  if (!profileNames.includes(name)) throw new Error(`Профиля «${name}» нет`);
}
/** Part 3 demo: Nexus answers for «Одобрить» (mod id → the Russian reason the core gives), and the lists «Сверить с Nexus» reads. */
const nexusRefusals = new Map<number, string>([[70134, 'Nexus: вы ещё не скачивали этот мод с этого аккаунта']]);
const nexusEndorsedIds = new Set<number>([189430]);
const nexusTrackedIds = new Set<number>([189430]);
const modPluginFiles = new Map<number, ModPluginFile[]>();
const foreignRow = (row: ModRow) => /^(DLC|Creation Club|Unmanaged): /.test(row.name);
const markLabels: Record<NexusMarkAction, string> = { endorse: 'Одобрено на Nexus', unendorse: 'Одобрение убрано', never: 'Отмечено «не буду одобрять»', track: 'Отслеживается на Nexus', untrack: 'Больше не отслеживается' };
/** MO2 «Hide in user interface»: listExecutables (and the core's add / update / remove answers) leave hidden entries out. */
function visibleExecutables() {
  return clone(executables.filter(x => !executableEdits.get(x.title)?.hide));
}
function overwriteInfo(): OverwriteInfo {
  const folders = new Map<string, { files: number; bytes: number }>();
  for (const e of overwriteEntries) { const top = e.path.split('\\')[0]; const f = folders.get(top) ?? { files: 0, bytes: 0 }; f.files++; f.bytes += e.bytes; folders.set(top, f); }
  const tool = (folder: string) => /Nemesis/i.test(folder) ? 'Nemesis' : /CalienteTools/i.test(folder) ? 'BodySlide' : /meshes/i.test(folder) ? 'Pandora' : null;
  return { files: overwriteEntries.length, bytes: overwriteEntries.reduce((n, e) => n + e.bytes, 0),
    folders: [...folders].map(([folder, f]) => ({ folder, ...f, tool: tool(folder) })).sort((a, b) => b.bytes - a.bytes),
    entries: clone(overwriteEntries), truncated: false };
}
function takeOverwrite(paths: string[] | null) {
  const wanted = paths ? new Set(paths) : null;
  const taken = overwriteEntries.filter(e => !wanted || wanted.has(e.path));
  overwriteEntries = overwriteEntries.filter(e => !taken.includes(e));
  return taken;
}
/** part 3 demo: the session → the mod whose «last time» choices it offers. */
const wizardPrevious = new Map<string, string>();
/** part 3 demo: the open update batch (a replace opens / joins it). */
let updateBatch: UpdateBatch | null = null;
function requireSession(id: string) {
  const session = sessions.get(id);
  if (!session) throw new Error("Сессия установки завершена. Откройте архив снова.");
  return session;
}
function wizardSummary(s: MockFomod): FomodSummary {
  const inari = s.steps[0].module.name === 'Inari Tails RaceMenu';
  const analysis = archiveAnalysis("Sakura-Combat-FOMOD.7z");
  return {
    session: s.session,
    files: 276,
    plugins: [inari ? 'InariTail_RM_2-3.esp' : 'SakuraCombat.esp'],
    preview: inari ? ['meshes/actors/character/character assets/InariTail.nif', 'textures/Inari/Tail.dds', 'InariTail_RM_2-3.esp'] : [
      ...analysis.preview.map((path) =>
        path.replace(/MoonlitMovement/g, "SakuraCombat").replace(/Moonlit/g, "Sakura"),
      ),
      "SKSE/Plugins/SakuraCombat.ini",
      "sound/fx/sakura/blade01.wav",
    ],
    requirements: inari ? [] : clone(animationRequirements),
    section: analysis.section,
    choices: visibleSteps(s).flatMap((step) => {
      const source = String(s.steps.indexOf(step));
      return step.groups.map((group) => ({
        step: step.name,
        group: group.name,
        options: group.options
          .filter((option) => s.selections[source]?.[group.id]?.includes(option.id))
          .map((option) => option.name),
      }));
    }),
  };
}

// Starter fixture follows the catalog IDs; file metadata and sizes are demonstration data.
const starterItems: StarterPlanItem[] = [
  {"id": "skse64", "name": "Skyrim Script Extender (SKSE64)", "tier": "required", "state": "installed", "installedAs": "SKSE64 2.2.8", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 30379, "fileId": 792256, "name": "skse64-2.2.8-AE.7z", "version": "2.2.8", "sizeBytes": 3984589}, "fomod": false, "rootFiles": true, "requires": [], "selected": false, "disabled": false},
  {"id": "address-library", "name": "Address Library for SKSE Plugins", "tier": "required", "state": "installed", "installedAs": "Address Library for SKSE Plugins", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 32444, "fileId": 795954, "name": "address-library-13-AE.7z", "version": "13", "sizeBytes": 19293798}, "fomod": false, "rootFiles": false, "requires": ["skse64"], "selected": false, "disabled": false},
  {"id": "bees", "name": "Backported Extended ESL Support (BEES)", "tier": "required", "state": "unavailable", "installedAs": null, "reason": "на 1.6.1170 не нужен", "file": null, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "engine-fixes", "name": "SSE Engine Fixes (skse64 plugin)", "tier": "recommended", "state": "installed", "installedAs": "SSE Engine Fixes (skse64 plugin)", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 17230, "fileId": 725753, "name": "engine-fixes-7.0.20-AE.7z", "version": "7.0.20", "sizeBytes": 1992294}, "fomod": false, "rootFiles": true, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "crash-logger", "name": "Crash Logger SSE AE VR - PDB support", "tier": "recommended", "state": "install", "installedAs": null, "reason": "Подходящий файл выбран для Skyrim AE 1.6.1170.", "file": {"modId": 59818, "fileId": 825684, "name": "crash-logger-1.27.0-AE.7z", "version": "1.27.0", "sizeBytes": 4404019}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": true, "disabled": false},
  {"id": "papyrus-tweaks-ng", "name": "Papyrus Tweaks NG", "tier": "optional", "state": "installed", "installedAs": "Papyrus Tweaks NG", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 77779, "fileId": 678973, "name": "papyrus-tweaks-ng-4.1.1-AE.7z", "version": "4.1.1", "sizeBytes": 146801}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "bug-fixes-sse", "name": "Bug Fixes SSE", "tier": "optional", "state": "installed", "installedAs": "Bug Fixes SSE", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 33261, "fileId": 368384, "name": "bug-fixes-sse-10-AE.7z", "version": "10", "sizeBytes": 94372}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "scrambled-bugs", "name": "Scrambled Bugs", "tier": "optional", "state": "installed", "installedAs": "Scrambled Bugs", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 43532, "fileId": 368378, "name": "scrambled-bugs-21-AE.7z", "version": "21", "sizeBytes": 188744}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "display-tweaks", "name": "SSE Display Tweaks", "tier": "recommended", "state": "install", "installedAs": null, "reason": "Подходящий файл выбран для Skyrim AE 1.6.1170.", "file": {"modId": 34705, "fileId": 797175, "name": "display-tweaks-0.5.25-AE.7z", "version": "0.5.25", "sizeBytes": 230687}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": true, "disabled": false},
  {"id": "po3-tweaks", "name": "powerofthree's Tweaks", "tier": "required", "state": "update", "installedAs": "powerofthree's Tweaks", "reason": "установлена версия 1.17.0, в наборе 1.17.1: обновится «powerofthree's Tweaks»", "file": {"modId": 51073, "fileId": 794717, "name": "po3-tweaks-1.17.1-AE.7z", "version": "1.17.1", "sizeBytes": 545260}, "fomod": true, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "po3-papyrus-extender", "name": "powerofthree's Papyrus Extender", "tier": "recommended", "state": "installed", "installedAs": "powerofthree's Papyrus Extender", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 22854, "fileId": 800720, "name": "po3-papyrus-extender-6.5.2-AE.7z", "version": "6.5.2", "sizeBytes": 1153434}, "fomod": true, "rootFiles": false, "requires": ["skse64", "address-library", "po3-tweaks"], "selected": false, "disabled": false},
  {"id": "papyrusutil", "name": "PapyrusUtil SE - Modders Scripting Utility Functions", "tier": "recommended", "state": "update", "installedAs": "PapyrusUtil SE - Modders Scripting Utility Functions", "reason": "установлена версия 4.5, в наборе 4.6: обновится «PapyrusUtil SE - Modders Scripting Utility Functions»", "file": {"modId": 13048, "fileId": 462773, "name": "papyrusutil-4.6-AE.7z", "version": "4.6", "sizeBytes": 692060}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "jcontainers", "name": "JContainers SE", "tier": "optional", "state": "installed", "installedAs": "JContainers SE", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 16495, "fileId": 813180, "name": "jcontainers-4.3.3-AE.7z", "version": "4.3.3", "sizeBytes": 524288}, "fomod": false, "rootFiles": false, "requires": ["skse64"], "selected": false, "disabled": false},
  {"id": "consoleutil-ng", "name": "ConsoleUtilSSE NG", "tier": "optional", "state": "installed", "installedAs": "ConsoleUtilSSE NG", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 76649, "fileId": 456904, "name": "consoleutil-ng-1.5.1-AE.7z", "version": "1.5.1", "sizeBytes": 125829}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "spid", "name": "Spell Perk Item Distributor (SPID)", "tier": "required", "state": "install", "installedAs": null, "reason": "Подходящий файл выбран для Skyrim AE 1.6.1170.", "file": {"modId": 36869, "fileId": 795621, "name": "spid-7.3.3-AE.7z", "version": "7.3.3", "sizeBytes": 660603}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library", "po3-tweaks"], "selected": true, "disabled": false},
  {"id": "kid", "name": "Keyword Item Distributor (KID)", "tier": "recommended", "state": "installed", "installedAs": "Keyword Item Distributor (KID)", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 55728, "fileId": 794743, "name": "kid-4.1.0-AE.7z", "version": "4.1.0", "sizeBytes": 304087}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library", "po3-tweaks"], "selected": false, "disabled": false},
  {"id": "bos", "name": "Base Object Swapper", "tier": "recommended", "state": "installed", "installedAs": "Base Object Swapper", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 60805, "fileId": 794962, "name": "bos-3.5.0-AE.7z", "version": "3.5.0", "sizeBytes": 387973}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library", "po3-tweaks"], "selected": false, "disabled": false},
  {"id": "ussep", "name": "Unofficial Skyrim Special Edition Patch - USSEP", "tier": "required", "state": "installed", "installedAs": "Unofficial Skyrim Special Edition Patch RU", "reason": "Архивная 4.3.8a для 1.6.1170. Новая ветка USSEP требует более свежей игры.", "file": {"modId": 266, "fileId": 733846, "name": "ussep-4.3.8a.7z", "version": "4.3.8a", "sizeBytes": 264241152}, "fomod": false, "rootFiles": false, "requires": [], "selected": false, "disabled": false},
  {"id": "usccc-patch", "name": "Unofficial Skyrim Creation Club Content Patches", "tier": "optional", "state": "install", "installedAs": null, "reason": "Подходящий файл выбран для Skyrim AE 1.6.1170.", "file": {"modId": 18975, "fileId": 784827, "name": "usccc-patch-8.5-AE.7z", "version": "8.5", "sizeBytes": 97517568}, "fomod": true, "rootFiles": false, "requires": ["ussep"], "selected": true, "disabled": false},
  {"id": "skyui", "name": "SkyUI", "tier": "required", "state": "installed", "installedAs": "SkyUI", "reason": "установлен, но выключен: «SkyUI», версия 5.2 — включите его в списке модов", "file": {"modId": 12604, "fileId": 749043, "name": "skyui-6.11.7z", "version": "6.11", "sizeBytes": 2936013}, "fomod": false, "rootFiles": false, "requires": ["skse64"], "selected": false, "disabled": true},
  {"id": "mcm-helper", "name": "MCM Helper", "tier": "recommended", "state": "install", "installedAs": null, "reason": "Подходящий файл выбран для Skyrim AE 1.6.1170.", "file": {"modId": 53000, "fileId": 746161, "name": "mcm-helper-1.6.2-AE.7z", "version": "1.6.2", "sizeBytes": 492831}, "fomod": true, "rootFiles": false, "requires": ["skse64", "address-library", "skyui"], "selected": false, "disabled": false},
  {"id": "uiextensions", "name": "UIExtensions", "tier": "optional", "state": "installed", "installedAs": "UIExtensions", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 17561, "fileId": 55628, "name": "uiextensions-1.2.0-AE.7z", "version": "1.2.0", "sizeBytes": 83886}, "fomod": false, "rootFiles": false, "requires": ["skse64"], "selected": false, "disabled": false},
  {"id": "i4", "name": "Inventory Interface Information Injector (I4)", "tier": "optional", "state": "installed", "installedAs": "Inventory Interface Information Injector (I4)", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 85702, "fileId": 796498, "name": "i4-1.1.1-AE.7z", "version": "1.1.1", "sizeBytes": 199229}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library", "skyui"], "selected": false, "disabled": false},
  {"id": "racemenu", "name": "RaceMenu", "tier": "recommended", "state": "installed", "installedAs": "RaceMenu", "reason": "Найден в активной сборке; повторная установка не нужна.", "file": {"modId": 19080, "fileId": 743640, "name": "racemenu-0.4.20.0-AE.7z", "version": "0.4.20.0", "sizeBytes": 8808038}, "fomod": false, "rootFiles": false, "requires": ["skse64"], "selected": false, "disabled": false},
  {"id": "xpmsse", "name": "XP32 Maximum Skeleton Special Extended - XPMSSE", "tier": "recommended", "state": "unverified", "installedAs": null, "reason": "Версия файла и совместимость XPMSSE не подтверждены. Проверьте перед установкой.", "file": null, "fomod": true, "rootFiles": false, "requires": [], "selected": false, "disabled": false},
  {"id": "animation-queue-fix", "name": "Animation Queue Fix", "tier": "recommended", "state": "install", "installedAs": null, "reason": "Подходящий файл выбран для Skyrim AE 1.6.1170.", "file": {"modId": 82395, "fileId": 798212, "name": "animation-queue-fix-1.0.2-AE.7z", "version": "1.0.2", "sizeBytes": 83886}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "paired-animation-improvements", "name": "Paired Animation Improvements", "tier": "recommended", "state": "install", "installedAs": null, "reason": "Подходящий файл выбран для Skyrim AE 1.6.1170.", "file": {"modId": 99621, "fileId": 798216, "name": "paired-animation-improvements-1.0.3-AE.7z", "version": "1.0.3", "sizeBytes": 125829}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library"], "selected": false, "disabled": false},
  {"id": "oar", "name": "Open Animation Replacer", "tier": "recommended", "state": "install", "installedAs": null, "reason": "Подходящий файл выбран для Skyrim AE 1.6.1170.", "file": {"modId": 92109, "fileId": 798222, "name": "oar-3.2.1-AE.7z", "version": "3.2.1", "sizeBytes": 3879731}, "fomod": false, "rootFiles": false, "requires": ["skse64", "address-library", "animation-queue-fix", "paired-animation-improvements"], "selected": false, "disabled": false},
  {"id": "dyn-fnis-aa", "name": "Dyn FNIS AA functions", "tier": "optional", "state": "install", "installedAs": null, "reason": "Подходящий файл выбран для Skyrim AE 1.6.1170.", "file": {"modId": 175362, "fileId": 811875, "name": "dyn-fnis-aa-3.1.1-AE.7z", "version": "3.1.1", "sizeBytes": 419430}, "fomod": false, "rootFiles": false, "requires": ["skse64", "pandora", "oar"], "selected": false, "disabled": false},
  {"id": "pandora", "name": "Pandora Behaviour Engine Plus", "tier": "recommended", "state": "update", "installedAs": "Pandora Behaviour Engine", "reason": "установлена версия 4.4.0-beta, в наборе 5.0.0-beta: обновится «Pandora Behaviour Engine»; после установки запустите «Pandora Behaviour Engine+.exe» через DXMod («Инструменты»), чтобы создать вывод в отдельный мод «Pandora Output» (последним в списке); когда вывод устареет после смены анимаций, DXMod напомнит и пересоберёт его по кнопке — или сам, если в Настройках включено «Пересобирать Pandora автоматически»", "file": {"modId": 133232, "fileId": 813165, "name": "pandora-5.0.0-beta-AE.7z", "version": "5.0.0-beta", "sizeBytes": 63963136}, "fomod": false, "rootFiles": false, "requires": [], "selected": false, "disabled": false}
];

let starterProgress: StarterProgress = { running: false, cancelled: false, items: [], done: 0, total: 0, error: null };
const starterListeners = new Set<(progress: StarterProgress) => void>();
let starterGeneration = 0;
let starterFrozen = false;
let starterLinkReceived = false;
let starterUnknown = false;
const starterInitial = clone(starterItems);
const terminalStarter = (state: StarterProgress['items'][number]['state']) => ['done', 'skipped', 'failed'].includes(state);
function emitStarter() {
  starterProgress.done = starterProgress.items.filter(item => terminalStarter(item.state)).length;
  starterListeners.forEach(cb => cb(clone(starterProgress)));
  tasks = tasks.filter(task => task.id !== 'starter-pack');
  if (starterProgress.total) {
    const failed = starterProgress.items.filter(item => item.state === 'failed');
    const detail = starterProgress.error || failed.map(item => `${item.name}: ${item.message}`).join('; ') || `${starterProgress.done} / ${starterProgress.total}`;
    const outcome = starterProgress.running ? null : starterProgress.cancelled ? 'cancelled' : starterProgress.error || failed.length ? 'failed' : 'done';
    tasks.push({ id: 'starter-pack', title: outcome === null ? 'Основа Skyrim' : outcome === 'cancelled' ? 'Основа Skyrim · остановлено' : outcome === 'failed' ? 'Основа Skyrim · ошибка' : 'Основа Skyrim · готово', progress: starterProgress.running ? starterProgress.done / starterProgress.total : 1, detail, outcome });
  }
  publishTasks();
}
function starterArchive(item: StarterPlanItem, installed: boolean) {
  if (!item.file) return;
  const path = `${instancePath}\\downloads\\${item.file.name}`;
  const previous = downloads.find(row => row.path === path);
  if (previous) { previous.installed = installed; previous.installedAs = installed ? item.name : null; return; }
  downloads.unshift({ file: item.file.name, path, sizeBytes: item.file.sizeBytes ?? 0, modified: new Date().toISOString(), name: item.name, modName: item.name, version: item.file.version, nexusModId: item.file.modId, nexusFileId: item.file.fileId, installed, installedAs: installed ? item.name : null });
}
/** The Nexus file page the core opens for a free account (archived files: the archive section). */
const starterArchived = new Set(['ussep']);
function starterFilePage(item: StarterPlanItem) {
  if (!item.file) return null;
  return `https://www.nexusmods.com/skyrimspecialedition/mods/${item.file.modId}?tab=files&file_id=${item.file.fileId}${starterArchived.has(item.id) ? '&category=archived' : ''}`;
}
function starterInstalled(item: StarterPlanItem) {
  item.state = 'installed'; item.selected = false; item.installedAs = item.name;
  item.reason = 'Установлено стартовым пакетом в активную сборку.';
  starterArchive(item, true);
  const previous = mods.find(mod => mod.nexusId === item.file?.modId || mod.name === item.name);
  if (previous) { previous.version = item.file?.version ?? null; previous.newestVersion = null; }
  else mods.push({ ...mods.find(mod => !mod.isSeparator)!, id: Math.max(0, ...mods.map(mod => mod.id)) + 1, priority: mods.length, name: item.name, displayName: item.name, enabled: true, locked: false, isSeparator: false, sectionId: null, category: 'Основа', version: item.file?.version ?? null, newestVersion: null, nexusId: item.file?.modId ?? null, hasRoot: item.rootFiles, overwrites: 0, overwritten: 0, notes: null });
  announceMods();
}
/** Browser-only controls; no registry, credentials, filesystem or real network writes. */
export const starterMockControls = {
  freeze(value: boolean) { starterFrozen = value; },
  receiveLink() { starterLinkReceived = true; },
  dependencyRisks() {
    if (starterProgress.running) return;
    starterItems.find(item => item.id === 'mcm-helper')!.selected = true;
    const animation = starterItems.find(item => item.id === 'dyn-fnis-aa')!;
    animation.requires = [...new Set([...animation.requires, 'xpmsse'])];
    animation.selected = true;
  },
  reset(complete = false, unknown = false) {
    if (starterProgress.running) return;
    starterGeneration++; starterFrozen = false; starterUnknown = unknown;
    starterItems.splice(0, starterItems.length, ...clone(starterInitial));
    if (complete) starterItems.filter(item => item.tier === 'required' && item.state !== 'unavailable').forEach(item => {
      if (item.state !== 'update') { item.state = 'installed'; item.installedAs = item.installedAs ?? item.name; item.reason = `уже есть: «${item.installedAs}»`; }
      item.disabled = false; item.selected = false;
    });
    starterProgress = { running: false, cancelled: false, items: [], done: 0, total: 0, error: null };
    emitStarter();
  },
};
async function simulateStarter(generation: number, premium: boolean) {
  const alive = () => generation === starterGeneration && starterProgress.running;
  const pause = async (ms: number) => {
    await delay(ms);
    while (alive() && starterFrozen) await delay(100);
    return alive();
  };
  try {
    for (const step of starterProgress.items) {
      if (!alive()) return;
      const item = starterItems.find(row => row.id === step.id)!;
      if (item.state === 'installed' || item.state === 'unavailable' || !item.file) {
        step.state = 'skipped'; step.message = item.state === 'installed' ? 'Уже есть в сборке' : item.reason; emitStarter();
        if (!await pause(180)) return;
        continue;
      }
      const blocked = starterProgress.items.find(row => item.requires.includes(row.id) && (row.state === 'failed' || (row.state === 'skipped' && row.message?.startsWith('Пропущен: не установлен'))));
      if (blocked) { step.state = 'skipped'; step.message = `Пропущен: не установлен «${blocked.name}».`; emitStarter(); continue; }
      if (!premium) {
        starterLinkReceived = false; step.state = 'needs-link'; step.url = starterFilePage(item); step.message = 'Страница файла открыта в браузере: нажмите там «Mod Manager Download».'; emitStarter();
        while (!starterLinkReceived) if (!await pause(150)) return;
      }
      step.state = 'downloading'; step.progress = 0; step.message = null; emitStarter();
      for (let n = 1; n <= 8; n++) {
        if (!await pause(260)) return;
        step.progress = n / 8; emitStarter();
      }
      starterArchive(item, false);
      step.state = 'installing'; step.progress = null; step.message = item.fomod ? 'Подбираем опции FOMOD для 1.6.1170' : 'Распаковка и установка файлов'; emitStarter();
      if (!await pause(850)) return;
      if (item.id === 'usccc-patch') {
        step.state = 'failed'; step.message = 'FOMOD требует ручного выбора наборов Creation Club. Откройте архив в «Загрузках» и выберите установленные дополнения.';
      } else {
        starterInstalled(item); step.state = 'done'; step.progress = 1; step.message = null; step.modName = item.name;
      }
      emitStarter();
      if (!await pause(220)) return;
    }
    if (alive()) { starterProgress.running = false; emitStarter(); }
  } catch (error) {
    if (alive()) {
      starterProgress.running = false; starterProgress.cancelled = true;
      starterProgress.error = error instanceof Error ? error.message : 'Не удалось завершить демонстрацию';
      starterProgress.items.filter(item => !terminalStarter(item.state)).forEach(item => { item.state = 'skipped'; item.progress = null; item.message = 'Запуск остановлен после ошибки'; });
      emitStarter();
    }
  }
}
let mockOpened = false;
const timelineProfiles = new Map<string, ReturnType<typeof createTimelineMock>>();
function activateTimeline() {
  const key = `${instancePath}:${profile}`;
  const existing = timelineProfiles.get(key);
  if (existing) { timelineService = existing; return; }
  timelineService = undefined;
  let initialTimelineWrite = true;
  const created = createTimelineMock({
  read: () => ({
    mods: Object.fromEntries(mods.map(mod => [mod.name, { version: mod.version ?? '', enabled: mod.enabled, order: mod.priority, locked: mod.locked }])),
    plugins: Object.fromEntries(plugins.map((plugin, order) => [plugin.name, { enabled: plugin.enabled, order, locked: plugin.locked }])), ini: {},
  }),
  write: state => {
    // Part 3 stage 4: a build made by «Новая сборка» starts empty — no demo history is written into it.
    if (initialTimelineWrite && newBuilds.has(instancePath)) { initialTimelineWrite = false; return; }
    if (initialTimelineWrite) { mods = mods.filter(mod => state.mods[mod.name]); initialTimelineWrite = false; }
    const template = mods.find(mod => !mod.isSeparator)!;
    let id = Math.max(0, ...mods.map(mod => mod.id)) + 1;
    for (const [name, row] of Object.entries(state.mods)) {
      let mod = mods.find(mod => mod.name === name);
      if (!mod) { mod = { ...clone(template), id: id++, name, displayName: name, isSeparator: false, sectionId: null, category: 'Геймплей',
        newestVersion: null, nexusId: null, url: null, author: 'Community', overwrites: 0, overwritten: 0, fullyOverwritten: false, hasRoot: false, notes: null, comments: null, color: null, updateIgnored: false, backupOf: null }; mods.push(mod); }
      mod.version = row.version || null; mod.enabled = row.enabled; mod.priority = row.order; mod.locked = row.locked ?? false;
    }
    mods.forEach(mod => { if (!state.mods[mod.name]) mod.enabled = false; });
    mods.sort((a, b) => a.priority - b.priority); normalizeMods();
    const pluginTemplate = plugins.find(plugin => !plugin.isPrimary)!;
    plugins = Object.entries(state.plugins).sort(([, a], [, b]) => a.order - b.order).map(([name, row]) => {
      const existing = plugins.find(plugin => plugin.name === name);
      return { ...(existing ?? { ...clone(pluginTemplate), name, isPrimary: false, isMaster: false, isLight: false, masters: [], problems: [], providerModId: null, providerModName: null }), enabled: row.enabled, locked: row.locked ?? false };
    });
    indexPlugins(); announceMods();
  },
  blocked: () => game.state === 'running' || game.state === 'preparing' ? 'Игра запущена. Завершите сеанс перед откатом сборки.' : null,
  });
  timelineProfiles.set(key, created);
  timelineService = created;
}
const regeneration = createRegenMock({ key: () => `${instancePath}:${profile}`, profile: () => profile,
    blocked: () => game.state === 'running' || game.state === 'preparing',
    record: (badge, detail) => timelineService!.recordRebuild(badge, detail),
  });
setMockGeneratorIssues(() => regeneration.preflightIssues());
const virtualData = createVDataMock(() => mods, () => profile, () => `${instancePath}:${profile}`);
const dedup = createDedupMock({ mods: () => mods, key: () => instancePath,
  blocked: () => game.state === 'running' || game.state === 'preparing', changed: () => announceMods(),
  record: (title, detail) => timelineService?.recordDedup(title, detail) });
const ini = createIniMock({ key: () => `${instancePath}:${profile}`, path: () => instancePath, profile: () => profile,
    blocked: () => game.state === 'running' || game.state === 'preparing' ? 'Игра запущена — INI читаются при её запуске, и плагины переписывают свои файлы. Закройте игру.' : null,
    record: (title, detail, files) => timelineService!.recordIni(title, detail, files) });
const keymap = createKeymapMock({ key: () => `${instancePath}:${profile}`, profile: () => profile, ini });
const installHelper = createInstallHelperMock({ mods: () => mods, account: () => mock.getNexusAccount() });
export const mock: DxApi = {
  ...ini,
  ...keymap.api,
  ...installHelper.api,
  async saveIniEdits(...args) { const doc = await ini.saveIniEdits(...args); await keymap.changed(); return doc; },
  async undoIniEdit(...args) { const doc = await ini.undoIniEdit(...args); await keymap.changed(); return doc; },
  ...createArchivesMock({ mods: () => mods, profile: () => profile, key: () => `${instancePath}:${profile}`, vdata: virtualData.api,
    blocked: () => game.state === 'running' || game.state === 'preparing' ? 'Сначала закройте игру.' : null,
    created: (name, source, bytes) => {
      const original = mods.find(m => m.id === source.modId) ?? mods.find(m => !m.isSeparator)!;
      const id = Math.max(0, ...mods.map(m => m.id)) + 1, priority = original.priority;
      mods.forEach(m => { if (m.priority >= priority) m.priority++; });
      const unique = mods.some(m => m.name === name) ? `${name} 2` : name;
      mods.push({ ...clone(original), id, priority, name: unique, displayName: unique, enabled: false, isSeparator: false, sizeBytes: bytes, hasPlugins: 0, locked: false, fullyOverwritten: false, overwrites: 0, overwritten: 0 });
      announceMods(); return id;
    },
    task: task => { tasks = [task, ...tasks.filter(t => t.id !== task.id)]; publishTasks(); } }),
  ...createTryOnMock({ mods: () => mods, profile: () => profile, key: () => instancePath, changed: () => announceMods(),
    fomod: (id, consume) => { const s = requireSession(id); if (!s.done) throw new Error('Сначала завершите мастер FOMOD.'); if (consume) sessions.delete(id); },
    blocked: async () => game.state === 'running' || game.state === 'preparing' ? 'Сначала закройте игру.' : (await mock.getHunt()).active ? 'Идёт охота на виновника вылета. Завершите её, затем начинайте примерку.' : null,
    record: (kept, title) => timelineService?.recordProfileChange(kept ? 'enable' : 'try-on', kept ? `Оставлен после примерки: «${title}»` : `Примерка: «${title}» выброшен`) }),
  ...dedup,
  async getDedupPlan(opts) { const plan = await dedup.getDedupPlan(opts); virtualData.addDedupGroups(plan.top); return plan; },
  async getDedupGroup(id) { const group = await dedup.getDedupGroup(id); virtualData.addDedupGroups([group]); return group; },
  ...virtualData.api,
  ...regeneration,
  ...createPulseMock({ path: () => instancePath, key: () => `${instancePath}:${profile}`, blocked: () => game.state === 'running' || game.state === 'preparing', saves: () => mock.listSaveInfos() }),
  ...createSavesMock({ path: () => instancePath, key: () => `${instancePath}:${profile}`, blocked: () => game.state === 'running' || game.state === 'preparing' }),
  ...createRuRadarMock(),
  ...createLootAdviceMock(),
  ...createPairPatchMock(),
  ...createWorldMapMock(),
  ...createRecipesMock(task => { tasks = [task, ...tasks.filter(t => t.id !== task.id)]; publishTasks(); }),
  ...createCollectionsMock(task => { tasks = [task, ...tasks.filter(t => t.id !== task.id)]; publishTasks(); }, () => instancePath),
  ...createCrashExplainMock({ signatureOf: async id => (await mock.listCrashReports()).find(r => r.id === id)?.signature ?? null }),
  ...createCrashMock({ key: () => `${instancePath}:${profile}`, blocked: () => game.state === 'running' || game.state === 'preparing', tryOn: () => mock.getTryOn(),
    candidates: async opts => {
      if (opts.candidates === 'all-enabled') return mods.filter(mod => mod.enabled && !mod.isSeparator).map(mod => mod.name);
      if (opts.candidates === 'suspects') {
        const groups = await mock.getCrashGroups();
        return groups.filter(group => !opts.signature || group.signature === opts.signature).flatMap(group => group.suspects.flatMap(suspect => suspect.mod ? [suspect.mod] : []));
      }
      const group = (await mock.getCrashGroups()).find(group => opts.signature ? group.signature === opts.signature : group.lastGoodEventId);
      const events = await mock.listTimeline({ limit: 200, before: null });
      const snapshot = events.find(event => event.id === group?.lastGoodEventId)?.snapshotId;
      if (!snapshot) return [];
      const diff = await mock.diffSnapshots(snapshot, 'current');
      return [...diff.modsAdded, ...diff.modsEnabled, ...diff.modsDisabled, ...diff.modsUpdated.map(row => row.mod)];
    } }),
  listTimeline: opts => timelineService!.listTimeline(opts),
  diffSnapshots: (from, to) => timelineService!.diffSnapshots(from, to),
  planRestore: id => timelineService!.planRestore(id),
  // part 3 demo: restoring the update batch's snapshot closes the batch.
  restoreSnapshot: async id => { const event = await timelineService!.restoreSnapshot(id); if (updateBatch?.snapshotId === id) updateBatch = null; return event; },
  pinSnapshot: (id, pinned, label) => timelineService!.pinSnapshot(id, pinned, label),
  markSnapshot: label => timelineService!.markSnapshot(label),
  onTimeline: cb => timelineService!.onTimeline(cb),
  ...createToolsMock(() => instancePath, name => {
    if (mods.some(row => !row.isSeparator && row.name === name)) return;
    const template = mods.find(row => !row.isSeparator)!;
    mods.push({ ...clone(template), id: Math.max(0, ...mods.map(row => row.id)) + 1, priority: mods.length,
      name, displayName: name, enabled: true, isSeparator: false, sectionId: null, category: 'Инструменты',
      version: null, newestVersion: null, nexusId: null, url: null, author: null, sizeBytes: 0, overwrites: 0,
      overwritten: 0, fullyOverwritten: false, hasPlugins: 0, hasRoot: false, locked: false, notes: null,
      comments: null, color: null, updateIgnored: false, backupOf: null });
    announceMods();
  }, task => { tasks = [...tasks.filter(previous => previous.id !== task.id), task]; publishTasks(); },
  () => game.state === 'running' || game.state === 'preparing'),
  ...createNexusMock(
    row => { if (!downloads.some(item => item.path === row.path)) downloads.unshift(row); },
    path => { const index = downloads.findIndex(row => row.path === path); if (index >= 0) downloads.splice(index, 1); },
    updates => { updates.forEach(update => { const mod = mods.find(row => !row.isSeparator && (row.name === update.modName || row.displayName === update.modName)) ?? mods.find(row => !row.isSeparator && row.displayName.toLowerCase().includes(update.modName.toLowerCase())); if (mod) { mod.newestVersion = update.latest; mod.nexusId = update.modId; } }); announceMods(); },
    () => `${instancePath}\\downloads`,
    task => { tasks = [...tasks.filter(previous => previous.id !== task.id), task]; publishTasks(); },
    path => downloads.find(row => row.path === path)?.installed,
  ),
  async listDownloads() {
    return clone(new URLSearchParams(location.search).has('tryon') ? tryOnArchiveRows(mods) : [...tryOnArchives, ...downloads]);
  },
  async pickArchive() {
    return new Promise((resolve) => {
      const input = document.createElement("input");
      input.type = "file";
      input.accept = ".7z,.zip,.rar";
      input.onchange = () => resolve(input.files?.[0]?.name || null);
      input.addEventListener("cancel", () => resolve(null), { once: true });
      input.click();
    });
  },
  async listProfiles() {
    await delay(80);
    return [...profileNames, ...serviceProfiles].map(profileInfo);
  },
  async createProfile(opts) {
    guardListEdit();
    const name = checkProfileName(opts.name, null);
    if (opts.from) guardProfile(opts.from);
    await delay(300);
    profileNames = [...profileNames, name];
    profileOptions.set(name, { localSaves: opts.localSaves, localSettings: opts.localSettings });
    const source = opts.from ? (opts.from === profile ? { mods: clone(mods), plugins: clone(plugins) } : profiles.get(`${instancePath}:${opts.from}`)) : null;
    profiles.set(`${instancePath}:${name}`, { mods: source ? clone(source.mods) : clone(initialMods).map(m => ({ ...m, enabled: false })), plugins: source ? clone(source.plugins) : clone(initialPlugins), mode: sortMode, completed: [], rules: clone(rules) });
    return profileInfo(name);
  },
  async renameProfile(name, newName) {
    guardListEdit();
    guardProfile(name);
    const clean = checkProfileName(newName, name);
    await delay(250);
    profileNames = profileNames.map(p => p === name ? clean : p);
    const options = profileOptions.get(name); if (options) { profileOptions.delete(name); profileOptions.set(clean, options); }
    const saved = profiles.get(`${instancePath}:${name}`); if (saved) { profiles.delete(`${instancePath}:${name}`); profiles.set(`${instancePath}:${clean}`, saved); }
    if (mo2Selected === name) mo2Selected = clean;
    if (profile === name) profile = clean;
    return profileInfo(clean);
  },
  async removeProfile(name) {
    guardListEdit();
    guardProfile(name);
    if (name === profile) throw new Error('Это активный профиль — сначала переключитесь на другой');
    if (name === mo2Selected) throw new Error('Этот профиль сейчас выбран в MO2 — сначала выберите в MO2 другой');
    if (profileNames.length <= 1) throw new Error('Это последний профиль сборки');
    await delay(300);
    profileNames = profileNames.filter(p => p !== name);
    profiles.delete(`${instancePath}:${name}`);
    return `${instancePath}\\dxmod\\replaced\\profiles\\${name}-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-')}`;
  },
  async setProfileOptions(name, opts) {
    guardListEdit();
    guardProfile(name);
    await delay(200);
    profileOptions.set(name, { ...opts });
    return profileInfo(name);
  },
  async getOverwrite() {
    await delay(150);
    return overwriteInfo();
  },
  async createModFromOverwrite(name, paths, at) {
    guardListEdit();
    const clean = checkListName(name, null, 'mod');
    if (!overwriteEntries.length) throw new Error('Overwrite пуст — переносить нечего');
    await delay(350);
    const taken = takeOverwrite(paths);
    const row = { ...blankRow(clean, false), sizeBytes: taken.reduce((n, e) => n + e.bytes, 0) };
    insertRow(row, at);
    const message = `Создан мод «${clean}» из Overwrite: ${taken.length} ${taken.length === 1 ? 'файл' : 'файлов'}`;
    timelineService?.recordProfileChange('edit', message);
    announceMods();
    return { moved: taken.length, skipped: [], movedTo: `${instancePath}\\mods\\${clean}`, modId: row.id, message, timelineEventId: null };
  },
  async moveOverwriteToMods(paths) {
    guardListEdit();
    await delay(300);
    const wanted = paths ? new Set(paths) : null;
    const owned = overwriteEntries.filter(e => (!wanted || wanted.has(e.path)) && e.owner);
    const skipped = overwriteEntries.filter(e => (!wanted || wanted.has(e.path)) && !e.owner).map(e => e.path);
    overwriteEntries = overwriteEntries.filter(e => !owned.includes(e));
    announceMods();
    return { moved: owned.length, skipped: skipped.slice(0, 20), movedTo: null, modId: null, timelineEventId: null,
      message: `Возвращено в моды: ${owned.length}. Остались в Overwrite (их нет ни в одном моде): ${skipped.length}` };
  },
  async clearOverwrite(paths) {
    guardListEdit();
    await delay(300);
    const taken = takeOverwrite(paths);
    const stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-');
    announceMods();
    return { moved: taken.length, skipped: [], movedTo: `${instancePath}\\dxmod\\replaced\\overwrite-${stamp}`, modId: null, timelineEventId: null,
      message: `Из Overwrite убрано файлов: ${taken.length} — они в dxmod\\replaced\\overwrite-${stamp}` };
  },
  async openOverwriteFolder() {
    await delay(50);
  },
  async listCategories() {
    await delay(60);
    return clone(categoryList);
  },
  async setModCategories(ids, categoryIds) {
    guardListEdit();
    await delay(150);
    const primary = categoryList.find(c => c.id === categoryIds[0]);
    mods.forEach(m => { if (ids.includes(m.id) && !m.isSeparator) { m.category = primary ? primary.name : 'Геймплей'; m.categoryIds = [...categoryIds]; } });
    announceMods();
  },
  async addExecutable(e) {
    guardListEdit();
    if (!e.title.trim()) throw new Error('Введите название программы');
    if (executables.some(x => x.title.toLowerCase() === e.title.trim().toLowerCase())) throw new Error(`Программа «${e.title.trim()}» уже есть`);
    if (!e.binary.trim()) throw new Error('Укажите файл программы');
    await delay(200);
    executables.push({ title: e.title.trim(), binary: e.binary, arguments: e.arguments, icon: 'tool', isPrimary: false, missing: false, iconUrl: null });
    executableEdits.set(e.title.trim(), clone(e));
    return visibleExecutables();
  },
  async updateExecutable(title, e) {
    guardListEdit();
    const row = executables.find(x => x.title === title);
    if (!row) throw new Error(`Программы «${title}» нет`);
    if (executables.some(x => x !== row && x.title.toLowerCase() === e.title.trim().toLowerCase())) throw new Error(`Программа «${e.title.trim()}» уже есть`);
    await delay(200);
    Object.assign(row, { title: e.title.trim(), binary: e.binary, arguments: e.arguments });
    executableEdits.delete(title); executableEdits.set(row.title, clone(e));
    return visibleExecutables();
  },
  async removeExecutable(title) {
    guardListEdit();
    const row = executables.find(x => x.title === title);
    if (!row) throw new Error(`Программы «${title}» нет`);
    if (row.isPrimary) throw new Error('Это главная кнопка «Играть» — её нельзя убрать');
    await delay(150);
    executables.splice(executables.indexOf(row), 1);
    executableEdits.delete(title);
    return visibleExecutables();
  },
  async getExecutable(title) {
    const row = executables.find(x => x.title === title);
    if (!row) throw new Error(`Программы «${title}» нет`);
    return clone(executableEdits.get(title) ?? { title: row.title, binary: row.binary, arguments: row.arguments, workingDirectory: '', outputMod: null, hide: false, toolbar: false });
  },
  async pickProgram() {
    await delay(100);
    return 'D:\\Tools\\Моя программа\\MyTool.exe';
  },
  async setFilesHidden(items, hidden) {
    guardListEdit();
    await delay(150);
    let changed = 0;
    for (const item of items) {
      const mod = mods.find(m => m.id === item.modId && !m.isSeparator);
      if (!mod) continue;
      const set = hiddenFiles.get(item.modId) ?? new Set<string>();
      const had = set.has(item.path);
      if (hidden && !had) { set.add(item.path); changed++; }
      if (!hidden && had) { set.delete(item.path); changed++; }
      hiddenFiles.set(item.modId, set);
    }
    announceMods();
    return { changed, skipped: [], message: hidden ? `Скрыто файлов: ${changed} — игра и конфликты их больше не видят` : `Возвращено файлов: ${changed}` };
  },
  async listHiddenFiles(modId) {
    await delay(50);
    return [...(hiddenFiles.get(modId) ?? [])];
  },
  async setNexusMark(ids, action) {
    guardListEdit();
    const rows = ids.map(id => mods.find(x => x.id === id));
    if (rows.some(r => !r)) throw new Error('Мод больше не существует: список модов устарел. Обновите список и повторите.');
    const result: NexusMarkResult = { changed: 0, unchanged: 0, failed: [], skipped: [], message: '' };
    // As MO2's endorse() / track(): a request only where the mark changes (no tracked key = not tracked).
    const needs = (row: ModRow) =>
      action === 'endorse' ? row.endorsed !== 'yes'
      : action === 'unendorse' ? row.endorsed === 'yes'
      : action === 'never' ? row.endorsed !== 'never'
      : action === 'track' ? row.tracked !== true
      : row.tracked === true;
    const seen = new Set<number>();
    const order: number[] = [];
    const needed = new Map<number, ModRow | null>();   // Nexus id → the first selected row that needs the request
    const neverRows: ModRow[] = [];
    for (const row of rows as ModRow[]) {
      if (seen.has(row.id)) continue;
      seen.add(row.id);
      if (row.isSeparator || row.backupOf || !row.nexusId || foreignRow(row)) { result.skipped.push(row.displayName); continue; }
      if (action === 'never') { if (needs(row)) neverRows.push(row); else result.unchanged++; continue; }
      if (!needed.has(row.nexusId)) { order.push(row.nexusId); needed.set(row.nexusId, null); }
      if (needs(row) && !needed.get(row.nexusId)) needed.set(row.nexusId, row);
    }
    const targets = order.map(id => needed.get(id)).filter((r): r is ModRow => !!r);
    result.unchanged += order.length - targets.length;
    if (targets.length && !(await mock.getNexusAccount()).connected) throw new Error('Аккаунт Nexus не подключён. Вставьте личный ключ API в «Настройки → Nexus Mods».');
    await delay(targets.length ? 300 : 80);
    let ok = 0;
    for (const row of neverRows) { row.endorsed = 'never'; result.changed++; ok++; }   // the selected rows only (MO2 «Won't endorse»)
    for (const row of targets) {
      const nexusId = row.nexusId!;
      const refusal = action === 'endorse' ? nexusRefusals.get(nexusId) : undefined;
      if (refusal) { result.failed.push({ modId: row.id, name: row.displayName, reason: refusal }); continue; }
      ok++;
      if (action === 'endorse') nexusEndorsedIds.add(nexusId);
      if (action === 'unendorse') nexusEndorsedIds.delete(nexusId);
      if (action === 'track') nexusTrackedIds.add(nexusId);
      if (action === 'untrack') nexusTrackedIds.delete(nexusId);
      for (const same of mods.filter(x => x.nexusId === nexusId && !x.isSeparator && !x.backupOf && !foreignRow(x))) {
        const before = `${same.endorsed}|${same.tracked}`;
        if (action === 'endorse') same.endorsed = 'yes';
        else if (action === 'unendorse') same.endorsed = 'never';   // Nexus answers «Abstained» to abstain
        else same.tracked = action === 'track';
        if (`${same.endorsed}|${same.tracked}` !== before) result.changed++;
      }
    }
    result.message = `${markLabels[action]}: ${ok}${result.unchanged ? `, уже так: ${result.unchanged}` : ''}${result.failed.length ? `, не вышло: ${result.failed.length}` : ''}${result.skipped.length ? `, пропущено: ${result.skipped.length}` : ''}`;
    announceMods();
    return result;
  },
  async syncNexusMarks() {
    guardListEdit();
    if (!(await mock.getNexusAccount()).connected) throw new Error('Аккаунт Nexus не подключён. Вставьте личный ключ API в «Настройки → Nexus Mods».');
    await delay(500);
    let changed = 0;
    // As MO2: only what the lists name (the demo lists hold «Endorsed» mods only).
    for (const row of mods) {
      if (row.isSeparator || row.backupOf || !row.nexusId || foreignRow(row)) continue;
      const before = `${row.endorsed}|${row.tracked}`;
      if (nexusEndorsedIds.has(row.nexusId)) row.endorsed = 'yes';
      else if (row.endorsed === 'yes') row.endorsed = 'no';            // endorsed here, no longer on Nexus
      if (nexusTrackedIds.has(row.nexusId)) row.tracked = true;
      else if (row.tracked === true) row.tracked = false;               // no key stays null
      if (`${row.endorsed}|${row.tracked}` !== before) changed++;
    }
    announceMods();
    return { changed, unchanged: 0, failed: [], skipped: [], message: `Сверено с Nexus: одобрено ${nexusEndorsedIds.size}, отслеживается ${nexusTrackedIds.size}; изменено отметок: ${changed}` };
  },
  async listModPlugins(modId) {
    await delay(80);
    const row = listRow(modId, 'mod');
    if (!modPluginFiles.has(modId)) {
      const own = plugins.filter(p => p.providerModId === modId).map(p => ({ name: p.name, path: p.name, optional: false, active: p.enabled }));
      if (row.name === 'СПУТНИК ДАГОТ УР') own.push({ name: 'Sputnik - Old Patch.esp', path: 'optional\\Sputnik - Old Patch.esp', optional: true, active: null } as never);
      modPluginFiles.set(modId, own);
    }
    return clone(modPluginFiles.get(modId)!);
  },
  async setPluginOptional(modId, path, optional) {
    guardListEdit();
    const list = await mock.listModPlugins(modId);
    const file = list.find(f => f.path.toLowerCase() === path.toLowerCase());
    if (!file) throw new Error(`Плагина «${path}» в моде нет`);
    if (file.optional === optional) throw new Error(optional ? 'Плагин уже необязательный' : 'Плагин уже в корне мода');
    const target = optional ? `optional\\${file.name}` : file.name;
    if (list.some(f => f !== file && f.path.toLowerCase() === target.toLowerCase())) throw new Error(`В моде уже есть «${target}» — переименуйте один из файлов вручную`);
    await delay(220);
    const updated = list.map(f => f === file ? { ...f, path: target, optional, active: optional ? null : false } : f);
    modPluginFiles.set(modId, updated);
    const row = listRow(modId, 'mod');
    row.hasPlugins = updated.filter(f => !f.optional).length;
    if (optional) { const i = plugins.findIndex(p => p.name === file.name && p.providerModId === modId); if (i >= 0) plugins.splice(i, 1); }
    announceMods();
    return { path: target, message: optional ? `«${file.name}» убран из игры: лежит в «${row.displayName}\\optional»` : `«${file.name}» снова в игре — включите его в «Плагинах»`, timelineEventId: null };
  },
  async findGameInstalls() {
    await delay(300);
    return clone(demoGames);
  },
  async pickFolder(title, start) {
    await delay(100);
    return /игр/i.test(title) ? demoGames[0].path : `${start && /^[A-Z]:\\/i.test(start) ? start.replace(/\\[^\\]*$/, '') : 'D:\\DXMod Сборки'}\\Моя новая сборка`;
  },
  async suggestInstanceFolder(name) {
    await delay(60);
    const clean = name.trim().replace(/[<>:"/\\|?*]/g, '').replace(/[. ]+$/, '') || 'Новая сборка';
    let folder = `D:\\DXMod Сборки\\${clean}`;
    for (let n = 2; newBuilds.has(folder); n++) folder = `D:\\DXMod Сборки\\${clean} (${n})`;
    return folder;
  },
  async checkNewInstance(opts) {
    await delay(200);
    const problems: string[] = [], warnings: string[] = [];
    const game = demoGames.find(g => g.path.toLowerCase() === opts.gamePath.trim().toLowerCase());
    if (!opts.name.trim()) problems.push('Введите название сборки');
    if ([...opts.name.trim()].length > 48) problems.push('Название длиннее 48 символов');
    if (!game) problems.push('В этой папке нет SkyrimSE.exe — выберите папку игры');
    if (!/^[A-Z]:\\/i.test(opts.folder.trim())) problems.push('Укажите полный путь к папке сборки, например D:\\DXMod Сборки\\Моя сборка');
    if (newBuilds.has(opts.folder.trim()) || opts.folder.trim().toLowerCase() === instancePath.toLowerCase()) problems.push('Папка не пуста — выберите пустую или новую папку, DXMod ничего не перезаписывает');
    if (game && opts.folder.trim().toLowerCase().startsWith(game.path.toLowerCase())) problems.push('Папка сборки внутри папки игры — так нельзя, выберите другую');
    if (game && opts.folder.trim() && game.path.toLowerCase().startsWith(`${opts.folder.trim().toLowerCase().replace(/\\+$/, '')}\\`)) problems.push('Папка игры внутри папки сборки — так нельзя, выберите другую');
    if (/^C:\\/i.test(opts.folder.trim())) warnings.push('Сборка на системном диске C: — моды займут много места, лучше выбрать другой диск');
    const around = /\\Stock Game$/i.test(opts.gamePath.trim()) ? opts.gamePath.trim().replace(/\\Stock Game$/i, '') : null;
    if (around) warnings.push(`Эта игра — копия внутри сборки MO2 (${around}): обе сборки будут работать с одной папкой игры. Лучше выбрать игру из Steam, GOG или Epic`);
    if (/^[A-Z]:\\Program Files/i.test(opts.folder.trim())) warnings.push('Папка в Program Files: Windows может мешать записи. Лучше выбрать папку вне Program Files');
    if (game && opts.folder.trim()[0]?.toUpperCase() !== game.path[0]) warnings.push('Сборка на другом диске, чем игра, — это работает, но запуск может быть чуть медленнее');
    if (/[<>"|?*]/.test(opts.profile) || !opts.profile.trim()) problems.push('Недопустимое имя профиля');
    return { folder: opts.folder.trim(), problems, warnings, freeBytes: 412 * 1024 ** 3, store: game?.store ?? 'unknown', version: game?.version ?? null,
      // SKSE is always the first program (the primary «Играть»): «Стартовый пакет» installs it as a Root mod later.
      executables: ['SKSE', 'Skyrim Special Edition', 'Skyrim Special Edition Launcher'] };
  },
  async createInstance(opts) {
    if (game.state === 'running' || game.state === 'preparing') throw new Error('Игра запущена — закройте её, чтобы открыть другую сборку');
    const check = await mock.checkNewInstance(opts);
    if (check.problems.length) throw new Error(check.problems[0]);
    await delay(600);
    const found = demoGames.find(g => g.path.toLowerCase() === opts.gamePath.trim().toLowerCase())!;
    profiles.set(`${instancePath}:${profile}`, { mods: clone(mods), plugins: clone(plugins), mode: sortMode, completed: [...completedMoves], rules: clone(rules) });
    newBuilds.set(check.folder, { gamePath: found.path, store: found.store, version: found.version });
    instancePath = check.folder;
    profile = opts.profile.trim();
    profileNames = [profile];
    mods = [];
    plugins = clone(initialPlugins.filter(p => /^(Skyrim|Update|Dawnguard|HearthFires|Dragonborn)\.esm$/i.test(p.name)));
    buildNames.set(instancePath, { title: opts.name.trim(), subtitle: null });
    mockOpened = true;
    undo = null; latestPreview = null; activateTimeline();
    announceMods();
    return (await mock.getInstance())!;
  },
  async setModColor(ids, color) {
    guardListEdit();
    if (color != null && !/^#[0-9a-f]{6}$/i.test(color)) throw new Error('Цвет должен быть в виде #rrggbb');
    await delay(120);
    for (const row of mods) if (ids.includes(row.id) && !foreignRow(row) && !row.backupOf) row.color = color?.toLowerCase() ?? null;
    announceMods();
  },
  async getBainChoice(name) {
    await delay(40);
    return bainChoiceOf(name);
  },
  async getUpdateBatch() {
    await delay(60);
    return updateBatch && updateBatch.profile === profile ? clone(updateBatch) : null;
  },
  async planModUpdate(archive, modId, fomodSession) {
    const mod = mods.find(m => m.id === modId);
    if (!mod || mod.isSeparator) throw new Error('Мод больше не существует');
    if (/^(DLC|Creation Club|Unmanaged): /.test(mod.name)) throw new Error('У этой строки нет своей папки — сравнивать не с чем');
    await delay(500);
    const file = archive.split(/[\\/]/).pop() || archive;
    const group = (count: number, examples: string[] = []) => ({ count, examples: examples.slice(0, 8) });
    const base = { modId, modName: mod.name, archive, fomodSession, versionFrom: mod.version,
      versionTo: (file.match(/(\d+(?:\.\d+)+)/) || [])[1] ?? null, dlls: [], conflicts: { wins: 0, loses: 0, mods: [] }, regen: [] as RegenTool[] };
    const fomod = /FOMOD/i.test(file);
    if (fomod && !fomodSession) {
      return { ...base, fomod, risk: 'careful' as const, verdict: 'Сначала пройдите шаги установщика — от выбора зависит, что изменится',
        reasons: ['Это установщик FOMOD: список файлов зависит от выбранных вариантов'],
        files: { added: group(0), removed: group(0), changed: group(0), same: 0 }, plugins: [], scriptsRemoved: group(0),
        yourChanges: group(0), yourChangesBasis: 'unknown' as const, midPlaythrough: false };
    }
    if (/safe|SkyUI/i.test(file)) {
      return { ...base, fomod, risk: 'safe' as const, verdict: 'Обычное обновление: 12 файлов изменились, плагины те же',
        reasons: [], files: { added: group(1, ['Interface/skyui/new_icons.swf']), removed: group(0), changed: group(12, ['Interface/skyui/configpanel.swf', 'Scripts/SKI_ConfigBase.pex']), same: 230 },
        plugins: [{ name: `${mod.name}.esp`, change: 'same' as const, active: mod.enabled, mastersAdded: [], mastersMissing: [], mastersRemoved: [], light: null, recordsAdded: 0, recordsRemoved: 0, dependents: [] }],
        scriptsRemoved: group(0), yourChanges: group(0), yourChangesBasis: 'archive' as const, midPlaythrough: false };
    }
    if (mod.hasPlugins > 0 || /risky/i.test(file)) {
      return { ...base, fomod, risk: 'risky' as const, verdict: 'Опасно посреди прохождения: пропадает плагин, меняется флаг ESL',
        reasons: [
          `Пропадает плагин «${mod.name} - Extras.esp» — от него зависит патч «Extras Patch.esp»: игра не запустится, пока патч включён`,
          `«${mod.name}.esp» становится лёгким (ESL): номера записей меняются — сохранения и 2 патча, сделанные под старую версию, сломаются`,
          `«${mod.name}.esp» теперь требует «Dawnguard.esm»`,
          'Из мода пропадают 2 скрипта — данные о них останутся в сохранениях',
          'Ваши изменения в 1 файле (SKSE/Plugins/Example.ini) заменятся — прежняя папка останется в dxmod\\replaced',
          'После обновления стоит пересобрать DynDOLOD',
        ],
        files: { added: group(14, ['meshes/example/new_tree.nif', 'textures/example/new_bark.dds']), removed: group(5, ['Scripts/OldQuestScript.pex', 'Scripts/OldEffect.pex', `${mod.name} - Extras.esp`]),
          changed: group(31, [`${mod.name}.esp`, 'SKSE/Plugins/Example.dll']), same: 402 },
        plugins: [
          { name: `${mod.name}.esp`, change: 'changed' as const, active: true, mastersAdded: ['Dawnguard.esm'], mastersMissing: [], mastersRemoved: [], light: { from: false, to: true },
            recordsAdded: 14, recordsRemoved: 3, dependents: ['Патч совместимости A.esp', 'Патч B.esp'] },
          { name: `${mod.name} - Extras.esp`, change: 'removed' as const, active: true, mastersAdded: [], mastersMissing: [], mastersRemoved: [], light: null, recordsAdded: 0, recordsRemoved: 0, dependents: ['Extras Patch.esp'] },
        ],
        scriptsRemoved: group(2, ['Scripts/OldQuestScript.pex', 'Scripts/OldEffect.pex']),
        dlls: [{ name: 'Example.dll', change: 'changed' as const, problem: null }],
        yourChanges: group(1, ['SKSE/Plugins/Example.ini']), yourChangesBasis: 'time' as const,
        conflicts: { wins: 6, loses: 2, mods: ['Nordic Surfaces', 'Majestic Mountains'] }, regen: ['dyndolod'] as RegenTool[], midPlaythrough: true };
    }
    return { ...base, fomod, risk: 'careful' as const, verdict: 'Обновление без плагинов: стоит пересобрать BodySlide и проверить свои настройки',
      reasons: ['Ваши изменения в 1 файле (SKSE/Plugins/Settings.json) заменятся — прежняя папка останется в dxmod\\replaced', 'После обновления стоит пересобрать BodySlide'],
      files: { added: group(3, ['meshes/armor/new_part.nif']), removed: group(0), changed: group(12, ['meshes/armor/cuirass.nif']), same: 88 }, plugins: [], scriptsRemoved: group(0),
      yourChanges: group(1, ['SKSE/Plugins/Settings.json']), yourChangesBasis: 'archive' as const,
      conflicts: { wins: 0, loses: 1, mods: ['Nordic Surfaces'] }, regen: ['bodyslide'] as RegenTool[], midPlaythrough: false };
  },
  async analyzeArchive(path) {
    await delay(450);
    if (!/\.(7z|zip|rar)$/i.test(path)) throw new Error("Выберите архив .7z, .zip или .rar");
    return clone(archiveAnalysis(path));
  },
  async fomodStart(path, previousOf) {
    installCancel = false;
    await delay(200);
    if (installCancel) throw new Error(INSTALL_CANCELLED);
    const s = makeWizard(path);
    sessions.set(s.session, s);
    if (previousOf) wizardPrevious.set(s.session, previousOf);
    return { kind: "step", step: currentStep(s) };
  },
  async fomodNext(session, selections): Promise<FomodNext> {
    await delay(180);
    const s = requireSession(session);
    const step = currentStep(s);
    for (const group of step.groups) {
      const selected = selections[group.id] || [];
      if (
        selected.some(
          (id) => !group.options.some((option) => option.id === id && option.type !== "notUsable"),
        )
      )
        throw new Error("Выбран недоступный вариант.");
      if (
        (group.type === "selectExactlyOne" && selected.length !== 1) ||
        (group.type === "selectAtMostOne" && selected.length > 1) ||
        (group.type === "selectAtLeastOne" && !selected.length)
      )
        throw new Error(`«${group.name}» — проверьте количество выбранных вариантов.`);
      if (
        group.options.some(
          (option) =>
            (option.type === "required" || group.type === "selectAll") &&
            !selected.includes(option.id),
        )
      )
        throw new Error("Выберите все обязательные компоненты.");
    }
    if (selections.patches?.includes("precision"))
      throw new Error(
        "Патч Precision требует включённый Precision. Включите зависимость или снимите этот патч.",
      );
    const source = String(s.steps.findIndex((candidate) => candidate.name === step.name));
    s.selections[source] = clone(selections);
    if (step.isLast) {
      s.done = true;
      return { kind: "done", summary: wizardSummary(s) };
    }
    s.cursor++;
    return { kind: "step", step: currentStep(s) };
  },
  async fomodBack(session) {
    await delay(150);
    const s = requireSession(session);
    if (s.done) s.done = false;
    else s.cursor = Math.max(0, s.cursor - 1);
    return currentStep(s);
  },
  async fomodCancel(session) {
    sessions.delete(session);
  },
  async cancelInstall() {
    installCancel = true;
  },
  async getModRequirements(id) {
    await delay(180);
    return clone(
      installedRequirements.get(id) ||
        (/animation|movement|combat/i.test(mods.find((mod) => mod.id === id)?.name || "")
          ? animationRequirements
          : []),
    );
  },
  async getAutoSections() {
    return clone(autoSections);
  },
  async setAutoSections(settings) {
    autoSections = clone(settings);
  },
  async installMod(req) {
    if (!req.name.trim() || /[<>:"/\\|?*]/.test(req.name))
      throw new Error("Укажите допустимое имя папки мода.");
    const existing = mods.find((mod) => mod.name === req.name && !mod.isSeparator);
    if (existing && req.mode === "new")
      throw new Error("Мод с таким именем уже существует. Выберите другое имя или режим замены.");
    const summary = req.fomodSession ? wizardSummary(requireSession(req.fomodSession)) : null;
    const analysis = archiveAnalysis(req.archive);
    // As the core: [] is refused; null / absent = the default (the last choice, else «00…»), refused when there is none.
    let bainPackages = req.bainPackages ?? null;
    if (analysis.bain && bainPackages && !bainPackages.length) throw new Error("Выберите хотя бы одну часть пакета BAIN.");
    if (analysis.bain && !bainPackages) {
      bainPackages = analysis.bain.packages.filter((p) => p.checked).map((p) => p.name);
      if (!bainPackages.length) throw new Error("В пакете BAIN нет частей по умолчанию (00…) — установите архив обычной установкой и выберите части.");
    }
    const bainPlugins = analysis.bain && bainPackages ? analysis.bain.packages.filter((p) => bainPackages!.includes(p.name)).flatMap((p) => p.plugins) : null;
    // As the core: a merge into the mod adds its packages to the recorded ones.
    if (analysis.bain && bainPackages) {
      const before = req.mode === "merge" && existing ? bainChoiceOf(req.name) ?? [] : [];
      bainChoices.set(req.name, [...before, ...bainPackages.filter((p) => !before.some((b) => b.toLowerCase() === p.toLowerCase()))]
        .sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase())));
    }
    const id = `install-${crypto.randomUUID()}`;
    installCancel = false;
    try {
      for (let i = 0; i <= 10; i++) {
        // Like the core: cancelable until the mod folder is in place (the last steps).
        if (installCancel && i <= 8) {
          if (req.fomodSession) sessions.delete(req.fomodSession);
          throw new Error(INSTALL_CANCELLED);
        }
        tasks = [
          ...tasks.filter((task) => task.id !== id),
          {
            id,
            title: `Установка ${req.name}`,
            progress: i / 10,
            outcome: null,
            detail: [
              "Проверка архива",
              "Распаковка файлов",
              "Запись метаданных",
              "Обновление списка модов",
            ][Math.min(3, Math.floor(i / 3))],
          },
        ];
        publishTasks();
        await delay(280);
        if (/Broken/i.test(req.archive) && i === 4)
          throw new Error(
            "Архив повреждён — ошибка CRC в meshes/armor/body.nif. Скачайте файл повторно.",
          );
      }
      const target = summary?.section || analysis.section;
      const mapped = autoSections.map.find((item) => item.category === target?.category)?.section;
      let section =
        req.section === ""
          ? null
          : (req.section ?? (autoSections.enabled ? mapped || target?.section || null : null));
      let separator = mods.find((mod) => mod.isSeparator && mod.displayName === section);
      let sectionCreated = false;
      const template = mods.find((mod) => !mod.isSeparator)!;
      let nextId = Math.max(0, ...mods.map((mod) => mod.id)) + 1;
      if (section && !separator && req.section === null && !autoSections.createMissing)
        section = null;
      if (section && !separator) {
        separator = {
          ...template,
          id: nextId++,
          name: `${section}_separator`,
          displayName: section,
          isSeparator: true,
          sectionId: null,
          category: null,
          enabled: true,
          locked: false,
          hasPlugins: 0,
          overwrites: 0,
          overwritten: 0,
        };
        mods.push(separator);
        sectionCreated = true;
      }
      if (existing) mods = mods.filter((mod) => mod.id !== existing.id);
      const fromDownload = downloads.find((d) => d.file === req.archive.split(/[\\/]/).pop());
      const mod: ModRow = {
        ...template,
        id: existing?.id ?? nextId,
        nexusId: fromDownload?.nexusModId ?? null,
        name: req.name,
        displayName: req.name,
        enabled: req.enable,
        sectionId: separator?.id ?? null,
        isSeparator: false,
        locked: false,
        category: target?.title ?? null,
        hasRoot: analysis.rootFiles > 0,
        hasPlugins: (summary?.plugins || bainPlugins || analysis.plugins).length,
        sizeBytes: analysis.sizeBytes,
        overwrites: 0,
        overwritten: 0,
        fullyOverwritten: false,
        newestVersion: null,
        comments: null,
        color: null,
        updateIgnored: false,
        backupOf: null,
      };
      const at = separator
        ? mods.findIndex((m) => m.id === separator.id) + 1
        : mods.findIndex((m) => m.isSeparator);
      mods.splice(at < 0 ? mods.length : at, 0, mod);
      normalizeMods();
      const requirements = summary?.requirements || analysis.requirements;
      installedRequirements.set(mod.id, clone(requirements));
      for (const name of summary?.plugins || bainPlugins || analysis.plugins) {
        const plugin = plugins.find((p) => p.name === name);
        if (plugin) {
          plugin.enabled = req.enable;
          plugin.providerModId = mod.id;
          plugin.providerModName = mod.name;
        } else
          plugins.push({
            name,
            loadIndex: null,
            enabled: req.enable,
            isPrimary: false,
            isMaster: false,
            isLight: true,
            lightEligible: true,
            providerModId: mod.id,
            providerModName: mod.name,
            masters: ["Skyrim.esm"],
            locked: false,
            problems: [],
          });
      }
      indexPlugins();
      const download = downloads.find((d) => d.file === req.archive.split(/[\\/]/).pop());
      if (download) {
        download.installed = true;
        download.installedAs = req.name;
      }
      if (req.fomodSession) sessions.delete(req.fomodSession);
      // «Безопасное обновление» part 3 demo: a replace opens (snapshot first) or joins the profile's update batch.
      let batch: UpdateBatch | null = null;
      let pluginRenames: { from: string; to: string }[] = [];
      if (req.mode === "replace") {
        let open = updateBatch;
        if (!open || open.profile !== profile) {
          const mark = await timelineService?.markSnapshot(`Перед обновлениями · ${new Date().toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' })}`);
          open = { snapshotId: mark?.snapshotId ?? `demo-before-updates-${Date.now()}`, since: new Date().toISOString(), profile, mods: [] };
          updateBatch = open;
        }
        if (!open.mods.includes(req.name)) open.mods.push(req.name);
        batch = clone(open);
        if (/Northern/i.test(req.archive)) pluginRenames = [{ from: `${req.name}.esp`, to: `${req.name}.esl` }];
      }
      announceMods();
      finishTask(id, 'done');
      return {
        pluginRenames,
        updateBatch: batch,
        modName: req.name,
        files: summary?.files || analysis.files,
        plugins: summary?.plugins || analysis.plugins,
        placement: section ? `После заголовка «${section}»` : "В начале списка модов",
        backup: req.mode === "replace" ? `${instancePath}\\dxmod\\backups\\${req.name}` : null,
        section,
        sectionCreated,
        requirements: clone(requirements),
        card: req.card === false ? null : installHelper.writeCard(mod.id, req.name, req.archive, req.version ?? null),
        nexusModId: mod.nexusId ?? null,
      };
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      finishTask(id, message === INSTALL_CANCELLED ? 'cancelled' : 'failed', message);
      throw error;
    }
  },
  async getInstance() {
    if (new URLSearchParams(location.search).has("firstRun") && !mockOpened) return null;
    return {
      path: instancePath,
      gameName: "Skyrim Special Edition",
      gamePath: newBuilds.get(instancePath)?.gamePath ?? `${instancePath}\\Stock Game`,
      gameVersion: newBuilds.get(instancePath)?.version ?? "1.6.1170.0",
      variant: newBuilds.get(instancePath)?.store ?? "steam",
      portable: true,
      profiles: [...profileNames, ...serviceProfiles],
      testProfiles: ["DXMod — Примерочная", "DXMod — Охотник"],
      activeProfile: profile,
      mo2Running: false,
      buildTitle: buildNames.get(instancePath)?.title ?? null,
      buildSubtitle: buildNames.get(instancePath)?.subtitle ?? null,
    };
  },
  async setBuildName(title, subtitle) {
    if (!(await mock.getInstance())) throw new Error("Сборка MO2 не открыта. Откройте папку сборки (там, где ModOrganizer.ini).");
    const name = oneLine(title);
    const sub = oneLine(subtitle);
    const chars = (text: string) => [...text].length;
    if (name && chars(name) > 48) throw new Error(`Название сборки слишком длинное: ${chars(name)} символов, можно не больше 48.`);
    if (name && chars(sub) > 64) throw new Error(`Подзаголовок сборки слишком длинный: ${chars(sub)} символов, можно не больше 64.`);
    if (name) buildNames.set(instancePath, { title: name, subtitle: sub || null });
    else buildNames.delete(instancePath);
    return (await mock.getInstance())!;
  },
  async openInstance(path) {
    profiles.set(`${instancePath}:${profile}`, { mods: clone(mods), plugins: clone(plugins), mode: sortMode, completed: [...completedMoves], rules: clone(rules) });
    mockOpened = true;
    instancePath = path;
    const saved = profiles.get(`${instancePath}:${profile}`);
    mods = clone(saved?.mods ?? initialMods); plugins = clone(saved?.plugins ?? initialPlugins);
    sortMode = saved?.mode ?? 'suggest'; completedMoves = new Set(saved?.completed ?? []); rules = clone(saved?.rules ?? initialRules);
    undo = null; latestPreview = null; activateTimeline();
    return (await mock.getInstance())!;
  },
  async setActiveProfile(value) {
    profiles.set(`${instancePath}:${profile}`, {
      mods: clone(mods),
      plugins: clone(plugins),
      mode: sortMode,
      completed: [...completedMoves],
      rules: clone(rules),
    });
    profile = value;
    const saved = profiles.get(`${instancePath}:${value}`);
    mods = clone(saved?.mods ?? initialMods);
    plugins = clone(saved?.plugins ?? initialPlugins);
    sortMode = saved?.mode ?? "suggest";
    completedMoves = new Set(saved?.completed ?? []);
    rules = clone(saved?.rules ?? initialRules);
    undo = null;
    latestPreview = null;
    activateTimeline();
    emitSort({ hints: null, busy: false, error: null, lastAuto: null });
    announceMods();
  },
  async listMods() {
    const shared = dedup.sharedByMod();
    return clone(mods.map(m => ({ ...m, sizeBytes: m.sizeBytes == null ? null : Math.max(m.sizeBytes, shared.get(m.id) ?? 0), sharedBytes: shared.get(m.id) ?? 0 })));
  },
  async setModsEnabled(ids, enabled) {
    mods.forEach((m) => {
      if (ids.includes(m.id) && !m.isSeparator && !(enabled && m.backupOf)) m.enabled = enabled;
    });
    announceMods();
  },
  async moveMods(ids, targetPriority) {
    moveMods(ids, targetPriority);
    announceMods();
  },
  async removeMods(ids) {
    if (game.state === 'running' || game.state === 'preparing') throw new Error('Игра запущена — закройте её, чтобы удалить мод');
    const targets = mods.filter((m) => ids.includes(m.id));
    if (targets.length !== ids.length) throw new Error('Мод больше не существует');
    if (targets.some((m) => m.isSeparator)) throw new Error('Разделитель нельзя удалить как мод');
    await delay(400);
    const stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-');
    const removed = targets.map((m) => ({ name: m.name, movedTo: `${instancePath}\\dxmod\\replaced\\${m.name}-${stamp}`,
      plugins: plugins.filter((p) => p.providerModId === m.id).map((p) => p.name) }));
    const gone = new Set(removed.flatMap((r) => r.plugins));
    plugins = plugins.filter((p) => !gone.has(p.name));
    mods = mods.filter((m) => !ids.includes(m.id));
    normalizeMods();
    indexPlugins();
    announceMods();
    const n = gone.size;
    return {
      removed, keptPlugins: [], backup: `${instancePath}\\dxmod\\backups\\${stamp}`, timelineEventId: `demo-uninstall-${stamp}`,
      message: removed.length === 1
        ? `Удалён «${removed[0].name}»: папка перенесена в dxmod\\replaced, плагинов убрано: ${n}`
        : `Удалено модов: ${removed.length}; папки перенесены в dxmod\\replaced, плагинов убрано: ${n}`,
    };
  },
  async setModLocked(ids, locked) {
    mods.forEach((m) => {
      if (ids.includes(m.id)) m.locked = locked;
    });
    announceMods();
  },
  async renameMod(id, name) {
    guardListEdit();
    const row = listRow(id, 'mod');
    if (row.backupOf) throw new Error('Это копия мода — её можно вернуть или удалить, но не переименовать');
    const clean = checkListName(name, id, 'mod');
    await delay(250);
    const old = row.name;
    if (old === clean) return { id, message: 'Имя не изменилось', timelineEventId: null };
    Object.assign(row, { name: clean, displayName: clean, backupOf: null });
    return editDone(id, `Переименован: «${old}» → «${clean}»`);
  },
  async createSeparator(name, at, color) {
    guardListEdit();
    const clean = checkListName(name, null, 'separator');
    if (color != null && !/^#[0-9a-f]{6}$/i.test(color)) throw new Error('Цвет должен быть в виде #rrggbb');
    await delay(250);
    const row = { ...blankRow(clean, true), color: color?.toLowerCase() ?? null };
    insertRow(row, at);
    return editDone(row.id, `Создан раздел «${clean}»`);
  },
  async renameSeparator(id, name) {
    guardListEdit();
    const row = listRow(id, 'separator');
    const clean = checkListName(name, id, 'separator');
    await delay(250);
    const old = row.displayName;
    Object.assign(row, { name: `${clean}_separator`, displayName: clean });
    return editDone(id, `Раздел переименован: «${old}» → «${clean}»`);
  },
  async setSeparatorColor(id, color) {
    guardListEdit();
    const row = listRow(id, 'separator');
    if (color != null && !/^#[0-9a-f]{6}$/i.test(color)) throw new Error('Цвет должен быть в виде #rrggbb');
    await delay(150);
    row.color = color?.toLowerCase() ?? null;
    announceMods();
  },
  async removeSeparator(id) {
    guardListEdit();
    const row = listRow(id, 'separator');
    await delay(300);
    const stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-');
    mods = mods.filter(m => m.id !== id);
    normalizeMods();
    announceMods();
    return { removed: [{ name: row.name, movedTo: `${instancePath}\\dxmod\\replaced\\${row.name}-${stamp}`, plugins: [] }], keptPlugins: [],
      backup: `${instancePath}\\dxmod\\backups\\${stamp}`, timelineEventId: `demo-uninstall-${stamp}`,
      message: `Раздел «${row.displayName}» удалён: папка перенесена в dxmod\\replaced, моды остались на месте` };
  },
  async createEmptyMod(name, at) {
    guardListEdit();
    const clean = checkListName(name, null, 'mod');
    await delay(250);
    const row = blankRow(clean, false);
    insertRow(row, at);
    return editDone(row.id, `Создан пустой мод «${clean}»`);
  },
  async setModNotes(id, comments, notes) {
    guardListEdit();
    const row = listRow(id);
    const short = comments.replace(/\s*[\r\n]+\s*/g, ' ').trim();
    if ([...short].length > 200) throw new Error('Короткая заметка длиннее 200 символов');
    if ([...notes].length > 20000) throw new Error('Заметка длиннее 20 000 символов');
    await delay(150);
    row.comments = short || null;
    row.notes = notes.trim() ? notes.replace(/\s+$/, '') : null;
    announceMods();
  },
  async getModInfo(id) {
    const row = listRow(id, 'mod');
    if (row.backupOf) throw new Error('Это копия мода — сведения меняются у исходного мода.');
    await delay(80);
    // The demo keeps ModRow only: a link that is the Nexus page of the id is the computed one, not the mod's own.
    const own = row.url && row.url !== nexusPage(row.nexusId) ? row.url : '';
    return { version: row.version ?? '', author: row.author ?? '', url: own, nexusId: row.nexusId };
  },
  async setModInfo(id, info) {
    guardListEdit();
    const row = listRow(id, 'mod');
    if (row.backupOf) throw new Error('У копии мода нет своих сведений — откройте исходный мод');
    const version = info.version.trim();
    const author = info.author.trim();
    const url = info.url.trim();
    if ([...version].length > 64) throw new Error('Версия длиннее 64 символов');
    if ([...author].length > 120) throw new Error('Имя автора длиннее 120 символов');
    if (url && !/^https?:\/\/\S+$/i.test(url)) throw new Error('Ссылка должна начинаться с http:// или https://');
    if (info.nexusId != null && (!Number.isInteger(info.nexusId) || info.nexusId <= 0)) throw new Error('Номер на Nexus — целое число больше нуля');
    await delay(200);
    // The Nexus page of the old or the new id is no link of the mod's own (the list shows the page of the id anyway).
    const own = url && url !== nexusPage(row.nexusId) && url !== nexusPage(info.nexusId) ? url : null;
    // A new id forgets the old page's update (and its «ignore»); the same id keeps them.
    if (info.nexusId !== row.nexusId) Object.assign(row, { newestVersion: null, updateIgnored: false });
    Object.assign(row, { version: version || null, author: author || null, url: own, nexusId: info.nexusId });
    if (row.newestVersion && row.newestVersion === row.version) Object.assign(row, { newestVersion: null, updateIgnored: false });
    announceMods();
  },
  async setUpdateIgnored(ids, ignored) {
    guardListEdit();
    await delay(150);
    mods.forEach(m => { if (ids.includes(m.id) && !m.isSeparator && m.newestVersion) m.updateIgnored = ignored; });
    announceMods();
  },
  async backupMod(id) {
    guardListEdit();
    const row = listRow(id, 'mod');
    if (row.backupOf) throw new Error('Это уже копия — сделайте копию исходного мода');
    await delay(900);
    let n = 1;
    while (mods.some(m => m.name.toLowerCase() === `${row.name}_backup${n}`.toLowerCase())) n++;
    const copy = { ...clone(row), ...blankRow(`${row.name}_backup${n}`, false), version: row.version, author: row.author, nexusId: row.nexusId,
      url: row.url, sizeBytes: row.sizeBytes, hasPlugins: row.hasPlugins, hasRoot: row.hasRoot, category: row.category, enabled: false, backupOf: row.name };
    // MO2 keeps copies out of modlist.txt: they are the last rows, sorted by name.
    mods.push(copy);
    const regular = mods.filter(m => !m.backupOf), copies = mods.filter(m => m.backupOf).sort((a, b) => a.name.localeCompare(b.name));
    mods = [...regular, ...copies];
    normalizeMods();
    return editDone(copy.id, `Копия: «${copy.name}»`);
  },
  async restoreModBackup(backupId) {
    guardListEdit();
    const copy = listRow(backupId, 'mod');
    if (!copy.backupOf) throw new Error('Это не копия мода');
    await delay(900);
    const original = mods.find(m => !m.isSeparator && m.name.toLowerCase() === copy.backupOf!.toLowerCase());
    if (original) {
      Object.assign(original, { version: copy.version, sizeBytes: copy.sizeBytes, hasPlugins: copy.hasPlugins, hasRoot: copy.hasRoot });
      timelineService?.recordProfileChange('update', `«${original.name}» возвращён из копии «${copy.name}»`);
      announceMods();
      return { id: original.id, message: `«${original.name}» возвращён из копии; прежняя папка — в dxmod\\replaced`, timelineEventId: null };
    }
    const back = { ...clone(copy), id: Math.max(0, ...mods.map(m => m.id)) + 1, name: copy.backupOf, displayName: copy.backupOf, backupOf: null, enabled: false };
    insertRow(back, mods.find(m => m.backupOf)?.priority ?? null);
    return editDone(back.id, `«${back.name}» возвращён из копии «${copy.name}»`);
  },
  async getModListText(format, enabledOnly) {
    await delay(120);
    return modListText(format, enabledOnly);
  },
  async saveModList(format, enabledOnly) {
    modListText(format, enabledOnly);
    await delay(400);
    const title = buildNames.get(instancePath)?.title ?? 'Сборка';
    return `D:\\Сборки\\${title} — ${profile}.${format === 'csv' ? 'csv' : 'txt'}`;
  },
  async openModFolder(modId) {
    if (!mods.some(mod => mod.id === modId && !mod.isSeparator)) throw new Error("Мод больше не существует");
  },
  async getModConflicts(id) {
    const mod = mods.find((m) => m.id === id);
    if (!mod) throw new Error("Мод больше не существует");
    const peers = mods.filter((m) => !m.isSeparator && m.id !== id);
    const files = (count: number, offset: number) =>
      Array.from({ length: count }, (_, i) => {
        const other = peers[(id + offset + i * 13) % peers.length];
        const path = mod.displayName === "Freed Prisoner Uses Items" ? "scripts/TIF_FreedPrisonerScript.psc" : [
            "textures/landscape/dirt02.dds",
            "textures/landscape/road01.dds",
            "meshes/architecture/stonewall.nif",
            "textures/terrain/mountains.dds",
          ][i % 4].replace(".", `_${i}.`);
        virtualData.addConflict(path, mod, other, offset === 7);
        return {
          path,
          otherModId: other.id,
          otherModName: other.displayName,
        };
      });
    return {
      modId: id,
      overwrites: files(mod.overwrites, 7),
      overwrittenBy: files(mod.overwritten, 11),
      nonConflicting: (id % 240) + 31,
    };
  },
  async listPlugins() {
    return clone(plugins);
  },
  async getPluginLimits() {
    return {
      full: plugins.filter((p) => p.enabled && !p.isLight).length,
      fullMax: 254,
      light: plugins.filter((p) => p.enabled && p.isLight).length,
      lightMax: 4096,
    };
  },
  async setPluginsEnabled(list, enabled) {
    plugins.forEach((p) => {
      if (list.includes(p.name) && !p.isPrimary) p.enabled = enabled;
    });
    indexPlugins();
    announceMods();
  },
  async movePlugins(list, targetIndex) {
    const original = [...plugins];
    const moving = plugins.filter((p) => list.includes(p.name) && !p.locked);
    const target = plugins
      .slice(0, targetIndex)
      .filter((p) => !moving.includes(p)).length;
    plugins = plugins.filter((p) => !moving.includes(p));
    plugins.splice(Math.max(5, target), 0, ...moving);
    plugins = keepPinned(original, plugins, (p) => p.locked);
    indexPlugins();
    announceMods();
  },
  async setPluginLocked(names, locked) {
    plugins.forEach((p) => {
      if (names.includes(p.name)) p.locked = locked;
    });
    announceMods();
  },
  async getSortMode() {
    return sortMode;
  },
  async setSortMode(value) {
    sortMode = value;
    emitSort({ busy: false, hints: null, error: null, lastAuto: null });
    scheduleCheck(300);
  },
  async previewSort(scope, pluginStyle) {
    const currentRevision = revision;
    const started = performance.now();
    tasks = [
      ...tasks.filter(task => task.id !== "sort"),
      {
        id: "sort",
        title: "Умная сортировка · анализ правил",
        progress: 0.15,
        detail: `${mods.length} модов · ${plugins.length} плагинов`,
        outcome: null,
      },
    ];
    publishTasks();
    await delay(600);
    tasks = tasks.map((task) =>
      task.id === "sort"
        ? {
            ...task,
            progress: 0.65,
            detail: "Проверка зависимостей и закреплённых разделов",
          }
        : task,
    );
    publishTasks();
    await delay(650);
    const moves = buildMoves(scope, pluginStyle);
    const preview: SortPreview = {
      scope,
      pluginStyle,
      moves,
      warnings:
        !moves.length && scope === "mods"
          ? []
          : [
              {
                kind: "locked",
                severity: "info",
                text: "Закреплённые элементы и разделы сохраняют свои позиции",
                names: ["Skyrim.esm"],
              },
              ...(scope === "mods"
                ? []
                : [
                    {
                      kind: "missingMaster" as const,
                      severity: "error" as const,
                      text: "У демонстрационного патча отсутствует мастер Northern Roads.esp",
                      names: ["Northern Roads.esp"],
                    },
                    {
                      kind: "cycle" as const,
                      severity: "warning" as const,
                      text: "Циклические правила двух патчей требуют ручной проверки",
                      names: ["Roads Patch A.esp", "Roads Patch B.esp"],
                    },
                  ]),
              ...(!masterlist.present
                ? [
                    {
                      kind: "masterlist" as const,
                      severity: "warning" as const,
                      text: "Скачайте список правил LOOT для проверки плагинов",
                      names: [],
                    },
                  ]
                : []),
              ...(pluginStyle === "loot"
                ? [
                    {
                      kind: "loot" as const,
                      severity: "warning" as const,
                      text: "Полная сортировка может существенно изменить порядок сборки",
                      names: [],
                    },
                  ]
                : []),
            ],
      masterlist: clone(masterlist),
      stats: {
        mods: mods.length,
        plugins: plugins.length,
        // Rules the engines checked (not the «Правила» list): on the TrueAE build
        // ~445 for the mods and ~21 800 for the plugins with the LOOT masterlist.
        rules:
          (scope === "plugins" ? 0 : 445) + (scope === "mods" ? 0 : 21816),
        durationMs: Math.round(performance.now() - started),
      },
    };
    finishTask("sort", "done");
    // Same check as the background one (the core does the same); a pending one reports.
    if (
      sortMode === "suggest" &&
      scope === "all" &&
      pluginStyle === "fix" &&
      !sortStatus.busy
    )
      emitSort({ hints: moves.length, error: null });
    latestPreview = { revision: currentRevision, preview: clone(preview) };
    return preview;
  },
  async applySort(requested) {
    let valid: SortMove[];
    if (requested === "all") {
      // Like the core: a fresh preview with the last scope and ALWAYS the "fix" style.
      valid = buildMoves(latestPreview?.preview.scope ?? "all", "fix").filter(
        (move) => move.selected,
      );
    } else {
      if (!latestPreview || latestPreview.revision !== revision)
        throw new Error("Список изменился. Обновите предпросмотр сортировки.");
      const preview = latestPreview.preview;
      valid = requested.filter((move) =>
        preview.moves.some(
          (item) => JSON.stringify(item) === JSON.stringify(move),
        ),
      );
      if (valid.length !== requested.length)
        throw new Error("Перемещения не соответствуют последнему предпросмотру.");
    }
    undo = {
      mods: clone(mods),
      plugins: clone(plugins),
      completed: [...completedMoves],
    };
    let applied = 0;
    for (const move of valid) {
      if (move.kind === "mod") {
        const mod = mods.find((row) => row.name === move.name);
        const target =
          move.after === null
            ? null
            : mods.find((row) => row.name === move.after);
        if (!mod || isModLocked(mod) || (move.after !== null && !target))
          continue;
        moveMods([mod.id], target ? target.priority + 1 : 0);
      } else {
        const plugin = plugins.find((row) => row.name === move.name);
        const target =
          move.after === null
            ? null
            : plugins.find((row) => row.name === move.after);
        if (!plugin || plugin.locked || (move.after !== null && !target))
          continue;
        const original = [...plugins];
        plugins = plugins.filter((row) => row !== plugin);
        plugins.splice(target ? plugins.indexOf(target) + 1 : 0, 0, plugin);
        plugins = keepPinned(original, plugins, (row) => row.locked);
      }
      applied++;
      completedMoves.add(`${move.kind}:${move.name}`);
    }
    indexPlugins();
    announceMods();
    latestPreview = null;
    return {
      applied,
      skipped: valid.length - applied,
      backup: `${instancePath}\\DXMod\\backups\\sort-${Date.now()}`,
    };
  },
  async canUndoSort() {
    return undo !== null;
  },
  async undoSort() {
    if (!undo) throw new Error("Резервная копия сортировки отсутствует");
    mods = undo.mods;
    plugins = undo.plugins;
    completedMoves = new Set(undo.completed);
    undo = null;
    normalizeMods();
    indexPlugins();
    announceMods();
  },
  async listSortRules() {
    return clone(rules);
  },
  async addSortRule(rule) {
    if (rule.subject === rule.target)
      throw new Error("Укажите разные элементы правила");
    const added: SortRule = {
      ...rule,
      note: rule.note ?? null,
      id: `user-${Date.now()}`,
      source: "user",
    };
    rules.push(added);
    announceMods();
    return clone(added);
  },
  async removeSortRule(id) {
    if (rules.some((rule) => rule.id === id && rule.source === "builtin"))
      throw new Error("Встроенное правило доступно только для чтения");
    rules = rules.filter((rule) => rule.id !== id);
    announceMods();
  },
  async getMasterlistInfo() {
    return clone(masterlist);
  },
  async updateMasterlist() {
    tasks = [
      ...tasks.filter(task => task.id !== "masterlist"),
      {
        id: "masterlist",
        title: "Обновление списка LOOT",
        progress: null,
        detail: "Загрузка masterlist.yaml",
        outcome: null,
      },
    ];
    publishTasks();
    await delay(800);
    masterlist = {
      ...masterlist,
      present: true,
      updated: new Date().toISOString(),
      revision: "mock-7fb3d2",
    };
    finishTask("masterlist", "done");
    announceMods();
    return clone(masterlist);
  },
  async listFolders() {
    const root = instancePath;
    const myGames =
      "C:\\Users\\Player\\Documents\\My Games\\Skyrim Special Edition";
    const profilePath = `${root}\\profiles\\${profile}`;
    const folder = (
      kind: FolderLink["kind"],
      title: string,
      path: string,
      group: FolderLink["group"],
      exists = true,
    ): FolderLink => ({ kind, title, path, group, exists });
    return [
      folder("game", "Папка с игрой", `${root}\\Stock Game`, "game"),
      folder("myGames", "My Games", myGames, "game"),
      folder("ini", "Папка с INI", profilePath, "game"),
      folder("saves", "Сохранения", `${profilePath}\\saves`, "game"),
      folder("skseLogs", "Логи SKSE", `${myGames}\\SKSE`, "game"),
      folder(
        "crashLogs",
        "Логи вылетов",
        `${myGames}\\SKSE\\Crashlogs`,
        "game",
        false,
      ),
      folder("instance", "Экземпляр", root, "instance"),
      folder("mods", "Моды", `${root}\\mods`, "instance"),
      folder("profile", "Профиль", profilePath, "instance"),
      folder("overwrite", "Overwrite", `${root}\\overwrite`, "instance"),
      folder("downloads", "Загрузки", `${root}\\downloads`, "instance"),
      folder("mo2", "MO2", root, "mo2"),
      folder("mo2Plugins", "Плагины MO2", `${root}\\plugins`, "mo2"),
      folder("mo2Styles", "Стили MO2", `${root}\\stylesheets`, "mo2"),
      folder("mo2Logs", "Логи MO2", `${root}\\logs`, "mo2"),
      folder("dxmod", "DXMod", "D:\\DORYX-ModManager", "dxmod"),
      folder("dxmodData", "Данные DXMod", `${root}\\DXMod\\data`, "dxmod"),
      folder("dxmodLogs", "Логи DXMod", `${root}\\DXMod\\logs`, "dxmod"),
      folder(
        "dxmodBackups",
        "Резервные копии DXMod",
        `${root}\\DXMod\\backups`,
        "dxmod",
      ),
    ];
  },
  async openFolder(kind) {
    const folder = (await mock.listFolders()).find(
      (folder) => folder.kind === kind,
    );
    if (!folder?.exists) throw new Error("Папка не найдена");
  },
  async listExecutables() {
    return visibleExecutables();
  },
  async listProgramEntries() {
    await delay(60);
    return clone(executables.map(x => ({ ...x, hidden: !!executableEdits.get(x.title)?.hide })));
  },
  ...preflightMock,
  async fixPreflight(issueId) {
    const result = await preflightMock.fixPreflight(issueId);
    timelineService!.recordProfileChange('preflight-fix', result.message);
    return result;
  },
  async fixAllSafePreflight() {
    const result = await preflightMock.fixAllSafePreflight();
    if (result.backup) timelineService!.recordProfileChange('preflight-fix', 'Исправлены безопасные замечания проверки');
    return result;
  },
  async launch(title) {
    if ((await mock.listTools()).some(tool => tool.state === 'running')) throw new Error('Игра не запустится, пока инструмент открыт');
    if (preflightMockBlocked()) throw new Error(PREFLIGHT_BLOCKED);
    if (game.state === "running" || game.state === "preparing") return;
    emitGame({
      state: "preparing",
      step: "Построение виртуального пространства…",
    });
    setTimeout(
      () =>
        emitGame({
          state: "preparing",
          step: "Развёртывание файлов · запуск SKSE…",
        }),
      1700,
    );
    setTimeout(
      () =>
        emitGame({
          state: "running",
          exe: title,
          pid: 18452,
          sinceMs: Date.now(),
        }),
      3600,
    );
    setTimeout(
      () => emitGame({ state: "exited", exe: title, code: 0, crashed: false }),
      14500,
    );
  },
  async listCrashes() {
    return [
      {
        file: "crash-2026-11-13-22-41.log",
        time: "2026-11-13T22:41:00+02:00",
        probableCause: "Ошибка обращения к памяти при загрузке меша",
        suspects: ["Northern Roads", "SSE Engine Fixes"],
      },
      {
        file: "crash-2026-11-12-19-08.log",
        time: "2026-11-12T19:08:00+02:00",
        probableCause: "Недостающая зависимость анимации",
        suspects: ["Open Animation Replacer"],
      },
    ];
  },
  async listStarterPack() {
    return starterItems.map(item => ({ id: item.id, name: item.name, tier: item.tier, installed: item.state === 'installed', description: item.reason }));
  },
  async planStarterPack() {
    await delay(180);
    const account = await mock.getNexusAccount();
    const items = clone(starterItems);
    return { runtime: starterUnknown ? 'unknown' : '1.6.1170', gameVersion: starterUnknown ? null : '1.6.1170.0', premium: account.connected && account.isPremium, connected: account.connected, items, totalBytes: items.filter(item => item.selected).reduce((sum, item) => sum + (item.file?.sizeBytes ?? 0), 0), notes: [starterUnknown ? 'Версия SkyrimSE.exe не определена. Проверьте путь к игре перед установкой.' : 'Файлы подобраны под SkyrimSE.exe 1.6.1170.0 из вашей сборки.', 'Уже установленные моды сохраняются. USSEP 4.3.8a выбран из архивной ветки для этого runtime.'] } satisfies StarterPlan;
  },
  async runStarterPack(ids) {
    if (starterProgress.running) throw new Error('Стартовый пакет уже устанавливается.');
    if (starterUnknown) throw new Error('Сначала определите версию игры.');
    const account = await mock.getNexusAccount();
    if (!account.connected) throw new Error('Подключите Nexus Mods в настройках.');
    if (account.error) throw new Error(account.error);
    if (!account.isPremium && !(await mock.getNxmHandler()).registered) throw new Error('Включите обработчик nxm-ссылок в настройках Nexus.');
    if (!ids.length || ids.some(id => !starterItems.some(item => item.id === id))) throw new Error('Выберите моды из плана.');
    // As the core: the chosen items plus, transitively, requirements whose state is "install" (installed / update are present).
    const selected = new Set<string>();
    const visit = (id: string, chosen: boolean) => {
      const item = starterItems.find(row => row.id === id);
      if (!item || selected.has(id) || (!chosen && item.state !== 'install')) return;
      selected.add(id); item.requires.forEach(dependency => visit(dependency, false));
    };
    ids.forEach(id => visit(id, true));
    const ordered = starterItems.filter(item => selected.has(item.id));
    starterProgress = { running: true, cancelled: false, items: ordered.map(item => ({ id: item.id, name: item.name, state: 'waiting', progress: null, message: ids.includes(item.id) ? null : 'Добавлен как зависимость', modName: null, url: null })), done: 0, total: ordered.length, error: null };
    emitStarter(); void simulateStarter(++starterGeneration, account.isPremium);
  },
  async cancelStarterPack() {
    if (!starterProgress.running) return;
    starterGeneration++;
    starterProgress.running = false; starterProgress.cancelled = true; starterProgress.error = null;
    starterProgress.items.filter(item => !terminalStarter(item.state)).forEach(item => { item.state = 'skipped'; item.progress = null; item.message = 'Остановлено пользователем'; });
    emitStarter();
  },
  async getStarterProgress() { return clone(starterProgress); },
  onStarterProgress(cb) { starterListeners.add(cb); cb(clone(starterProgress)); return () => { starterListeners.delete(cb); }; },
  onSortStatus(cb) {
    sortListeners.add(cb);
    cb(clone(sortStatus));
    return () => {
      sortListeners.delete(cb);
    };
  },
  onCloseDeferred() {
    return () => {};
  },
  onTasks(cb) {
    taskListeners.add(cb);
    cb(clone(tasks));
    return () => {
      taskListeners.delete(cb);
    };
  },
  onGameState(cb) {
    gameListeners.add(cb);
    cb(clone(game));
    return () => {
      gameListeners.delete(cb);
    };
  },
  onModsChanged(cb) {
    modListeners.add(cb);
    return () => {
      modListeners.delete(cb);
    };
  },
};

// Tool output folders above are part of the fixture, rather than new changes on every page load.
for (const row of mods) if (!initialMods.some(mod => mod.name === row.name)) initialMods.push(clone(row));
activateTimeline();

// Keep task completion asynchronous to exercise the same push boundary as the core.
setTimeout(() => {
  tasks = [
    ...tasks,
    {
      id: "vfs",
      title: "Карта VFS готова",
      progress: 1,
      detail: "Все файлы сопоставлены",
      outcome: "done",
    },
  ];
  taskListeners.forEach((cb) => cb(clone(tasks)));
}, 800);
