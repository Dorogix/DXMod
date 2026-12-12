/**
 * DXMod UI <-> core contract (v0).
 *
 * The UI talks ONLY through the `DxApi` interface below. Two implementations exist:
 *  - `mock`  : in-browser fake data (used by `npm run dev` and while the Rust core is in progress);
 *  - `tauri` : `invoke()` calls into the Rust core (added by the lead developer).
 * Names and shapes here are the source of truth; the Rust side serialises to exactly these
 * (serde `rename_all = "camelCase"`). Change this file only together with the lead.
 *
 * Priority convention (same as Mod Organizer 2):
 *  - Mod list is shown top -> bottom in ascending priority: row 0 loads first (lowest priority),
 *    the bottom row wins file conflicts.
 *  - Plugin list is shown in load order (index 0 = Skyrim.esm).
 */

export type ProfileName = string;

export interface InstanceSummary {
  path: string;                 // e.g. D:\TrueAE\TRUEAE_V54_EXT
  gameName: string;             // "Skyrim Special Edition"
  gamePath: string;             // ...\Stock Game
  gameVersion: string | null;   // file version of SkyrimSE.exe, e.g. "1.6.1170.0"
  variant: "steam" | "gog" | "epic" | "unknown";
  portable: boolean;
  profiles: ProfileName[];
  activeProfile: ProfileName;
  mo2Running: boolean;          // writes are blocked while MO2 itself runs on this instance
  /** The owner's own build name for the stage (`setBuildName`), kept per instance in the DXMod
   *  settings, never in the MO2 instance. null = not named yet (the stage shows «Моя сборка»).
   *  The modlist author's name (MO2's primary executable title) is never used for it. */
  buildTitle: string | null;
  /** Second line under the build name; null = the stage shows the active profile name. */
  buildSubtitle: string | null;
  testProfiles?: ProfileName[]; // DXMod's own test profiles («DXMod — Охотник», «DXMod — Примерочная»): hidden in the profile dropdown
}

/**
 * «Удалить мод» (the owner's request 24.11.2026: «Я установил мод и захотел его удалить а такой кнопки нету»). Takes mods
 * out of the build without destroying them:
 * - each folder moves to `<instance>\dxmod\replaced\…` (kept, like a mod replaced at install);
 * - the mods leave the profile's modlist.txt; their plugins leave plugins.txt / loadorder.txt unless another mod that stays
 *   provides the same file (then they stay, listed in `keptPlugins`);
 * - a backup of the profile lists first; one timeline event per call («Удалён «X»» / «Удалено модов: N», kind "uninstall")
 *   that «Машина времени» can undo (folders back from dxmod\replaced, lists back).
 * Refuses (rejects with a Russian reason) while MO2 / the game / a tool runs, for separators and for unknown ids; the click
 * after the window's confirm dialog is the consent. Overwrite is never touched.
 */
export interface RemoveModsResult {
  removed: { name: string; movedTo: string; plugins: string[] }[];   // movedTo: the folder now under dxmod\replaced (`<mod>-YYYY-MM-DD_HH-MM-SS`, what «Машина времени» restores from); "" when the folder was already gone (lines removed only); plugins taken out of the lists
  keptPlugins: string[];             // plugins of the removed mods still provided by a mod that stays (left in the lists)
  backup: string | null;             // backup of the profile lists made before writing
  timelineEventId: string | null;
  message: string;                   // Russian: «Удалён «X»: папка перенесена в dxmod\replaced, плагинов убрано: 1»
}

export interface ModRow {
  id: number;                   // stable id for this session (index into the core's mod table)
  priority: number;             // 0 = lowest (top row)
  name: string;                 // folder name; separators end with "_separator" (displayName strips it)
  displayName: string;
  enabled: boolean;
  isSeparator: boolean;
  sectionId: number | null;     // id of the separator this mod sits under (null = before the first one)
  category: string | null;
  categoryIds?: number[];       // MO2 parity part 2: meta.ini `category` ids set by hand, primary first ([] / absent = none, the automatic section)
  version: string | null;
  newestVersion: string | null; // set when an update is known
  nexusId: number | null;
  url: string | null;
  author: string | null;
  sizeBytes: number | null;     // null until the background scan reaches this mod
  tryOn?: TryOnRole | null;     // «Примерочная»: this mod's role in the active try-on (chips in the list and the inspector)
  sharedBytes?: number | null;  // «Склад без дублей»: bytes of this mod stored once together with other copies (deleting the mod frees sizeBytes − sharedBytes)
  overwrites: number;           // files where this mod wins over others
  overwritten: number;          // files where this mod loses
  fullyOverwritten: boolean;    // every file of this mod is overridden (the mod has no effect)
  hasPlugins: number;           // number of .esp/.esm/.esl inside
  hasRoot: boolean;             // contains a Root folder (deployed next to SkyrimSE.exe)
  locked: boolean;              // smart sort must not move it
  notes: string | null;         // long note: meta.ini `notes` (MO2 keeps HTML; the core returns plain text)
  comments: string | null;      // short note shown in the list: meta.ini `comments` (MO2's «Notes» column); null = none
  color: string | null;         // colour "#rrggbb" from meta.ini `color` (MO2's QColor value; separators and, since part 3, regular mods); null = default
  endorsed?: EndorseState | null;   // MO2 parity part 3: meta.ini `endorsed` (0 «no», 1 «yes», 3 «never»); null / absent = unknown (never synced)
  tracked?: boolean | null;     // MO2 parity part 3: meta.ini `tracked` (0 / 1); null / absent = unknown
  updateIgnored: boolean;       // the known update is ignored: meta.ini `ignoredVersion` equals `newestVersion` (MO2 «Ignore update»)
  backupOf: string | null;      // this folder is a copy «<name>_backup<N>» made by backupMod or MO2 «Create Backup»: <name> = the original.
                                // MO2 keeps copies out of modlist.txt: they are the last rows of the list (after every other row, by name),
                                // always off, without an update (newestVersion null); setModsEnabled / moveMods / setModInfo / backupMod skip or refuse them
}

export interface FileConflict {
  path: string;                 // relative to Data, e.g. textures/landscape/dirt02.dds
  otherModId: number;
  otherModName: string;
}

export interface ModConflicts {
  modId: number;
  overwrites: FileConflict[];   // this mod wins, other loses
  overwrittenBy: FileConflict[];// other mod wins
  nonConflicting: number;       // count of files only this mod provides
  overwritesTotal?: number;     // real totals when the lists are capped (core caps each list at 2000)
  overwrittenByTotal?: number;
  truncated?: boolean;          // true when a list was capped: show "показано 2000 из N"
}

export interface PluginRow {
  name: string;                 // e.g. "Skyrim.esm"
  loadIndex: string | null;     // "00".."FD" for full plugins, "FE:000".."FE:FFF" for light; null if inactive
  enabled: boolean;
  isPrimary: boolean;           // base game / DLC / Creation Club, always on
  isMaster: boolean;
  isLight: boolean;
  lightEligible: boolean;       // could be ESL-flagged safely
  providerModId: number | null; // mod that provides the winning copy (null = game Data)
  providerModName: string | null;
  masters: string[];
  locked: boolean;              // pinned index (lockedorder.txt)
  problems: PluginProblem[];
}

export interface PluginProblem {
  kind: "missingMaster" | "masterBelowDependent" | "nonMasterAboveMaster" | "dirty" | "message";
  severity: "info" | "warning" | "error";
  text: string;
}

export interface PluginLimits {
  full: number; fullMax: 254;
  light: number; lightMax: 4096;
}

export interface Executable {
  title: string;                // "Skyrim TrueAE V5.4 EXTENDED"
  binary: string;
  arguments: string;
  icon: "game" | "xedit" | "bodyslide" | "pandora" | "dyndolod" | "synthesis" | "loot" | "tool";
  isPrimary: boolean;           // the main PLAY target
  missing: boolean;             // binary not found (stale path)
  iconUrl: string | null;       // "data:image/png;base64,..." (64x64) taken from the exe itself; null = use `icon`
}

/**
 * Built-in tools («Встроенные инструменты»). DXMod knows these tools:
 * - finds them in the build (MO2 executables, `tools\`, mods);
 * - checks their version against Nexus / GitHub;
 * - downloads missing ones: into `<instance>\tools\<Tool>`, or as a mod when the tool ships Data
 *   files, like BodySlide;
 * - sets them up: game Data path, arguments, the output mod;
 * - runs them through the VFS with one button.
 * Files a tool creates go to its output mod (MO2 `customOverwrites`, profile `settings.ini`), not
 * to overwrite.
 */
export type ToolId =
  | "xedit" | "xedit-autoclean" | "bodyslide" | "outfitstudio" | "pandora"
  | "texgen" | "dyndolod" | "xlodgen" | "synthesis";

export interface ToolDownload {
  site: "nexus" | "github" | "other";
  url: string;                  // page or release URL (shown to the user)
  fileName: string | null;
  version: string | null;
  sizeBytes: number | null;
  installAs: "tool" | "mod";    // tool → <instance>\tools\<Tool>; mod → a normal mod (Data files)
  premiumOnly: boolean;         // Nexus direct download needs Premium; otherwise DXMod opens the page
}

export interface ToolInfo {
  id: ToolId;
  name: string;                 // «SSEEdit», «BodySlide», «Pandora Behaviour Engine+», …
  purpose: string;              // Russian one-liner
  state: "ready" | "missing" | "update" | "needs-setup" | "running";
  version: string | null;       // found version
  latest: string | null;        // newest known version, null when unknown or offline
  path: string | null;          // the exe DXMod will run
  source: "mo2" | "tools" | "mod" | "dxmod" | "user" | null;  // where it was found (user = picked by hand)
  executableTitle: string | null; // the matching MO2 executable, when there is one
  arguments: string;            // the effective arguments DXMod passes (game path etc.)
  outputMod: string | null;     // mod that receives the tool's new files; null = overwrite
  suggestedOutputMod: string | null; // e.g. «Synthesis_Output» when none is set yet
  problems: string[];           // Russian, why "needs-setup", e.g. «нет DynDOLOD Resources SE», «нужен .NET SDK 8+»
  needsPrepare: boolean;        // Synthesis only: patchers must be built outside the VFS first (prepareSynthesis); false for other tools
  requires: string[];           // Russian names of mods or programs it needs, with ✓/✗ resolved in `problems`
  download: ToolDownload | null; // for "missing" / "update"
  lastRun: { at: string; exitCode: number | null; durationMs: number; newFiles: number; changedFiles: number } | null;
  regen?: RegenBadge | null;    // «Автоперегенерация»: is this tool's output stale (badge on the tool card)
}

/** What `installDotnetSdk` will do, for an honest confirmation (sizes and folders come from the core). */
export interface DotnetSdkPlan {
  installed: boolean;           // a usable SDK is already there (DXMod's portable one or a system SDK)
  sdkVersion: string | null;    // e.g. "10.0.404"
  runtimes: string[];           // extra runtimes installed with it, e.g. ["9.0.23", "8.0.34"]
  totalBytes: number | null;    // download size of everything
  folder: string;               // where it goes (instance drive)
  minSdk: string;               // the minimum Synthesis needs, e.g. "5"
  touchesC: string[];           // Russian: anything that still lands on C: (empty = nothing)
}

export interface ToolRunResult {
  exitCode: number | null;      // null = could not be read
  durationMs: number;
  outputMod: string | null;
  newFiles: number;             // files the tool created (in the output mod or overwrite)
  changedFiles: number;
  message: string;              // Russian summary, e.g. «Synthesis: создан Synthesis.esp в «Synthesis_Output»»; ends with a «Внимание: …» line when changedInOtherMods is not empty
  /** Files OUTSIDE the output that the run changed in place (usvfs writes a file that exists in
   *  another mod into that mod, as in MO2) or that vanished from DXMod's pre-run copy: other
   *  enabled mods, or the game's Data (`mod` = «Data игры»). Never the output mod, overwrite or
   *  the tool's own mod. Empty = nothing outside the output changed. xEdit cleaning plugins in
   *  their own mods shows up here by design. */
  changedInOtherMods: { mod: string; file: string }[];
}

/** "Open folder" menu (like MO2's folder button). */
export type FolderKind =
  | "game" | "myGames" | "ini" | "saves" | "skseLogs" | "crashLogs"
  | "instance" | "mods" | "profile" | "overwrite" | "downloads"
  | "mo2" | "mo2Plugins" | "mo2Styles" | "mo2Logs"
  | "dxmod" | "dxmodData" | "dxmodLogs" | "dxmodBackups";

export interface FolderLink {
  kind: FolderKind;
  title: string;                // Russian menu text, e.g. "Папка с игрой"
  path: string;
  group: "game" | "instance" | "mo2" | "dxmod";   // menu sections, in this order
  exists: boolean;              // false = show disabled
}

/**
 * Smart sort. Modes are per profile:
 *  - "manual":  nothing happens by itself (nothing is checked, `SortStatus.hints` is null);
 *               preview and apply are still available on request.
 *  - "suggest": after the list loads or changes (1.5 s debounce), the core computes a "fix"
 *               preview of everything in the background and reports the number of hints through
 *               `onSortStatus`; nothing is applied.
 *  - "auto":    mods and plugins that are NEW for this profile (not seen before) are placed
 *               automatically with a backup: new mods by high-confidence rules only, new plugins
 *               by high- and medium-confidence rules (masters, LOOT masterlist after/req, the
 *               generator pipeline). The existing order is never rearranged automatically and
 *               never checked (`hints` is null). Placements are reported through
 *               `SortStatus.lastAuto`.
 * Locked mods (ModRow.locked), locked separators (lock the whole section) and locked plugins
 * (PluginRow.locked = lockedorder.txt) never move in any mode.
 */
export type SortMode = "auto" | "suggest" | "manual";
export type SortScope = "all" | "mods" | "plugins";
/** Plugins: "fix" = the smallest set of moves that fixes real problems (masters, LOOT
 *  masterlist rules, user rules); "loot" = the full LOOT order (may move many plugins). */
export type PluginSortStyle = "fix" | "loot";

export interface SortMove {
  kind: "mod" | "plugin";
  name: string;                 // mod folder name / plugin file name
  fromIndex: number;            // mods: priority; plugins: index in the full plugin list
  toIndex: number;              // position in the proposed order
  after: string | null;         // place right after this item (null = very top); used to apply subsets
  reason: string;               // human explanation in Russian, e.g. "Патч для X должен стоять ниже X: X перекрывает 12 его файлов"
  confidence: "high" | "medium" | "low";
  related: string[];            // names the reason refers to (the patched mod, the master, ...)
  ruleId: string | null;        // user rule that produced this move, if any
  selected: boolean;            // default checkbox state in the preview (low confidence = false)
}

export interface SortWarning {
  kind: "cycle" | "locked" | "missingMaster" | "masterlist" | "loot" | "other";
  severity: "info" | "warning" | "error";
  text: string;                 // Russian
  names: string[];
}

export interface MasterlistInfo {
  present: boolean;             // a LOOT masterlist is available locally
  source: string;               // where it comes from (URL)
  updated: string | null;       // ISO time of the local copy
  revision: string | null;      // git revision / date line from the masterlist, if known
}

export interface SortPreview {
  scope: SortScope;
  pluginStyle: PluginSortStyle;
  moves: SortMove[];            // mods first (by toIndex), then plugins (by toIndex)
  warnings: SortWarning[];
  masterlist: MasterlistInfo;
  stats: { mods: number; plugins: number; rules: number; durationMs: number };
}

export interface SortApplyResult {
  applied: number;
  skipped: number;              // locked or no longer valid
  backup: string | null;        // folder of the backup made before applying
}

export interface SortRule {
  id: string;
  kind: "mod" | "plugin";
  subject: string;              // the mod/plugin being placed
  relation: "below" | "above";  // subject must be below/above target
  target: string;
  source: "user" | "builtin";
  note: string | null;
}

export interface SortStatus {
  mode: SortMode;
  /** Suggest mode: moves found by the last background check (0 = the checked part is in order).
   *  null = NOT checked: manual or auto mode, a check is pending (from the start of the
   *  debounce) or running, or the last check failed fully (see `error`). */
  hints: number | null;
  busy: boolean;                // suggest: a check is pending or running; auto: placing new items
  /** The last background check failed fully (`hints` null) or in part (`hints` counts only what
   *  was checked, e.g. «Плагины не проверены: …»). Russian, one line per failed part. */
  error: string | null;
  lastAuto: {                   // auto mode: what was just placed
    mods: number;
    plugins: number;
    text: string;
    time: string;               // ISO time of the placement (show the text only while it is recent)
  } | null;
}

/**
 * Preflight v1 («Предполётная проверка»): checks of the active profile before «Играть».
 * Quick checks run on every call. Heavy scans (SKSE DLL exports, .pex natives, hkx/nif headers,
 * SPID/KID/BOS ini, archives) are cached by file size + mtime and refreshed in the background
 * (task "preflight-scan"); `preflightReport` never waits for them longer than the quick checks.
 */
export type PreflightCategory =
  | "game"            // game exe, SKSE loader/version, Address Library, Crash Logger
  | "skse"            // SKSE plugins: wrong runtime, missing DLLs, SKSE scripts overridden by old copies
  | "plugins"         // missing masters, order, limits, unreadable plugins
  | "requirements"    // frameworks missing or provided only by disabled mods
  | "distributions"   // SPID / KID / BOS ini syntax and references
  | "animations"      // LE / XML / empty hkx
  | "meshes"          // LE meshes where they crash (actors, armor, skinned)
  | "generators"      // Pandora / Nemesis / FNIS, BodySlide, DynDOLOD output older than its inputs
  | "ini"             // game INI traps, Engine Fixes
  | "environment";    // MO2 running, Root, disk space, path length, executables

export interface PreflightItem {
  label: string;                // mod name, plugin or file (path relative to the mod)
  mod: string | null;           // mod folder, for «Открыть папку» / jump to the mod in the list
  path: string | null;          // absolute file path for «Открыть файл», when meaningful
  note: string | null;          // Russian, e.g. «строка 12: неизвестный тип "Spel"»
}

export interface PreflightIssue {
  id: string;                   // stable: kind + subject (used by fix / ignore)
  severity: "info" | "warning" | "error";
  title: string;                // short Russian title
  detail: string;               // Russian: what is wrong, why it matters, what the fix does
  fixLabel: string | null;      // e.g. "Исправить", "Восстановить из архива"; null when there is no automatic fix
  category: PreflightCategory;
  items: PreflightItem[];       // concrete subjects, at most 200
  itemCount: number;            // total count, even when `items` is cut
  ignorable: boolean;           // the user may hide it; it comes back when its items change
  fixRisk: "safe" | "changes-files" | null; // safe: profile lists / INI with a backup; changes-files: hides or restores files in mods (with a backup)
  regenTool?: RegenTool | null; // issues "regen:<tool>" (category "generators") open planRebuild; they replace "generator-outdated:*"
}

export interface PreflightReport {
  issues: PreflightIssue[];     // not ignored; sorted error > warning > info, then by category
  ignored: PreflightIssue[];    // hidden by the user (shown collapsed)
  checkedAt: string;            // ISO
  scanning: boolean;            // heavy scans still running: more issues may appear (pushed by onPreflight)
  scanProgress: number | null;  // 0..1 while scanning
  blocking: boolean;            // mode "block" and at least one error: «Играть» refuses to launch
  durationMs: number;           // of this call
}

export interface PreflightFixResult {
  message: string;              // Russian, what was done
  backup: string | null;        // backup folder, when one was made
  report: PreflightReport;      // fresh report after the fix
}

// Before «Играть»: off = do not check; warn = show the dialog when there are problems, the user may
// still play; block = do not launch while errors remain (warnings only warn).
export type PreflightMode = "off" | "warn" | "block";

/** Error message of `launch` refused in mode "block" while preflight errors remain. */
export const PREFLIGHT_BLOCKED = "Запуск остановлен предполётной проверкой: в сборке есть ошибки.";

export interface TaskInfo {
  id: string;
  title: string;                // "Загрузка Northern Roads", "Построение VFS"
  progress: number | null;      // 0..1, null = indeterminate
  detail: string | null;
  // Set by the core on a finished task's final snapshot (a notice): "done", "cancelled" (stopped by
  // the user or after an error) or "failed". null while the task runs. A task that vanishes
  // without a final snapshot has no known outcome: show it neutrally, never as «Готово».
  outcome: "done" | "cancelled" | "failed" | null;
}

export type GameState =
  | { state: "idle" }
  | { state: "preparing"; step: string }      // mapping VFS, Root deploy...
  | { state: "running"; exe: string; pid: number; sinceMs: number }
  | { state: "exited"; exe: string; code: number; crashed: boolean };

export interface CrashSummary {
  file: string;
  time: string;                 // ISO
  probableCause: string | null; // short Russian text
  suspects: string[];           // mod or plugin names
}

/**
 * «Охотник на виновника вылета».
 * 1. Every Crash Logger log (`crash-*.log`) is read in full: the exception, the crashing module + offset
 *    (the signature), the probable call stack, the relevant objects (forms with their plugins,
 *    meshes, scripts) and the SKSE plugin list. Suspects are mapped to the mods that provide them
 *    (VFS winner) and get a weight.
 * 2. Crashes with the same signature form a group. With the timeline («Машина времени»), DXMod
 *    finds the changes between the last good session and the first crash of the group and
 *    ranks them: «Вылеты начались после включения «X» в 21:45».
 * 3. Autobisection: in a separate test profile («DXMod — Охотник», a copy of the active one; the
 *    real profile is never touched), DXMod disables half of the candidate mods (with everything
 *    that depends on them), the user plays until the crash would happen, and DXMod narrows the
 *    set. A test save is copied into the test profile, so the real saves stay untouched.
 */
export interface CrashSuspect {
  kind: "dll" | "plugin" | "mesh" | "script" | "form" | "mod";
  name: string;                 // e.g. "ImprovedCameraSE.dll", "Apprentice.esp", "meshes\\actors\\…\\x.nif"
  mod: string | null;           // the enabled mod that provides it (VFS winner), when known
  weight: number;               // 0..1 confidence
  evidence: string;             // Russian: where in the log, e.g. «в вероятном стеке вызовов, строка 0»
}

export interface CrashReport {
  id: string;                   // the log file name
  file: string;                 // full path
  time: string;                 // ISO (CRASH TIME, else file time)
  gameVersion: string | null;   // "1.6.1170"
  signature: string;            // module+offset of the crash, e.g. "SkyrimSE.exe+02B789A"
  exception: string | null;     // "EXCEPTION_ACCESS_VIOLATION"
  probableCause: string | null; // Russian, plain words
  suspects: CrashSuspect[];     // strongest first
  timelineEventId: string | null; // the game session it belongs to, when known
  pulse?: PulseBadge | null;    // «Пульс Papyrus» of that session, when known
  tryOn?: { id: string; title: string } | null; // «Примерочная»: the crash happened during a try-on run
}

/**
 * «Разбор вылета», «База известных вылетов» (design: docs\notes\crash-explain-design.md §2, §5).
 * Offline: DXMod matches the crash log against `crates\doryx-insight\data\crash-signatures.json`
 * (fact-checked entries only; `checked: null` ones are ignored) and explains it in plain Russian.
 * Owner's decisions (19.11.2026): free; on the «Объяснить» click only; a weak match is shown as
 * «возможно…»; the Gemini part is deferred (Google AI Studio is not available to the owner) —
 * no AI types here yet.
 */
export type ExplainConfidence = "high" | "medium" | "low";   // уверенно / вероятно / возможно
export type CrashActionKind =
  | "hunt" | "save-doctor" | "pulse" | "preflight" | "rebuild-pandora" | "rebuild-bodyslide"
  | "show-mod" | "vdata" | "ini" | "keymap" | "try-on-without" | "update-mod" | "reinstall-mod"
  | "folders" | "open-url";
export interface CrashAction {
  kind: CrashActionKind;
  label: string;                // Russian button text
  target: string | null;        // mod name / Data path / "Section|key" / URL / null
}
export interface KnownCrashMatch {
  id: string;                   // crash-signatures.json id
  tier: "known" | "class";      // a known crash, or only its class («проблема с памятью»)
  title: string;                // Russian
  text: string;                 // Russian, placeholders filled
  confidence: number;           // 0..1
  level: ExplainConfidence;
  evidence: string[];           // Russian lines: what in the log matched
  actions: CrashAction[];
  fixedBy: string | null;       // «похоже, уже исправлено: …» (a fix mod in the build names the same function)
  sources: { title: string; url: string }[];
}
export interface CrashBaseResult {
  crashId: string;              // CrashReport.id
  logSha256: string;
  primary: KnownCrashMatch | null;   // null = «База этот вылет не знает»
  alternatives: KnownCrashMatch[];   // ≤ 2, «также возможно»
  secondary: KnownCrashMatch[];      // «Ещё замечено»
  sameEventAs: string | null;        // a log ≤ 2 s earlier of the same crash: explain that one
  datasetVersion: number;
  unchecked: number;                 // entries ignored until the fact check (dev info)
}
export interface CrashExplainSettings {
  source: "off" | "base";       // default "base"
}

export interface CrashStartedAfter {
  eventId: string;              // timeline event
  at: string;
  title: string;                // the event title
  mods: string[];               // mods changed by it
  score: number;                // 0..1: timing + overlap with the crash suspects
  reason: string;               // Russian, why it is ranked here
}

export interface CrashGroup {
  signature: string;
  count: number;
  first: string;                // ISO
  last: string;
  crashIds: string[];           // newest first
  probableCause: string | null;
  suspects: CrashSuspect[];     // merged over the group
  startedAfter: CrashStartedAfter[]; // ranked; empty when the timeline has no history for it
  lastGoodEventId: string | null;    // newest snapshot followed by an "ok" session before the first crash
  historyNote: string | null;   // Russian, e.g. «История DXMod начинается 15.11 — для более ранних вылетов изменений не видно»
}

export interface SaveSummary {
  file: string;                 // full path of the .ess
  name: string;                 // file name without extension
  time: string;                 // ISO (file time)
  sizeBytes: number;
  character: string | null;     // from the save header, when readable
  level: number | null;
  location: string | null;
}

/**
 * «Доктор сейвов» and the «Сейвы» tab.
 * DXMod reads each save itself (.ess header + Papyrus section, .skse co-save size): script
 * instances, unattached instances, active threads (by the script and event on top of the stack),
 * suspended stacks, function messages, scripts that no longer exist in the current Data, plugins
 * the save needs but the load order lacks, and the growth since the previous save. Cleaning works
 * like ReSaver (the way Save35 was cleaned on 14.11): the original goes to
 * `<instance>\dxmod\saves-backup\`, the cleaned save takes its place, one click brings the original
 * back. Saves are never deleted: «Убрать» moves them to `dxmod\replaced\saves`.
 */
export interface SaveInfo extends SaveSummary {
  number: number | null;        // save number from the header
  race: string | null;
  gameDate: string | null;      // in-game date/time text from the header
  screenshot: string | null;    // "data:image/png;base64,..." thumbnail from the save header
  coSaveBytes: number | null;   // the .skse co-save size (null = none)
  plugins: number | null;       // full + light plugins the save lists
  health: "ok" | "warning" | "bad" | "unknown"; // unknown until the Papyrus scan reached it
  healthNote: string | null;    // Russian, one line (e.g. «193 зависших потока OCollectorMCM.OnConfigManagerReady»)
  hasBackup: boolean;           // a pre-cleaning original exists in dxmod\saves-backup
  levelUp?: { source: string; targetLevel: number } | null; // made by «Поднять уровень» (record <name>.dxmod.json, or the old «_DXModLv<T>» name); source = the source save's file name with .ess, or «Save<N>» when an old-named copy's source is gone
}

export interface SaveThreadGroup {
  script: string;               // top-of-stack script
  event: string | null;         // top function/event
  count: number;
  suspended: number;            // how many of them are suspended stacks
  mod: string | null;           // the mod that provides the script (VFS winner), when known
}

export type SaveFix = "zero-threads" | "remove-unattached" | "remove-undefined";

export interface SaveProblem {
  id: string;
  severity: "info" | "warning" | "error";
  title: string;                // Russian
  detail: string;
  fix: SaveFix | null;
}

export interface SaveCounts {
  scriptInstances: number;
  unattachedInstances: number;
  references: number;
  arrays: number;
  activeThreads: number;
  suspendedStacks: number;
  functionMessages: number;
  undefinedScripts: number;     // instances of scripts with no .pex in the current Data
}

export interface SaveDiagnosis {
  file: string;
  sizeBytes: number;
  papyrusBytes: number;
  counts: SaveCounts;
  threadGroups: SaveThreadGroup[];       // biggest first
  undefinedScripts: { script: string; instances: number }[];
  missingPlugins: string[];              // in the save but not enabled now
  growth: { prevFile: string; sizeDelta: number; threadsDelta: number; instancesDelta: number } | null;
  problems: SaveProblem[];
}

export interface SaveCleanPlan {
  file: string;
  fixes: { fix: SaveFix; count: number; detail: string }[]; // Russian detail, e.g. «2 потока The Collector (OCollectorMCM.OnInit…)»
  threadScripts: string[];      // for zero-threads: the scripts whose running threads are zeroed
  warnings: string[];
  blocked: string | null;       // Russian reason (the game is running, MO2 is running, unreadable save)
}

export interface SaveCleanResult {
  file: string;
  backup: string;               // the original's path in dxmod\saves-backup
  before: SaveCounts;
  after: SaveCounts;
  message: string;              // Russian
}

/**
 * Save editor — «Поднять уровень» (owner's request 16.11). Vanilla-exact: DXMod adds only the player's
 * real XP (ACHR 0x14 PlayerSkills.xp + the header copy, an 8-byte same-size patch) to a NEW copy of
 * the save. On load the game offers the banked level-ups in the Skills menu one after another: each
 * gives the usual attribute choice (+10 Health / Magicka / Stamina, +5 carry weight for Stamina)
 * and +1 perk point. Level, attributes and perk points are never written directly (their storage is
 * not fully known). XP for level L→L+1 = 75 + 25·L (fXPLevelUpBase/Mult, checked in the build).
 */
export interface LevelUpPlan {
  file: string;                 // the source save (never changed)
  currentLevel: number;
  currentXp: number;
  threshold: number;            // XP needed for the next level now
  targetLevel: number;
  xpToAdd: number;
  newXp: number;
  levelUps: number;             // = targetLevel - currentLevel: attribute choices and perk points the game will give
  newFile: string;              // the new save's file name (created next to the original)
  warnings: string[];           // Russian (e.g. «уровни поднимаются в меню навыков по одному»)
  blocked: string | null;       // Russian reason (compressed save, unexpected layout, the game running, level out of range)
}

/**
 * «Пульс Papyrus» (design: docs\notes\papyrus-pulse-design.md).
 * While the game runs, DXMod tails the newest Papyrus log (`<My Games>\Logs\Script\Papyrus.0.log`,
 * rotated by the game when its script engine starts, ~90 s after launch) and parses every new save
 * of the session (the same facts as the save doctor). It shows how loaded Papyrus is, which
 * script.events hold it (stack dumps, suspended stacks in saves) and which scripts keep logging
 * errors, each with the mod that provides it. It never predicts a crash: it reports overload and
 * growth, and what happened before in this build. After the session a summary is kept with the
 * timeline game event and a compressed copy of the log (the game itself keeps only 4 logs).
 * Before a game, the newest saves of the active profile give the pre-launch signals («save-bad»).
 */
export type PulseLevel = "calm" | "busy" | "overloaded" | "unknown";
export type PulsePhase = "idle" | "waiting-log" | "main-menu" | "loading" | "saving" | "playing" | "ended";

export interface PulseScript {
  script: string;               // e.g. "OCollectorMCM"
  event: string | null;         // e.g. "OnConfigManagerReady" (bottom frame / dump summary event)
  mod: string | null;           // provider of Scripts\<script>.pex (VFS winner, loose or BSA)
  plugin: string | null;        // plugin of the object (FormID → load order of the session), when known
  dumps: number;                // seen in stack dumps (Papyrus Tweaks summary Frequency or frames)
  dumpShare: number;            // 0..1 of all dump frames of the session
  suspended: number | null;     // in the newest save snapshot of the session
  errors: number;               // error/warning entries in the play phase
  everySec: number | null;      // regular period when it repeats (repeat offender)
  sample: string | null;        // one log line, trimmed to 200 chars
  isNew: boolean;               // not seen in the previous session of this profile
}

export interface PulseSignal {
  id: "stack-dumps" | "dominant-event" | "queue-growth" | "save-bad" | "saved-overloaded"
    | "save-failed" | "repeat-offender" | "load-noise" | "new-errors" | "logging-off" | "log-missing";
  level: "info" | "warning" | "danger";
  title: string;                // Russian
  detail: string;               // Russian, with the numbers it is based on
  scripts: string[];            // "Script.Event"
  save: string | null;          // the save file it refers to
  at: string;                   // ISO, first seen
}

export interface PulseMinute {
  at: string;                   // ISO, start of the minute
  lines: number;
  errors: number;               // play phase only
  dumps: number;
  marks: ("load" | "save" | "crash")[];
}

export interface PulseSnapshot {
  file: string;                 // .ess
  at: string;                   // the save's own time
  threads: number;
  suspended: number;
  top: { script: string; event: string | null; count: number; mod: string | null } | null;
  health: "ok" | "warning" | "bad" | "unknown"; // the doctor's verdict
}

export interface PulseState {
  sessionId: string | null;     // timeline game event id, or "log:<opened ISO>" for games outside DXMod
  phase: PulsePhase;
  level: PulseLevel;
  levelSource: "log" | "save" | "both" | null;
  startedAt: string | null;
  logOpenedAt: string | null;
  launchedBy: "dxmod" | "other" | null;
  logging: "on" | "off" | "unknown";
  live: boolean;                // false = the log is read after the session (busy file, off, missing)
  rates: { linesPerMin: number; errorsPerMin: number; dumpsPerMin: number }; // last 5 min, play phase
  minutes: PulseMinute[];       // whole session (≤ 1440)
  holders: PulseScript[];       // «Что держит Papyrus» (dumps + snapshots), biggest first, ≤ 50
  errors: PulseScript[];        // «Ошибки скриптов», play phase, ≤ 50
  snapshots: PulseSnapshot[];   // saves of this session (+ the loaded one when known)
  signals: PulseSignal[];       // newest first; before a session: the pre-launch ones
  message: string;              // Russian, one line
}

export interface PulseSessionSummary {
  id: string;
  timelineEventId: string | null;
  profile: string | null;
  launchedBy: "dxmod" | "other";
  startedAt: string;
  endedAt: string | null;
  outcome: "ok" | "crash" | "unknown";
  crashId: string | null;       // CrashReport.id when the session crashed
  level: PulseLevel;            // the highest level reached
  loads: number;                // save loads (freeze/thaw without a new save)
  saves: number;
  lines: number;
  errorCount: number;           // error/warning entries in the play phase (the list is PulseSessionDetail.errors)
  dumps: number;
  maxDumpsPerMin: number;
  maxSuspended: number | null;
  topHolder: PulseScript | null;
  newErrorKinds: number;
  logArchived: boolean;
  tryOn?: string | null;        // «Примерочная»: a try-on session (kept out of the baselines, like a hunt step)
}

export interface PulseSessionDetail extends PulseSessionSummary {
  minutes: PulseMinute[];
  holders: PulseScript[];
  errors: PulseScript[];
  snapshots: PulseSnapshot[];
  signals: PulseSignal[];
  loadNoise: { entries: number; seconds: number }[]; // one per load
}

/** Small badge for the timeline and the hunter. */
export interface PulseBadge {
  sessionId: string;
  level: PulseLevel;
  dumps: number;
  topHolder: string | null;     // "OCollectorMCM.OnConfigManagerReady (GMPL - The Collector)"
}

export interface PapyrusLoggingLink {
  file: string;                 // full path (the VFS source file)
  kind: "profile" | "my-games" | "plugin-ini" | "papyrus-tweaks";
  mod: string | null;           // e.g. "Legacy of the Dragonborn"
  values: Record<string, string>; // bEnableLogging, bEnableTrace, bLoadDebugInformation, bEnableProfiling…
}

export interface PapyrusLogging {
  logging: boolean | null;      // effective; null = unknown
  trace: boolean | null;
  debugInfo: boolean | null;
  chain: PapyrusLoggingLink[];  // reading order; the last one with a key wins
  decidedBy: string | null;     // Russian, e.g. «мод «Legacy of the Dragonborn» (LegacyoftheDragonborn.ini)»
  logDir: string | null;
  note: string;                 // Russian
}

export interface PapyrusLoggingPlan {
  want: { logging: boolean; trace: boolean | null };
  action: "profile-ini" | "my-games-ini" | "override-mod" | "nothing";
  file: string | null;          // what will be written
  backup: string | null;        // where the backup goes (timeline snapshot / dxmod\backups\ini\…)
  warnings: string[];           // Russian
  blocked: string | null;       // Russian reason (game or MO2 running, no instance)
}

/**
 * «Автоперегенерация» (design: docs\notes\auto-regen-design.md).
 * DXMod knows when the output of a generator is stale because its real inputs changed:
 * - Pandora: Nemesis/Pandora patch folders with info.ini/info.xml, FNIS lists + their behaviour graphs,
 *   the selection in <output>\Pandora_Engine\ActiveMods.json, the Pandora version;
 * - BodySlide: slider sets (.osp), shape data, groups, presets, BuildSelection.xml;
 * - Synthesis: plugins before Synthesis.esp, enabled patchers and their settings;
 * - TexGen / DynDOLOD / xLODGen: plugins with worldspace objects or landscape, DynDOLOD Resources (heuristic only).
 * At every DXMod run of a generator the inputs are recorded in <instance>\dxmod\regen\ ("exact"); outputs made
 * elsewhere get a baseline from the tool's own log and file times ("likely"); LOD tools are "maybe" at most.
 * Files the game writes into mods (SKSE logs/INIs, MCM settings) never count. Status is per profile.
 * Only Pandora (and BodySlide when no dialog can appear) rebuild without a window; the owner's click is the
 * consent, the optional setting autoPandora is the only automatic rebuild. Never while the game or MO2 runs.
 */
export type RegenTool = "pandora" | "bodyslide" | "synthesis" | "texgen" | "dyndolod" | "xlodgen";
export type RegenVerdict =
  | "fresh" | "stale" | "likely-stale" | "maybe-stale" | "unknown" | "no-output" | "output-off";
export type RegenBasis = "record" | "log" | "times" | "none"; // record = DXMod's own; log = the tool's log/selection; times = install/file times

export interface RegenReason {
  id: string;                   // stable: kind + unit, e.g. "fnis-added:character/WVLWerewolf"
  kind:
    | "mod-enabled" | "mod-disabled" | "mod-installed" | "mod-removed" | "mod-changed" | "provider-changed"
    | "patch-new" | "patch-changed" | "patch-removed" | "fnis-added" | "fnis-changed" | "fnis-removed"
    | "set-changed" | "set-new-unbuilt" | "set-prebuilt" | "preset-changed" | "selection-changed"
    | "plugin-added" | "plugin-removed" | "plugin-moved" | "plugin-changed" | "patcher-changed"
    | "resources-updated" | "tool-updated" | "changed-during-build" | "built-elsewhere" | "run-outside-dxmod";
  certainty: "exact" | "likely" | "maybe";
  severity: "info" | "warning";
  text: string;                 // Russian, with names and counts
  mods: string[];               // providing mods (for «показать в списке»)
  plugins: string[];
  count: number | null;         // animations, sets, files, REFR/LAND…
  at: string | null;            // ISO, when the change happened, when known
}

export interface RegenOutput {
  mod: string;                  // e.g. «Pandora_Output OSTIM»
  enabled: boolean;             // in the active profile
  builtAt: string | null;       // ISO
  builtAtSource: "dxmod" | "tool-log" | "selection-file" | "install-time" | "unknown";
  builtBy: "dxmod" | "other-on-this-pc" | "elsewhere" | "unknown"; // elsewhere = foreign paths (modpack author)
  builtForProfile: string | null; // from DXMod's record
  sharedWithProfiles: string[]; // other profiles where this output mod is on
  files: number;
  bytes: number;
}

export interface RegenPlan {
  mode: "unattended" | "window" | "none";
  blocked: string | null;       // Russian: «игра запущена», «DynDOLOD не найден», «мод вывода выключен», «идёт другой инструмент»
  estimateSec: number | null;   // from DXMod's history or measured runs (Pandora ≈ 40)
  estimateText: string;         // «≈ 40 с», «часы; на этом ПК не измерялось»
  newPatches: { code: string; name: string; mod: string }[]; // Pandora: not in ActiveMods.json → off in an unattended run unless ticked
  presets: string[];            // BodySlide: candidates, recorded one first
  preset: string | null;        // BodySlide: the one DXMod would use (null = the owner must pick)
  outfits: number | null;       // BodySlide: sets to build
  needsBytes: number | null;    // free space needed on the instance drive
  warnings: string[];           // Russian, e.g. shared output, BodySlide 5.8.2 may show a dialog
}

export interface RegenStatus {
  tool: RegenTool;
  name: string;                 // «Pandora Behaviour Engine+»
  profile: string;
  verdict: RegenVerdict;
  basis: RegenBasis;
  output: RegenOutput | null;
  reasons: RegenReason[];       // ≤ 50, warnings first
  reasonCount: number;
  notes: string[];              // Russian, not reasons: «8 списков FNIS Pandora не берёт…», «Патч «Fill Her Up» выключен — ваш выбор»
  inputs: { units: number; files: number };
  rebuild: RegenPlan;
  undo: { available: boolean; builtAt: string | null; reason: string | null }; // «Вернуть прежний вывод»: a DXMod backup of the previous output exists and the output is untouched since; reason = Russian why not (e.g. «DXMod этот вывод не пересобирал»)
  checkedAt: string;            // ISO
}

export interface RegenRun {
  tool: RegenTool;
  unattended: boolean;
  phase: "queued" | "preparing" | "running" | "verifying" | "merging" | "done" | "failed" | "interrupted";
  startedAt: string | null;
  detail: string | null;        // Russian, one line
  eventId: string | null;       // timeline event of this rebuild
}

export interface RegenReport {
  profile: string;
  items: RegenStatus[];         // one per tool that has inputs or an output in this profile
  scanning: boolean;            // the background scan is still running
  running: RegenRun | null;
  queued: RegenRun | null;      // at most one waiting
  recovery: string | null;      // Russian, while an interrupted rebuild is being finished or rolled back
  notice: { tool: RegenTool; text: string; at: string } | null; // for the toast (fresh → stale), once per change
  checkedAt: string;
  durationMs: number;
}

export interface RegenSettings {
  autoPandora: boolean;         // default false: rebuild Pandora by itself after changes and before a launch
  toast: boolean;               // default true: toast for Pandora/BodySlide when they go stale
  offerBeforeLaunch: boolean;   // default true: «Пересобрать и играть» in the preflight dialog
}

export interface RegenOptions {
  unattended: boolean;          // false = open the tool's window (always possible when the tool exists)
  tickPatches?: string[];       // Pandora: new codes the owner ticked (appended to ActiveMods.json, backup first)
  preset?: string | null;       // BodySlide
  outputMod?: string | null;    // BodySlide: target for new projects
}

export interface RegenResult {
  ok: boolean;
  message: string;              // Russian summary
  run: ToolRunResult | null;    // the underlying tool run
  eventId: string | null;
  status: RegenStatus;          // fresh status after the run
}

/** Small badge for tool cards, the preflight dialog and the launch area. */
export interface RegenBadge {
  tool: RegenTool;
  verdict: RegenVerdict;
  reasonCount: number;
  label: string;                // «Устарел: 2 причины», «Вероятно устарел», «Может быть устаревшим»
  canRebuild: boolean;          // mode != "none" and not blocked
}

/**
 * «Конфликты наглядно» / «Виртуальный Data» (design: docs\notes\visual-conflicts-design.md).
 * The virtual Data folder of the ACTIVE profile as the game sees it:
 * - loose files: game Data < enabled mods (ascending priority) < Overwrite — taken from the conflict index (no second walk);
 * - archives the game loads: the INI lists (sResourceArchiveList, sResourceArchiveList2) first, then `<plugin>.bsa` and
 *   `<plugin> - Textures.bsa` of every active plugin in load order. A loose file always wins over any archive; between
 *   archives the later one wins. Archives whose plugin is not active are facts, not providers.
 * Paths are relative to Data with "\" separators and case-insensitive; a folder keeps the spelling seen first, a file
 * the winner's spelling. `Data\Root\…` is shown under the pseudo-root ROOT_PATH («Корень игры (Root)»).
 * Lists come in pages per folder (never the whole tree). This screen never changes a file.
 * Previews are served by the custom protocol `dxpreview` (Windows: http://dxpreview.localhost/…) from opaque tokens
 * issued by the commands below; URLs are valid for the current generation (410 afterwards: ask again).
 */
export const ROOT_PATH = "<root>";
export type VDataOriginKind = "game" | "mod" | "overwrite" | "archive";
export type VDataFileKind =
  | "texture" | "mesh" | "animation" | "script" | "sound" | "plugin" | "archive" | "interface" | "other";
export type VDataConflict =
  | "none"          // one provider
  | "loose"         // several loose copies: the winner hides the others
  | "over-archive"  // a loose file hides a copy inside a loaded archive (by design: loose files always win)
  | "archives";     // only archives provide it, more than one: the later loaded archive wins

export interface VDataWinner {
  kind: VDataOriginKind;
  modId: number | null;         // ModRow.id (for "archive": the mod holding the archive); null = game Data / Overwrite
  name: string;                 // display: the mod, «Файлы игры (Data)», «Overwrite»
  archive: string | null;       // "archive": the archive file name, e.g. «3DNPC.bsa»
}

export interface VDataOrigin extends VDataWinner {
  ref: string;                  // opaque handle of this copy (previews, compare, reveal); valid for `generation`
  loadedBy: string | null;      // "archive": the plugin that loads it; null = the INI list
  sizeBytes: number;            // loose: file size; archive: stored size (packed when `packed`)
  packed: boolean;              // archive entry is compressed
  modified: string | null;      // ISO, loose copies only
  wins: boolean;                // the copy the game uses
  sameAsWinner: boolean | null; // null = not compared yet (compareOrigins); true only after a byte compare
}

export interface VDataEntry {
  name: string;
  path: string;                 // relative to Data, e.g. "textures\\sky\\skyrimgalaxy.dds"
  isFolder: boolean;
  files: number;                // folder: files below (all sources); file: 1
  conflicts: number;            // folder: contested files below; file: 0 or 1
  kind: VDataFileKind | null;   // files only
  sizeBytes: number | null;     // files: the winning copy
  winner: VDataWinner | null;   // files only
  providers: number;            // files: loose + archive copies
  conflict: VDataConflict;      // folders: "none"
  identical: boolean | null;    // files: every overridden loose copy equals the winner (null = unknown)
}

export interface VDataFolder {
  path: string;                 // "" = the Data root, ROOT_PATH = «Корень игры (Root)»
  name: string;
  children: number;             // direct children before filters
  files: number;                // below, all sources
  conflicts: number;            // contested below
  bytes: number;                // winning copies below
}

export type VDataSort = "name" | "size" | "winner" | "providers";
export interface VDataFilters {
  onlyConflicts?: boolean;      // also hides folders without contested files below
  modId?: number | null;        // only files this mod provides (won or lost)
  kinds?: VDataFileKind[];
  extensions?: string[];        // ".dds", ".nif"
  source?: "all" | "loose" | "archives"; // default "all" (as the game sees it); "loose" = MO2's Data tab
}
export interface VDataListOptions extends VDataFilters {
  offset: number;
  limit: number;                // ≤ 500
  sort?: VDataSort;             // folders always first; default "name"
  desc?: boolean;
}
export interface VDataPage {
  generation: number;
  folder: VDataFolder;
  total: number;                // children matching the filters
  offset: number;
  entries: VDataEntry[];
  building: boolean;            // the index or the archive layer is still building: the list may grow
}
export interface VDataSearchResult {
  generation: number;
  total: number;
  capped: boolean;
  entries: VDataEntry[];        // folders and files whose path matches; `path` is the full path
}

export interface VDataStatus {
  generation: number;
  profile: ProfileName;
  state: "building" | "ready" | "error";
  archiveLayer: "building" | "ready" | "error";
  files: number;                // unique paths (loose + archives)
  looseFiles: number;
  archiveFiles: number;         // unique paths found only in archives
  folders: number;
  conflicts: number;
  archives: { loaded: number; notLoaded: string[]; missingInIni: string[] }; // notLoaded: no active plugin of that name; missingInIni: named in the INI lists, absent
  builtMs: number;
  message: string | null;       // Russian, on error
}

export interface FileOrigins {
  generation: number;
  path: string;
  kind: VDataFileKind;
  origins: VDataOrigin[];       // the winner first, then lower loose copies (highest priority first), then archives (latest first)
  note: string | null;          // Russian: Root, Overwrite, archive facts
  preview: "texture" | "mesh" | null;
}

export type TextureRole =
  | "diffuse" | "normal" | "normal-model" | "specular" | "envmask" | "env" | "glow" | "parallax" | "skin" | "backlight" | "other";
export type TextureView = "rgb" | "rgba" | "alpha" | "r" | "g" | "b" | "relief";
export interface TextureInfo {
  width: number;
  height: number;
  format: string;               // "BC7", "BC1", "BC3", "BC4", "BC5", "BC2", "BC6H", "B8G8R8A8", "B8G8R8", "L8", …
  formatLabel: string;          // Russian, e.g. «BC7 — сжатая, с альфой»
  srgb: boolean;
  mips: number;
  cubemap: boolean;
  layers: number;
  sizeBytes: number;            // unpacked
  role: TextureRole;            // by suffix, or by the texture-set slot when opened from a mesh
  supported: boolean;
}
export interface TexturePreview {
  info: TextureInfo;
  url: string | null;           // http://dxpreview.localhost/t/<token>.png; null = not drawable (see note)
  width: number;                // of the returned image
  height: number;
  mipShown: number;
  view: TextureView;
  note: string | null;          // Russian: the mip used, coarse preview, cube map cross, unsupported format
}

export interface ConflictPreview {
  path: string;
  kind: "texture" | "mesh" | "other";
  a: VDataOrigin;               // default: the winner
  b: VDataOrigin;               // default: the copy right below it
  identical: boolean | null;
  textures: [TexturePreview, TexturePreview] | null; // same displayed size
  sizesDiffer: boolean;
  aspectDiffers: boolean;
  formatsDiffer: boolean;
  summary: string;              // Russian, e.g. «4096×4096 BC7 против 2048×2048 BC1»
}

export interface MeshTexture {
  slot: number;                 // texture-set slot (0 diffuse, 1 normal, …); 0 for BSEffectShaderProperty
  path: string;                 // as written in the NIF
  resolvedPath: string | null;  // normalised "textures\…" that exists in the virtual Data
  origin: VDataWinner | null;   // who provides it
  url: string | null;           // 1024 px preview of the winning copy
}
export interface MeshPart {
  name: string;
  block: string;                // "BSTriShape", "BSDynamicTriShape", "BSSubIndexTriShape", "BSMeshLODTriShape", "NiTriShape", "BSLODTriShape"
  vertices: number;
  triangles: number;
  skinned: boolean;
  positions: [number, number];  // [byteOffset, byteLength] in the geometry buffer: Float32 ×3, world space, Skyrim units, Z up
  normals: [number, number] | null;   // Float32 ×3
  uvs: [number, number] | null;       // Float32 ×2
  indices: [number, number];          // Uint32 ×3
  diffuse: MeshTexture | null;
  normalMap: MeshTexture | null;
  alpha: "opaque" | "test" | "blend";
  alphaThreshold: number | null;
  doubleSided: boolean;
  effectShader: boolean;        // BSEffectShaderProperty
}
export interface MeshInfo {
  format: "sse" | "le" | "other";
  bsVersion: number;
  blocks: number;
  parts: number;
  vertices: number;
  triangles: number;
  bounds: { min: [number, number, number]; max: [number, number, number] } | null;
  skipped: { type: string; count: number; reason: string }[];
  particlesOnly: boolean;
  hasCollision: boolean;
}
export interface MeshPreview {
  info: MeshInfo;
  geometryUrl: string | null;   // http://dxpreview.localhost/m/<token>.bin (one little-endian buffer); null = nothing to draw
  parts: MeshPart[];
  note: string | null;          // Russian: LE format, other game, particles only, truncated
}

/**
 * Вкладка «BSA/BA2» (design: docs\notes\bsa-ini-design.md).
 * Every .bsa/.ba2 at the root of the game Data, of the enabled and disabled mods of the ACTIVE profile and of
 * Overwrite, with the state the game sees (the INI lists first, then <plugin>.bsa / <plugin> - Textures.bsa of active
 * plugins in load order; the VFS winner of a name is the copy that loads). Browse, search, preview (the dxpreview
 * pipeline of «Виртуальный Data»), integrity check, extraction into a NEW disabled mod or a folder OUTSIDE the build.
 * Nothing here writes an archive; extraction never overwrites a file and never writes into an existing mod or Overwrite.
 * Ids and refs are valid for `generation` (an index build bumps it; old ones answer «список устарел»).
 */
export type ArchiveState =
  | "loaded"        // the game loads it (loadedBy / loadOrder)
  | "not-loaded"    // no active plugin of that name and not in the INI lists
  | "shadowed"      // a same-name copy in a higher mod is the one that loads
  | "disabled-mod"  // in a mod that is off in this profile
  | "other-game";   // BA2, or a BSA version Skyrim SE cannot read (v103/v104 is shown, flagged)

export interface ArchiveCheckSummary {
  checkedAt: string;            // ISO
  ok: boolean;
  errors: number;
  warnings: number;
  stale: boolean;               // the file changed since the check
}

export interface ArchiveRow {
  id: string;
  name: string;                 // «3DNPC.bsa»
  modId: number | null;         // ModRow.id; null = game Data / Overwrite
  origin: string;               // «Interesting NPCs» | «Файлы игры (Data)» | «Overwrite»
  state: ArchiveState;
  loadedBy: string | null;      // "loaded": the plugin, or null = the INI list
  loadOrder: number | null;     // 1-based among loaded archives; a later one wins
  shadowedBy: string | null;    // "shadowed": the mod whose copy loads
  format: "bsa" | "ba2";
  version: number | null;       // 103 | 104 | 105 (BA2: its own version)
  compressed: boolean;          // archive default (flag 0x4)
  embedNames: boolean;          // flag 0x100
  files: number;
  folders: number;
  sizeBytes: number;            // on disk
  sharedEntries: number;        // entries sharing their data with another entry
  scripts: number;              // .pex inside
  hiddenByLoose: number | null; // loaded archives: entries a loose file hides
  problem: string | null;       // Russian. state "not-loaded": the REASON («Не загружается: нет включённого плагина …») — not a fault;
                                // otherwise a real problem (unreadable directory, other game…). Style it by `state`, not by its presence.
  check: ArchiveCheckSummary | null;
}

export interface ArchiveList {
  generation: number;
  profile: ProfileName;
  archives: ArchiveRow[];       // loaded in load order, then the rest by name
  missingInIni: string[];       // named in the INI lists, absent
  building: boolean;
}

export type ArchiveEntryState = "used" | "hidden-by-loose" | "hidden-by-archive" | "unused";
export interface ArchiveEntry {
  name: string;
  path: string;                 // relative to Data, from the directory (never the embedded prefix)
  isFolder: boolean;
  files: number;                // folder: files below; file: 1
  storedBytes: number;          // folder: sum below
  unpackedBytes: number | null; // null until read (compressed entries)
  packed: boolean;
  kind: VDataFileKind | null;
  state: ArchiveEntryState | null; // files only
  winner: VDataWinner | null;   // who the game uses instead, when not "used"
  ref: string | null;           // files: for previewArchiveEntry / extraction
}

export interface ArchivePage {
  generation: number;
  archiveId: string;
  folder: string;               // "" = archive root
  total: number;
  offset: number;
  entries: ArchiveEntry[];      // folders first
}

export interface ArchiveSearchHit { archiveId: string; archive: string; path: string; storedBytes: number; packed: boolean; ref: string }
export interface ArchiveSearchResult { generation: number; total: number; capped: boolean; hits: ArchiveSearchHit[] }

export interface ArchivePreview {
  texture: TexturePreview | null;
  mesh: MeshPreview | null;
  text: string | null;          // .ini .txt .json .psc .xml, first 256 KiB
  note: string | null;          // Russian
}

export type ArchiveProblemKind =
  | "header" | "bounds" | "overlap" | "hash" | "order" | "unpack" | "size" | "checksum" | "prefix" | "shared" | "name";
export interface ArchiveProblem {
  kind: ArchiveProblemKind;
  severity: "error" | "warning" | "info";
  path: string | null;
  text: string;                 // Russian
}
export interface ArchiveCheck {
  archiveId: string;
  summary: ArchiveCheckSummary;
  entries: number;
  unpackedBytes: number;
  checksums: number;            // LZ4 frames with a content checksum that was verified
  problems: ArchiveProblem[];   // at most 500, errors first
  ms: number;
}

export type ExtractTarget =
  | { kind: "new-mod"; name: string }   // created disabled, directly above the archive's mod
  | { kind: "folder"; path: string };   // outside the instance and Stock Game; a new subfolder is made inside it
export type ExtractSelection = { paths: string[] } | "all"; // paths: files or folders of the archive

export interface ExtractPlan {
  archiveId: string;
  files: number;
  unpackedBytes: number;
  target: ExtractTarget;
  resolvedPath: string;         // the folder that will be created
  placement: string | null;     // Russian, new-mod: «выключен, над «Interesting NPCs»»
  alreadyLoose: number;         // files of the selection that already exist loose in the profile
  freeBytes: number;
  blocked: string | null;       // Russian
  warnings: string[];           // Russian
}

export interface ExtractResult {
  files: number;
  bytes: number;
  ms: number;
  path: string;
  modId: number | null;         // new-mod
  skipped: { path: string; reason: string }[];
  cancelled: boolean;
  message: string;              // Russian
}

/**
 * Вкладка «INI» (design: docs\notes\bsa-ini-design.md). Game INIs of the ACTIVE profile (LocalSettings) or of My Games,
 * plugin INIs of active plugins (read-only), and INIs of mods (SKSE\Plugins, MCM\Settings editable on the VFS winner;
 * others read-only). Edits are key-level: set a value (every occurrence of the key in every block of its section), add
 * a missing key, reset to the default; everything else in the file stays byte for byte (encoding, BOM, line ends,
 * comments, order). Writes are refused while the game, MO2 or a DXMod task runs, while a hunt/try-on restore is due
 * (mod configs), for linked or read-only files, and when the file changed since it was read (INI_CHANGED). Each save is
 * a timeline event (kind "ini") that can be undone. Test profiles are never listed.
 */
export type IniFileKind =
  | "game" | "prefs" | "custom"          // Skyrim.ini, SkyrimPrefs.ini, SkyrimCustom.ini
  | "plugin-ini"                          // <active plugin>.ini at the Data root
  | "skse" | "mcm" | "distributor" | "enb" | "other";

export interface IniFileRow {
  id: string;
  name: string;                 // «SSEDisplayTweaks.ini»
  kind: IniFileKind;
  scope: "profile" | "my-games" | "mod" | "overwrite" | "game-data";
  modId: number | null;
  modName: string | null;
  relPath: string;              // relative to the mod / Data; the file name for profile INIs
  path: string;
  editable: boolean;
  readOnlyReason: string | null; // Russian
  overriddenBy: string | null;  // a higher mod's copy of the same path is the one in use
  rewrittenByGame: boolean;     // seen re-saved at a launch (game-writes.json)
  keys: number;
  issues: number;
  encoding: "ascii" | "utf-8" | "ansi" | "utf-16";
  bom: boolean;
  lineEnd: "crlf" | "lf" | "mixed" | "none";
  sizeBytes: number;
}

export interface IniFileGroups {
  generation: number;
  profile: ProfileName;
  localSettings: boolean;
  groups: { title: string; kind: IniFileKind | "profile"; files: IniFileRow[] }[]; // Russian titles
}

export interface IniHint {
  title: string;                // Russian
  text: string;                 // Russian, checked
  type: "bool" | "int" | "uint" | "float" | "string";
  range: { min: number; max: number } | null;
  values: { value: string; label: string }[] | null;
  tags: ("performance" | "graphics" | "gameplay" | "interface" | "audio" | "stability")[];
  caution: string | null;       // Russian, only with two sources
  sources: { title: string; url: string }[];
  checkedOn: string;            // ISO date of the fact check
}

export type IniIssueKind =
  | "duplicate" | "custom-wins" | "plugin-overrides" | "prefs-wins" | "unknown-key" | "maybe-typo"
  | "wrong-section" | "type" | "range" | "missing-archive" | "inline-comment" | "protected";
export interface IniIssue { kind: IniIssueKind; severity: "warning" | "info"; text: string } // Russian

export interface IniChainLink { file: string; source: string; value: string; wins: boolean; uncertain: boolean } // source: «Skyrim.ini профиля», «мод «NAT-ENB»»

export interface IniEntry {
  section: string;
  key: string;                  // as written
  value: string;                // as written (inline comment excluded)
  line: number;                 // 1-based, first occurrence
  occurrences: number;          // > 1 = duplicate
  inlineComment: string | null;
  authorComment: string | null; // comment lines right above the key (mod INIs)
  effective: { value: string; decidedBy: string; chain: IniChainLink[] } | null; // game keys only
  default: { value: string; source: string } | null; // «Skyrim_Default.ini», «проверенная подсказка»
  differsFromDefault: boolean | null;
  hint: IniHint | null;
  issues: IniIssue[];
  protected: string | null;     // Russian: why DXMod/MO2 need it
  keyBindingId?: string | null; // «Карта клавиш»: a known key → «Клавиша: F1 · открыть на карте клавиш»
}

export interface IniDocument {
  file: IniFileRow;
  sha256: string;               // send back with edits
  sections: { name: string; line: number; keys: number; duplicate: boolean }[];
  entries: IniEntry[];
  text: string | null;          // the whole file for the read-only view (≤ 1 MiB)
}

export type IniEdit =
  | { op: "set"; section: string; key: string; value: string }
  | { op: "add"; section: string; key: string; value: string }   // a key the file does not have
  | { op: "reset"; section: string; key: string };              // = set the known default

export interface IniSavePlan {
  fileId: string;
  changes: { section: string; key: string; from: string | null; to: string; effectiveAfter: string | null }[];
  noEffect: string[];           // Russian: keys whose new value the game will not use (overridden), with who wins
  undo: string;                 // Russian: «снимок «Машины времени»» | «копия в истории DXMod»
  changedOnDisk: boolean;       // sha256 differs: the edits are re-applied to the new file (see `rebased`)
  rebased: { section: string; key: string; theirs: string; yours: string }[];
  blocked: string | null;       // Russian
  warnings: string[];           // Russian
}

export interface IniPresetDiff {
  preset: "low" | "medium" | "high" | "ultra";
  rows: { section: string; key: string; preset: string; current: string | null; effective: string | null }[];
}

/**
 * «Карта клавиш» (design: docs\notes\keymap-design.md). Every key binding DXMod can see for the ACTIVE profile:
 * the game's controlmap.txt (VFS winner, or <My Games>\ControlMap_Custom.txt when present), MCM Helper keymaps
 * (config.json + MCM\Settings\<mod>.ini + the global MCM\Settings\keybinds.json) and hotkeys of SKSE plugins in
 * INI / JSON / TOML files described by DXMod's checked key schema. Codes use SKSE's numbering: keyboard = DirectInput
 * scan code 1–255, mouse 256–265, gamepad 266–281; values written as Windows VK codes, names, indexes or flags are
 * converted on read and written back in the file's own notation. Conflicts = same chord, both active, overlapping
 * contexts. Classic SkyUI MCM keys live in the save: listed in `invisible`, never guessed. Rebinding of INI-held keys
 * goes through the INI tab's writer (same refusals, INI_CHANGED, «Машина времени» event kind "ini", undo).
 * Stage A: JSON / TOML keys, creating a missing MCM Helper user file and keybinds.json are read-only.
 * The keyboard layout (full / TKL) and the legend (EN / RU / both) are UI preferences, not in the core.
 */
export type KeyDevice = "keyboard" | "mouse" | "gamepad";
export type KeyModifier = "ctrl" | "shift" | "alt";
export interface KeyChord { device: KeyDevice; code: number; mods: KeyModifier[] }

export type KeySource = "game" | "mcm-helper" | "mcm-keybind" | "skse-ini" | "json" | "toml" | "copy" | "possible";
export type KeyReliability = "exact" | "schema" | "possible" | "save-default";
export type KeyCodeSystem = "dik" | "vk" | "name" | "mouse-index" | "flag" | "enum" | "list" | "combo" | "game";
export type KeyTrigger = "press" | "hold" | "double" | "modifier";
export type KeyContext =
  | "gameplay" | "global" | "menu" | "inventory" | "favorites" | "magic" | "map" | "console" | "mcm" | "dialogue"
  | "wheel" | "photo" | "scene" | "furniture" | "other" | "unknown";

export interface KeyBinding {
  id: string;                    // stable: "g|<context>|<event>", "m|<mod>|<rel>|<section>|<key>", "k|<mod>|<id>", "j|<mod>|<rel>|<path>"
  owner: string;                 // «Wheeler» | «Игра»
  modId: number | null;
  action: string;                // Russian title from the schema / MCM text, else the setting name
  setting: string;               // «[InputBindings.MKB] toggleWheel» | «iHotkey:General» | «Activate»
  source: KeySource;
  reliability: KeyReliability;
  file: { id: string | null; path: string; relPath: string; line: number | null; sha256: string } | null; // id = INI tab file id
  raw: string;                   // as written: «0x67», «F1», «17, 16, 123», «-1»
  codeSystem: KeyCodeSystem;
  chords: KeyChord[];            // [] = unbound; several = alternatives
  trigger: KeyTrigger;
  contexts: KeyContext[];
  active: boolean;
  inactiveReason: string | null; // Russian: «[OSD] Enable = false»
  editable: boolean;
  readOnlyReason: string | null; // Russian (the INI writer's refusal, «в сейве», «формат JSON — в следующем обновлении»…)
  rewrittenByGame: boolean;
  overriddenCopies: string[];    // mods whose copies of this file lose
  ignoresConflicts: boolean;     // MCM Helper "ignoreConflicts": true
  note: string | null;           // Russian
}

export type KeyConflictSeverity = "conflict" | "overlap" | "info";
export interface KeyConflict {
  id: string;                    // hash of the chord + the binding ids (an ignore survives until one of them changes)
  chord: KeyChord;
  contexts: KeyContext[];
  severity: KeyConflictSeverity;
  bindings: string[];            // KeyBinding.id
  text: string;                  // Russian, with the reason
  ignored: boolean;
}

export interface KeyInvisibleMod {
  mod: string;
  modId: number | null;
  kind: "classic-mcm" | "papyrus" | "save-global";
  text: string;                  // Russian: where to change it in game
  defaults: KeyBinding[];        // reliability "save-default", from a defaults file when one exists (OStim)
}

export interface KeyMap {
  generation: number;
  profile: ProfileName;
  game: { source: string; custom: boolean };      // «Skyrim - Interface.bsa» | «ControlMap_Custom.txt»
  bindings: KeyBinding[];        // game + mods, every device
  possible: KeyBinding[];        // heuristic candidates, not on the keyboard until confirmed
  conflicts: KeyConflict[];
  invisible: KeyInvisibleMod[];
  missingKeys: { chord: KeyChord; label: string; bindings: string[] }[]; // F13–F24 and the like
  stats: { bindings: number; mods: number; conflicts: number; overlaps: number; invisibleMods: number; numpad: number };
  building: boolean;
}

export interface KeyRebindPlan {
  bindingId: string;
  from: string;                  // «F1»
  to: string;                    // «F6» | «не назначена»
  fileChanges: { file: string; line: number | null; before: string; after: string }[]; // raw values, file notation
  newConflicts: KeyConflict[];
  resolved: string[];            // KeyConflict.id that disappear
  takesEffect: string;           // Russian: «при следующем запуске игры…»
  undo: string;                  // Russian (from the INI writer's plan)
  blocked: string | null;        // Russian
  warnings: string[];            // Russian
}

/**
 * «Склад без дублей» (design: docs\notes\dedup-store-design.md). Identical files of different mods (and inside one mod)
 * stored once on disk through NTFS hard links, inside the instance's mods folder only. Policy (defaults): assets the game
 * only reads (textures, meshes, animations, sounds, scripts, archives, interface files, SKSE DLLs) ≥ 64 KiB. Never:
 * generator outputs and the paths they provide, configs and logs, plugins, meta.ini, Root\, SKSE\Plugins data, MCM\,
 * Overwrite, Stock Game, folders outside mods\. BodySlide shape data (CalienteTools\) only on request. A copy is replaced
 * only after a byte compare under a write-denying handle; every step is journalled and survives a power cut; everything
 * can be split back. Linked files are read-only by default, so programs that rewrite files in place fail instead of
 * changing every copy. Scanning reads files only; applying and splitting refuse while the game, MO2 or a tool runs.
 */
export type DedupKind =
  | "textures" | "meshes" | "animations" | "sounds" | "scripts" | "archives" | "interface" | "code" | "bodyslide";
export type DedupSkipReason =
  | "generator-output" | "generator-target" | "overwrite" | "root" | "config" | "plugin" | "tool-data"
  | "bodyslide-off" | "small" | "attributes" | "security" | "other-volume" | "in-use" | "changed" | "link-limit";

export interface DedupMember {
  modId: number | null;         // ModRow.id; null = a folder in mods\ that is not in the list
  mod: string;                  // folder name
  path: string;                 // relative to the mod folder, "\" separators, on-disk spelling
  enabled: boolean;             // in the active profile
  wins: boolean;                // the copy the game uses at this path in the active profile
  keeper: boolean;              // the file whose data stays (DxApi chooses: highest-priority enabled copy)
  linked: boolean;              // already shares the keeper's data
}

export type DedupGroupState =
  | "candidate"                 // identical copies, not linked yet
  | "linked"                    // all members share one file
  | "partial"                   // some members skipped (see skipped) or chunked at 1000 links
  | "changed"                   // the shared file was rewritten in place (see getDedupChanges)
  | "split";                    // split back by the user

export interface DedupGroup {
  id: string;                   // "<16 hex of BLAKE3>-<size>", stable across scans
  sizeBytes: number;
  copies: number;
  savingBytes: number;          // what linking frees now ((copies − 1) × size, minus what is already linked)
  kind: DedupKind;
  samePath: boolean;            // every copy at the same relative path (conflict copies)
  insideOneMod: boolean;
  state: DedupGroupState;
  members: DedupMember[];       // capped at 50 in plan lists; getDedupGroup returns all
  membersTotal: number;
  skipped: { mod: string; path: string; reason: DedupSkipReason }[];
  note: string | null;          // Russian risk note (facegen, OAR, BodySlide set, disabled mods)
}

export interface DedupScan {
  state: "idle" | "scanning" | "paused" | "ready" | "error";
  startedAt: string | null;     // ISO
  finishedAt: string | null;
  progress: number | null;      // 0..1
  filesSeen: number;            // eligible files after the policy filter
  filesHashed: number;          // this scan (the rest came from the cache)
  bytesRead: number;
  durationMs: number | null;
  message: string | null;       // Russian, on error or pause («Игра запущена — поиск продолжится после неё»)
}

export interface DedupPlanOptions {
  minSizeBytes?: number;        // default 65536; 4096 … 16 MiB
  kinds?: DedupKind[];          // default: all except "bodyslide"
  mods?: number[] | null;       // only groups touching these mods (ModRow.id); null = all
  includeDisabledMods?: boolean;// default true
}

export interface DedupPlan {
  scannedAt: string;            // ISO of the scan the plan comes from
  options: Required<DedupPlanOptions>;
  groups: number;
  files: number;
  savingBytes: number;          // freed by applying the whole plan
  alreadyLinkedBytes: number;   // saved earlier and still linked
  samePathBytes: number;
  differentPathBytes: number;
  insideOneModBytes: number;
  byKind: { kind: DedupKind; groups: number; files: number; savingBytes: number }[];
  byMod: { modId: number | null; mod: string; files: number; savingBytes: number }[]; // top 200, equal share per copy
  leftOut: { reason: DedupSkipReason; files: number; bytes: number }[];               // what the policy keeps out
  top: DedupGroup[];            // ≤ 200 biggest savings
  freeSpaceBytes: number;       // on the mods volume
  volume: string;               // e.g. "D:\\"
  warnings: string[];           // Russian
}

export interface DedupResult {
  op: "apply" | "split";
  groups: number;
  files: number;                // linked / split
  bytes: number;                // freed (apply) / used again (split)
  skipped: { groupId: string; mod: string; path: string; reason: DedupSkipReason; detail: string }[];
  interrupted: boolean;         // cancelled or stopped by a refusal; what is done stays done
  durationMs: number;
  message: string;              // Russian summary
}

export interface DedupChange {
  groupId: string;
  detectedAt: string;           // ISO
  path: string;                 // a representative path
  sizeBefore: number;
  sizeAfter: number;
  writtenAt: string | null;     // ISO, the new write time
  writtenVia: { mod: string; path: string; how: "vfs-winner" | "directory-entry" | "tool" } | null; // null = unknown
  members: DedupMember[];
  restorable: { mod: string; path: string; archive: string }[]; // members whose old content is in a download archive (hash checked)
}

export interface DedupStatus {
  state: "idle" | "scanning" | "applying" | "splitting" | "checking" | "recovering" | "blocked";
  blockedReason: string | null; // Russian: game / MO2 / tool running, recovery pending
  linkedGroups: number;
  linkedFiles: number;
  savedBytes: number;           // on disk now (from links.json, after the last check)
  availableBytes: number | null;// what the last plan could still free; null = never scanned
  changes: number;              // unresolved in-place changes
  protect: boolean;             // read-only protection of linked files
  lastScanAt: string | null;
  lastCheckAt: string | null;
  journalPending: boolean;
  scan: DedupScan | null;
  keptBytes?: number;           // dxmod\dedup\kept\: new contents saved before a restore-from-archive (cleaned after 30 days once resolved)
}

/**
 * «Примерочная» (design: docs\notes\try-on-design.md).
 * A mod is «tried on»: the game runs with it in a separate profile «DXMod — Примерочная», a copy of the active profile
 * with the try-on set applied. The user's profile, saves, INIs, mod folders and Overwrite are never written until
 * «Оставить». What can be tried (v1): an installed mod that is disabled in the active profile, or an archive (FOMOD
 * included) that DXMod unpacks into its own folder outside mods\. The set may also enable disabled mods the tried mod
 * needs and disable enabled mods it replaces («вместо»: variants, ENB presets, a full-plugin slot) — for the try-on only.
 * Isolation: the run sees a COPY of Overwrite (the real one is not mapped), its own saves (one save copied in) and INIs,
 * an isolated Root deploy (files copied, the game folder put back); files the game rewrites in place inside mods
 * (SKSE\Plugins / MCM\Settings configs and the ones it was seen rewriting before) are backed up before each run and put
 * back after it. After the game: keepTryOn writes the set into the real profile like an install / enable (profile
 * backup + timeline event), optionally copying the try-on saves and the settings files the mod created; discardTryOn
 * changes nothing in the real profile and moves the try-on saves and new files to dxmod\replaced\tryon. Every step is
 * journalled (<instance>\dxmod\tryon\tryon.json) and survives a power cut. One try-on at a time; never during a hunt.
 */
export type TryOnSource =
  | { kind: "mod"; modId: number }                                     // ModRow.id of a disabled mod of the active profile
  | { kind: "archive"; archive: string; fomodSession: string | null } // a FOMOD session in kind "done", or null for a simple layout
  | { kind: "update"; archive: string; fomodSession: string | null; modId: number }; // «Безопасное обновление» part 4: the archive as a NEW VERSION of the installed mod `modId` (see TryOnUpdate)
// MO2 parity part 3 stage 2: a BAIN archive is not tried on yet — planTryOn refuses it in Russian («Пакет BAIN пока нельзя примерить…»).

/** «Безопасное обновление» part 4 «Примерить обновление» (source kind "update"). In the try-on profile the staged new version
 *  takes the installed mod's place in the mod order (its plugins the old plugins' places, a renamed plugin by its stem) and the
 *  installed mod is off for the try-on — a fixed «instead» item, not a suggestion; `installedAs` is null; startTryOn needs no
 *  `instead` for it. keepTryOn = the installer's «Заменить» of that mod from the staged files (the try-on's FOMOD choices or the
 *  plain plan): the old folder to dxmod\replaced, place / on-off / the user's meta.ini fields kept, `pluginRenames`, the update
 *  batch, the FOMOD choices recorded, one timeline "update" event; saves / files carried as for any keep. Keep refuses when the
 *  installed mod is gone or renamed since the start (Russian reason). discardTryOn as usual: the real profile is untouched. */
export interface TryOnUpdate {
  modId: number;                // the installed mod (ModRow.id in the active profile)
  name: string;                 // its folder
  displayName?: string;         // its name as the mod list shows it (absent on an older core: use `name`)
  versionFrom: string | null;   // its meta.ini version
  versionTo: string | null;     // the archive's version (as planModUpdate finds it)
}

export type TryOnRole = "tried" | "requirement" | "instead";           // instead = an enabled mod turned OFF for the try-on

export interface TryOnItem {
  role: TryOnRole;
  name: string;                 // mod folder name (archive: the staged name)
  displayName: string;
  modId: number | null;         // ModRow.id in the active profile; null for a staged archive
  staged: boolean;              // unpacked by DXMod outside mods\
  placement: string;            // Russian: «На своём месте, раздел «Интерфейс»», «Раздел «Анимации», после «X»»
  plugins: { name: string; light: boolean; loadIndex: string | null; after: string | null }[]; // in the try-on load order
  hasRoot: boolean;
  sizeBytes: number;
}

export interface TryOnSuggestion {
  role: "requirement" | "instead";
  modId: number;
  name: string;
  reason: string;               // Russian: «нужен как мастер X.esp», «перекрывает 96 % его файлов», «освобождает полный слот»
  checked: boolean;             // DXMod's default
}

export interface TryOnGenerator {
  tool: "pandora" | "bodyslide" | "synthesis" | "lod";
  need: "needed" | "maybe";
  text: string;                 // Russian, with counts
  build: { estimateSec: number | null; blocked: string | null } | null; // v1: pandora only; null = no try-on build offered
  built: boolean;               // a try-on build exists and the try-on launches use it
}

export interface TryOnPlan {
  source: TryOnSource;
  title: string;                // the tried mod's display name
  items: TryOnItem[];           // with the suggestions applied as checked
  suggestions: TryOnSuggestion[];
  installedAs: { modId: number; name: string; enabled: boolean; version: string | null } | null; // archive of an installed Nexus mod + version (null for kind "update")
  update?: TryOnUpdate | null;  // part 4: kind "update"
  issues: PreflightIssue[];     // only what the set adds to the active profile's report
  generators: TryOnGenerator[];
  slots: PluginLimits;          // in the try-on load order
  saves: SaveSummary[];         // the active profile's saves, newest first
  defaultSave: string | null;   // SaveSummary.file, newest by time; null = no saves
  needsBytes: number;           // Overwrite copy + seed save + unpacked archive
  freeBytes: number;
  blocked: string | null;       // Russian: why it cannot start now
  warnings: string[];           // Russian
}

export interface TryOnOptions {
  source: TryOnSource;
  save: string | null;          // SaveSummary.file to copy in; null = new game
  requirements: number[];       // ModRow.id of disabled mods enabled for the try-on
  instead: number[];            // ModRow.id of enabled mods disabled for the try-on
  pandora: boolean;             // build a try-on Pandora output before the first launch (≈ 50 s)
}

export interface TryOnRun {
  n: number;
  at: string;                   // ISO
  durationMs: number | null;
  outcome: "ok" | "crash" | "running" | "unknown";
  eventId: string | null;       // timeline game event (under the try-on profile)
  crashId: string | null;       // CrashReport.id
  note: string | null;          // Russian: guard notes, an unseen end, Steam
}

export interface TryOnCrash {
  crashId: string;
  time: string;
  signature: string;
  probableCause: string | null;
  suspects: CrashSuspect[];     // mapped against the try-on set (`mod` can be the tried mod)
  setSuspected: boolean;        // a suspect belongs to the try-on set
  seenBefore: { count: number; last: string } | null; // the same signature in crashes outside try-ons
}

export interface TryOnFile {
  path: string;                 // relative to Overwrite
  bytes: number;
  kind: "settings" | "cache" | "log" | "save-data" | "other";
  changed: boolean;             // false = new in the run; true = an existing Overwrite file the run changed (never carried over)
  suggested: boolean;           // preselected for carry-over
}

export type TryOnPhase =
  | "idle" | "preparing" | "ready" | "launching" | "running" | "deciding" | "keeping" | "discarding" | "recovering";

export interface TryOnState {
  active: boolean;
  id: string | null;
  phase: TryOnPhase;
  title: string | null;
  profile: string | null;       // «DXMod — Примерочная»
  realProfile: string | null;
  items: TryOnItem[];
  save: string | null;          // seed save file name; null = new game
  runs: TryOnRun[];
  playedMs: number;
  newSaves: SaveSummary[];      // made during the try-on (in the try-on profile)
  files: TryOnFile[];           // ≤ 200 of the run's new / changed Overwrite files; total in filesTotal
  filesTotal: number;
  generators: TryOnGenerator[];
  crash: TryOnCrash | null;     // the newest crash of a try-on run
  guardNotes: string[];         // Russian: mod files the game rewrote in place and DXMod put back / could not put back
  baseChanged: boolean;         // the real profile's lists changed since the start
  message: string;              // Russian: what to do now
  startedAt: string | null;
  recovery: string | null;      // Russian, while an interrupted try-on is settled or a keep is finished
  update?: TryOnUpdate | null;  // part 4: the running try-on is an update of an installed mod («Оставить обновление»)
}

export interface TryOnKeepPlan {
  changes: string[];            // Russian lines: what the real profile gets
  name: string | null;          // archive: the folder name in mods\
  nameTaken: boolean;
  section: string | null;       // archive: the section it goes to (created if missing, as an install)
  saves: { file: string; target: string }[]; // try-on save → its name in the real profile
  files: TryOnFile[];           // carry-over candidates (new files only)
  blocked: string | null;
  warnings: string[];
}

export interface TryOnKeepOptions {
  copySaves: string[];          // TryOnState.newSaves[].file
  carryFiles: string[];         // TryOnFile.path; a file that exists in the real Overwrite is never replaced
  name?: string;                // archive: the folder name in mods\
  section?: string | null;      // archive: like InstallRequest.section
}

export interface TryOnResult {
  ok: boolean;
  message: string;              // Russian summary
  eventId: string | null;       // timeline event under the real profile
  archived: string | null;      // dxmod\replaced\tryon\<…>
  state: TryOnState;
  install?: InstallResult | null; // part 4: an update kept = the replace's result (pluginRenames, updateBatch…); null otherwise
}

export interface TryOnHistoryItem {
  id: string;
  title: string;
  startedAt: string;
  endedAt: string | null;
  decision: "kept" | "discarded" | "interrupted";
  runs: number;
  playedMs: number;
  crashes: number;
  archived: string | null;
}

export type HuntOutcome = "crash" | "no-crash" | "unsure";

export interface HuntStep {
  step: number;
  disabled: string[];           // candidate mods disabled in this step (plus their dependents)
  outcome: HuntOutcome | null;  // null while waiting
  detected: HuntOutcome | null; // what DXMod saw itself (a crash log with the same signature, an ok session)
  at: string;
}

export interface HuntState {
  active: boolean;
  signature: string | null;     // the crash group being hunted (null = any crash)
  profile: string | null;       // the test profile name
  save: string | null;          // the test save copied into the test profile
  candidates: string[];         // mods still suspected
  cleared: string[];            // mods proven innocent
  step: number;
  stepsLeftEstimate: number;    // ceil(log2(candidates)) + room for unsure answers
  current: HuntStep | null;
  history: HuntStep[];
  culprit: string[] | null;     // found: one mod, or a minimal set (two mods that only crash together)
  message: string;              // Russian: what to do now
}

export interface HuntOptions {
  signature: string | null;
  candidates: "since-last-good" | "suspects" | "all-enabled";
  save: string | null;          // a SaveSummary.file to copy into the test profile; null = none
}

/**
 * «Машина времени»: a timeline of the build.
 *
 * Every change DXMod makes is recorded as an event together with a snapshot of the profile state
 * after it: install, update, uninstall, enable/disable, order, plugins, sort, tool run, preflight
 * fix, starter pack, restore. Changes made outside DXMod (MO2, by hand) are found on open and
 * recorded as "external". Game sessions are events too, marked «игра работала нормально» or «вылет».
 *
 * A snapshot holds:
 * - the profile lists (modlist / plugins / loadorder / lockedorder);
 * - the profile INIs;
 * - `settings.ini`;
 * - the mod set with versions.
 * It never holds the mod files themselves. Snapshots are stored content-addressed, so identical
 * files are kept once. They live in `<instance>\dxmod\timeline\`.
 *
 * A restore brings the lists and INIs back, disables mods installed after the snapshot (it never
 * deletes them), and brings removed or replaced mods back from `dxmod\replaced` or from their
 * archive when possible. A restore is itself an event, so it can be undone.
 */
export type TimelineEventKind =
  | "install" | "update" | "uninstall" | "enable" | "disable" | "order" | "plugins" | "sort"
  | "tool" | "preflight-fix" | "starter" | "restore" | "external" | "game" | "manual" | "dedup" | "try-on" | "ini" | "recipe"
  | "edit";                     // list edits of the MO2 parity part 1: rename, separators, empty mod, mod copies

export interface TimelineGame {
  exe: string;                  // executable title
  durationMs: number | null;
  outcome: "ok" | "crash" | "running" | "unknown"; // crash = a new crash log appeared during the session
  crashLog: string | null;      // path of that log
  pulse?: PulseBadge | null;    // «Пульс Papyrus» of this session, when known
  tryOn?: string | null;        // «Примерочная»: the try-on title of this session
}

export interface TimelineEvent {
  id: string;
  at: string;                   // ISO
  kind: TimelineEventKind;
  title: string;                // Russian, e.g. «Установлен «Improved Camera SE»», «Игра: 41 мин, без вылета»
  detail: string | null;        // Russian, short summary of what changed
  snapshotId: string | null;    // the state after this event (null for game events)
  game: TimelineGame | null;    // for kind "game"
  pinned: boolean;              // kept forever (e.g. «рабочая сборка»)
  label: string | null;         // user label for pinned snapshots
  regen?: { tool: RegenTool; result: "ok" | "failed" | "interrupted"; reasons: number } | null; // a rebuild by «Автоперегенерация»
  fileEdits?: { path: string; label: string; undoable: boolean }[]; // kind "ini": INIs of mods / Overwrite / My Games edited (profile INIs are in the snapshot)
}

export interface SnapshotDiff {
  from: string;                 // snapshot id
  to: string;                   // snapshot id or "current"
  modsAdded: string[];
  modsRemoved: string[];
  modsEnabled: string[];
  modsDisabled: string[];
  modsUpdated: { mod: string; from: string | null; to: string | null }[];
  modsMoved: number;            // priority changes (count; the UI shows it as a number)
  modsRenamed?: { from: string; to: string }[];   // renamed mod folders (renameMod / renameSeparator); absent when none
  pluginsAdded: string[];
  pluginsRemoved: string[];
  pluginsEnabled: string[];
  pluginsDisabled: string[];
  pluginsMoved: number;
  iniChanged: string[];         // file names, e.g. "Skyrim.ini", plus "settings.ini"
  identical: boolean;
}

export interface RestorePlan {
  snapshotId: string;
  diff: SnapshotDiff;           // current → target
  modsToDisable: string[];      // installed after the snapshot: disabled, never deleted
  modsToBringBack: { mod: string; from: "replaced" | "archive" | "missing" }[]; // removed or replaced since; "missing" = cannot be restored
  warnings: string[];           // Russian
  blocked: string | null;       // Russian reason when a restore is impossible right now (MO2 or the game running)
}

/**
 * «Рецепты», stage A «Сравнение» (`docs\notes\recipes-design.md` §5 A): two states of the build
 * side by side. Read-only. A side is a profile as it is now (any profile of the instance, not
 * only the active one) or a «Машина времени» snapshot of any profile; stage B adds a recipe file.
 *
 * Rules:
 * - a mod is "in" a side when its line is in that side's `modlist.txt` or, when the side knows
 *   the mods folder (a profile now, a snapshot with a mod set), when its folder is there without
 *   a line — MO2 shows such a mod disabled at the end of the list, and so does this comparison
 *   (separators and the game's own entries are not mods here). `modsAdded` / `modsRemoved` = only on the right /
 *   only on the left; `modsEnabled` / `modsDisabled` = on both sides, enabled on the right only /
 *   on the left only. Profiles share the mods folder, so between two profiles the difference is
 *   mostly enabled / disabled, which is how it is shown;
 * - order: over the mods on both sides, `modsMoved` lists the mods that changed place, the
 *   fewest of them (the mods outside the longest common order), each with its section before
 *   and after; plugins likewise over `plugins.txt` / `loadorder.txt`;
 * - versions: the snapshot's mod set or, for a profile now, `meta.ini` `version`;
 * - INI: the profile INIs and `settings.ini`, compared per section and key.
 */
export type CompareSide =
  | { kind: "profile"; profile: string }          // the profile as it is on disk now
  | { kind: "snapshot"; snapshotId: string };     // a «Машина времени» snapshot (TimelineEvent.snapshotId)

export interface CompareSnapshotOption {
  snapshotId: string;
  eventId: string;
  profile: string;
  at: string;                   // ISO
  title: string;                // the event's title (Russian)
  pinned: boolean;
  label: string | null;         // the user's label of a pinned snapshot
}

export interface CompareSources {
  activeProfile: string;
  profiles: { name: string; mods: number; enabled: number }[];   // DXMod's test profiles («DXMod — …») left out
  snapshots: CompareSnapshotOption[];                              // every profile, newest first, at most 500
}

export interface CompareSideInfo {
  side: CompareSide;
  title: string;                // Russian: «Профиль «V5.4 LORE» сейчас», «Снимок 24.11 14:03 — Установлен «X»»
  profile: string;
  at: string | null;            // ISO for a snapshot; null = now
  mods: number;                 // mods of the side (no separators): lines of its modlist plus folders without a line (disabled)
  enabled: number;
  plugins: number;              // enabled plugins
}

export interface ModMove {
  mod: string;
  from: number;                 // the priority the «Моды» screen shows on the left side (0-based, «0042» there)
  to: number;                   // … on the right side
  fromSection: string | null;   // the separator it sits under (name without «_separator»); null = none
  toSection: string | null;
}

export interface PluginMove {
  plugin: string;
  from: number;                 // 0-based place in the load order on the left side (Skyrim.esm = 0), as MO2's plugin priority
  to: number;
}

export interface IniKeyChange {
  section: string;
  key: string;
  left: string | null;          // null = no such key on that side
  right: string | null;
}

export interface BuildCompare {
  left: CompareSideInfo;
  right: CompareSideInfo;
  modsAdded: string[];
  modsRemoved: string[];
  modsEnabled: string[];
  modsDisabled: string[];
  modsUpdated: { mod: string; from: string | null; to: string | null }[];
  modsMoved: ModMove[];
  pluginsAdded: string[];
  pluginsRemoved: string[];
  pluginsEnabled: string[];
  pluginsDisabled: string[];
  pluginsMoved: PluginMove[];
  ini: { file: string; changes: IniKeyChange[] }[];   // only files with changes; "settings.ini" included
  identical: boolean;
  notes: string[];              // Russian, e.g. «Разные профили: папка модов общая, поэтому разница — в основном включено / выключено»
  ms: number;
}

/**
 * «Рецепты», stage B «Экспорт рецепта» (`docs\notes\recipes-design.md` §5 B, the user's decisions §6):
 * a profile as a recipe file `<name>.dxrecipe` — a zip with `recipe.json` (schema in the note,
 * appendix П1), the user's own files and the file prints of the linked mods. OFFLINE: no Nexus
 * request is made (the user chose «Экспорт без сети»; exact file ids, «deleted / archived» and
 * 18+ are stage C). The build is only read; the recipe is written where the user chooses.
 *
 * Scope:
 * - "full": every mod of the profile;
 * - "addon" (the user's choice «По дате установки»): the mods whose folders appeared after the base
 *   day — by default the day most mod folders appeared (the authored build unpacked: 31.10, 3 359
 *   mods on the user's build) — plus `include`, minus `exclude`. The other mods are written as
 *   `base` (the player has them from the base build): the recipe still carries the whole order,
 *   the enabled state and the plugin order, but no source for them. A later mod the user took out
 *   (`exclude`, stronger than `include`) is `cls` "base" with the decision "leave-out" and is not in
 *   the recipe at all. `baseName` tells the player which build to install first.
 *
 * Every mod gets a class and a default decision; nothing of someone else's is bundled by default:
 * - "nexus": it has a Nexus page (the installed-mod page helper) → "link": mod id, file id when
 *   known (meta.ini `[installedFiles]`, the download's `.meta`), archive name, version;
 * - "generated": a generator's output (DynDOLOD, LodGen, TexGen, xLODGen, Grass Cache, BodySlide,
 *   Pandora, Nemesis, Synthesis, PGPatcher, «Автоперегенерация» output mods) → "rebuild"; when only
 *   the folder name says so (a guess, noted in the row) the user may also pick "manual" or "bundle";
 * - "game": only the game's own content (Creation Club / Anniversary Edition files) → "requirement";
 * - "dxmod": made by DXMod («DXMod - …») → "dxmod" (the player's DXMod makes it again);
 * - "other-site": no Nexus page, meta.ini `url` of another site → "manual" with that link;
 * - "unknown": no page, no url → "manual" without a link until the user gives one, or marks it
 *   "bundle" («Мой — положить целиком») or "leave-out";
 * - "base": an addon's base mod → "base".
 *
 * Warnings (never blocking): foreign copies inside a bundled mod (files byte-equal to a Nexus mod's,
 * by the «Склад без дублей» index); edited files inside a linked mod (changed after its install,
 * «не перенесутся — патчи-разницы позже»); in BOTH scopes, a mod that is not `base`, has no Nexus page
 * and appeared on or before the detected base day is the authored build's («нужно разрешение автора»,
 * louder when it is bundled); a link-less "manual" mod; what the check of copies did not cover.
 *
 * FOMOD: since stage B DXMod records the choices of every FOMOD install
 * (`<instance>\dxmod\fomod-choices.json`, by mod folder); recorded choices go into the recipe,
 * other linked mods carry their file print for the player's DXMod to match (stage D).
 */
export type RecipeScope = "full" | "addon";
export type RecipeModClass = "nexus" | "generated" | "game" | "dxmod" | "other-site" | "unknown" | "base";
export type RecipeModDecision = "link" | "bundle" | "manual" | "rebuild" | "requirement" | "dxmod" | "base" | "leave-out";

export interface RecipeExportOptions {
  profile: string;
  scope: RecipeScope;
  baseDay: string | null;                         // "YYYY-MM-DD" for "addon"; null = the detected day
  include: string[];                              // mod folders put into the addon by hand
  exclude: string[];                              // mod folders taken out of the addon by hand
  decisions: Record<string, RecipeModDecision>;   // by mod folder: the user's decision (must be one of the row's `choices`)
  manualLinks: Record<string, string>;            // by mod folder: the link of a "manual" mod
  files: Record<string, number>;                  // by mod folder: the Nexus file id the user picked (stage C); stronger than what is found
  onlyEnabled: boolean;                           // disabled mods default to "leave-out"
  profileIni: boolean;                            // the profile INIs go into the recipe (default true)
  overwrite: boolean;                             // Overwrite goes into the recipe (default false)
  name: string;                                   // the recipe's name, e.g. «Моя сборка — дополнение»
  baseName: string;                               // "addon": the base build the player installs first, e.g. «TrueAE V5.4»; "" = not named (a warning)
  author: string;
  version: string;                                // e.g. "1.0"
}

export interface RecipeModRow {
  mod: string;                                    // folder name
  priority: number;                               // as the «Моды» screen shows it
  section: string | null;
  enabled: boolean;
  cls: RecipeModClass;
  decision: RecipeModDecision;                    // in effect: the user's, else the default
  defaultDecision: RecipeModDecision;
  choices: RecipeModDecision[];                   // what the user may pick for this mod
  nexus: {
    modId: number;
    fileId: number | null;
    fileIdFrom: "installed-files" | "download-meta" | null;
    fileName: string | null;                      // the archive's name (meta.ini installationFile)
    version: string | null;
  } | null;
  url: string | null;                             // meta.ini url (or the user's manual link)
  installedAt: string | null;                     // ISO: when the folder appeared
  bytes: number;
  files: number;
  fomod: "recorded" | "none";
  foreignCopies: { files: number; bytes: number; examples: { file: string; sameAs: string }[] } | null;   // sameAs = «<mod>\<file>»
  editedFiles: { files: number; examples: string[] } | null;
  notes: string[];                                // Russian
}

export interface RecipeExportPlan {
  profile: string;
  scope: RecipeScope;
  baseDay: string | null;                         // in use for "addon"
  detectedBaseDay: string | null;
  days: { day: string; mods: number }[];          // mod folders that appeared per day, the most first (≤ 12)
  game: { runtime: string | null; needsAnniversary: boolean };
  rows: RecipeModRow[];                           // every mod of the profile in priority order (separators left out)
  totals: { cls: RecipeModClass; mods: number; bytes: number }[];
  decided: { decision: RecipeModDecision; mods: number; bytes: number }[];
  linklessManual: number;                         // "manual" mods without a link
  bundleBytes: number;                            // the user's own files going into the recipe
  overwriteBytes: number;
  plugins: number;                                // plugins in the recipe's load order
  warnings: string[];                             // Russian
  ms: number;
}

export interface RecipeExportResult {
  path: string;
  bytes: number;
  mods: number;                                   // lines in the recipe
  counts: { decision: RecipeModDecision; mods: number }[];
  nexusPage: string;                              // BBCode for the Nexus page: what the recipe needs, with links
  warnings: string[];                             // Russian
  ms: number;
}

/**
 * «Рецепты», stage C «Проверка перед публикацией» (`docs\notes\recipes-design.md` §5 C): are the
 * linked files of an export still on Nexus, and which file exactly is meant. ONLINE, and only by the
 * user's press («Проверить на Nexus»): API v2 with the user's key, at most 40 requests per press
 * (the user: «До 40 на нажатие»), the rest «нажмите ещё раз»; answers are kept 7 days by page
 * (`<dxmod-data>\nexus\recipe-check.json`). Nothing is downloaded. `getRecipeCheck` never asks.
 *
 * Asked by page, not by mod: the pages (80 per request: name, status, adult flag), then the files of
 * the pages (several pages per request; archived files are in the answer). A mod's file, the first
 * rule that fits:
 * 1. "user": the file the user picked (`RecipeExportOptions.files`);
 * 2. "file-id": the file id the build knows (meta.ini `[installedFiles]`, the download's `.meta`);
 * 3. "archive-name": the archive's name is a file's `uri`, or ends with its `sqid` (the Nexus app's
 *    names) or with its upload time (the site's names); a file Nexus gives by a storage path
 *    (`c4/5f/44/…`, newer uploads) instead of an archive name is found by id, sqid or time only;
 * 4. "name-version": the name and the version read from the archive's name are one file's;
 * 5. "version": one file only has the mod's version (a guess, noted); of several with it, one that
 *    is not archived or old counts when it is the only such one.
 * Otherwise the user picks ("choose") or nothing fits ("not-found"). Nothing is replaced by itself:
 * a newer file is only offered.
 *
 * What is found goes into the recipe (file id, archive name, size, how it was found, its state) and
 * into the Nexus page text; `adult` = true when a linked page is 18+, false when Nexus showed every linked
 * page and none is, else null.
 */
export type RecipeCheckState =
  | "ok"            // the file is on the page: main, update, optional or miscellaneous
  | "old"           // among the page's old versions: can still be downloaded
  | "archived"      // archived by the author: not on the page any more
  | "removed"       // the known file is not among the page's files (or is marked removed)
  | "choose"        // several files fit: the user picks
  | "not-found"     // no file of the page fits
  | "page-gone"     // Nexus does not return the page: hidden, removed, or 18+ not shown to this account
  | "unchecked";    // not asked yet (or older than 7 days)

export interface RecipeFileOption {
  fileId: number;
  name: string;                                   // the file's title on the page
  fileName: string;                               // the archive's name; "" when Nexus gives none (newer uploads have a storage path instead)
  version: string | null;
  category: string;                               // "main" | "update" | "optional" | "old" | "misc" | "archived" | "removed" | "other"
  bytes: number | null;
  uploadedAt: string | null;                      // ISO
}

export interface RecipeCheckRow {
  mod: string;                                    // mod folder
  modId: number;
  section: string | null;
  pageName: string | null;                        // the mod's name on Nexus
  adult: boolean;
  state: RecipeCheckState;
  how: "user" | "file-id" | "archive-name" | "name-version" | "version" | null;
  file: RecipeFileOption | null;                  // the file meant, when one is found
  options: RecipeFileOption[];                    // what the user may pick: the files that fit first, then the page's other files but archived / removed ones (old versions too), the newest first (≤ 30; a suggestion always among them)
  suggested: number | null;                       // file id DXMod would take instead of an archived / removed / not found one: a newer current file (main, update, optional, misc) of the same title, each title's own version aside; no title known: the page's only current main file; else null. Only a suggestion
  notes: string[];                                // Russian
}

export interface RecipeCheck {
  rows: RecipeCheckRow[];                         // every mod the export links to Nexus, in priority order
  counts: { state: RecipeCheckState; mods: number }[];
  pages: number;                                  // distinct Nexus pages
  pagesChecked: number;                           // of them with a kept answer
  requestsNeeded: number;                         // estimate for the rest
  requestsUsed: number;                           // by the last press
  adultMods: number;
  adult: boolean | null;                          // the recipe's 18+ mark (see above)
  downloadBytes: number;                          // of the found files still there ("ok", "old")
  downloadFiles: number;                          // the same files, each once = presses on a free account
  freeSeconds: number;                            // at 3 MB/s, the free account's speed
  manualMods: number;                             // "manual" mods of the export: the player gets them by hand
  stopped: "budget" | "rate-limit" | "cancelled" | "network" | "auth" | null;   // why the last press ended early
  checkedAt: string | null;                       // ISO, the oldest kept answer in use
  warnings: string[];                             // Russian; an early end by budget, a stop or a limit without a wait time is not repeated here (`stopped` says it)
}

/**
 * «Рецепты», stage D «Установка рецепта» (`docs\notes\recipes-design.md` §5 D), part D1 «План установки»:
 * a `.dxrecipe` opened and laid against THIS build. Offline; nothing is written (the build, the recipe and
 * Downloads are only read). The user's decisions (29.11): parts D1 → D2 «установка из скачанного» → D3
 * «скачивание» → D4 «сверка с автором»; a recipe goes into a NEW profile of this build, never over an
 * existing one; a mod folder of the recipe's name that holds another file stays as it is and the recipe's
 * mod goes next to it as «<имя> (рецепт)» (« (рецепт 2)» … when that is taken too).
 *
 * What a line will do:
 * - "have": the build has it — a folder of that name whose meta.ini names the same Nexus file (else the
 *   same archive name); a bundled mod: the same files (size and hash); a "base" line: the folder exists.
 *   With nothing to compare (no file id, no archive name) a folder of the name counts, with a note;
 * - "install": its archive is in Downloads (`.meta` with the page and file id, else the same archive
 *   name, and the size when the recipe knows it): installed from there in D2 (a "manual" line too
 *   when its archive is there);
 * - "download": a Nexus file to fetch (D3; a free account presses once per file);
 * - "choose": a Nexus mod with neither a file id nor an archive name: the player picks it on the page
 *   (D3); with an archive name it is "download" and D3 finds the file by it;
 * - "manual": the player gets the file by hand (the recipe's link, http(s) only); D3 watches Downloads
 *   for it. A source this DXMod does not know (a newer recipe) is "manual" without a link, with a
 *   warning «обновите DXMod»;
 * - "bundled": the author's own files inside the recipe;
 * - "generate": an output (BodySlide, Pandora …) made again after the install;
 * - "game": the game's own content (Anniversary Edition, Creation Club) — the game must have it;
 * - "dxmod": made by DXMod itself;
 * - "missing": an addon's base mod this build does not have (the base build is not installed, or changed);
 * - "separator".
 */
export type RecipeInstallAction =
  | "have" | "install" | "download" | "choose" | "manual" | "bundled"
  | "generate" | "game" | "dxmod" | "missing" | "separator";

export interface RecipeInstallRow {
  name: string;                                   // the recipe's folder name (a separator's without «_separator»)
  folder: string;                                 // the folder it has / will have in this build
  renamed: boolean;                               // `folder` is «<name> (рецепт)»: the name was taken by another file
  section: string | null;                         // the separator above it
  enabled: boolean;
  action: RecipeInstallAction;
  nexus: {
    modId: number;
    fileId: number | null;
    fileName: string | null;
    version: string | null;
    pageName: string | null;
    state: RecipeCheckState | null;               // what the author's check (stage C) said; null = not checked
  } | null;
  url: string | null;                             // "manual": the recipe's link
  instructions?: string | null;                   // "manual": the author's instructions for getting the file (collections: «direct» / «browse» / «manual» sources); null / absent = none
  archive: string | null;                         // "install": the archive found in Downloads (its file name)
  bytes: number | null;                           // to download ("download", "manual"; null = not known)
  installedBytes: number | null;                  // the mod's folder once installed (the recipe's print / bundle); null = not known
  fomod: boolean;                                 // the recipe carries the author's FOMOD choices
  notes: string[];                                // Russian
}

export interface RecipeInstallOptions {
  path: string;                                   // the .dxrecipe
  profileName: string;                            // the new profile's name; "" = the recipe's name made usable (bad characters → «_», ≤ 80, no trailing dot, not a device name)
  /** E3 «Скачивание» (= «Рецепты» D3; collections-import-design.md §8c). true: after what is there is installed, the recipe's
   *  missing Nexus files ("download" lines; not "choose" / "manual") are downloaded into this build's Downloads and each takes
   *  its place in the new profile as it arrives. Premium: by itself through the download queue (2 at a time); a free account:
   *  DXMod opens the file's page in the browser and waits for the user's «Slow download» (the nxm link), then opens the next
   *  page at once — DXMod never presses anything on the site. Absent / false: D2 as before. */
  fetch?: boolean;
  deleteArchives?: boolean;                       // E3: an archive DXMod downloaded for this install is deleted once its mod is installed (default false: archives stay in Downloads, as MO2)
}

export interface RecipeInstallPlan {
  path: string;
  recipe: {
    name: string;
    version: string;
    author: string;
    created: string;                              // ISO
    dxmod: string;                                // DXMod version that made it
    scope: RecipeScope;                           // "addon": it goes on top of a base build
    baseName: string | null;                      // the base build an addon needs (as the author named it)
    baseMods: number;                             // its lines from the base build
    adult: boolean | null;                        // 18+ (stage C); null = not known
    runtime: string | null;                       // the game version it was made on
    readme: string | null;                        // README.txt of the recipe
  };
  game: { runtime: string | null; same: boolean | null; note: string | null };   // this build's game version against the recipe's (note: Russian, when they differ or one is not known; not repeated in `warnings`)
  profile: { name: string; taken: boolean; problem: string | null };              // the new profile: its name, a profile of that name exists, why the name cannot be used (Russian) or null
  rows: RecipeInstallRow[];                       // the recipe's order: lowest priority first, as on «Моды»
  counts: { action: RecipeInstallAction; mods: number; bytes: number }[];        // bytes: to download ("download", "manual"), else installed ("have" too)
  download: { files: number; bytes: number; unknown: number; freeSeconds: number; premium: boolean | null };   // "download" + "choose" (each once): presses on a free account, time at 3 MB/s; unknown: of them without a known size (bytes and time are then «не меньше»); premium: the last account check of this session (null: not known)
  space: { needBytes: number; unknown: number; freeBytes: number | null; drive: string; enough: boolean | null };   // archives to download + mods to install, against the drive of the mods folder; unknown: lines whose size is not known (needBytes is then «не меньше»)
  plugins: { total: number; active: number; locked: number };
  ini: string[];                                  // the profile's INI files the recipe carries
  overwrite: boolean;                             // the recipe carries Overwrite files
  /** «Коллекции Nexus» E2: what the install does beyond a plain recipe when the recipe came from a collection; null / absent
   *  for other recipes. The profile gets its OWN INIs (copies of this build's current ones — the open profile's own, else
   *  My Games, else Skyrim_Default) and its OWN saves, so the collection's INI tweaks and saves never touch the other profiles. */
  collection?: {
    name: string;                                 // the collection's name
    revision: number;
    iniTweaks: { name: string; target: string; optional: boolean; applies: boolean }[];   // target: the profile INI it changes, e.g. "Skyrim.ini" (as named in brackets even when it is no profile INI); optional ones are NOT applied (as Vortex by default); applies = required and its target is one of the profile's INIs
    localSettings: boolean;                       // the new profile gets its own INIs (the recipe's flag; collections: true unless the recipe says false)
    localSaves: boolean;                          // …and its own saves
    pluginRules: number;                          // the collection's plugin «after» rules kept for this profile only
    pluginsOutside: number;                       // plugins of the profile's mods the author's list does not name: switched on and placed by «Умная сортировка»
    /** E4 (collections-import-design.md §8d). Binary patches (BSDIFF40) the author made to files of these mods: each is
     *  applied after its mod is installed when the file's CRC32 is the one the author patched, else skipped and shown.
     *  A mod with patches always gets its own fresh folder (never an existing one of the build: other profiles use it). */
    patches?: { mods: string[]; files: number };
    /** E4: mods the author asked to install «как у автора» (Replicate, `hashes`): no FOMOD, the archive's files laid out by
     *  the author's list (md5); files of the archive the list does not name are left out. */
    replicate?: string[];
    /** E4: mods whose author asked for a newer file than the one named: "latest" (the newest of the file's update chain on
     *  Nexus) / "prefer" (the named file unless it is archived on Nexus or fails to download). Found while downloading;
     *  an archive of the named file already in Downloads is used as it is (as Vortex). */
    newer?: { latest: string[]; prefer: string[] };
  } | null;
  warnings: string[];                             // Russian
  ms: number;
}

/**
 * «Рецепты» D, part D2 «Установка из скачанного»: the plan of D1 carried out — a NEW profile of this build made
 * from the recipe with what this build and Downloads already have. The click «Установить» is the consent; MO2
 * must be closed. The user's decisions (29.11): install what there is now — lines still to fetch ("download",
 * "choose", "manual" without its archive) and "missing" base mods stay out of the profile for now and take their
 * places later (D3 lays the profile again by the recipe's order); the recipe's Overwrite files become a mod
 * «<рецепт> — Overwrite» at the end of the new profile's list (the build's own Overwrite is not touched).
 *
 * The steps (a journal `<build>\dxmod\recipes\<id>\progress.json` is written after each mod; after a stop or a
 * power cut «Продолжить» goes on from the first mod not done, a mod done is never done twice):
 * 1. checks: MO2 closed, the recipe file unchanged since its plan, the profile name free and usable, the space
 *    on the drive of mods;
 * 2. "install" lines: each archive into its folder (the recipe's name or «(рецепт)»), FOMOD by the recipe's
 *    recorded choices (when they do not fit the archive: DXMod's own auto choice, noted in `fomodAuto`), meta.ini
 *    with the Nexus page, file, archive name and version;
 * 3. "bundled" lines: the author's files from the recipe into their folders;
 * 4. Overwrite (when the recipe carries it): a mod «<рецепт> — Overwrite»;
 * 5. the profile, made aside and moved in at once: modlist.txt in the recipe's order (only folders that exist:
 *    "have", installed, bundled, separators; disabled lines stay disabled), plugins.txt / loadorder.txt /
 *    lockedorder.txt by the recipe (plugins no folder of the profile and no game file gives are left out and
 *    named), the recipe's INI files, settings.ini (local saves / settings, archive invalidation).
 * Nothing of the user's other profiles, mods or Overwrite changes: folders are only added. One timeline event
 * «Установка рецепта «…»» (kind "recipe"). «Отменить установку» moves the folders this install made to
 * `dxmod\replaced` and the profile aside (it can be brought back from «Машина времени»).
 */
/** "done": the end was reached (single mods that failed are in `failed`); "stopped": by «Остановить», or cut
 * (power, a crash — then a warning says so) — «Продолжить» goes on; "failed": the install itself broke off (MO2 or
 * the game started meanwhile, the journal or the profile could not be written, the name got taken meanwhile). */
export type RecipeInstallRunState = "running" | "done" | "stopped" | "failed" | "undone";

/** E3: the download part of an install (RecipeInstallRun.fetch). */
export type RecipeFetchState = "downloading" | "waiting-click" | "done" | "stopped" | "failed";
export interface RecipeFetch {
  state: RecipeFetchState;                        // "waiting-click": a free account — the page of `waiting` is open, DXMod waits for «Slow download»
  premium: boolean;                               // the account checked at the start
  total: number;                                  // Nexus files to fetch (each once)
  totalBytes: number | null;                      // their size when known (null: some sizes not known)
  fromDownloads: number;                          // of them already in Downloads (by .meta Nexus ids, or name + size): not downloaded again
  downloaded: number;                             // archives ready (downloaded now or found)
  installed: number;                              // of them installed into their folders (the profile lists follow in batches and at the end)
  bytes: number;                                  // downloaded now
  speedBps: number | null;
  etaSeconds: number | null;                      // Premium only; null: not known
  failed: { name: string; reason: string }[];     // Russian: Nexus refused (archived / hidden 18+ / removed / limit), the size or MD5 differs, the install failed
  skipped: string[];                              // free account: files the user skipped
  waiting: { name: string; modId: number; fileId: number; page: string; index: number } | null;   // free account: the file whose page is open (index: 1-based of `total`)
  deleteArchives: boolean;
  rate: { daily: number | null; hourly: number | null };   // Nexus API calls left (from the last answer)
}

export interface RecipeInstallRun {
  id: string;                                     // the journal's id
  path: string;                                   // the .dxrecipe
  recipe: string;                                 // the recipe's name
  profile: string;                                // the new profile
  state: RecipeInstallRunState;
  startedAt: string;                              // ISO
  endedAt: string | null;
  installed: number;                              // folders made now (archives, bundled, the Overwrite mod)
  kept: number;                                   // "have" lines used as they are
  inProfile: number;                              // mods (not separators) the profile names
  left: { action: RecipeInstallAction; mods: number }[];   // lines not in the profile (only non-zero; order download, choose, manual, missing, game — content the game lacks, generate and dxmod — made again after the install)
  failed: { name: string; error: string }[];      // mods that could not be installed (Russian); the others went on
  fomodAuto: string[];                            // mods whose FOMOD DXMod chose itself
  plugins: { written: number; leftOut: string[] };          // leftOut: the recipe's plugins nobody gives (≤ 50 names)
  bytes: number;                                  // the folders made, meta.ini included
  canResume: boolean;                             // "stopped" / "failed" before the end: «Продолжить»
  canUndo: boolean;                               // "done" / "stopped" / "failed" with something made
  active: boolean;                                // the new profile exists and is the session's active one
  fetch?: RecipeFetch | null;                     // E3: the download part (opts.fetch); null / absent when not asked for. The run stays "running" while it downloads; «Остановить» (stopRecipeInstall) stops new downloads and pauses the running ones, «Продолжить» (resumeRecipeInstall) goes on; a power cut loses nothing done
  /** «Коллекции Nexus» E2 (see RecipeInstallPlan.collection); null / absent for other recipes. */
  collection?: {
    iniTweaks: { applied: string[]; optionalSkipped: string[]; failed: { name: string; reason: string }[] };   // tweak file names; reason Russian
    pluginsEnabled: string[];                     // plugins outside the author's list switched on (≤ 50 names)
    pluginsPlaced: number;                        // of them placed by «Умная сортировка» (the rest kept the place the list gave)
    rules: number;                                // the collection's plugin rules kept for this profile (`profiles\<name>\dxmod-sort-rules.json`)
    fomodByIndex: string[];                       // mods whose recorded FOMOD option was found by its position, not its name
    /** E4: the binary patches. skipped: the file is not the one the author patched (another CRC32, e.g. a newer version of
     *  the mod) — the mod stays as installed; failed: the file or the patch is missing, or the patch is damaged — the file
     *  stays unchanged. mod = the profile's mod name, file = the path inside the mod; reason Russian. */
    patches?: { applied: number; skipped: { mod: string; file: string; reason: string }[]; failed: { mod: string; file: string; reason: string }[] };
    /** E4: Replicate. mods laid out by the author's list; missing: files of the list the archive did not have (the mod is
     *  installed without them). */
    replicate?: { mods: string[]; missing: { mod: string; file: string }[] };
    /** E4: mods installed from a newer file than the one named (policy latest / prefer). Their FOMOD choices were replayed
     *  by names on the new file; the author's patches for them are skipped (another file). */
    newer?: { mod: string; policy: "latest" | "prefer"; fromVersion: string | null; toVersion: string | null; fileId: number }[];
  } | null;
  warnings: string[];                             // Russian
  ms: number;
}

/**
 * «Рецепты» D, part D4 «Сверка с автором»: after an install, the recipe's mods in this build laid against the
 * author's prints (`prints/<mod>.tsv` in the recipe: every file's path and size as the author had it). Read-only,
 * offline; the user decided (30.11) to do D4 before D3. A mod:
 * - "same": every file of the print is in the folder with its size, and nothing more (meta.ini and DXMod's own files
 *   aside);
 * - "differs": files missing, of another size, or extra — counted, with a few examples; a FOMOD mod notes that other
 *   options give other files;
 * - "no-print": the recipe has no print of it (the author's own files are checked by their zip sizes instead and are
 *   "same" / "differs"; generated outputs, game content and DXMod's own mods have none);
 * - "absent": not in the profile yet (to download, to get by hand, a base mod missing).
 * Generators: the outputs the recipe marks to be made again, with the tool; `regenTool` set when DXMod's
 * «Автоперегенерация» rebuilds it (the window then shows its card — for the ACTIVE profile only).
 */
export type RecipeVerifyState = "same" | "differs" | "no-print" | "absent";

export interface RecipeVerifyRow {
  name: string;                                   // the recipe's folder name
  folder: string | null;                          // the folder in this build (renamed «(рецепт)» too); null = not in the profile ("absent", or "no-print" of an output / DXMod mod not made yet)
  state: RecipeVerifyState;                       // "differs" also when the folder could not be read (counts 0, a note says it)
  missing: number;                                // files of the print not in the folder
  sized: number;                                  // files of another size
  extra: number;                                  // files not in the print
  examples: string[];                             // ≤ 5, Russian: «нет: textures\a.dds», «размер: meshes\b.nif», «лишний: c.esp»
  fomod: boolean;                                 // installed with FOMOD options
  notes: string[];                                // Russian
}

export interface RecipeVerifyGenerator {
  tool: string;                                   // "bodyslide", "pandora", "dyndolod" …
  label: string;                                  // «BodySlide»
  mods: string[];                                 // the recipe's output folders of it
  regenTool: RegenTool | null;                    // DXMod rebuilds it in «Автоперегенерация»; null = by hand
  note: string;                                   // Russian: what to do
}

export interface RecipeVerify {
  path: string;                                   // the recipe
  profile: string;                                // the profile of its last install
  active: boolean;                                // that profile is the active one (regen cards work only then)
  rows: RecipeVerifyRow[];                        // the recipe's mods in its order (no separators)
  counts: { state: RecipeVerifyState; mods: number }[];   // order same, differs, no-print, absent; only non-zero
  files: { checked: number; missing: number; sized: number; extra: number };   // checked: files of the prints and of the author's own mods laid against the folders
  generators: RecipeVerifyGenerator[];
  warnings: string[];                             // Russian
  ms: number;
}

export interface StarterModRow {
  id: string;
  name: string;
  tier: "required" | "recommended" | "optional";
  installed: boolean;
  description: string;
}

/**
 * Mod installation: archives (.7z/.zip/.rar) from the downloads folder or anywhere, simple
 * layouts (Data content, wrapped folders, Root files like skse64_loader.exe) and FOMOD wizards.
 * The FOMOD logic (visible steps, conditions, flags, file dependencies) runs in the core; the UI
 * only renders the current step and sends the user's selections.
 */
export interface DownloadRow {
  file: string;                 // archive file name in the downloads folder
  path: string;                 // full path
  sizeBytes: number;
  modified: string;             // ISO time
  name: string | null;          // MO2 .meta "name" (file title) when present
  modName: string | null;       // MO2 .meta "modName"
  version: string | null;
  nexusModId: number | null;
  nexusFileId: number | null;
  installed: boolean;           // .meta installed=true, or a mod whose meta.ini installationFile is this archive
  installedAs: string | null;   // that mod's folder name, if known
}

/** What a mod needs to work ("без каких модов этот мод работать не будет"). */
export interface Requirement {
  id: string;                   // stable key, e.g. "skse", "address-library", "master:Foo.esm", "papyrusutil"
  name: string;                 // display name, e.g. "SKSE64", "Address Library for SKSE Plugins", "Foo.esm"
  reason: string;               // Russian: why it is needed, e.g. "плагин SKSE: SKSE/Plugins/x.dll", "мастер плагина Bar.esp"
  status: "ok" | "disabled" | "missing" | "unknown";  // enabled in the build / present but disabled / not found / cannot tell
  provider: string | null;      // mod folder that provides it in the build (when found)
  url: string | null;           // where to get it (known frameworks: Nexus page), null if unknown
  severity: "required" | "optional";
}

/** Automatic sections ("Анимации", "Текстуры", ...): where a newly installed mod goes. */
export interface SectionTarget {
  category: string;             // detected category id, e.g. "animations", "textures", "armor-weapons", "ui", "audio", "frameworks"
  title: string;                // Russian category title, e.g. "Анимации"
  section: string;              // display name of the section the mod will go to (existing or new)
  exists: boolean;              // true = an existing section of the build matched; false = it will be created
  confidence: "high" | "medium" | "low";
  reason: string;               // Russian: why this category (e.g. "анимации OAR: meshes/actors/.../OpenAnimationReplacer")
}

export interface AutoSectionsSettings {
  enabled: boolean;             // put newly installed mods into category sections (default true)
  createMissing: boolean;       // create a new section when none matches (default true)
  map: { category: string; title: string; section: string | null }[];   // category -> chosen existing section (null = automatic)
}

export interface InstallAnalysis {
  archive: string;              // full path
  suggestedName: string;        // proposed mod folder name (from .meta / archive name, cleaned)
  existingMod: string | null;   // folder name of an existing mod with that name -> replace / merge / other name
  existingReason?: string | null; // «Помощник установки»: why it is the same mod when the name differs («тот же плагин и 158 тех же скриптов»)
  layout: "fomod" | "data" | "root" | "mixed" | "unknown" | "bain";   // "bain": MO2 parity part 3 stage 2 — see `bain`
  dataRoot: string | null;      // folder inside the archive that maps to Data ("" = archive root); null for fomod/unknown
  rootFiles: number;            // files that go next to SkyrimSE.exe (installed into the mod's "Root" folder, Root Builder style)
  files: number;
  sizeBytes: number;            // unpacked
  plugins: string[];            // plugins that will be installed (non-FOMOD layouts)
  preview: string[];            // up to 300 destination paths inside the mod, e.g. "SKSE/Plugins/x.dll", "Root/skse64_loader.exe"
  nexus: { modId: number | null; fileId: number | null; version: string | null } | null;
  warnings: string[];           // Russian
  requirements: Requirement[];  // what the mod needs, checked against the build (non-FOMOD: whole archive; FOMOD: see FomodSummary)
  section: SectionTarget | null; // where it will go when auto sections are on
  bain?: BainInfo | null;       // MO2 parity part 3 stage 2: a BAIN package (layout "bain"); null / absent = not BAIN
}

/* ── MO2 parity, part 3, stage 2 (`docs\notes\mo2-parity-part3-stage2.md`): BAIN packages and «необязательные» plugins.
 * BAIN as MO2's installer_bain: candidates are the archive's top folders except fomod / omod conversion data / images /
 * screenshots / docs and «--…»; a package is a folder whose content looks like Data (plugins, meshes, textures, scripts,
 * interface, SKSE…); BAIN = at least 2 such packages (a FOMOD archive stays FOMOD). The chosen packages are merged into
 * the mod root in name order (a later one overrides an earlier one, as Wrye Bash); top-level files (package.txt…) are left out.
 * As built: only an archive whose root is not Data itself can be BAIN (MO2's simple installer goes first); inside a package
 * files for the game folder go to Root\ as in a plain install; the choice is kept in <instance>\dxmod\bain-choices.json by mod
 * folder (follows renameMod; a plain / FOMOD install into the folder forgets it); when none of the recorded packages is in
 * the new archive the default «00…» stays; `readme` is read for zip / non-solid 7z or archives ≤ 64 MB (else null). */
export interface BainPackage {
  name: string;                 // the top folder, e.g. "00 Core", "20 Patch - Lux"
  files: number;
  sizeBytes: number;
  plugins: string[];            // plugins at the package's root (what will reach the plugin list)
  checked: boolean;             // the default: the name starts with "00", or the package was chosen when `existingMod` was installed from this BAIN archive
  previous?: boolean;           // chosen at the last install of `existingMod` (old core: absent)
  /** Live check 08.12: the destination paths of this package alone inside the mod, as `InstallAnalysis.preview` spells them
   *  ("Towers.esp", "meshes/tower.nif", "Root/skse64_loader.exe" for files of the game folder), sorted ignoring case, at most
   *  300. The installer shows the merge of the chosen packages (union, case-insensitive, sorted, ≤ 300) in «Файлы установки»,
   *  so the tree follows the ticks. Absent on an old core (the window then shows `InstallAnalysis.preview`, the default choice). */
  preview?: string[];
}

export interface BainInfo {
  packages: BainPackage[];      // name order
  ignored: string[];            // top folders that are not packages (fomod, docs, images, screenshots, omod conversion data, «--…»)
  unsure: string[];             // top folders that do not look like Data: MO2 asks «ставить как BAIN?»; [] = sure
  readme: string | null;        // package.txt (≤ 64 KB), shown as «Описание пакета»; null = none
}

/** A plugin file inside a mod (MO2 «Optional ESPs»): in the mod root it reaches Data; in any sub-folder it is «необязательный». */
export interface ModPluginFile {
  name: string;                 // "X.esp"
  path: string;                 // relative to the mod, e.g. "X.esp" or "optional\\X.esp"
  optional: boolean;            // not in the mod root
  active: boolean | null;       // enabled in the active profile's plugin list; null for optional files (not in the list)
}

export interface PluginMoveResult {
  path: string;                 // the plugin's new path inside the mod
  message: string;              // Russian
  timelineEventId: string | null;
}

export type FomodGroupType = "selectExactlyOne" | "selectAtMostOne" | "selectAtLeastOne" | "selectAll" | "selectAny";
export type FomodOptionType = "required" | "recommended" | "optional" | "couldBeUsable" | "notUsable";

export interface FomodOption {
  id: string;
  name: string;
  description: string;
  image: string | null;         // data URL (downscaled), null if none
  type: FomodOptionType;        // already evaluated against the build (dependency type patterns)
  selected: boolean;            // default or previously chosen state
  disabled: boolean;            // notUsable, or forced by the group type (selectAll / required)
  hints?: FomodOptionHint[];    // «Помощник установки»: judged by the option's own plugins / DLLs (old core: absent); never disables the option
  /** «Умные патчи» stage C (smart-patches-design.md §3, §5.3): DXMod recommends ticking this option — a patch for mods
   *  the build has: its plugin's external masters (not base game, not the installer's own plugins) are all active and
   *  they come from ≥ 2 different mods (or from 1 and the option / plugin name says «patch»), no critical hint, and that plugin is not
   *  already in the build. The Russian reason, e.g. «патч для ваших модов: High Poly Head и Ohmes-Raht»; null / absent =
   *  no recommendation (old core: absent). */
  pick?: string | null;
}

export interface FomodGroup {
  id: string;
  name: string;
  type: FomodGroupType;
  options: FomodOption[];
}

export interface FomodStep {
  session: string;              // FOMOD session id
  module: { name: string; author: string | null; version: string | null; website: string | null; image: string | null };
  index: number;                // 0-based index of this step among the steps shown so far
  name: string;
  groups: FomodGroup[];
  canBack: boolean;
  isLast: boolean;              // no further visible step with the current choices
  /** «Умные патчи» stage C: the full selection DXMod proposes for each group it changes, by the group rules —
   *  selectExactlyOne / selectAtMostOne: only when exactly one usable option of the group has `pick` (it replaces the
   *  default); selectAny / selectAtLeastOne: the defaults plus every `pick` option; required, notUsable and options with a
   *  critical hint are never changed. Groups without a change are absent; [] / absent = nothing to tick. The UI applies it
   *  in «новичок» on the first visit of a step (marker «отмечено DXMod», unticking is the undo) and by the button
   *  «Отметить рекомендованное» in «опытный». The starter pack's automatic installs apply it too. */
  recommended?: { groupId: string; optionIds: string[] }[];
  /** «Безопасное обновление» part 3 «как было»: when the wizard was started with `previousOf` (the mod this archive replaces)
   *  and DXMod recorded that mod's FOMOD choices (dxmod\fomod-choices.json), the options ticked last time for the groups of
   *  this step whose step / group / option names match (case-insensitive). The UI ticks them on the first visit of the step
   *  (both helper modes; they win over `recommended` in the same group) with the marker «как в прошлый раз».
   *  [] / absent = nothing recorded or nothing fits. */
  previous?: { groupId: string; optionIds: string[] }[];
}

export interface FomodSummary {
  session: string;
  files: number;
  plugins: string[];
  preview: string[];            // up to 300 destination paths
  choices: { step: string; group: string; options: string[] }[];   // human-readable recap
  requirements: Requirement[];  // for the chosen files
  section: SectionTarget | null;
}

export type FomodNext = { kind: "step"; step: FomodStep } | { kind: "done"; summary: FomodSummary };

/* ── «Безопасное обновление», part 1 «Что изменится» (design: docs\notes\safe-update-design.md) ─────────────────
 * Before an archive replaces an installed mod (the installer's «Заменить»), DXMod compares what the update would install
 * with the mod's folder now and says what changes for the build. Read-only for the build: mods, lists and settings are never
 * written; the plugins / DLLs it must read are copied to <instance>\dxmod\staging\u-<run> and removed after. For a FOMOD archive
 * the plan needs the finished session (the files depend on the choices); without it the plan has only `fomod: true`.
 * Plugins are compared by their headers and record lists (the same reader as the translation check «Русификатор»).
 * As built: `mastersMissing` counts only plugins that are or will be active; `active` = active from THIS mod (a plugin another
 * mod / Data also provides is not «пропадает»); files without a CRC in the listing compare by size. */
export type UpdateRisk = "safe" | "careful" | "risky";

/** «Безопасное обновление» part 3 «откат пачки»: right before the first install that REPLACES a mod in a profile, DXMod marks
 *  a pinned «Машина времени» snapshot «Перед обновлениями · ДД.ММ ЧЧ:ММ»; every later replace of that profile joins the batch.
 *  A batch closes 12 hours after its last update, when the profile changes, or when the build is restored to its snapshot
 *  (the UI's «Откатить все обновления» = planRestore(snapshotId) + restoreSnapshot(snapshotId)). Kept in
 *  <instance>\dxmod\update-batch.json (survives a restart). */
export interface UpdateBatch {
  snapshotId: string;           // the pinned snapshot made before the first update of the batch
  since: string;                // ISO, when that snapshot was made
  profile: string;
  mods: string[];               // mods replaced in this batch, oldest first (a mod updated twice is listed once)
}

/** Up to 8 example paths (relative to the mod folder, as in the archive) and the full count. */
export interface UpdateFileGroup { count: number; examples: string[] }

export interface UpdatePluginChange {
  name: string;                 // plugin file name, e.g. "SkyUI_SE.esp"
  change: "added" | "removed" | "changed" | "same";
  active: boolean;              // the plugin is active in the profile now (false for "added")
  mastersAdded: string[];       // masters the new version needs that the old one did not
  mastersMissing: string[];     // of all its masters, those not active in the build: the game will not start with it
  mastersRemoved: string[];
  light: { from: boolean; to: boolean } | null;   // ESL flag / .esl changes (FormIDs move: saves and patches break); null = unchanged
  recordsAdded: number;         // own records (not overrides) new in the update
  recordsRemoved: number;       // own records gone: saves and patches that use them lose them
  dependents: string[];         // active plugins of OTHER mods that have this plugin as a master (patches built for the old version)
}

export interface UpdateDllChange {
  name: string;                 // SKSE plugin file name
  change: "added" | "removed" | "changed";
  problem: string | null;       // Russian, when the new DLL does not fit the game («собрана для 1.6.1170 и новее — у вас 1.5.97»); null = fits or unknown
}

export interface ModUpdatePlan {
  modId: number;                // ModRow.id of the installed mod
  modName: string;
  archive: string;
  fomod: boolean;               // a FOMOD archive
  fomodSession: string | null;  // the finished session this plan was made with; a FOMOD archive without one: only `fomod` is filled, `risk` "careful", reasons ask to pass the installer's steps first
  versionFrom: string | null;   // meta.ini of the installed mod
  versionTo: string | null;     // from the archive (.meta of the download, FOMOD info, Nexus info, the archive name)
  risk: UpdateRisk;             // "risky": the game may not start or saves / patches break; "careful": things to know (rebuild, settings replaced); "safe": a plain update
  verdict: string;              // Russian one-liner, e.g. «Обычное обновление: 12 файлов изменились, плагины те же»
  reasons: string[];            // Russian, worst first; one line per finding («Пропадает плагин X.esp — от него зависят 2 патча: A.esp, B.esp»)
  files: { added: UpdateFileGroup; removed: UpdateFileGroup; changed: UpdateFileGroup; same: number };
  plugins: UpdatePluginChange[];   // every plugin of the old or the new version
  scriptsRemoved: UpdateFileGroup;  // .pex the mod has now and the update does not (saves may still hold their data)
  dlls: UpdateDllChange[];
  yourChanges: UpdateFileGroup;     // files inside the mod folder changed or added after it was installed (configs, own edits, tool output) that the update replaces or leaves out — they go to dxmod\replaced with the old folder
  yourChangesBasis: "archive" | "time" | "unknown";   // how yourChanges was found: against the old archive still in Downloads (exact), by file times after the install (likely), or not at all
  conflicts: { wins: number; loses: number; mods: string[] };   // files only the new version has that override (wins) / are overridden by (loses) other enabled mods; mods ≤ 8 names
  regen: RegenTool[];           // generated outputs that copy what changes and should be rebuilt after the update
  midPlaythrough: boolean;      // a plugin goes away, records go away or the light flag changes: «не обновляйте посреди прохождения»
}

export interface InstallRequest {
  archive: string;
  name: string;                 // target mod folder name (validated by the core)
  mode: "new" | "replace" | "merge";   // when a mod with that name already exists
  fomodSession: string | null;  // a finished FOMOD session (kind "done") to install from
  enable: boolean;              // enable the mod and its new plugins after install
  section: string | null;       // null = automatic (AutoSectionsSettings); "" = do not put into a section; else an existing section's display name
  version?: string | null;      // «Помощник установки»: written to meta.ini instead of the install date (null / absent = as before)
  bainPackages?: string[] | null;   // MO2 parity part 3 stage 2: the chosen BAIN packages (layout "bain"; [] is refused «Выберите хотя бы одну часть пакета BAIN.»); null / absent = the default — the packages of this mod's last BAIN install, else those starting with «00» (none: refused «В пакете BAIN нет частей по умолчанию (00…) — …»; the installer window always sends its choice, the starter pack / «Русификатор» / «Рецепты» use the default); recorded for the next install of this mod
  card?: boolean;               // write the mod card (default true)
}

/** Error message of an `installMod` / `fomodStart` stopped by `cancelInstall`. */
export const INSTALL_CANCELLED = "Установка отменена.";

export interface InstallResult {
  modName: string;
  files: number;
  plugins: string[];
  placement: string | null;     // where the mod was put in the list, Russian
  backup: string | null;        // backup of the profile lists made before writing
  section: string | null;       // section the mod was put into (auto sections), null if off/none
  sectionCreated: boolean;      // that section was created by this install
  requirements: Requirement[];  // re-checked after install (what is still missing)
  card?: ModCard | null;        // «Помощник установки»: the mod card written after this install (old core: absent)
  nexusModId?: number | null;   // «Умные патчи» B: the Nexus page id of the installed mod (meta.ini `modid`); null = none; absent on an old core
  /** «Безопасное обновление» part 3: a replaced mod's plugin that the new version ships under another name with the same stem
   *  (X.esp → X.esl / X.esm) took the old one's place in the load order and its on/off state instead of going to the end;
   *  absent / [] = none. */
  pluginRenames?: { from: string; to: string }[];
  /** part 3: the open batch of updates after this install (null / absent when the install replaced nothing). */
  updateBatch?: UpdateBatch | null;
}

/**
 * «Помощник установки» (design: docs\notes\install-helper-design.md). Hints for one archive (and an
 * optional finished or running FOMOD session) judged against the active profile, BEFORE the files land.
 * Fast hints come with the first answer; slow ones (README / plugin / scripts of solid archives > 64 MiB)
 * arrive by `onInstallHints` with the same `archive` + `session` and `pending: false`. Nothing here writes
 * anything; installing never waits for the hints. Owner's decisions (19.11.2026): hints with `alwaysShown`
 * (the critical list) are shown in «Я опытный» too; name / section suggestions are offered with [Принять]
 * (beginner) and pre-filled (experienced); ESL is information only (no action); Nexus requirements come in
 * stage B with the owner's key.
 */
export type HintSeverity = "critical" | "warning" | "tip" | "info";
/** Panel order: «Чего не хватает» → «Что выбрать» → «Куда встанет» → «Что перекроет» → «Что пересобрать» → «После установки». */
export type HintStep = "needs" | "choose" | "place" | "overrides" | "rebuild" | "after";
export type HintKind =
  | "requirement"      // a hard requirement missing / disabled (from `requirements`)
  | "slots"            // full-plugin slots: last slot / over the limit
  | "esl"              // can the new plugin be flagged light without renumbering (information only)
  | "soft-deps"        // optional integrations and shims found in the scripts (OSLArousedNative ← a shim…)
  | "skse-dll"         // an SKSE plugin that will not load on this runtime
  | "regen"            // Pandora / BodySlide / LOD / Synthesis needed after install
  | "file-conflicts"   // files that already exist in installed mods: who wins
  | "translation"      // Russian text inside or not
  | "same-mod"         // this is an update of an installed mod (evidence: plugin / DLL / scripts / Nexus id)
  | "naming"           // name / section learned from the owner's list
  | "version"          // version parsed from the archive name / README / FOMOD / .meta
  | "readme"           // README-declared requirement, conflict, start, uninstall, update, load order, rebuild
  | "fomod-option"     // a chosen FOMOD option with a missing master / non-loading DLL, or a patch for installed mods
  | "try-on"           // a risky mod (WIP, many scripts / quests): suggest «Примерить»
  | "program"          // a program or files next to the game, a tool that writes outside its folder; also «program|no-background» («Подробная проверка не запустилась»)
  | "game-version"     // LE content / wrong game
  | "new-game"         // README: start a new game / a save without this mod
  | "record-overrides" // stage B
  | "loot"             // stage B: LOOT masterlist messages
  | "nexus";           // Nexus v2 requirements of an archive from Nexus missing in the build (id «nexus|<modId or name>»; only with nexusLookups)
export type RegenToolKind = "pandora" | "bodyslide" | "lod" | "synthesis";
export type HintAction =
  | { kind: "set-name"; name: string }
  | { kind: "set-section"; section: string }     // an existing section's display name
  | { kind: "set-version"; version: string }
  | { kind: "replace"; existing: string }        // install as «Заменить» over this mod folder name
  | { kind: "try-on" }
  | { kind: "open-readme"; doc: string; line: number }   // ReadmeDoc.path, 1-based line
  | { kind: "open-url"; url: string }
  | { kind: "regen"; tool: RegenToolKind };
export interface InstallHint {
  id: string;                   // stable per archive: "<kind>|<subject>"
  kind: HintKind;
  severity: HintSeverity;
  step: HintStep;
  title: string;                // Russian, one line (the experienced summary and the critical strip use it)
  text: string;                 // Russian, the beginner explanation (plain words)
  evidence: string[];           // file paths, README lines «README.txt:167», counts — shown under «Почему так»
  action: HintAction | null;
  alwaysShown: boolean;         // the critical list: shown in «Я опытный» too
}
export type ReadmeCategory =
  | "requirements" | "optional" | "conflicts" | "install" | "start" | "uninstall" | "update"
  | "load-order" | "rebuild" | "faq" | "other";
export interface ReadmeItem {
  text: string;                 // the line as written (no translation)
  alternatives: string[];       // «OSL Aroused (or SexLab Aroused NG)» → both names
  minVersion: string | null;    // «ZaZ Animation Pack 8.0+» → "8.0"
  match: {
    mod: string | null;         // installed mod folder name that satisfies it
    status: "ok" | "disabled" | "missing" | "unknown";
    how: "nexus" | "plugin" | "framework" | "name" | null;
  };
}
export interface ReadmeSection {
  category: ReadmeCategory;
  heading: string | null;       // as written
  line: number;                 // 1-based line of the heading (or the first line)
  lines: string[];              // the section text, ≤ 200 lines
  items: ReadmeItem[];          // only for requirements / optional / conflicts
}
export interface ReadmeDoc {
  path: string;                 // path inside the archive (FOMOD: inside the extracted session)
  kind: "readme" | "licence" | "changelog" | "fomod-info";
  format: "txt" | "md" | "html" | "rtf" | "docx" | "pdf" | "bbcode";
  encoding: string;             // "utf-8", "utf-16le", "windows-1251", …
  text: string | null;          // ≤ 64 KiB; null for pdf (stage A does not extract pdf text)
  sections: ReadmeSection[];
}
export interface InstallSlots {
  fullBefore: number;           // active full plugins in the profile now
  fullAfter: number;            // after this install with the mod enabled (replaced plugins counted once)
  maxFull: number;              // 254
  lightAfter: number;
  maxLight: number;             // 4096
  newFull: string[];            // this archive's full plugins (with the current FOMOD choices)
  newLight: string[];
  unknownFlag?: string[];       // new plugins whose ESL flag was not read (big solid archive): counted in neither number; a «флаг ESL не проверен» warning says so
  eslCandidates: { plugin: string; how: "flag" | "flag-1.71" }[];   // build plugins flaggable without renumbering — information only
}
export interface InstallHints {
  archive: string;
  session: string | null;       // the FOMOD session these hints were judged with (null = whole archive / non-FOMOD)
  pending: boolean;             // slow hints still coming by onInstallHints
  hints: InstallHint[];         // sorted by step, then severity
  suggestions: {
    name: string | null;        // «GMPL - OSubmissivePet»
    section: string | null;     // an existing section's display name («OSTIM»)
    version: string | null;     // «0.2.7»
    existingMod: string | null; // the installed mod this archive updates (same-mod evidence)
    mode: "new" | "replace" | null;
  };
  slots: InstallSlots;
  language: "ru" | "en" | "ru-partial" | null;   // chip «RU» / «EN» / «RU частично»; null = no text found
  readme: ReadmeDoc[];
  summary: string;              // Russian, the experienced one-liner: «Слоты 253 → 254/254 · обновление «…» · Pandora · README ✓ · EN»
}
export interface FomodOptionHint {
  severity: HintSeverity;       // critical: installs a plugin with a missing master / a DLL that will not load; tip: a patch for installed mods
  text: string;                 // Russian badge text: «нет мастера: UBE_AllRace.esp», «для ваших: High Poly Head»
  detail: string;               // Russian sentence for the preview pane
}
/** After-install memo of one mod (`dxmod\mod-cards\`), shown in the success card and the mod's «Памятка» tab. */
export interface ModCard {
  mod: string;                  // mod folder name
  version: string | null;
  howToStart: string[];         // README lines (original language)
  beforeUninstall: string[];
  newGame: string[];            // «start a new game» style lines
  rebuild: RegenToolKind[];
  readme: string | null;        // README path inside the mod folder, if it was installed
  archive: string | null;
  savedAt: string;              // ISO
}
export interface InstallHelperSettings {
  mode: "beginner" | "experienced";   // default "beginner"
  nexusLookups: boolean;              // stage B; the owner agreed (19.11.2026), default true
}

/**
 * «Докачать недостающее» (design: docs\notes\install-helper-autofetch.md; the owner's request 19.11.2026,
 * built right after stage A). `planFetchMissing` is read-only: it says what is missing for this archive (with the
 * current FOMOD choice), where the right file is and how it can be fetched. The UI then runs the chain with the
 * existing calls, one visible step at a time:
 * - `enable` items: `setModsEnabled([enableModId], true)`;
 * - `download-install`: `downloadNexusFile(modId, file.fileId)` (Premium), or, for a free account,
 *   `openNexusPage(modId, true)` and wait in `onDownloadJobs` for the nxm job of that mod;
 * - each finished archive goes through the normal installer: a plain archive installs at once with the helper's
 *   suggestions; a FOMOD one opens its own wizard;
 * - then the mod itself.
 * When a step fails, the chain stops before the mod and says why. Only Nexus, nothing runs from an archive, and
 * optional requirements are never fetched unless ticked.
 */
export type FetchAction = "download-install" | "enable" | "choose-file" | "manual";
export type FetchSource = "starter-pack" | "frameworks" | "nexus-requirements" | "readme-link";
export interface FetchPlanItem {
  requirementId: string;        // Requirement.id («papyrusutil», «master:Foo.esm»), «readme:<name>», «nexus:<id>» / «nexus:<name>», «soft:<plugin>»
  name: string;                 // display name
  action: FetchAction;          // choose-file: several files fit — the owner picks one of `files`
  source: FetchSource | null;   // where the mod / file choice came from (null for enable / manual)
  optional: boolean;            // an optional requirement (README «Optional», soft deps); listed only when it can be downloaded
  selected: boolean;            // default: required → true, optional → false
  modId: number | null;         // Nexus mod id (a «manual» item may have one: its page when no account is connected)
  modName: string | null;       // Nexus mod name
  file: NexusFile | null;       // the file DXMod would download (download-install); null otherwise
  files: NexusFile[];           // candidates for choose-file: the main files that fit this game runtime; all main files when none clearly fits
  enableModId: number | null;   // ModRow.id of the installed but disabled mod to enable (action "enable")
  reason: string;               // Russian: why this file / why enable / why manual
  url: string | null;           // page to open: download items — the Nexus files tab; manual — an official page (e.g. LoversLab) or null
}
export interface FetchPlan {
  archive: string;
  session: string | null;
  items: FetchPlanItem[];       // missing / disabled requirements only; empty = nothing to fetch
  account: "premium" | "free" | "none";   // none: no Nexus key or a key Nexus refuses — only «enable» and «manual» items can be done
  totalBytes: number;           // of the selected download items with a known size
  blocked: string | null;       // Russian: why nothing can be fetched now (game / MO2 running, offline, old core)
}

/**
 * Nexus Mods. The personal API key is typed by the user in DXMod and stored only in the Windows
 * Credential Manager (never in files or logs). Free accounts download through the site's
 * "Mod Manager Download" button (nxm:// link -> DXMod); Premium accounts can also download
 * directly from DXMod. Game: skyrimspecialedition.
 */
export interface NexusAccount {
  connected: boolean;           // a valid key is stored
  name: string | null;
  isPremium: boolean;
  isSupporter: boolean;
  avatar: string | null;        // URL
  dailyRemaining: number | null;   // API rate limits from the last response headers
  hourlyRemaining: number | null;
  error: string | null;         // Russian: why the stored key does not work (expired, revoked, offline)
}

export interface NxmHandlerState {
  registered: boolean;          // nxm:// links open DXMod (HKCU\Software\Classes\nxm)
  currentCommand: string | null;    // what Windows runs for nxm:// now (e.g. MO2's nxmhandler.exe)
  previousCommand: string | null;   // what DXMod replaced (restored when turned off)
  dxmodCommand: string;         // what DXMod would register
  // Read-only findings the core also sends (the UI may ignore them):
  overrideWarning?: string | null;  // Russian warning when Windows' "Default apps" choice (UserChoice) names another program, so the HKCU key does not decide; null otherwise
  machineCommand?: string | null;   // HKLM\Software\Classes\nxm\shell\open\command (used only when HKCU has no command)
  userChoiceProgId?: string | null; // ProgId of UserChoiceLatest / UserChoice for nxm, if any
}

export type DownloadJobState = "queued" | "downloading" | "paused" | "done" | "failed" | "canceled";

export interface DownloadJob {
  id: string;
  fileName: string;
  modName: string | null;
  modId: number | null;
  fileId: number | null;
  version: string | null;
  sizeBytes: number | null;     // total if known
  doneBytes: number;
  speedBps: number | null;
  state: DownloadJobState;
  error: string | null;         // Russian
  path: string | null;          // final archive path in the downloads folder (state "done")
  source: "nxm" | "premium" | "url";
  startedAt: string;            // ISO
  resumable: boolean;           // server supports ranges: pause/resume keeps the progress
  installed: boolean;           // the archive's .meta says installed=true (DXMod or MO2 already installed it)
}

export interface NexusFile {
  fileId: number;
  name: string;
  version: string | null;
  category: "main" | "update" | "optional" | "old" | "misc" | "archived" | "other";
  sizeBytes: number | null;
  uploadedAt: string | null;    // ISO
  description: string;          // plain text (BBCode stripped)
  fileName: string;
  isPrimary: boolean;
}

export interface NexusModInfo {
  modId: number;
  name: string;
  summary: string;
  author: string | null;
  version: string | null;
  pictureUrl: string | null;
  endorsements: number | null;
  updatedAt: string | null;
  adult: boolean;
  url: string;                  // https://www.nexusmods.com/skyrimspecialedition/mods/<id>
  files: NexusFile[];
  installedAs: string[];        // mod folders of this build installed from this Nexus mod
}

export interface ModUpdate {
  modId: number;                // Nexus id
  modName: string;              // mod folder in the build
  installed: string | null;     // version in meta.ini
  latest: string | null;        // latest version on Nexus (for starter-pack mods: the newest file for the build's game version)
  url: string;
  warning: string | null;       // Russian, when the newest file may need another game version («похоже, только для Skyrim 1.7 — у вас 1.6.1170»)
}

/**
 * Starter pack («Основа Skyrim»): data/starter-pack.json, files picked for the build's game
 * runtime (detected from SkyrimSE.exe). Installed through the normal installer (backups, auto
 * sections, requirements). Premium: DXMod downloads every file itself; free accounts: DXMod
 * opens each file page and installs when the «Mod Manager Download» nxm link arrives.
 */
export type StarterRuntime = "1.7.104" | "1.6.1170" | "1.5.97" | "gog-1.6.1179" | "unknown";

export interface StarterPlanItem {
  id: string;
  name: string;
  tier: "required" | "recommended" | "optional";
  state: "install" | "installed" | "update" | "unavailable" | "unverified";  // update: never selected by default
  installedAs: string | null;     // mod folder in the build that already provides it (by Nexus id or known files)
  disabled: boolean;              // installed / update, but only in a disabled mod: show a warning, do not count it as present
  reason: string;                 // Russian: why this state (e.g. «уже есть: «SKSE64»», «установлен, но выключен: …», «для 1.5.97 нет подходящего файла»)
  file: { modId: number; fileId: number; name: string; version: string | null; sizeBytes: number | null } | null;
  fomod: boolean;                 // archive is a FOMOD installer: options are picked automatically (recommended + matching the game version)
  rootFiles: boolean;             // part of it goes next to SkyrimSE.exe (Root folder, Root Builder style)
  requires: string[];             // ids of other pack items it needs; a run adds those whose state is "install" (installed / update count as present)
  selected: boolean;              // default checkbox state
}

export interface StarterPlan {
  runtime: StarterRuntime;
  gameVersion: string | null;     // e.g. "1.6.1170.0"
  premium: boolean;               // Nexus Premium connected (direct downloads)
  connected: boolean;             // Nexus account connected at all
  items: StarterPlanItem[];       // in install order
  totalBytes: number;             // of the selected items (when sizes are known)
  notes: string[];                // Russian notes (runtime caveats, free-account flow, ...)
}

export type StarterStepState = "waiting" | "needs-link" | "downloading" | "installing" | "done" | "skipped" | "failed";

export interface StarterProgress {
  running: boolean;
  // progress: 0..1 over all archives of the item (by size when known, so it matches file.sizeBytes);
  // url: the Nexus file page DXMod opened for this item (free accounts, "needs-link"), else null
  items: { id: string; name: string; state: StarterStepState; progress: number | null; message: string | null; modName: string | null; url: string | null }[];
  done: number;
  total: number;
  cancelled: boolean;             // the run ended by «Остановить» (or a stop after an error); unfinished items are "skipped"
  error: string | null;           // Russian, when the whole run stopped
}

/**
 * «Русификатор-радар», stage A (design: docs\notes\ru-radar-design.md §3, decisions §8). A read-only,
 * local scan of the active profile: which mods show English text in a Russian game, which MCM menus
 * show `$keys`, and where a later plugin brings English names back over Russian ones. The only write
 * of stage A is `makeRussianMenus` (a click): Russian copies of English MCM files in one DXMod-made
 * mod at the lowest priority. Stages B (Nexus search), C (install) and D («Русские названия» through
 * Dynamic String Distributor) extend this contract.
 */
export type RuStatus = "ru" | "partial" | "none" | "nothing";        // «Есть русский» / «Частично» / «Нет русского» / «Нечего переводить»
export type RuTextClass = "ru" | "mixed" | "mostly-en" | "en" | "no-text";
export type RuMenuState = "ru" | "mixed" | "english-copy" | "missing" | "other-only";
// ru: the _RUSSIAN file has Russian text · mixed: partly · english-copy: the _RUSSIAN file holds English text
// missing: no _RUSSIAN file, the game shows $keys · other-only: only another language that is not English

export interface RuTypeCount { type: string; label: string; latin: number; cyrillic: number }   // label: «оружие», «броня», …

export interface RuPlugin {
  name: string;                      // plugin file name as loaded
  localized: boolean;                // TES4 flag 0x80: text lives in strings\<plugin>_<lang>.*
  light: boolean;
  text: RuTextClass;                 // visible strings (non-localized) or the _russian tables (localized)
  cyrillic: number;                  // visible strings counted
  latin: number;
  chargenLatin: number;              // hair / eyes / head parts (HDPT, EYES): shown apart, never «weight»
  byType: RuTypeCount[];             // top record types by English strings (≤ 6)
  examples: string[];                // ≤ 3 English strings
  strings: "full" | "partial" | "missing" | "english" | null;     // localized only: the _russian tables
  stringsIn: "loose" | "bsa" | null;
  winnerMod: string;                 // the mod whose copy the game loads
  hiddenRussianIn: string | null;    // a lower-priority copy of this plugin has Russian text («Перевод скрыт копией»)
}

export interface RuMenu {
  base: string;                      // file base name, e.g. "truehud" (Interface\Translations\<base>_<LANG>.txt)
  state: RuMenuState;
  source: "loose" | "bsa";
  provider: string;                  // mod of the winning _RUSSIAN file (of the English one when missing)
  keysTotal: number;                 // keys of the English file
  keysMissing: number;               // English keys absent from the Russian file
  pluginMatch: boolean;              // an active plugin has this base name (SKSE loads the file only then)
  kind: "txt" | "mcm-helper" | "script";   // mcm-helper / script: literal English text in config.json / .pex (no file to copy)
  dxmodCopy: boolean;                // the _RUSSIAN file is DXMod's own copy of the English one
}

export interface RuModRow {
  modId: number;                     // ModRow.id of the owner (the lowest-priority mod that ships the plugin / menu)
  name: string;
  status: RuStatus;
  weight: number;                    // English visible strings + MCM entries without Russian text
  minor: boolean;                    // weight ≤ 3 («мелочь»): collapsed by default
  plugins: RuPlugin[];
  menus: RuMenu[];
  translatedBy: string[];            // installed translation mods (higher priority, same files)
  ownPatch: boolean;                 // «Своя правка сборки»: no meta.ini / no Nexus id / the build's own files
  nexus: { modId: number; version: string | null; fileId: number | null } | null;
  reasons: string[];                 // Russian lines, e.g. «Плагин на английском: 1 152 строки (оружие 353, броня 342)»
  hidden: boolean;                   // «Не показывать» (kept per profile)
  search: RuSearchResult | null;     // stage B: the last Nexus search for this mod (cached); null = never searched
}

/**
 * «Русификатор-радар», stage B: Russian translations on Nexus (docs\notes\ru-radar-nexus.md; decision
 * «Nexus, вкл. 18+»). Official API v2 only, with the connected account's key: the page language
 * («Russian»), stemmed name search and the requirement links. No page scraping, no other sites.
 * Nothing is downloaded or installed in stage B; the click on «Найти перевод» is the consent.
 */
export type RuSearchState =
  | "found"          // ≥ 1 candidate with confidence "translation"
  | "maybe"          // only "maybe" candidates (a name match without proof, or a patch translation)
  | "none"           // Nexus has no Russian mod that looks like a translation of it
  | "not-original"   // the meta.ini id is itself a Russian mod (e.g. the translation's page): note says which
  | "error";         // this mod could not be checked (note: the Russian reason); others may be fine

export type RuFileCategory = "main" | "update" | "optional" | "old" | "misc" | "archived";

export interface RuCandidateFile {
  fileId: number;
  name: string;
  version: string | null;
  category: RuFileCategory;          // removed files are never listed
  uploadedAt: string | null;         // ISO
  sizeBytes: number | null;
  description: string;               // plain text, ≤ 240 chars («Только .txt», «Требуется оригинал», …)
}

export interface RuCandidate {
  nexusModId: number;
  title: string;                     // the page name
  author: string;
  version: string | null;            // the page version (may be meaningless: "1")
  updatedAt: string | null;          // ISO
  adult: boolean;                    // «18+»
  url: string;                       // https://www.nexusmods.com/skyrimspecialedition/mods/<id>
  confidence: "translation" | "maybe";
  why: string[];                     // Russian, e.g. «название как у оригинала», «требует оригинал», «похоже на перевод патча»
  requiresOriginal: boolean;         // its page lists the original as a requirement
  forVersion: string | null;         // the original's version it states it translates (requirement notes, file version, name)
  versionMatch: "same" | "older" | "newer" | "unknown";   // forVersion vs the installed original's meta.ini version
  installedAs: string | null;        // a mod folder of this build installed from this page (meta.ini id)
  enabled: boolean;                  // installedAs is enabled in the profile
  files: RuCandidateFile[] | null;   // main / update / optional / misc first; null = not fetched (a "maybe" beyond the first few)
  downloads: number | null;          // for the order only
}

export interface RuSearchResult {
  state: RuSearchState;
  checkedAt: string;                 // ISO of the Nexus answer (the cache keeps it 7 days)
  original: { title: string; version: string | null; adult: boolean } | null;   // the original's page as Nexus sees it
  candidates: RuCandidate[];         // "translation" first, then "maybe"; inside: installed, versionMatch "same", newest
  note: string | null;               // Russian, e.g. «В meta.ini id перевода «…» (Russian); оригинал — мод 12345» / the error
}

export interface RuSearchStatus {
  running: boolean;
  done: number;                      // mods checked in this run (cache hits included)
  total: number;                     // mods asked for in this run
  requests: number;                  // API v2 requests made in this run
  notice: string | null;             // Russian: «Проверено 120 из 334 — нажмите ещё раз, чтобы продолжить», «Подключите Nexus…», «Nexus: лимит запросов»
}

/**
 * «Русификатор-радар», stage C (ru-radar-design.md §3.5–3.7, decisions §8): install a found translation as its
 * own mod «<оригинал> - RU» right after the original (higher priority) with a sort rule that keeps it there.
 * The original's files are never changed. `planTranslationInstall` is read-only and checks the archive against
 * the build; `installTranslation` refuses when the plan is blocked. Plain archives and (C+) FOMOD archives through the
 * FOMOD wizard (the plan is made for the chosen files); a translation whose files the game already loads byte for byte
 * is blocked as «уже стоит».
 * Download first: Premium `downloadNexusFile(nexusModId, fileId)`; a free account `openNexusPage(nexusModId, true)`
 * and the nxm job of that mod in `onDownloadJobs`; or a local archive from `pickArchive()`.
 */
export type RuCheckVerdict =
  | "same-version"   // «Перевод той же версии»: same masters, record set and non-text data
  | "text-plus"      // «Есть отличия кроме текста»: same record set, N records differ outside text — allowed with consent
  | "other-version"  // «Перевод от другой версии мода»: another record set — blocked (saves and patches use FormIDs)
  | "other-masters"  // «Другие мастера»: blocked
  | "new-plugin";    // the build has no plugin of that name — it would be added as a new plugin (consent)

export interface RuPluginCheck {
  plugin: string;
  target: string | null;             // the owner mod whose copy it replaces (null for "new-plugin")
  alsoComparedWith: string | null;   // the current winner, when it is another mod's copy
  verdict: RuCheckVerdict;
  mastersSame: boolean;
  recordCountSame: boolean;
  recordSetSame: boolean;
  nonTextDiff: number;               // records that differ outside text
  diffTypes: string[];               // their record types (≤ 8), e.g. ["WEAP", "NPC_"]
  cyrillic: number;                  // visible strings of the translation copy (shows it is Russian)
  latin: number;
  eslFix: boolean;                   // the original is light, the translation is not, same record set: DXMod sets the flag on the translation's own copy («Флаг ESL как у оригинала»)
  hiddenBy: string | null;           // a higher-priority mod ships the same plugin: the translation would be hidden («Перевод будет скрыт копией в “…”»)
  hiddenByTool: "eslifier" | null;   // that copy is ESLifier output: the answer is «Пересобрать ESLifier», not «выше копии»
  identical: boolean;                // byte-identical to the copy the game loads now (loose files; a copy inside a BSA never counts) — «уже стоит»
  aboveCopy: "offer" | "refused" | null;   // «Поставить перевод выше копии»: offer — the checkbox is shown (on by default); refused — not possible (another version of the plugin; the reason is in warnings); null — no hiding copy, or it is overwrite / tool output (no checkbox)
}

export interface RuStringsCheck {
  plugin: string;                    // strings\<plugin>_russian.*
  files: number;                     // tables in the archive (1–3)
  pluginLocalized: boolean;          // the build's plugin of that name is localized (else the tables do nothing)
  idsUsed: number;                   // lstring ids the plugin uses
  idsMissing: number;                // of them, absent from the tables
  russian: boolean;                  // the tables hold Russian text (UTF-8 or CP1251)
  identical: boolean;                // every table is byte-identical to the one the game loads now
}

export interface RuMenuCheck {
  file: string;                      // Interface\Translations\<base>_RUSSIAN.txt
  base: string;
  keysTotal: number;                 // keys of the English file in the build (0 when there is none)
  keysMissing: number;               // English keys absent from this file («Нет перевода для N ключей»)
  encodingOk: boolean;               // UTF-16 LE with BOM (SKSE skips anything else)
  pluginMatch: boolean;              // an active plugin has this base name (SKSE loads it only then)
  russian: boolean;
  identical: boolean;                // byte-identical to the _RUSSIAN file the game loads now
}

export interface RuInstallPlan {
  archive: string;
  forModId: number;                  // ModRow.id of the original
  original: string;                  // the original's mod name
  name: string;                      // suggested mod name «<оригинал> - RU» (the archive's own name when it already says RU)
  existing: string | null;           // a mod with that name exists: when it is a translation of this original it is replaced (needsConsent; the old one moves to dxmod\replaced), otherwise the plan is blocked («выберите другое имя»)
  placement: string;                 // Russian: «Сразу после «…» (выше по приоритету), правило сортировки удержит его там»
  fomod: boolean;                    // a FOMOD archive: without `fomodSession` the plan has only this flag (no checks, not blocked) — the UI runs the FOMOD wizard (fomodStart / fomodNext / fomodBack) and plans again with the finished session
  fomodSession: string | null;       // the finished FOMOD session this plan was made with (null for plain archives)
  alreadyInBuild: boolean;           // every file of the translation is byte-identical to what the game loads now: blocked «Этот перевод уже стоит в сборке…»
  plugins: RuPluginCheck[];
  strings: RuStringsCheck[];
  menus: RuMenuCheck[];
  otherFiles: { count: number; examples: string[] };   // anything else (meshes, textures, scripts, SKSE files) — installed too, with consent
  blocked: string | null;            // Russian, null = can install
  warnings: string[];                // Russian, shown always
  needsConsent: string[];            // Russian lines the owner must accept («Есть отличия кроме текста: 12 записей (WEAP, NPC_)», «В архиве не только перевод: 34 файла», «Новый плагин …»)
  regenAfter: RegenTool[];           // generated outputs that copy these names and should be rebuilt (synthesis, dyndolod, …)
}

export interface RuInstallRequest {
  archive: string;
  forModId: number;
  name: string;                      // the mod folder name (validated by the core)
  acceptWarnings: boolean;           // the owner accepted every needsConsent line
  fomodSession: string | null;       // the finished FOMOD session (kind "done") the plan was made with; null for plain archives
  placeAboveCopies: boolean;         // answer to «Перевод будет скрыт копией»: put the translation above the plain duplicate (never above ESLifier output)
  source: { nexusModId: number; fileId: number | null; version: string | null } | null;   // where it came from (links the translation to the original for «может устареть»)
}

export interface RuInstalledTranslation {
  modName: string;                   // a translation installed by DXMod
  forMod: string;                    // the original's mod name
  nexusModId: number | null;
  fileId: number | null;
  version: string | null;            // the translation's version
  originalVersion: string | null;    // the original's meta.ini version at install time
  installedAt: string;               // ISO
  enabled: boolean;
  stale: boolean;                    // the original's version changed since: «может устареть»
  originalMissing: boolean;          // the original is gone or disabled: offer «Убрать перевод»
}

/**
 * A record is a regression when its final name is Latin while an earlier plugin gave it a Cyrillic one. Stage D: the
 * final name counts what DSD JSON files of OTHER mods replace (a name another DSD file makes Russian is not a
 * regression); DXMod's own «Русские названия» files are left out of that, so a rebuild still sees every record they fix.
 */
export interface RuRegression {
  plugin: string;                    // the winning plugin that brings English names back
  mod: string;
  records: number;
  byType: { type: string; label: string; count: number }[];
  examples: { english: string; russian: string; russianFrom: string }[];   // ≤ 3; russianFrom: the plugin with the Russian name
  toolOutput: "synthesis" | "dyndolod" | "eslifier" | null;               // a generated plugin: «пересоберите», not «найдите перевод»
  fixed: number;                     // stage D: records of this plugin DXMod's DSD file brings back now (same Russian text)
  included: boolean;                 // stage D: not unticked by the owner («Русские названия» covers this plugin)
}

/**
 * «Русификатор», stage D «Русские названия» (decision 22.11.2026: through Dynamic String Distributor, Nexus 107676,
 * which the build already has; not an own ESL; ru-radar-design.md §12). For every regression of an included winning
 * plugin DXMod writes the Russian name into a DSD JSON file of one DXMod-made mod «DXMod - Русские названия (DSD)»:
 * `SKSE\Plugins\DynamicStringDistributor\<winning plugin>\DXMod - Русские названия.json`, a JSON array of
 * `{ "form_id": "<6 hex>|<origin plugin>", "type": "<REC> FULL", "string": "<the exact Russian name>" }`
 * (the origin plugin defines the record; the folder is the winning plugin, so DSD reads the file only while that plugin
 * is active and gives it that plugin's load-order priority). No plugin is added and no record is copied: DSD replaces
 * only the name in game. The radar compares the mod's files with the regressions on every scan (`stale`).
 */
export interface RuNamesDsd {
  installed: boolean;                // SKSE\Plugins\DynamicStringDistributor.dll is in the winning Data (an enabled mod ships it)
  mod: string | null;                // the mod that ships it
  version: string | null;            // its meta.ini version (display only)
}

export interface RuNamesState {
  mod: string | null;                // «DXMod - Русские названия (DSD)» when it exists in the profile
  enabled: boolean;
  entries: number;                   // entries in its JSON files now
  builtAt: string | null;            // ISO of the last build
  fixed: number;                     // regressions its files bring back now (same Russian text)
  pending: number;                   // regressions of included plugins its files do not cover (new since the build; all of them before the first build)
  extra: number;                     // its entries no longer needed (that English winner is gone, or the Russian name changed)
  stale: boolean;                    // the mod exists and pending + extra > 0 → «Обновить русские названия»
  excluded: string[];                // winning plugins the owner unticked (kept per profile, as written by the owner)
  dsd: RuNamesDsd;
}

export interface RuNamesPlanPlugin {
  plugin: string;                    // the winning plugin (the DSD folder name)
  mod: string;
  records: number;
  byType: { type: string; label: string; count: number }[];
  examples: { english: string; russian: string; russianFrom: string }[];   // ≤ 3
  toolOutput: "synthesis" | "dyndolod" | "eslifier" | null;               // a generated plugin: a rebuild of that tool would fix it too (warnings say so)
  included: boolean;                 // not in the `excluded` the plan was asked with
}

export interface RuNamesPlan {
  mod: string;                       // «DXMod - Русские названия (DSD)»
  exists: boolean;                   // the mod is already there: its files are rewritten (files of unticked plugins removed)
  dsd: RuNamesDsd;
  plugins: RuNamesPlanPlugin[];      // every winning plugin with regressions, most records first
  entries: number;                   // entries that will be written (included plugins)
  files: number;                     // JSON files (one per included winning plugin)
  skipped: { reason: string; count: number }[];   // Russian: records left out and why («Мастер записи не активен», …)
  blocked: string | null;            // Russian, null = can build: «Нужен Dynamic String Distributor (Nexus 107676) — установите и включите его», «MO2 запущен — закройте его», «Нечего возвращать — английских названий поверх русских нет»
  warnings: string[];                // Russian, shown always (e.g. Synthesis / DynDOLOD: their rebuild after the translations would fix the same names)
}

export interface RuRadarReport {
  profile: string;
  language: string;                  // sLanguage as read (upper case); ≠ "RUSSIAN" → rows empty, notice set
  notice: string | null;             // «Игра не на русском (sLanguage=ENGLISH)», «Сборка не открыта», …
  scannedAt: string | null;          // ISO; null before the first scan
  scanning: boolean;
  progress: { done: number; total: number } | null;   // plugins scanned, while scanning
  counts: { ru: number; partial: number; none: number; nothing: number; minor: number };
  mods: RuModRow[];                  // every owner with a plugin or a menu (statuses ru / nothing included)
  regressions: RuRegression[];
  menusDollarKeys: number;           // menus that show $keys (state "missing", kind "txt", pluginMatch)
  menusEnglish: number;              // _RUSSIAN files with English text (DXMod copies included)
  slots: { full: number; maxFull: number };   // full (non-light) plugins: 254 / 254 here
  copyMod: string | null;            // the DXMod mod with the MCM copies, when it exists
  search: RuSearchStatus | null;     // stage B: the running or last search of this session; null = none yet
  nexusConnected: boolean;           // a Nexus key is stored («Найти перевод» needs it)
  translations: RuInstalledTranslation[];   // stage C: translations DXMod installed in this profile
  names: RuNamesState | null;        // stage D: «Русские названия» through DSD; null = an older core without stage D
}

/**
 * «Умные патчи», stage A «Советы LOOT» (docs\notes\smart-patches-design.md §5.1, decisions §8). The LOOT masterlist's
 * messages, requirements, incompatibilities and dirty-plugin data evaluated by libloot for the active profile (the
 * DXMod LOOT session; files from mods' `Root\` folders are seen as the game sees them). Local, ~1 s, read-only except
 * `applyLootAdvice`. Shown: missing patches and errors in view, LOOT notes collapsed («Патчи и ошибки»).
 * The preflight adds one Info issue `loot-advice` (category "plugins", not blocking) «Советы LOOT: 2 ошибки, 8 патчей»
 * while counts.errors + counts.patches > 0 (from the last evaluation when the plugin list and the masterlist are
 * unchanged); the UI links it to the screen «Умные патчи».
 */
export type LootAdviceGroup =
  | "patch"       // a compatibility patch for two mods of the build (LOOT: patch3rdParty, patchProvided, patchIncluded, …)
  | "patch-hub"   // a patch compilation for a mod of the build (compatPatch, compatPatchForX)
  | "redundant"   // a plugin is already included in another active one (alreadyInX, useOnlyOneX, …) — LOOT error
  | "missing"     // a required plugin / file / resource is missing (requiresX, failed req)
  | "conflict"    // incompatible plugins both active (compatIssuesWithX, present inc)
  | "outdated"    // an old version of a plugin (obsolete, patchOutdated, versionXIncY, …)
  | "dirty"       // the plugin's CRC is listed as dirty
  | "note";       // anything else (shown collapsed)
export type LootPatchStatus =
  | "absent"        // the patch is not in the build: open its Nexus page
  | "disabled"      // its plugin is in the build but inactive / in a disabled mod: «Включить»
  | "covered"       // the build already has it under another name (an active non-generator plugin masters both mods, or a mod with the patch page's Nexus id): collapsed «Похоже, уже есть»
  | "in-installer"  // LOOT: the patch is inside the advising mod's installer and its archive is on disk: «Переустановить и отметить патч»
  | "hub-installed";// patch-hub: a mod with the hub's Nexus id is installed
export type LootAdviceAction =
  | { kind: "enable-plugin"; plugin: string }                 // status disabled: enable the plugin (its mod too)
  | { kind: "disable-plugin"; plugin: string }                // group redundant: «Выключить лишний плагин»
  | { kind: "open-nexus"; modId: number }                     // UI: openNexusPage(modId, true)
  | { kind: "reinstall"; mod: string; archive: string };      // UI: the installer with this archive (stage C ticks the patch)

export interface LootAdviceItem {
  id: string;                   // stable: "<plugin>|<anchor>|<hash of the substitutions>" (or "general|…"), used by «Скрыть»
  group: LootAdviceGroup;
  severity: "say" | "warn" | "error";   // LOOT's message type (requirements / incompatibilities: "error")
  plugin: string | null;        // the advising plugin; null for a general message
  mod: string | null;           // the mod that provides it (folder name)
  title: string;                // Russian, DXMod's own, e.g. «Нет патча: Trade and Barter + Beyond Skyrim – Bruma», «Лишний плагин: man_MeridiaShrine.esp»
  text: string;                 // LOOT's Russian text (markdown links kept); English when LOOT has none
  english: string;              // LOOT's English text («Почему так»)
  links: string[];              // URLs from the text
  nexusModId: number | null;    // the patch / hub page (patchProvided / patchIncluded: the advising mod's page)
  status: LootPatchStatus | null;   // for patch / patch-hub; null for the other groups
  evidence: string[];           // Russian lines: «активен «Embers XD - Patch - Campfire.esp» (мастера: Campfire.esm, Embers XD.esp)», «условие LOOT: …»
  action: LootAdviceAction | null;
  hidden: boolean;              // «Скрыть»: kept per profile until the item's text or condition changes
}

export interface LootAdvice {
  masterlist: MasterlistInfo;
  items: LootAdviceItem[];      // every fired item, hidden ones included (flagged); order: errors, patches, the rest
  counts: { patches: number; errors: number; notes: number; hidden: number };   // not hidden: patches = group patch with status absent | disabled | in-installer; errors = severity error
  checkedAt: string | null;     // ISO of this evaluation; null = never ran
  running: boolean;
  ms: number;                   // the last evaluation
  notes: string[];              // Russian: «Masterlist LOOT не загружен — обновите его в «Сортировке»», «Сборка не открыта», …
}
/**
 * «Умные патчи», stage B (smart-patches-design.md §2, §5.2; the owner's decision 22.11 «Только по кнопке»): pair
 * patches on Nexus for ONE mod, on a click — in the mod inspector and after installing a Nexus mod. Official API v2
 * only, with the connected account's key: the mod's `modsRequiringThisMod` (all pages) and each requirer's own
 * `nexusRequirements`. A pair patch for A is a Nexus mod that requires A AND at least one other mod B of this build.
 * Nothing is downloaded or installed and the build is not touched: «Открыть на Nexus» is `openNexusPage(id, true)`;
 * the owner downloads through the normal nxm / Premium flow. Adult mods are listed with «18+» (ru-radar «вкл. 18+»).
 * A common dependency of the build (> 300 requirers on Nexus: Address Library, USSEP…) is a partner only when the
 * candidate's name mentions it. ≤ 40 API requests per click (3 for a mod with ≤ 80 requirers — its page, the forward
 * checks, the requirer counts of the build mods the candidates need; 2 when none needs one; ~25 for USSEP-size); cached
 * per Nexus id 7 days.
 */
export type PairPatchState =
  | "found"        // ≥ 1 candidate
  | "none"         // no Nexus mod requires this one together with another mod of the build
  | "framework"    // too many requirers to read within one click's budget (a base for thousands of mods): note says search from the other mod
  | "error";       // note: the Russian reason (no key, Nexus does not know the id, rate limit, no connection); never cached

export interface PairPatchBuildMod {
  nexusModId: number;
  name: string;                      // the build's mod folder (the first one when several share the id)
  enabled: boolean;                  // any of its folders is enabled in the profile
}

export interface PairPatchCandidate {
  nexusModId: number;
  title: string;                     // the page name
  author: string;
  version: string | null;
  updatedAt: string | null;          // ISO
  adult: boolean;                    // «18+»
  url: string;                       // https://www.nexusmods.com/skyrimspecialedition/mods/<id>
  downloads: number | null;
  partners: PairPatchBuildMod[];     // the OTHER mods of this build it requires (B, …); always ≥ 1; a common dependency only when the name mentions it (why: «… (упомянут в названии)»)
  missing: { nexusModId: number; name: string }[];   // its other Nexus requirements that are not in the build («Нужен ещё: …»)
  requirementsUnread: number;        // requirements beyond the ones read (its page lists more than DXMod reads); 0 normally
  looksLikePatch: boolean;           // the name says patch / patches / compat… / fix / патч / совмест…, or carries the names of both mods
  why: string[];                     // Russian, e.g. «требует ваш мод «SmoothCam»», «в названии: patch»
}

export interface PairPatchSearch {
  nexusModId: number;
  state: PairPatchState;
  checkedAt: string;                 // ISO of the Nexus answer (the cache keeps it 7 days)
  title: string | null;              // this mod's page name on Nexus (null when Nexus did not answer)
  requirersTotal: number;            // Nexus mods that require this one (all of them)
  requirersRead: number;             // how many of them were read (= total unless "framework" / "error")
  candidates: PairPatchCandidate[];  // looksLikePatch first; then nothing missing first; then the newest; then the most downloaded
  installed: PairPatchBuildMod[];    // requirers that are already in the build (patches and add-ons you have)
  requests: number;                  // API v2 requests of this click (0 = from the cache)
  fromCache: boolean;
  note: string | null;               // Russian: the framework / error reason, or a remark («Nexus показал 80 из 81 зависимого мода»)
}
/**
 * «Карта мира конфликтов» (docs\notes\conflict-map-design.md; the owner's decisions 23.11.2026: only lost edits are
 * highlighted, the owner's paper map when installed else a relief drawn from the landscape, every world with Tamriel
 * first, the scan runs when the screen opens, stale generators violet with «Перегенерировать»). Read-only: nothing in
 * the build is written; MO2 may run. Stage A: the core and a grid view (`image` null); stage B: the pictures.
 */
export type WorldLayer = "land" | "navmesh" | "objects" | "cell";   // LAND (+ seams) / NAVM / placed references / the CELL record
export type WorldCellClass =
  | "lost"        // a mod's edit is lost: the winner neither carries it nor has that mod as a master (red)
  | "generator"   // lost only to a generator's output (Occlusion.esp, DynDOLOD, Synthesis, ParallaxGen…): stale, rebuild it (violet)
  | "kept"        // ≥ 2 mods edit one record and a patch / merge keeps both (amber, «подробно» only)
  | "overlap"     // ≥ 2 mods in the cell, no shared record (grey, «подробно» only)
  | "single";     // one mod over the base game (not coloured)

/**
 * Stage C, preflight: an info issue `id: "world-map"` (category "plugins") «Карта мира: N ячеек с потерянными правками»
 * from the LAST scan of this session when it matches the current lists (no scan is started for it — the owner's decision:
 * the map scans when its screen opens); items = the worlds with lost cells, most first («Скайрим: 1 811 ячеек»). The window
 * shows «Открыть «Карту мира»» on it.
 */
export interface WorldSummary {
  key: string;                       // "<owner plugin>|<FormID hex>", e.g. "Skyrim.esm|0000003C" — never the editor id (they repeat)
  editorId: string;                  // "Tamriel"
  name: string | null;               // the in-game name (FULL), Russian when the build has it; null = none
  owner: string;                     // the plugin that defines the world
  plugins: number;                   // non-base plugins with exterior data in it
  cells: number;                     // cells touched by a non-base plugin
  lostCells: number;                 // cells with class "lost" in any layer
  generatorCells: number;            // cells whose worst class is "generator"
  picture: "paper" | "relief" | "grid";   // what getWorldMap will draw under the cells (stage A: always "grid")
}

export interface WorldList {
  worlds: WorldSummary[];            // Tamriel first, then by lostCells, then by cells; worlds with no non-base data are left out
  scannedAt: string | null;          // ISO of the merge; null = never
  ms: number;                        // the last scan (walk + merge + compare)
  plugins: number;                   // active plugins of the profile
  pluginsWithWorld: number;          // of them with exterior world data
  unreadable: string[];              // plugins read only partly (damaged / over the caps), shown as a warning
  notes: string[];                   // Russian: «Сборка не открыта», «Профиль изменился — пересчитано», …
}

export interface WorldCell {
  x: number;                         // cell grid (XCLC); a cell spans world units [x·4096, (x+1)·4096)
  y: number;
  cls: Record<WorldLayer, WorldCellClass | null>;   // null = no non-base data of that layer in the cell
  lost: Record<WorldLayer, number>;  // records whose edit is lost («generator» losses included)
  kept: Record<WorldLayer, number>;  // records two mods edit and a patch keeps
  plugins: number;                   // non-base plugins with data in the cell
  seams: ("e" | "n")[];              // a landscape seam > 16 units on this cell's east / north edge, new against the base state
  deletedNavmesh: number;            // deleted NAVM records (crash risk) — a marker
  twoLand: boolean;                  // two LAND records in one cell — a marker
}

export interface WorldLossPair {
  loser: string;                     // plugin whose edits are lost
  winner: string;                    // plugin that wins those records
  lost: Record<WorldLayer, number>;
  cells: number;
  generator: boolean;                // the winner is a generator output
  // Stage C (links): the mods behind the two plugins and the tool that rebuilds a generator winner.
  loserMod: string | null;           // the mod whose page loserNexusModId is: the lowest-priority provider of the plugin with a page (the original under a translation that overrides it); else the providing mod (null = the game's Data)
  loserNexusModId: number | null;    // its Nexus page (Skyrim SE meta.ini id) — «Найти патчи на Nexus»
  winnerMod: string | null;
  winnerNexusModId: number | null;
  regenTool: RegenTool | null;       // generator winners only: the «Автоперегенерация» tool whose output provides the plugin (DynDOLOD / xLODGen output → "dyndolod" / "xlodgen", Synthesis.esp → "synthesis"); null = not a generator or no tool knows it (Bashed / Smashed patch, ParallaxGen)
}

export interface WorldMap {
  world: WorldSummary;
  cells: WorldCell[];                // only cells touched by a non-base plugin
  bounds: { minX: number; maxX: number; minY: number; maxY: number };   // of the world's cells with any data (base included)
  image: {                           // null = draw a grid (stage A, or no picture for this world)
    url: string;                     // served by the core (dxpreview scheme), PNG / downscaled DDS
    width: number;
    height: number;
    transform: { ax: number; bx: number; ay: number; by: number };     // pixel = (ax·X + bx, ay·Y + by) for grid units X, Y (cell (x, y) spans X ∈ [x, x+1], Y ∈ [y, y+1]); ay < 0: north is up
    source: string;                  // Russian: «Бумажная карта: Skyrim and Solstheim Paper Map» / «Рельеф по ландшафту сборки»
  } | null;
  pairs: WorldLossPair[];            // «Где больше всего потерь»: top 20 by lost records
  generation: number;                // the scan this map belongs to
}

export interface WorldCellPlugin {
  plugin: string;
  mod: string | null;                // the mod folder that provides the file; null = the game's Data
  nexusModId: number | null;         // of that mod (for «Найти патчи на Nexus»)
  index: string;                     // load-order index as xEdit shows it: "1A" / "FE:012"
  isBase: boolean;                   // the game's masters and Creation Club (folded in the panel)
  generator: boolean;
  counts: Record<WorldLayer, { added: number; changed: number; wins: number }>;
  lostEdits: number;                 // its records in this cell whose edit is lost
  movedRefs: number;                 // references it moves into or out of this cell
  deletedRefs: number;
}

export interface WorldCellRecord {
  formId: string;                    // "0001A2B3" resolved in load-order terms, plus the owner: see `owner`
  owner: string;                     // the plugin that defines the record
  kind: string;                      // "CELL" | "LAND" | "NAVM" | "REFR" | "ACHR" | …
  editorId: string | null;
  baseName: string | null;           // for references: the placed object's name or editor id
  winner: string;
  losers: { plugin: string; lost: string[]; generator: boolean }[];   // lost: Russian subrecord names — «позиция», «высоты», «раскраска текстур», «форма навмеша», «другой объект», «включение от родителя», …
}

export interface WorldCellPair {
  loser: string;
  winner: string;
  lost: number;                      // records
  what: string[];                    // Russian subrecord names
  generator: boolean;
  loserMod: string | null;           // stage C, as in WorldLossPair
  loserNexusModId: number | null;
  winnerMod: string | null;
  winnerNexusModId: number | null;
  regenTool: RegenTool | null;
}

export interface WorldCellDetail {
  world: string;                     // WorldSummary.key
  x: number;
  y: number;
  title: string;                     // «Тамриэль (26, 25)»
  plugins: WorldCellPlugin[];        // load order: plugins with data in this cell or moving a reference into / out of it (the same set WorldCell.plugins counts)
  pairs: WorldCellPair[];            // «Что потеряно», by pair; lost = records; base-game / Creation Club losers are left out (as on the map)
  lostRecords: number;               // records of this cell with a lost edit (the unit of WorldCell.lost, summed over layers)
  records: WorldCellRecord[];        // lost first, at most 200
  recordsTotal: number;
  generation: number;                // the scan this panel belongs to (WorldMap.generation); another value = the build changed, reload the map
  seams: { side: "e" | "n" | "w" | "s"; units: number; neighbourWinner: string; winner: string }[];
}
export interface RuMenuCopyPlan {
  mod: string;                       // «DXMod - MCM на английском (вместо $ключей)»
  exists: boolean;                   // the mod is already there: new copies are added to it
  items: { base: string; from: string; fromMod: string; keys: number; to: string }[];   // to: Interface\Translations\<base>_RUSSIAN.txt
  skipped: { base: string; reason: string }[];      // Russian reason: «нет английского файла», «файл в BSA не читается», …
  blocked: string | null;            // Russian, e.g. «MO2 запущен — закройте его»
}

/* ── MO2 parity, part 1: list actions (`docs\notes\mo2-vortex-parity.md` §6, items 1–8) ─────────────
 * Everything here works the way MO2 2.5 stores it, so MO2 opens the build unchanged afterwards:
 * - a mod is a folder in the instance's mods directory with `meta.ini` (QSettings INI, keys in [General]);
 * - a separator is a folder «<name>_separator»; its colour is meta.ini `color` (QColor, MO2's own format);
 * - a copy of a mod is a folder «<name>_backup<N>» (N = 1, 2… first free; MO2 treats it as a backup that can't be enabled);
 * - short note = `comments`, long note = `notes`, version / author / link / Nexus id = `version`, `author`, `url`
 *   (+ `hasCustomURL=true`), `modid`; ignored update = `ignoredVersion`.
 * Every write refuses with a Russian reason while MO2 runs (it rewrites the lists when it exits), while the game or a tool
 * started from DXMod runs, for unknown ids and for rows the action doesn't fit (a separator for renameMod etc.);
 * the click in the window (after its own dialog) is the consent. Names are checked the same way everywhere: trimmed,
 * 1–120 characters, no < > : " / \ | ? * or control characters, no trailing dot, not a Windows device name (CON, NUL, COM1…),
 * not ending with "_separator" or "backup<digits>" (MO2 would take the folder for a separator or a copy), and no other
 * folder of the mods directory with the same name ignoring case. Overwrite is never touched.
 * Changes of the lists or folders record one «Машина времени» event (kind "edit"; a copy restore — "update", so the previous
 * folder comes back from dxmod\replaced); meta-only changes (notes, colour, version, ignore) record none and must not show up
 * later as «изменено вне DXMod». */

/** Result of one list action. */
export interface ModEditResult {
  id: number | null;            // the row this call created or renamed, as listMods returns it now (to scroll to and select); null when none
  message: string;              // Russian, e.g. «Переименован: «Old» → «New»», «Создан разделитель «Графика»», «Копия: «X_backup1»»
  timelineEventId: string | null;
}

/** «Сведения» of a mod (meta.ini). An empty string clears the field; nexusId null = not from Nexus (modid=0).
 *  getModInfo answers meta.ini's own values (not ModRow's computed ones: ModRow.author may be Nexus's uploader,
 *  ModRow.url the Nexus page of the id, ModRow.nexusId the page read from the archive name) — the window edits these. */
export interface ModInfoEdit {
  version: string;              // ≤ 64 characters, e.g. "1.2.3"
  author: string;               // ≤ 120 characters; getModInfo: meta.ini author only (never the uploader)
  url: string;                  // "" or an http(s) address (saved with hasCustomURL=true); getModInfo: the mod's own link only (hasCustomURL), else "".
                                // setModInfo: the Nexus page of the old or the new id is no own link (not saved; an own link it replaces is cleared);
                                // "" clears the own link (a link meta.ini keeps without hasCustomURL stays)
  nexusId: number | null;       // positive whole number; getModInfo: meta.ini modid (null when 0 / missing)
}

/** «Экспорт списка»: "text" — readable list by sections for a forum or a friend; "csv" — a table (UTF-8 with BOM, «;»,
 *  columns: Приоритет; Раздел; Мод; Включён; Версия; Автор; Nexus ID; Ссылка; Заметка). Separators give their names to the
 *  «Раздел» column and to the section headers of the text; enabledOnly leaves out switched-off mods (and empty sections). */
export type ModListExportFormat = "text" | "csv";

/* ── MO2 parity, part 3, stage 4 (`docs\notes\mo2-parity-part3-stage4.md`): «Новая сборка» — a build from scratch in MO2 2.5's
 * portable layout on the chosen drive (<folder>\ModOrganizer.ini, mods, downloads, profiles\<profile>, overwrite, portable.txt):
 * ModOrganizer.ini as MO2's CreateInstanceDialog writes it (gameName, gamePath=@ByteArray, game_edition, profile defaults) plus
 * selected_profile and [customExecutables] with the game folder's programs (always «SKSE» first, <game>\skse64_loader.exe even before the starter pack brings it — «Играть» is then `missing`; the others when their file is there), the
 * profile's lists / settings.ini / own INIs as createProfile makes them. Nothing is written to C: (no MO2 «global» instance).
 * As built: CRLF, Qt 6 key order; no `version` / `first_start` (MO2 asks its usual first-start questions on its first open, as for
 * an instance it made itself); ModOrganizer.ini is written last; on an error everything made goes again (an empty folder of the
 * owner stays, empty). */
export type GameStore = "steam" | "gog" | "epic" | "unknown";

/** A Skyrim SE / AE installation found on this PC (MO2's game plugin search + Steam libraries). */
export interface GameInstall {
  path: string;                 // the folder with SkyrimSE.exe
  store: GameStore;             // by files as MO2: Galaxy64.dll → gog, EOSSDK-Win64-Shipping.dll → epic, else steam
  version: string | null;       // SkyrimSE.exe file version, e.g. "1.6.1170.0"
  source: string;               // Russian: where it was found («реестр Steam» / «реестр Bethesda» (the Bethesda Softworks key of a non-Steam copy), «GOG», «Epic Games», «библиотека Steam», «открытая сборка»); order: registry, GOG, Epic, Steam libraries, the open build's game last
  skse: boolean;                // skse64_loader.exe is next to the game
}

export interface NewInstanceOptions {
  name: string;                 // the build's own name: DXMod's build title (setBuildName) and the folder name suggestion; 1–48 chars
  folder: string;               // the build folder: must not exist, or be empty
  gamePath: string;             // the folder with SkyrimSE.exe
  profile: string;              // the first profile, e.g. «Основной» (names checked as createProfile)
  localSaves: boolean;          // own saves folder (default true: a new build does not mix saves with other builds)
  localSettings: boolean;       // own INIs (copies of the current ones / Skyrim_Default.ini / empty), default true
  archiveInvalidation: boolean; // MO2 «Automatic archive invalidation», default true
}

export interface NewInstanceCheck {
  folder: string;               // normalised full path (as typed when it is not a full path)
  problems: string[];           // Russian, blocking (createInstance refuses with the first), in this order: «Введите название сборки» / «Название длиннее 48 символов»; «В этой папке нет SkyrimSE.exe…»; the path: «Укажите полный путь…» (not «X:\…»), bad characters < > : " | ? *, a folder name ending in «.» or « », a Windows device name («CON»…), «Диска X: нет на этом компьютере»; the folder: «По этому пути лежит файл…», «Папка не пуста…», «В папке осталась недоделанная новая сборка…» (only what an interrupted creation leaves: its folders, portable.txt, the temporary ini), «Папка недоступна: …»; «Папка сборки внутри папки игры…» / «Папка игры внутри папки сборки…»; the profile name (createProfile's texts: empty, over 80, < > : " / \ | ? *, ending in «.» or « », a device name, a DXMod service name)
  warnings: string[];           // Russian, not blocking: inside Program Files; under 10 ГБ free; another drive than the game; the system drive (with «лучше выбрать другой диск» only when this PC has another fixed drive); a game folder inside another MO2 build (its «Stock Game»: both builds would change one game folder)
  freeBytes: number | null;     // free space on the folder's drive
  store: GameStore;             // of gamePath ("unknown" without SkyrimSE.exe)
  version: string | null;       // of gamePath
  executables: string[];        // the programs the list will have, MO2's order: always «SKSE» first (its loader there or not: the starter pack installs SKSE as a mod with Root, where the launch finds it), then «Skyrim Special Edition», «Skyrim Special Edition Launcher», «Creation Kit» when their file is in the game folder
}

/* ── MO2 parity, part 3, stage 1 (`docs\notes\mo2-vortex-parity.md` §6, item 14 + the mod colour of item 18): endorse /
 * track mods on Nexus ONLY on a click (never in the background), stored as MO2 2.5 stores them — meta.ini `endorsed`
 * (0 = not endorsed, 1 = endorsed, 3 = «не буду одобрять»; no key = unknown) and `tracked` (0 / 1). Requests as MO2:
 * POST v1/games/<domain>/mods/<id>/endorse.json or abstain.json with {Version: meta.ini `version` as written — MO2 sends
 * its parsed canonicalString}; POST / DELETE
 * v1/user/tracked_mods.json?domain_name=<domain> with {mod_id}; GET v1/user/endorsements.json and v1/user/tracked_mods.json.
 * <domain> comes from meta.ini `gameName` (SkyrimSE / empty → skyrimspecialedition, Skyrim → skyrim, Fallout4 → fallout4…).
 * Writes refuse (Russian) while MO2 / the game / a tool runs, like every list edit; the Nexus key is never shown. */
export type EndorseState = "yes" | "no" | "never";

/** endorse / unendorse (Nexus «abstain»: the answer's status decides — «Abstained» → never, else no) / never (local only, no request,
 *  the selected rows only — not the other rows of the same Nexus mod — as MO2 «Won't endorse») / track / untrack. */
export type NexusMarkAction = "endorse" | "unendorse" | "never" | "track" | "untrack";

export interface NexusMarkResult {
  changed: number;              // rows whose meta.ini mark changed (rows sharing one Nexus mod all follow a request; «never» only the selected rows)
  unchanged: number;            // setNexusMark: already so — nothing sent, no key needed (Nexus mods; rows for «never»); message «…, уже так: N». 0 for syncNexusMarks
  failed: { modId: number; name: string; reason: string }[];   // modId = ModRow.id. Russian: «Nexus: вы ещё не скачивали этот мод с этого аккаунта», «…через 15 минут после скачивания», «свой мод одобрить нельзя», no version, an unknown game (meta.ini gameName), key / limit / network («Не отправлено: …» for the mods after it)
  skipped: string[];            // display names left alone: no Nexus id, separators, rows without a folder, copies (_backupN)
  message: string;              // Russian summary
}

/* ── MO2 parity, part 2 (`docs\notes\mo2-vortex-parity.md` §6, items 9–13): profiles, Overwrite, categories by hand,
 * own programs, hidden files. As in part 1: everything is stored the way MO2 2.5 does; every write refuses (Russian) while
 * MO2, the game or a tool started from DXMod runs, and for DXMod's service profiles («Охотник», «Примерочная»); the click
 * after the window's own dialog is the consent; nothing is erased — what goes away moves to <instance>\dxmod\replaced. */

/** A profile of the instance (folder <instance>\profiles\<name>: modlist.txt, plugins.txt, loadorder.txt, settings.ini…). */
export interface ProfileInfo {
  name: string;
  active: boolean;              // DXMod's active profile
  mo2Selected: boolean;         // ModOrganizer.ini `selected_profile` (what MO2 opens)
  test: boolean;                // DXMod's own service profile (hidden in the stage dropdown; never renamed / removed here)
  localSaves: boolean;          // settings.ini [General] LocalSaves: own saves folder <profile>\saves
  localSettings: boolean;       // settings.ini [General] LocalSettings: own Skyrim.ini / SkyrimPrefs.ini / SkyrimCustom.ini in the profile
  automaticArchiveInvalidation: boolean;   // settings.ini [General] AutomaticArchiveInvalidation (shown, kept)
  enabledMods: number;
  activePlugins: number;
  saves: number | null;         // its own saves when localSaves, else null (the shared My Games folder)
  modified: string | null;      // ISO, newest list change
}

/** «Новый профиль»: from = the profile to copy (its lists, settings.ini, own INIs and — when copySaves — own saves);
 *  null = an empty profile as MO2 makes it (every mod off, the base game plugins only). */
export interface ProfileCreate {
  name: string;
  from: string | null;
  localSaves: boolean;
  localSettings: boolean;       // with from = null: the profile gets copies of the current INIs (MO2 does the same)
  copySaves: boolean;           // only with from + localSaves on both: copy the source profile's own saves
}

export interface ProfileOptions {
  localSaves: boolean;          // on: <profile>\saves is created (existing saves of My Games are not moved); off: the folder stays, unused
  localSettings: boolean;       // on: the profile gets copies of the INIs the game uses now (unless it already has its own); off: they stay, unused
}

/** Overwrite (<instance>\overwrite): files tools and the game wrote through the VFS that no mod owns. */
export interface OverwriteEntry {
  path: string;                 // relative to Overwrite, e.g. "SKSE\Plugins\ConsoleUtilSSE.log"
  bytes: number;
  modified: string;             // ISO
  kind: "settings" | "cache" | "log" | "generated" | "save-data" | "other";
  owner: string | null;         // the highest-priority enabled mod that ships the same path (where «Вернуть в моды» puts it); null = none
}

export interface OverwriteInfo {
  files: number;
  bytes: number;
  folders: { folder: string; files: number; bytes: number; tool: string | null }[];   // top folders, biggest first; tool = the program that likely wrote it («Nemesis», «BodySlide»…)
  entries: OverwriteEntry[];    // newest first, ≤ 2000 (files counts all)
  truncated: boolean;
}

export interface OverwriteResult {
  moved: number;                // files acted on
  skipped: string[];            // ≤ 20 paths left where they were (with the reason in `message`)
  movedTo: string | null;       // the mod folder or dxmod\replaced\overwrite-<stamp>
  modId: number | null;         // createModFromOverwrite: the new mod's row id
  message: string;              // Russian
  timelineEventId: string | null;
}

/** A category of MO2's categories.dat (<instance>\categories.dat; MO2's default list when the file is missing). */
export interface CategoryInfo {
  id: number;
  name: string;
  parentId: number;             // 0 = top level
  nexusIds: number[];
}

/** An entry of MO2's list for the «Свои программы» editor: hidden entries (MO2 «Hide in user interface») included. */
export interface ProgramEntry extends Executable {
  hidden: boolean;
}

/** A program of MO2's list (ModOrganizer.ini [customExecutables]) as the editor sees it. */
export interface ExecutableEdit {
  title: string;                // unique, ≤ 80
  binary: string;               // absolute path of the .exe (or .bat / .cmd / .jar)
  arguments: string;
  workingDirectory: string;     // "" = the exe's folder
  outputMod: string | null;     // MO2 «Create files in mod instead of overwrite»: profile settings.ini [custom_overwrites]; null = Overwrite
  hide: boolean;                // MO2 «Hide in user interface»
  toolbar: boolean;             // MO2 toolbar flag (kept for MO2)
}


/* ── «Коллекции Nexus», E1 «Открыть коллекцию» (`docs\notes\collections-import-design.md`, part 3 stage 5 of the MO2/Vortex
 * parity = «Рецепты» stage E). A collection is turned into a DXMod recipe (`.dxrecipe`); the recipe flow then takes it:
 * D1 plan (planRecipeInstall), D2 install of what is downloaded (installRecipe — a NEW profile), D4 verify. The user's
 * decisions (09.12.2026): plugins in the author's order (the collection's `plugins` list; LOOT only places plugins it does
 * not list); the collection's mods in ONE section «Коллекция «<name>»» ordered by its before/after rules; one download
 * pipeline for collections and recipes (stage E3 = recipes D3); a new profile by default.
 * Nexus: the collection is read by one public GraphQL request (no key); its own archive (one small file) is fetched with
 * the stored key only on a click; mod files are NOT downloaded in E1. DXMod follows the account's 18+ settings (never sends
 * `viewAdultContent: true` over them); «Slow download» is never pressed for the user. */
export interface CollectionInfo {
  domain: string;               // game domain, e.g. "skyrimspecialedition"
  slug: string;                 // the collection's slug, e.g. "tckf0m"
  revision: number;             // the revision asked for; a link without one = the latest published
  latestRevision: number | null;   // the latest published revision (null: not known); > revision → the window says «есть новее»
  status: "published" | "draft" | "retracted" | "unknown";
  name: string;
  author: string;
  summary: string | null;       // the short description
  url: string;                  // the collection page on nexusmods.com
  adult: boolean;               // 18+
  gameVersions: string[];       // as the author wrote them, e.g. ["1.6.1170"]
  game: { runtime: string | null; same: boolean | null; note: string | null };   // this build's game version against gameVersions (as RecipeInstallPlan.game; note: Russian)
  mods: number;                 // required mod files
  optionalMods: number;         // optional mod files
  totalBytes: number | null;    // the download size of all files; null when Nexus does not say
  installNotes: string | null;  // the author's installation notes
  premium: boolean | null;      // the stored account (null: no key / not checked): Premium downloads by itself later (E3), a free account presses once per file on the site
}

export interface CollectionImportOptions {
  link: string;                 // as for getCollectionInfo
  revision: number;             // the revision shown (CollectionInfo.revision): the archive of exactly this one
  optional: "none" | "all";     // the collection's optional mods: left out (as Vortex by default) or taken as lines switched off
}

export interface CollectionImport {
  info: CollectionInfo;
  recipe: string;               // the .dxrecipe written: `<build>\dxmod\collections\<slug>-r<revision>\<name>.dxrecipe` → planRecipeInstall({ path: recipe, profileName: "" })
  archive: string;              // the collection's own archive kept beside it
  converted: {
    mods: number;               // recipe lines made (without the section line)
    nexus: number;              // lines from Nexus files
    bundled: number;            // the collection's own files (type "bundle"), carried inside the recipe
    manual: number;             // "direct" / "browse" / "manual": the link and the author's instructions
    fomodChoices: number;       // mods with recorded FOMOD choices (step / group / option names; the option index is kept too)
    optionalLeftOut: number;    // optional mods not taken (optional: "none")
    plugins: number;            // the author's plugin list, in the author's load order
    rules: number;              // before/after rules used for the mod order
    rulesSkipped: number;       // rules naming a mod that is not in the collection or not found
    cycles: string[][];         // rule cycles that had to be broken (mod names), shown to the user
    iniTweaks: string[];        // the collection's «INI Tweaks» (file names): carried in the recipe, applied by E2
    later: string[];            // Russian, what DXMod does not do yet for this collection; empty since E4 (patches, «как у автора», policies are done) — kept for what a later stage may leave out
  };
  warnings: string[];           // Russian
}

export interface DxApi {
  // instance & profiles
  getInstance(): Promise<InstanceSummary | null>;
  openInstance(path: string): Promise<InstanceSummary>;
  setActiveProfile(profile: ProfileName): Promise<void>;
  /** Names the open build (per instance, DXMod settings only; works while MO2 or the game runs).
   *  Values are trimmed (whitespace runs become one space); a null, empty or blank title clears
   *  the name and its subtitle; a null or blank subtitle = none. Title max 48 characters, subtitle
   *  max 64: longer values are refused with a Russian message. Returns the updated summary. */
  setBuildName(title: string | null, subtitle: string | null): Promise<InstanceSummary>;

  // mods
  listMods(): Promise<ModRow[]>;
  setModsEnabled(ids: number[], enabled: boolean): Promise<void>;
  moveMods(ids: number[], targetPriority: number): Promise<void>;   // move as a block before targetPriority
  setModLocked(ids: number[], locked: boolean): Promise<void>;
  removeMods(ids: number[]): Promise<RemoveModsResult>;   // «Удалить мод»: folders to dxmod\replaced, out of the lists (backup + timeline event, undo in «Машина времени»); refuses while MO2 / the game / a tool runs and for separators
  /** MO2 parity part 1 (see ModEditResult above for the shared rules). */
  renameMod(id: number, name: string): Promise<ModEditResult>;            // folder renamed; every profile's modlist.txt keeps the mod's place and on/off state under the new name; DXMod's own records naming the folder (locks, try-on, dedup store, timeline diffs…) follow; refuses for separators (renameSeparator) and rows without a folder
  createSeparator(name: string, at: number | null, color: string | null): Promise<ModEditResult>;   // folder «<name>_separator» + meta.ini; put in front of the row with priority `at` (null = end of the list) in the active profile
  renameSeparator(id: number, name: string): Promise<ModEditResult>;      // «<name>_separator»; every profile follows, as renameMod
  setSeparatorColor(id: number, color: string | null): Promise<void>;     // "#rrggbb"; null = MO2 «Reset Color» (key removed)
  removeSeparator(id: number): Promise<RemoveModsResult>;                 // like removeMods for one separator: folder to dxmod\replaced, out of the active profile's list; its mods stay where they are and now belong to the section above; undo in «Машина времени»
  createEmptyMod(name: string, at: number | null): Promise<ModEditResult>;   // MO2 «Create empty mod»: folder + meta.ini (modid=0, empty version), switched on, in front of the row with priority `at` (null = end of the list), active profile only
  setModNotes(id: number, comments: string, notes: string): Promise<void>;   // short note (one line, ≤ 200) and long note (≤ 20 000, line breaks kept); "" clears; works for separators too
  getModInfo(id: number): Promise<ModInfoEdit>;                          // «Сведения» opened: meta.ini's own values (see ModInfoEdit); read-only, works while MO2 runs; refuses for separators, copies and rows without a folder
  setModInfo(id: number, info: ModInfoEdit): Promise<void>;               // «Сведения»: version / author / link / Nexus id; update checks use the new values (a new Nexus id clears the known update and the ignored one; the same id keeps them); refuses for copies
  setUpdateIgnored(ids: number[], ignored: boolean): Promise<void>;       // ignoredVersion = the known newest version (rows without a known update are skipped); a newer update later shows again
  backupMod(id: number): Promise<ModEditResult>;                         // copies the folder to «<name>_backup<N>» (real copy, not links; temp folder then rename; task «mod-backup» in onTasks; refuses when the disk lacks size + 1 GB); the copy is the last row of the list, switched off (MO2 keeps copies out of modlist.txt and can't switch them on)
  restoreModBackup(backupId: number): Promise<ModEditResult>;             // the original's folder goes to dxmod\replaced, the copy is copied back under the original's name (the copy stays); place and on/off state in every profile are kept; when the original is gone, it comes back as the last regular row (right above the copies), switched off (active profile); refuses for rows that aren't copies
  getModListText(format: ModListExportFormat, enabledOnly: boolean): Promise<string>;   // active profile, in list order; read-only, works while MO2 runs
  saveModList(format: ModListExportFormat, enabledOnly: boolean): Promise<string | null>;   // native «Сохранить как» (suggested «<сборка> — <профиль>.txt/.csv»); returns the written path, null when cancelled
  /** MO2 parity part 2 (see the block before DxApi). Profiles: names are checked like MO2 (1–80 chars, no < > : " / \ | ? *,
   *  no trailing dot / space, not a Windows device name, not taken ignoring case, never a DXMod service profile name). */
  listProfiles(): Promise<ProfileInfo[]>;
  createProfile(opts: ProfileCreate): Promise<ProfileInfo>;               // one timeline event in the new profile («Создан профиль»)
  renameProfile(name: string, newName: string): Promise<ProfileInfo>;     // folder renamed; ModOrganizer.ini selected_profile and DXMod's own records keyed by the profile follow (active profile, timeline, update batch, try-on, settings); refuses for service profiles
  removeProfile(name: string): Promise<string>;                          // the folder (with its own saves) → dxmod\replaced\profiles\<name>-<stamp>; returns that path; refuses for the active profile, MO2's selected one, the last regular profile and service profiles
  setProfileOptions(name: string, opts: ProfileOptions): Promise<ProfileInfo>;
  /** Overwrite. All writes keep MO2's layout; a file is never overwritten silently (a name clash is skipped and named). */
  getOverwrite(): Promise<OverwriteInfo>;                                  // read-only, works while MO2 runs
  createModFromOverwrite(name: string, paths: string[] | null, at: number | null): Promise<OverwriteResult>;   // MO2 «Create Mod…»: moves the files (null = all) into a new mod (meta.ini as createEmptyMod), switched on, in front of the row with priority `at` (null = end)
  moveOverwriteToMods(paths: string[] | null): Promise<OverwriteResult>;  // MO2 «Sync to Mods»: each file goes back into its `owner` (replacing that mod's copy, which goes to dxmod\replaced); files without an owner stay
  clearOverwrite(paths: string[] | null): Promise<OverwriteResult>;       // moves the files (null = all) to dxmod\replaced\overwrite-<stamp>; back only by hand («Машина времени» restores lists and mod folders, not Overwrite files)
  openOverwriteFolder(): Promise<void>;
  /** Categories by hand: meta.ini `category` = "primary,other,…" ids (MO2's format); ModRow.category then shows the primary
   *  category's name instead of the automatic section. [] clears (back to the automatic one). */
  listCategories(): Promise<CategoryInfo[]>;
  setModCategories(ids: number[], categoryIds: number[]): Promise<void>;  // categoryIds[0] = primary; separators and rows without a folder are skipped
  /** Own programs: MO2's [customExecutables] in ModOrganizer.ini, written MO2-style (size, N\title, N\binary, N\arguments,
   *  N\workingDirectory, N\hide, N\ownicon, N\steamAppID, N\toolbar; unknown keys kept); the output mod lives in the ACTIVE profile's
   *  settings.ini [custom_overwrites] (MO2 2.5 has no ownCustomOverwrite key); a new title moves its keys in every profile.
   *  Run through the VFS by `launch(title)` as before. `listExecutables` leaves hidden entries out; the editor uses `listProgramEntries`. */
  listProgramEntries(): Promise<ProgramEntry[]>;                             // every entry, hidden ones too (marked); the primary one as in listExecutables
  addExecutable(e: ExecutableEdit): Promise<Executable[]>;
  updateExecutable(title: string, e: ExecutableEdit): Promise<Executable[]>;   // title = the current title
  removeExecutable(title: string): Promise<Executable[]>;                    // refuses for the primary «Играть» entry
  getExecutable(title: string): Promise<ExecutableEdit>;                     // the editor's fields of an existing entry
  pickProgram(): Promise<string | null>;                                     // native «Открыть файл» (*.exe, *.bat, *.cmd, *.jar)
  /** Hidden files: MO2 renames <file> to <file>.mohidden — the VFS, conflicts and «Данные» skip it. */
  setFilesHidden(items: { modId: number; path: string }[], hidden: boolean): Promise<{ changed: number; skipped: string[]; message: string }>;   // path relative to the mod (without .mohidden); separators / rows without a folder / Overwrite refused
  listHiddenFiles(modId: number): Promise<string[]>;                         // a mod's hidden files, paths without .mohidden
  /** MO2 parity part 3, stage 1 (see the block before DxApi). Only on a click; requests one Nexus mod at a time (rows with
   *  the same game + Nexus id share one request), stopping the rest with a reason on a key / limit / network error. A request
   *  goes only where the mark changes, as MO2's endorse() / track(): endorse unless endorsed, unendorse only an endorsed row,
   *  track unless tracked, untrack only a tracked row (no meta.ini key = not tracked); the rest is `unchanged`; when nothing
   *  is left to send, no Nexus key is needed. Unknown ids reject (nothing sent). */
  setNexusMark(ids: number[], action: NexusMarkAction): Promise<NexusMarkResult>;
  syncNexusMarks(): Promise<NexusMarkResult>;                              // «Сверить с Nexus», as MO2 — writes only what the lists name: a mod in the endorsement list → «Endorsed» yes, «Abstained» never, another status no (a local «never» gives way only to Endorsed — unlike MO2, which never overrides it); a mod endorsed here but no longer in the list → no; others not in the list untouched. Tracked: in the list → true; not in it → false only where it is true now (no key stays null). failed = meta.ini that could not be written
  setModColor(ids: number[], color: string | null): Promise<void>;         // "#rrggbb" for regular mods and separators; null = MO2 «Reset Color» (key removed)
  /** MO2 parity part 3 stage 4 «Новая сборка» (see the block before DxApi). Read-only until createInstance. */
  findGameInstalls(): Promise<GameInstall[]>;                               // registry (Bethesda / GOG), Epic manifests, Steam libraries, the open build's game; no duplicates
  pickFolder(title: string, start?: string | null): Promise<string | null>; // native «Выбор папки»; null when cancelled
  suggestInstanceFolder(name: string): Promise<string>;                     // a free folder for the name, e.g. «D:\DXMod Сборки\<имя>» (the game's drive or the first non-system fixed drive)
  checkNewInstance(opts: NewInstanceOptions): Promise<NewInstanceCheck>;
  createInstance(opts: NewInstanceOptions): Promise<InstanceSummary>;       // creates (all or nothing: a half-made folder is removed) and opens it; refuses while the game / a tool runs
  /** MO2 parity part 3 stage 2: «необязательные» plugins (MO2 «Optional ESPs»). Moving a plugin changes Data: one timeline
   *  event, the plugin list and conflicts follow; refuses while MO2 / the game / a tool runs; a name clash is refused (nothing
   *  is overwritten). optional = true: <mod>\X.esp → <mod>\optional\X.esp; false: → the mod root.
   *  As built: the list has the root plugins first, then the optional ones (hidden *.mohidden left out); Overwrite (-1),
   *  separators and rows without a folder are refused. A plugin made optional leaves the plugin list and plugins.txt /
   *  loadorder.txt (as MO2 saves them); one brought back joins the end of the list switched off. «Откатить сюда» to a
   *  snapshot from before the move puts the file back where it was. */
  listModPlugins(modId: number): Promise<ModPluginFile[]>;
  setPluginOptional(modId: number, path: string, optional: boolean): Promise<PluginMoveResult>;
  getModConflicts(id: number): Promise<ModConflicts>;
  openModFolder(modId: number): Promise<void>;

  // plugins
  listPlugins(): Promise<PluginRow[]>;
  getPluginLimits(): Promise<PluginLimits>;
  setPluginsEnabled(names: string[], enabled: boolean): Promise<void>;
  movePlugins(names: string[], targetIndex: number): Promise<void>;
  setPluginLocked(names: string[], locked: boolean): Promise<void>;   // pins the current index (lockedorder.txt)

  // smart sort
  getSortMode(): Promise<SortMode>;
  setSortMode(mode: SortMode): Promise<void>;
  /** Long-running (LOOT on 3600+ plugins can take tens of seconds): shows up in `onTasks`. */
  previewSort(scope: SortScope, pluginStyle: PluginSortStyle): Promise<SortPreview>;
  /** Moves from the latest preview (all or a subset). "all" = every `selected` move of a fresh
   *  preview with the scope of the latest preview (default "all") and ALWAYS the "fix" plugin
   *  style, whatever style the latest preview had: "all" never applies a full LOOT order the user
   *  did not review. Fails with a clear message if the list changed since. */
  applySort(moves: SortMove[] | "all"): Promise<SortApplyResult>;
  /** The undo record lives in `<instance>\dxmod\sort-undo.json`, so undo also works after a
   *  restart; it is possible only while the list files are exactly what the sort wrote. */
  canUndoSort(): Promise<boolean>;
  undoSort(): Promise<void>;                       // restores the backup made by the last applySort / auto placement
  listSortRules(): Promise<SortRule[]>;
  addSortRule(rule: { kind: "mod" | "plugin"; subject: string; relation: "below" | "above"; target: string; note?: string | null }): Promise<SortRule>;
  removeSortRule(id: string): Promise<void>;
  getMasterlistInfo(): Promise<MasterlistInfo>;
  updateMasterlist(): Promise<MasterlistInfo>;     // downloads the LOOT masterlist (network)

  // installation (long operations report progress through onTasks)
  listDownloads(): Promise<DownloadRow[]>;
  pickArchive(): Promise<string | null>;                 // native "open file" dialog (*.7z, *.zip, *.rar)
  analyzeArchive(path: string): Promise<InstallAnalysis>;
  fomodStart(path: string, previousOf?: string | null): Promise<FomodNext>;   // first visible step ("done" if nothing to choose); previousOf = the mod folder this archive replaces: steps carry `previous` (part 3)
  fomodNext(session: string, selections: Record<string, string[]>): Promise<FomodNext>;  // groupId -> optionIds of the current step
  fomodBack(session: string): Promise<FomodStep>;
  fomodCancel(session: string): Promise<void>;
  installMod(req: InstallRequest): Promise<InstallResult>;
  /**
   * Stops the running `installMod` (until the mod folder is put in place) or the archive
   * extraction of a running `fomodStart` (solid 7z). Returns at once; the pending call then
   * rejects with `INSTALL_CANCELLED`: nothing is installed, the mods folder and the profile
   * lists are untouched and the staging folder is removed. A FOMOD session used by a cancelled
   * install is gone (start the wizard again). Harmless when nothing runs; may be sent again.
   */
  cancelInstall(): Promise<void>;
  /** «Безопасное обновление» part 1: what replacing the installed mod `modId` with `archive` changes (read-only; task «update-plan»
   *  in onTasks on a big mod). `fomodSession` = the installer's finished FOMOD session of this archive, null for plain archives.
   *  Rejects (Russian) for separators, rows without a folder and unknown ids. Works while MO2 or the game runs. */
  planModUpdate(archive: string, modId: number, fomodSession: string | null, bainPackages?: string[] | null): Promise<ModUpdatePlan>;   // part 3 stage 2: a BAIN archive is planned with the chosen packages (null / absent: the default ones)
  /** part 3: the open update batch of the active profile (null = none / closed). Read-only. */
  getUpdateBatch(): Promise<UpdateBatch | null>;
  /** MO2 parity part 3: the BAIN packages of the last BAIN install of the mod folder `name` (any case; null = none recorded).
   *  The installer ticks them when the owner picks another mod to replace or merge into than the analysis found. Read-only. */
  getBainChoice(name: string): Promise<string[] | null>;
  getModRequirements(id: number): Promise<Requirement[]>;   // for the mod details (expanded row)
  getAutoSections(): Promise<AutoSectionsSettings>;
  setAutoSections(settings: AutoSectionsSettings): Promise<void>;

  // Nexus Mods and downloads (progress through onDownloadJobs)
  getNexusAccount(): Promise<NexusAccount>;
  setNexusApiKey(key: string): Promise<NexusAccount>;   // validates with Nexus, stores in Windows Credential Manager
  forgetNexusApiKey(): Promise<void>;
  openNexusApiKeyPage(): Promise<void>;                 // opens https://www.nexusmods.com/users/myaccount?tab=api in the browser
  getNxmHandler(): Promise<NxmHandlerState>;
  setNxmHandler(enabled: boolean): Promise<NxmHandlerState>;  // explicit user action only; off = restore the previous handler
  listDownloadJobs(): Promise<DownloadJob[]>;
  startNxmDownload(url: string): Promise<DownloadJob>;  // nxm://skyrimspecialedition/mods/<id>/files/<fid>?key=..&expires=..&user_id=..
  getNexusMod(modIdOrUrl: string): Promise<NexusModInfo>;   // id, or a nexusmods.com mod URL
  downloadNexusFile(modId: number, fileId: number): Promise<DownloadJob>;  // Premium only; free accounts get a clear Russian error
  openNexusPage(modId: number, filesTab: boolean): Promise<void>;          // opens the mod page (files tab) in the browser
  pauseDownload(id: string): Promise<void>;
  resumeDownload(id: string): Promise<void>;
  cancelDownload(id: string): Promise<void>;           // removes the partial file
  retryDownload(id: string): Promise<void>;
  removeDownloadJob(id: string, deleteFile: boolean): Promise<void>;
  checkModUpdates(): Promise<ModUpdate[]>;              // installed Nexus mods with a newer version (cached, rate-limit friendly; a big build is checked over several runs — the onTasks notice "Обновления проверены частично" says how many mods are still unchecked)

  // starter pack (long run: progress through onStarterProgress and onTasks)
  planStarterPack(): Promise<StarterPlan>;              // reads Nexus file info (sizes, versions) when connected
  runStarterPack(ids: string[]): Promise<void>;         // starts in the background, in install order; dependencies of selected items whose state is "install" are added
  cancelStarterPack(): Promise<void>;                   // stops after the current step; what is installed stays (with backups)
  getStarterProgress(): Promise<StarterProgress>;

  // folders
  listFolders(): Promise<FolderLink[]>;
  openFolder(kind: FolderKind): Promise<void>;     // opens it in Explorer

  // launch
  listExecutables(): Promise<Executable[]>;
  // built-in tools
  listTools(): Promise<ToolInfo[]>;                     // fast (cached); versions on Nexus/GitHub refresh in the background (onTools)
  installTool(id: ToolId): Promise<void>;               // download + install in the background (onDownloadJobs, onTasks, onTools); the user's click is the consent
  runTool(id: ToolId, unattended?: boolean): Promise<ToolRunResult>; // through the VFS; resolves when the tool exits; the game cannot start meanwhile. unattended (default false, not for the UI buttons): the tool's own auto-run switches (only Pandora: --auto_run --auto_close), closed after 30 min; a crash, a non-zero exit, no output or (Pandora) an Engine.log without a finished build REJECTS with the Russian reason
  setToolOutputMod(id: ToolId, mod: string | null): Promise<ToolInfo>; // creates the mod when it does not exist; written MO2-style
  setToolPath(id: ToolId, exePath: string): Promise<ToolInfo>;        // the user points to an existing exe
  installDotnetSdk(): Promise<void>;                    // portable .NET SDK on the instance drive, only for Synthesis; user click = consent
  getDotnetSdkPlan(): Promise<DotnetSdkPlan>;           // for the confirmation dialog
  prepareSynthesis(): Promise<ToolRunResult>;           // builds Synthesis patchers OUTSIDE the VFS (Synthesis refuses to build inside a usvfs process); then runTool("synthesis") runs them
  preflight(): Promise<PreflightIssue[]>;               // v0, kept for compatibility: = preflightReport().issues
  preflightReport(): Promise<PreflightReport>;
  fixPreflight(issueId: string): Promise<PreflightFixResult>;
  fixAllSafePreflight(): Promise<PreflightFixResult>;   // every issue with fixRisk "safe", one backup
  ignorePreflight(issueId: string, ignore: boolean): Promise<PreflightReport>;
  getPreflightMode(): Promise<PreflightMode>;           // per instance, default "warn"
  setPreflightMode(mode: PreflightMode): Promise<void>;
  launch(title: string): Promise<void>;                 // mode "block" with errors: rejects with PREFLIGHT_BLOCKED

  // misc screens (may return empty lists in v0)
  listCrashes(): Promise<CrashSummary[]>;               // v0, kept for compatibility

  // «Охотник на виновника вылета»
  listCrashReports(): Promise<CrashReport[]>;           // newest first; parsed logs are cached by file time
  getCrashGroups(): Promise<CrashGroup[]>;              // newest group first
  // «Разбор вылета» — База известных вылетов (offline, cached per log hash + dataset version)
  explainCrash(crashId: string): Promise<CrashBaseResult>;
  getCrashExplainSettings(): Promise<CrashExplainSettings>;
  setCrashExplainSettings(s: CrashExplainSettings): Promise<CrashExplainSettings>;
  listSaves(): Promise<SaveSummary[]>;                 // the active profile's saves (local or My Games), newest first

  // «Доктор сейвов» / «Сейвы»
  listSaveInfos(): Promise<SaveInfo[]>;                 // fast (headers); health fills in from a background scan (onSaves)
  diagnoseSave(file: string): Promise<SaveDiagnosis>;
  planSaveClean(file: string, fixes: SaveFix[], threadScripts: string[]): Promise<SaveCleanPlan>;
  cleanSave(file: string, fixes: SaveFix[], threadScripts: string[]): Promise<SaveCleanResult>; // original → dxmod\saves-backup first
  restoreSaveBackup(file: string): Promise<void>;       // puts the pre-cleaning original back (the cleaned one is kept in saves-backup)
  trashSave(file: string): Promise<void>;               // moves .ess + .skse to dxmod\replaced\saves (never deletes)
  planLevelUp(file: string, targetLevel: number): Promise<LevelUpPlan>;
  applyLevelUp(file: string, targetLevel: number): Promise<SaveInfo>; // writes the NEW save (+ a copy of the .skse); returns it
  // «Пульс Papyrus»
  getPulse(): Promise<PulseState>;                               // idle = pre-launch signals from the newest saves
  listPulseSessions(opts: { limit: number; before: string | null }): Promise<PulseSessionSummary[]>; // newest first
  getPulseSession(id: string): Promise<PulseSessionDetail>;
  openPulseLog(id: string): Promise<void>;                       // unpacks the archived copy to a temp file and opens it
  getPapyrusLogging(): Promise<PapyrusLogging>;                  // read-only
  planPapyrusLogging(logging: boolean, trace: boolean | null): Promise<PapyrusLoggingPlan>;
  setPapyrusLogging(logging: boolean, trace: boolean | null): Promise<PapyrusLogging>; // user click only; refuses while the game/MO2 runs
  // «Автоперегенерация»
  getRegenStatus(): Promise<RegenReport>;                        // fast: the last scan (scanning = true while it refreshes)
  planRebuild(tool: RegenTool): Promise<RegenPlan>;              // for the dialog: mode, new patches, preset, estimate, space
  rebuildOutput(tool: RegenTool, unattended: boolean, opts?: Omit<RegenOptions, "unattended">): Promise<RegenResult>; // owner's click = consent; rejects with a Russian reason when blocked; queued while another tool runs; never while the game/MO2 runs
  cancelRebuild(): Promise<void>;                                // removes the queued one; a running unattended Pandora is closed and rolled back
  undoRebuild(tool: RegenTool): Promise<RegenResult>;            // brings the previous output back (backup / dxmod\replaced) while it is untouched
  setRegenOutputMod(tool: RegenTool, mod: string, isOutput: boolean): Promise<RegenStatus>; // declare e.g. «Cinematic - BodySlide Character Parts» as a BodySlide output
  getRegenSettings(): Promise<RegenSettings>;
  setRegenSettings(s: RegenSettings): Promise<RegenSettings>;
  // «Конфликты наглядно» / «Виртуальный Data» (read-only; follows the active profile)
  getVDataStatus(): Promise<VDataStatus>;
  listVData(path: string, opts: VDataListOptions): Promise<VDataPage>;            // a page of one folder; "" = Data root
  searchVData(query: string, opts: VDataFilters & { under?: string; limit: number }): Promise<VDataSearchResult>; // substring or * ? wildcards, case-insensitive; limit ≤ 1000
  getFileOrigins(path: string): Promise<FileOrigins>;
  compareOrigins(path: string): Promise<FileOrigins>;   // byte-compares every overridden copy with the winner; fills sameAsWinner (cached by size+time); a new call cancels the previous one
  getTexturePreview(path: string, origin: string, size: number, opts?: { view?: TextureView; face?: number }): Promise<TexturePreview>; // origin = VDataOrigin.ref; size = longest side, 64…4096
  getConflictPreview(path: string, a: string | null, b: string | null, size: number): Promise<ConflictPreview>; // null = winner / the copy below it
  getMeshPreview(path: string, origin: string): Promise<MeshPreview>;
  revealVDataFile(path: string, origin: string): Promise<void>;   // Explorer with the file selected (an archive copy selects the .bsa)
  // Вкладка «BSA/BA2» (reads archives; writes only a NEW disabled mod or a new folder outside the build on extraction)
  listArchives(): Promise<ArchiveList>;
  listArchive(archiveId: string, folder: string, opts: { offset: number; limit: number; sort?: "name" | "size" | "state"; desc?: boolean }): Promise<ArchivePage>; // limit ≤ 500
  searchArchives(query: string, opts: { archiveId?: string | null; limit: number }): Promise<ArchiveSearchResult>; // substring or * ?; limit ≤ 1000
  previewArchiveEntry(ref: string, size: number, opts?: { view?: TextureView; face?: number }): Promise<ArchivePreview>;
  checkArchive(archiveId: string | "all"): Promise<ArchiveCheck[]>;          // background task «archive-check»; resolves when done
  planExtract(archiveId: string, selection: ExtractSelection, target: ExtractTarget): Promise<ExtractPlan>;
  extractArchive(archiveId: string, selection: ExtractSelection, target: ExtractTarget): Promise<ExtractResult>; // the click is the consent; task «archive-extract»
  cancelArchiveTask(): Promise<void>;
  pickExtractFolder(): Promise<string | null>;                                 // native folder dialog
  revealArchive(archiveId: string): Promise<void>;
  // Вкладка «INI» (reads INIs; writes only key-level edits the owner saves, each a timeline event that can be undone)
  listIniFiles(): Promise<IniFileGroups>;
  getIniFile(fileId: string): Promise<IniDocument>;
  searchIni(query: string, opts: { kinds?: IniFileKind[]; limit: number }): Promise<{ fileId: string; section: string; key: string; value: string }[]>;
  planIniEdits(fileId: string, sha256: string, edits: IniEdit[]): Promise<IniSavePlan>;
  saveIniEdits(fileId: string, sha256: string, edits: IniEdit[]): Promise<IniDocument>; // rejects with "INI_CHANGED: <Russian>" when the file changed since getIniFile (the UI then calls planIniEdits with the old sha256 to show `rebased`), or a Russian refusal
  undoIniEdit(eventId: string, file?: string): Promise<IniDocument>;                     // timeline event of kind "ini"
  compareIniPreset(preset: "low" | "medium" | "high" | "ultra"): Promise<IniPresetDiff>;
  openIniExternally(fileId: string): Promise<void>;                                      // Explorer with the file selected
  // «Карта клавиш» (reads key files; rebinding writes only INI-held keys through the INI tab's writer)
  getKeyMap(): Promise<KeyMap>;
  planRebind(bindingId: string, chord: KeyChord | null): Promise<KeyRebindPlan>;          // null = unbind
  rebindKey(bindingId: string, chord: KeyChord | null, sha256: string): Promise<KeyMap>;  // the click is the consent; rejects "INI_CHANGED: …" / a Russian refusal
  suggestFreeKeys(bindingId: string, opts: { tkl: boolean; limit: number }): Promise<KeyChord[]>;
  setKeyConflictIgnored(conflictId: string, ignored: boolean): Promise<void>;
  confirmPossibleKey(bindingId: string, codeSystem: "dik" | "vk" | null): Promise<KeyMap>; // null = «это не клавиша»
  // «Склад без дублей» (scan is read-only; apply/split change mod folders and refuse while the game, MO2 or a tool runs)
  getDedupStatus(): Promise<DedupStatus>;
  scanDuplicates(): Promise<DedupScan>;                         // starts or joins the background scan (onTasks + onDedup)
  cancelDedupScan(): Promise<void>;
  getDedupPlan(opts?: DedupPlanOptions): Promise<DedupPlan>;    // from the last scan; never touches files
  getDedupGroup(id: string): Promise<DedupGroup>;               // all members
  applyDedup(target: string[] | "all", opts?: DedupPlanOptions): Promise<DedupResult>;  // group ids or the whole plan; the click is the consent
  splitLinks(target: string[] | { modId: number } | "all"): Promise<DedupResult>;      // back to independent copies with their original times
  checkLinks(opts?: { content?: boolean }): Promise<DedupStatus>; // stats every linked group (content: re-hash, ≈ 20 s)
  getDedupChanges(): Promise<DedupChange[]>;
  resolveDedupChange(groupId: string, action: "restore-from-archive" | "keep-new" | "split"): Promise<DedupResult>;
  setDedupSettings(s: { minSizeBytes?: number; kinds?: DedupKind[]; protect?: boolean }): Promise<DedupStatus>;
  // «Примерочная» (plan is read-only; start writes only the try-on profile and dxmod\tryon; the real profile changes only in keepTryOn)
  planTryOn(source: TryOnSource): Promise<TryOnPlan>;
  startTryOn(opts: TryOnOptions): Promise<TryOnState>;       // refuses while the game/MO2/a tool runs, during a hunt, a restore or another try-on
  buildTryOnPandora(): Promise<TryOnState>;                  // ≈ 50 s, into the try-on folder; the real output is not touched
  tryOnLaunch(): Promise<void>;                              // the primary game executable with the try-on profile
  getTryOn(): Promise<TryOnState>;                           // settles a run DXMod did not see end
  planKeepTryOn(): Promise<TryOnKeepPlan>;
  keepTryOn(opts: TryOnKeepOptions): Promise<TryOnResult>;   // the click is the consent; profile backup + timeline event
  discardTryOn(): Promise<TryOnResult>;
  listTryOnHistory(): Promise<TryOnHistoryItem[]>;
  getHunt(): Promise<HuntState>;
  startHunt(opts: HuntOptions): Promise<HuntState>;     // creates the test profile and the first step; refuses while MO2/the game runs
  huntLaunch(): Promise<void>;                          // launches the game in the test profile for the current step
  huntAnswer(outcome: HuntOutcome): Promise<HuntState>; // the user's answer for the current step (DXMod suggests `detected`)
  stopHunt(keepProfile: boolean): Promise<HuntState>;   // switches back to the real profile; the test profile goes to dxmod\replaced unless kept

  // «Машина времени»
  listTimeline(opts: { limit: number; before: string | null }): Promise<TimelineEvent[]>; // newest first; `before` = an event id for paging
  diffSnapshots(from: string, to: string): Promise<SnapshotDiff>;   // `to` may be "current"
  planRestore(snapshotId: string): Promise<RestorePlan>;
  restoreSnapshot(snapshotId: string): Promise<TimelineEvent>;      // applies the plan and records a "restore" event; resolves with that event
  pinSnapshot(eventId: string, pinned: boolean, label: string | null): Promise<TimelineEvent>;
  markSnapshot(label: string): Promise<TimelineEvent>;              // a "manual" event: «Снимок вручную», with the current state
  listStarterPack(): Promise<StarterModRow[]>;

  // «Помощник установки» (read-only: hints never write; installMod writes the version and the mod card)
  getInstallHints(archive: string, fomodSession: string | null): Promise<InstallHints>;   // fast hints at once; slow ones by onInstallHints
  getModCard(modId: number): Promise<ModCard | null>;              // read-only; cards follow MO2 renames / removals at the next install
  getInstallHelperSettings(): Promise<InstallHelperSettings>;
  setInstallHelperSettings(s: InstallHelperSettings): Promise<InstallHelperSettings>;
  planFetchMissing(archive: string, fomodSession: string | null): Promise<FetchPlan>;    // «Докачать недостающее»: read-only plan (≤ 1 API v2 request per archive, ≤ 1 files request per item, cached)

  // «Русификатор-радар», stage A (ru-radar-design.md): local and read-only, except makeRussianMenus
  getRuRadar(): Promise<RuRadarReport>;                         // fast: the last scan (scanning = true while it refreshes)
  scanRuRadar(): Promise<RuRadarReport>;                        // starts or joins the background scan (task «ru-radar», onTasks + onRuRadar)
  setRuRadarHidden(modIds: number[], hidden: boolean): Promise<RuRadarReport>;   // «Не показывать» / «Показать снова»
  planRussianMenus(bases: string[]): Promise<RuMenuCopyPlan>;   // read-only
  makeRussianMenus(bases: string[]): Promise<InstallResult>;    // the click is the consent; backup + timeline event; refuses while MO2 / the game / a tool runs
  removeRussianMenus(bases: string[]): Promise<RuRadarReport>;  // removes these copies; the last one disables the mod and moves it to dxmod\replaced
  // stage B (ru-radar-nexus.md): Nexus search of Russian translations, on a click only
  findTranslations(modIds: number[], refresh: boolean): Promise<RuRadarReport>;   // starts or joins the background search (task «ru-search», onTasks + onRuRadar); rows with a Nexus id only; cached 7 days unless refresh; ≤ 40 API requests per run, the rest «нажмите ещё раз»
  stopTranslationSearch(): Promise<void>;                       // «Остановить»: what was found stays cached
  // stage C: install a translation (plain archives in v1)
  planTranslationInstall(archive: string, forModId: number, name?: string | null, fomodSession?: string | null): Promise<RuInstallPlan>;   // read-only; `archive` may also be an unpacked folder; `name` = the mod name the owner typed (null = suggest one); `fomodSession` = a finished FOMOD session of this archive; installTranslation re-plans with req.name / req.fomodSession and refuses what this plan would block
  installTranslation(req: RuInstallRequest): Promise<InstallResult>;                   // the click is the consent; refuses when blocked, when needsConsent is not accepted, or while MO2 / the game / a tool runs; backup + timeline event «Перевод: <мод>»; rescans the radar
  removeTranslation(modName: string): Promise<RuRadarReport>;                         // DXMod-installed translations only: disable, move to dxmod\replaced, drop its sort rule; timeline event
  // «Умные патчи», stage A «Советы LOOT» (smart-patches-design.md)
  getLootAdvice(refresh: boolean): Promise<LootAdvice>;            // the last evaluation; refresh (or a changed plugin list / masterlist) evaluates again (~1 s, task «loot-advice»)
  hideLootAdvice(id: string, hidden: boolean): Promise<LootAdvice>;
  applyLootAdvice(id: string): Promise<LootAdvice>;               // enable-plugin / disable-plugin only: the click is the consent; refuses while MO2 / the game / a tool runs; backup of the lists + timeline event; evaluates again
  // stage B: pair patches on Nexus for one mod, on a click
  findPairPatches(nexusModId: number, refresh: boolean): Promise<PairPatchSearch>;   // the click is the consent; the cache (7 days) unless refresh; partners / installed / missing are judged against the CURRENT build even for a cached answer; problems come back as state "error" (rejects only on an id ≤ 0)
  // «Рецепты» A «Сравнение» (recipes-design.md §5 A): read-only
  listCompareSources(): Promise<CompareSources>;
  compareBuilds(left: CompareSide, right: CompareSide): Promise<BuildCompare>;   // rejects on an unknown profile or snapshot
  // «Рецепты» B «Экспорт рецепта» (recipes-design.md §5 B): offline, the build is only read
  planRecipeExport(opts: RecipeExportOptions): Promise<RecipeExportPlan>;          // read-only; first call on a big build may take seconds (task «recipe-plan» in onTasks), then cached until the profile or mods change
  pickRecipeSavePath(suggestedName: string): Promise<string | null>;               // native "save file" dialog (*.dxrecipe); null = cancelled
  exportRecipe(opts: RecipeExportOptions, path: string): Promise<RecipeExportResult>;   // the click is the consent: writes `path` (temp file, then rename; an existing file is replaced only then); task «recipe-export» with progress in onTasks; never writes into the build
  cancelRecipeExport(): Promise<void>;                                             // stops a running export; no file is left behind
  // «Рецепты» C «Проверка перед публикацией» (recipes-design.md §5 C)
  getRecipeCheck(opts: RecipeExportOptions): Promise<RecipeCheck>;                 // from the kept answers, no request
  checkRecipe(opts: RecipeExportOptions, refresh: boolean): Promise<RecipeCheck>;  // the press is the consent: asks Nexus (≤ 40 requests, task «recipe-check» in onTasks) for pages without a kept answer (refresh: for all); needs a stored key; resolves with what is known, `stopped` says why it ended early
  stopRecipeCheck(): Promise<void>;                                                // what was answered stays kept
  // «Рецепты» D «Установка рецепта» (recipes-design.md §5 D), part D1 «План установки»: offline, nothing is written
  pickRecipeFile(): Promise<string | null>;                                        // native "open file" dialog (*.dxrecipe); null = cancelled
  planRecipeInstall(opts: RecipeInstallOptions): Promise<RecipeInstallPlan>;       // reads the recipe and this build (task «recipe-open» in onTasks on a big one); rejects (Russian) on a file that is not a recipe, a newer schema or another game
  openRecipeLink(url: string): Promise<void>;                                       // a "manual" line's link in the browser; http(s) only, else rejects
  // «Рецепты» D2 «Установка из скачанного»: writes the build (new folders and a new profile only)
  installRecipe(opts: RecipeInstallOptions): Promise<RecipeInstallRun>;          // the click is the consent; needs a planRecipeInstall of the same file in this run of DXMod; task «recipe-install» in onTasks (progress by mod); resolves at the end (done / stopped / failed); rejects (Russian) when MO2 or the game runs, the recipe changed since the plan, the name is taken or bad, the space is short, another install runs, an unfinished install of this recipe waits («продолжите её или отмените»)
  getRecipeInstall(path: string): Promise<RecipeInstallRun | null>;               // the last install of this recipe in this build (its journal), or the running one; no writes
  resumeRecipeInstall(id: string): Promise<RecipeInstallRun>;                    // «Продолжить» a stopped or cut install; rejects when the recipe file changed since the start («отмените установку и поставьте рецепт заново») or nothing is left
  stopRecipeInstall(): Promise<void>;                                            // stops before the next mod; what is done stays ("stopped", can go on)
  openRecipeFetchPage(): Promise<void>;                                          // E3, free account: opens the waiting file's page in the browser again (rejects when nothing waits)
  skipRecipeFetchFile(): Promise<void>;                                          // E3, free account: skips the waiting file (it stays «скачать» in the plan) and opens the next one
  undoRecipeInstall(id: string): Promise<RecipeInstallRun>;                      // «Отменить установку»: its folders → dxmod\replaced, its profile aside; "undone"; MO2 must be closed
  // «Рецепты» D4 «Сверка с автором»: read-only
  verifyRecipeInstall(path: string): Promise<RecipeVerify>;                        // the last install of this recipe in this build against the author's prints; task «recipe-verify» in onTasks; rejects (Russian) when there is no install of it (or it was undone), it still runs, it did not reach the profile, its profile is gone
  // «Коллекции Nexus» E1 (see CollectionInfo): a collection becomes a recipe; then the recipe flow above takes it
  getCollectionInfo(link: string): Promise<CollectionInfo>;          // read-only: one public GraphQL request, no key; `link`: https://www.nexusmods.com/games/<domain>/collections/<slug>[/revisions/<n>], the next.nexusmods.com form, nxm://<domain>/collections/<slug>/revisions/<n|latest> or a bare slug (the open build's game); rejects (Russian) on a link that is no collection, an unknown slug or revision, a collection of another game, no network
  importCollection(opts: CollectionImportOptions): Promise<CollectionImport>;   // the click is the consent: fetches the collection's own archive (one small file, with the stored key; task «collection-import» in onTasks with bytes), reads collection.json, writes the recipe; the build's mods, profiles, lists and Downloads are not touched (only `dxmod\collections`); rejects (Russian) with no stored key, on a revision that is gone, a damaged archive (works while MO2 runs)
  cancelCollectionImport(): Promise<void>;                             // stops a running importCollection (it rejects with «Импорт коллекции отменён.»); nothing half-made is left
  // «Карта мира конфликтов» (conflict-map-design.md): read-only
  listWorlds(refresh: boolean): Promise<WorldList>;               // scans on first use (task «world-map», onTasks; ≈ 2.5 s, per-plugin caches), then answers from memory until the list / plugins change (≈ 0.6 s re-merge); refresh re-reads every plugin
  getWorldMap(key: string): Promise<WorldMap>;                    // the cells of one world (after listWorlds); rejects on an unknown key
  getWorldCell(key: string, x: number, y: number): Promise<WorldCellDetail>;   // the panel of one cell; rejects when the cell has no data
  // stage D «Русские названия» through Dynamic String Distributor (no plugin is added)
  planRussianNames(excluded: string[]): Promise<RuNamesPlan>;      // read-only; excluded = winning plugins to leave out (null-free; [] = all)
  buildRussianNames(excluded: string[]): Promise<InstallResult>;   // the click is the consent: creates or rewrites «DXMod - Русские названия (DSD)», remembers `excluded`; refuses when the plan is blocked or while MO2 / the game / a tool runs; backup of the lists when the mod is created; timeline event «Русские названия: N записей»; rescans the radar
  removeRussianNames(): Promise<RuRadarReport>;                    // disables the mod and moves it to dxmod\replaced; timeline event; rescans

  // push events from the core
  onTasks(cb: (tasks: TaskInfo[]) => void): () => void;
  onGameState(cb: (s: GameState) => void): () => void;
  onPreflight(cb: (r: PreflightReport) => void): () => void;   // after a background scan, a fix, an ignore or a profile change
  onTools(cb: (tools: ToolInfo[]) => void): () => void;         // after detection, a version check, an install, a run
  onTimeline(cb: (e: TimelineEvent) => void): () => void;       // each new or changed event (a running game session updates its event)
  onHunt(cb: (h: HuntState) => void): () => void;                // after each step, launch result and answer
  onSaves(cb: (saves: SaveInfo[]) => void): () => void;          // when the background scan updates health, after a clean / restore / trash
  onPulse(cb: (p: PulseState) => void): () => void;              // «Пульс Papyrus»: ≤ 2/s during a session, once at the end
  onRegen(cb: (r: RegenReport) => void): () => void;             // «Автоперегенерация»: after each scan, run phase change, recovery, settings change
  onVData(cb: (s: VDataStatus) => void): () => void;             // «Виртуальный Data»: after each index / archive-layer build and profile change
  onDedup(cb: (s: DedupStatus) => void): () => void;             // «Склад без дублей»: scan progress, apply/split progress, check results, recovery
  onTryOn(cb: (s: TryOnState) => void): () => void;              // «Примерочная»: after each phase change, launch result, recovery
  onArchives(cb: (list: ArchiveList) => void): () => void;       // «BSA/BA2»: after each list rebuild (index build, profile change, check result)
  onKeyMap(cb: (map: KeyMap) => void): () => void;               // «Карта клавиш»: after each rebuild (index build, an INI write, a rebind, a confirmation)
  onInstallHints(cb: (h: InstallHints) => void): () => void;     // «Помощник установки»: the slow hints of an archive (`pending: false`)
  onRuRadar(cb: (r: RuRadarReport) => void): () => void;         // «Русификатор»: scan progress (≤ 2/s), the finished scan, a hide or a menu copy
  onModsChanged(cb: () => void): () => void;
  onCloseDeferred(cb: () => void): () => void;
  onSortStatus(cb: (s: SortStatus) => void): () => void;
  onStarterProgress(cb: (p: StarterProgress) => void): () => void;
  onDownloadJobs(cb: (jobs: DownloadJob[]) => void): () => void;   // whole queue on every change (throttled ~4/s)
  onNxmLink(cb: (url: string) => void): () => void;                // DXMod received an nxm:// link (already queued by the core). A collection link (nxm://<domain>/collections/<slug>/revisions/<n>, «Add to Vortex» on the site) is not queued (E1): it comes here as is and the window opens «Коллекция Nexus» with it
}
