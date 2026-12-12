import type { DxApi, InstallResult, RuCandidate, RuCandidateFile, RuInstallPlan, RuMenu, RuModRow, RuNamesPlan, RuNamesState, RuPluginCheck, RuRadarReport, RuRegression, RuSearchResult } from './contract';

const copy = <T,>(v: T): T => structuredClone(v);
const wait = (ms: number) => new Promise(r => setTimeout(r, ms));
const COPY_MOD = 'DXMod - MCM на английском (вместо $ключей)';
const NAMES_MOD = 'DXMod - Русские названия (DSD)';

/** «Русификатор» demo: invented mods (no names from a real build), shaped like the stage A scan. */
const menu = (base: string, state: RuMenu['state'], provider: string, keysTotal: number, extra: Partial<RuMenu> = {}): RuMenu =>
  ({ base, state, source: 'loose', provider, keysTotal, keysMissing: state === 'missing' ? keysTotal : 0, pluginMatch: true, kind: 'txt', dxmodCopy: false, ...extra });

const rows = (): Omit<RuModRow, 'search'>[] => [
  {
    modId: 9101, name: 'Northern Lanterns Expanded', status: 'none', weight: 1186, minor: false,
    plugins: [{ name: 'NorthernLanterns.esp', localized: false, light: true, text: 'en', cyrillic: 0, latin: 1152, chargenLatin: 0,
      byType: [{ type: 'WEAP', label: 'оружие', latin: 353, cyrillic: 0 }, { type: 'ARMO', label: 'броня', latin: 342, cyrillic: 0 }, { type: 'MISC', label: 'предметы', latin: 210, cyrillic: 0 }],
      examples: ['Iron Lantern Shield', 'Lantern Oil', 'A Keeper’s Notes'], strings: null, stringsIn: null, winnerMod: 'Northern Lanterns Expanded', hiddenRussianIn: null }],
    menus: [menu('northernlanterns', 'missing', 'Northern Lanterns Expanded', 34)],
    translatedBy: [], ownPatch: false, nexus: { modId: 100001, version: '2.3.0', fileId: 400001 },
    reasons: ['Плагин на английском: 1 152 строки (оружие 353, броня 342)', 'Меню MCM без русского файла — будут видны $ключи'], hidden: false,
  },
  {
    modId: 9102, name: 'Hearth Tales', status: 'partial', weight: 214, minor: false,
    plugins: [{ name: 'HearthTales.esp', localized: false, light: false, text: 'mixed', cyrillic: 640, latin: 214, chargenLatin: 0,
      byType: [{ type: 'INFO', label: 'реплики', latin: 180, cyrillic: 520 }, { type: 'QUST', label: 'задания', latin: 34, cyrillic: 120 }],
      examples: ['I have heard of you.', 'Bring me the ledger.'], strings: null, stringsIn: null, winnerMod: 'Hearth Tales', hiddenRussianIn: null }],
    menus: [menu('hearthtales', 'english-copy', 'Hearth Tales', 52)],
    translatedBy: ['Hearth Tales - RU'], ownPatch: false, nexus: { modId: 100002, version: '1.4', fileId: 400002 },
    reasons: ['Часть реплик на английском: 214 строк', 'Русский файл MCM — копия английского'], hidden: false,
  },
  {
    modId: 9103, name: 'Quiet Roads', status: 'partial', weight: 0, minor: false,
    plugins: [{ name: 'QuietRoads.esp', localized: false, light: true, text: 'en', cyrillic: 0, latin: 96, chargenLatin: 0,
      byType: [{ type: 'CELL', label: 'локации', latin: 96, cyrillic: 0 }], examples: ['Old Toll Road'], strings: null, stringsIn: null,
      winnerMod: 'Patch Hub Output', hiddenRussianIn: 'Quiet Roads - RU' }],
    menus: [], translatedBy: ['Quiet Roads - RU'], ownPatch: false, nexus: { modId: 100003, version: '3.0.1', fileId: 400003 },
    reasons: ['Перевод скрыт копией из «Patch Hub Output»'], hidden: false,
  },
  {
    modId: 9104, name: 'Wild Herbs of the Reach', status: 'none', weight: 3, minor: true,
    plugins: [{ name: 'WildHerbsReach.esp', localized: false, light: true, text: 'en', cyrillic: 0, latin: 3, chargenLatin: 0,
      byType: [{ type: 'INGR', label: 'ингредиенты', latin: 3, cyrillic: 0 }], examples: ['Reach Sage', 'Bitter Root'], strings: null, stringsIn: null,
      winnerMod: 'Wild Herbs of the Reach', hiddenRussianIn: null }],
    menus: [], translatedBy: [], ownPatch: false, nexus: { modId: 100004, version: '1.0', fileId: 400004 },
    reasons: ['Плагин на английском: 3 строки (ингредиенты 3)'], hidden: false,
  },
  {
    modId: 9105, name: 'Snowberry Camp Fix', status: 'none', weight: 1, minor: true,
    plugins: [{ name: 'SnowberryCampFix.esp', localized: false, light: true, text: 'en', cyrillic: 0, latin: 1, chargenLatin: 0,
      byType: [{ type: 'CELL', label: 'локации', latin: 1, cyrillic: 0 }], examples: ['Snowberry Camp'], strings: null, stringsIn: null,
      winnerMod: 'Snowberry Camp Fix', hiddenRussianIn: null }],
    menus: [], translatedBy: [], ownPatch: true, nexus: null,
    reasons: ['Плагин на английском: 1 строка (локации 1)'], hidden: false,
  },
  {
    modId: 9106, name: 'Better Saddlebags', status: 'none', weight: 41, minor: false,
    plugins: [{ name: 'BetterSaddlebags.esp', localized: true, light: true, text: 'en', cyrillic: 0, latin: 41, chargenLatin: 0,
      byType: [{ type: 'MISC', label: 'предметы', latin: 41, cyrillic: 0 }], examples: ['Leather Saddlebag'], strings: 'english', stringsIn: 'bsa',
      winnerMod: 'Better Saddlebags', hiddenRussianIn: null }],
    menus: [menu('bettersaddlebags', 'missing', 'Better Saddlebags', 18, { source: 'bsa' })],
    translatedBy: [], ownPatch: false, nexus: { modId: 100006, version: '2.0', fileId: 400006 },
    reasons: ['Русские строки есть, но в них английский текст', 'Меню MCM без русского файла — будут видны $ключи'], hidden: false,
  },
  {
    modId: 9107, name: 'Camp Cooking Plus', status: 'partial', weight: 22, minor: false,
    plugins: [{ name: 'CampCookingPlus.esp', localized: false, light: true, text: 'ru', cyrillic: 310, latin: 0, chargenLatin: 0, byType: [], examples: [],
      strings: null, stringsIn: null, winnerMod: 'Camp Cooking Plus', hiddenRussianIn: null }],
    menus: [menu('campcooking', 'ru', 'Camp Cooking Plus', 22), menu('campcookingplus', 'missing', 'Camp Cooking Plus', 22, { kind: 'mcm-helper' })],
    translatedBy: [], ownPatch: false, nexus: { modId: 100007, version: '5.2', fileId: 400007 },
    reasons: ['Меню MCM Helper с английским текстом (config.json): 22 строки'], hidden: false,
  },
  {
    modId: 9108, name: 'Old Forts Restored', status: 'ru', weight: 0, minor: false,
    plugins: [{ name: 'OldFortsRestored.esp', localized: false, light: false, text: 'ru', cyrillic: 2210, latin: 0, chargenLatin: 0, byType: [], examples: [],
      strings: null, stringsIn: null, winnerMod: 'Old Forts Restored - RU', hiddenRussianIn: null }],
    menus: [], translatedBy: ['Old Forts Restored - RU'], ownPatch: false, nexus: { modId: 100008, version: '1.9', fileId: 400008 }, reasons: [], hidden: false,
  },
  {
    modId: 9109, name: 'Fur Textures 2K', status: 'nothing', weight: 0, minor: false, plugins: [], menus: [], translatedBy: [], ownPatch: false,
    nexus: { modId: 100009, version: '1.0', fileId: 400009 }, reasons: [], hidden: false,
  },
  {
    modId: 9110, name: 'Ash Spire Quests', status: 'partial', weight: 58, minor: false,
    plugins: [{ name: 'AshSpireQuests.esp', localized: false, light: false, text: 'mixed', cyrillic: 900, latin: 58, chargenLatin: 0,
      byType: [{ type: 'BOOK', label: 'книги', latin: 58, cyrillic: 40 }], examples: ['The Spire Journal'], strings: null, stringsIn: null,
      winnerMod: 'Ash Spire Quests', hiddenRussianIn: null }],
    menus: [], translatedBy: [], ownPatch: false, nexus: { modId: 100110, version: '1.2', fileId: 400110 },
    reasons: ['Часть книг на английском: 58 строк'], hidden: false,
  },
];

/** Stage B demo: what a Nexus search could return (invented pages and authors). */
const file = (fileId: number, name: string, version: string | null, category: RuCandidateFile['category'], sizeBytes: number, description: string, days: number): RuCandidateFile =>
  ({ fileId, name, version, category, uploadedAt: new Date(Date.now() - days * 86400000).toISOString(), sizeBytes, description });
const cand = (c: Partial<RuCandidate> & Pick<RuCandidate, 'nexusModId' | 'title'>): RuCandidate => ({
  author: 'demo_translator', version: null, updatedAt: new Date(Date.now() - 20 * 86400000).toISOString(), adult: false,
  url: `https://www.nexusmods.com/skyrimspecialedition/mods/${c.nexusModId}`, confidence: 'translation', why: [], requiresOriginal: false,
  forVersion: null, versionMatch: 'unknown', installedAs: null, enabled: false, files: null, downloads: null, ...c,
});
const searchDemo = (): Record<number, Omit<RuSearchResult, 'checkedAt'>> => ({
  100001: { state: 'found', original: { title: 'Northern Lanterns Expanded', version: '2.3.0', adult: false }, note: null, candidates: [
    cand({ nexusModId: 200101, title: 'Northern Lanterns Expanded - RU', author: 'lantern_ru', version: '2.3.0', why: ['название как у оригинала', 'требует оригинал'],
      requiresOriginal: true, forVersion: '2.3.0', versionMatch: 'same', downloads: 4120,
      files: [file(500101, 'Northern Lanterns Expanded RU', '2.3.0', 'main', 1258291, 'Ставить поверх оригинала. Требуется оригинальный мод.', 12),
              file(500102, 'Только MCM', '2.3.0', 'optional', 6144, 'Только .txt для меню MCM', 12),
              file(500100, 'Northern Lanterns Expanded RU', '2.2.1', 'old', 1240000, 'Для версии 2.2.1', 120)] }),
    cand({ nexusModId: 200102, title: 'Northern Lanterns - Patch Hub RU', author: 'hub_fan', version: '1.1', confidence: 'maybe',
      why: ['похоже на перевод патча', 'требует оригинал'], requiresOriginal: true, forVersion: null, downloads: 310,
      files: [file(500103, 'Patch Hub RU', '1.1', 'main', 52000, 'Перевод сборника патчей', 60)] }),
  ] },
  100002: { state: 'found', original: { title: 'Hearth Tales', version: '1.4', adult: false }, note: null, candidates: [
    cand({ nexusModId: 200201, title: 'Hearth Tales RU', author: 'tales_ru', version: '1.3', why: ['название как у оригинала', 'требует оригинал'],
      requiresOriginal: true, forVersion: '1.3', versionMatch: 'older', installedAs: 'Hearth Tales - RU', enabled: true, downloads: 2210,
      files: [file(500201, 'Hearth Tales RU', '1.3', 'main', 880000, 'Требуется оригинал', 200)] }),
    cand({ nexusModId: 200202, title: 'Hearth Tales - полный перевод (18+)', author: 'night_quill', version: '1.4', adult: true,
      why: ['название как у оригинала', 'требует оригинал'], requiresOriginal: true, forVersion: '1.4', versionMatch: 'same', downloads: 940,
      files: [file(500202, 'Hearth Tales RU full', '1.4', 'main', 910000, 'Реплики и книги, версия 1.4', 9)] }),
  ] },
  100003: { state: 'found', original: { title: 'Quiet Roads', version: '3.0.1', adult: false }, note: null, candidates: [
    cand({ nexusModId: 200301, title: 'Quiet Roads RUS', author: 'roads_ru', version: '3.0.1', why: ['название как у оригинала'], forVersion: '3.0.1',
      versionMatch: 'same', installedAs: 'Quiet Roads - RU', enabled: true, downloads: 1500,
      files: [file(500301, 'Quiet Roads RUS', '3.0.1', 'main', 64000, '', 30)] }),
  ] },
  100004: { state: 'none', original: { title: 'Wild Herbs of the Reach', version: '1.0', adult: false }, note: null, candidates: [] },
  100006: { state: 'maybe', original: { title: 'Better Saddlebags', version: '2.0', adult: false }, note: null, candidates: [
    cand({ nexusModId: 200601, title: 'Saddlebags and Pouches RU', author: 'pouch_ru', version: '1', confidence: 'maybe', why: ['название совпадает частично'],
      forVersion: null, versionMatch: 'unknown', downloads: 120, files: null }),
  ] },
  100007: { state: 'none', original: { title: 'Camp Cooking Plus', version: '5.2', adult: false }, note: null, candidates: [] },
  100008: { state: 'found', original: { title: 'Old Forts Restored', version: '1.9', adult: false }, note: null, candidates: [
    cand({ nexusModId: 200801, title: 'Old Forts Restored - Russian', author: 'forts_ru', version: '1.9', why: ['название как у оригинала', 'требует оригинал'],
      requiresOriginal: true, forVersion: '1.9', versionMatch: 'same', installedAs: 'Old Forts Restored - RU', enabled: true, downloads: 3020,
      files: [file(500801, 'Old Forts Restored RU', '1.9', 'main', 2100000, '', 45)] }),
  ] },
  100110: { state: 'not-original', original: { title: 'Ash Spire Quests - RU', version: '1.2', adult: false },
    note: 'В meta.ini номер русского перевода «Ash Spire Quests - RU»; оригинал — мод 100111 «Ash Spire Quests»', candidates: [] },
});

const regressions = (): RuRegression[] => [
  { plugin: 'LightingOverhaulPatch.esp', mod: 'Lighting Overhaul - Patches', records: 412,
    byType: [{ type: 'CELL', label: 'локации', count: 398 }, { type: 'LIGH', label: 'свет', count: 14 }],
    examples: [{ english: 'Riverwood Inn', russian: 'Таверна Ривервуда', russianFrom: 'RussianWorld.esp' }, { english: 'Old Mill', russian: 'Старая мельница', russianFrom: 'RussianWorld.esp' }],
    toolOutput: null, fixed: 0, included: true },
  { plugin: 'synthesis.esp', mod: 'Synthesis Output', records: 67,
    byType: [{ type: 'ARMO', label: 'броня', count: 40 }, { type: 'WEAP', label: 'оружие', count: 27 }],
    examples: [{ english: 'Steel Sword', russian: 'Стальной меч', russianFrom: 'Skyrim.esm' }],
    toolOutput: 'synthesis', fixed: 0, included: true },
  { plugin: 'Beast Folk - Patch.esp', mod: 'Beast Folk Patches', records: 23,
    byType: [{ type: 'NPC_', label: 'персонажи', count: 15 }, { type: 'RACE', label: 'расы', count: 8 }],
    examples: [{ english: 'Marsh Hunter', russian: 'Болотный охотник', russianFrom: 'BeastFolk.esp' }, { english: 'Tall Reed Tribe', russian: 'Племя Высокого Тростника', russianFrom: 'BeastFolk.esp' }],
    toolOutput: null, fixed: 0, included: true },
];

/** Stage D demo: «Русские названия» through Dynamic String Distributor. */
const DSD = { installed: true, mod: 'Dynamic String Distributor', version: '1.5.2' };
const fold = (s: string) => s.toLowerCase();


/** Stage C demo: what the core's structural check could say for each demo original (invented data). */
const check = (c: Partial<RuPluginCheck> & Pick<RuPluginCheck, 'plugin' | 'verdict'>): RuPluginCheck => ({
  target: null, alsoComparedWith: null, mastersSame: true, recordCountSame: true, recordSetSame: true, nonTextDiff: 0, diffTypes: [],
  cyrillic: 1100, latin: 4, eslFix: false, hiddenBy: null, hiddenByTool: null, aboveCopy: null, identical: false, ...c,
});
const demoPlan = (archive: string, row: RuModRow, typed?: string | null, others: string[] = [], fomodSession: string | null = null): RuInstallPlan => {
  const plan = fomodSession ? { ...demoPlanFor(archive.replace(/fomod/ig, ''), row), fomod: true, fomodSession } : demoPlanFor(archive, row);
  const name = typed?.trim() || plan.name;
  if (name === plan.name) return plan;
  if (others.includes(name)) return { ...plan, name, existing: name, blocked: `Мод «${name}» уже есть и это не перевод «${row.name}» — выберите другое имя` };
  if (row.translatedBy.includes(name)) return { ...plan, name, existing: name, needsConsent: [...plan.needsConsent, `Мод «${name}» уже есть — старый уйдёт в dxmod\\replaced`] };
  return { ...plan, name, existing: null };
};
const demoPlanFor = (archive: string, row: RuModRow): RuInstallPlan => {
  const base: RuInstallPlan = {
    archive, forModId: row.modId, original: row.name, name: `${row.name} - RU`, existing: null,
    placement: `Сразу после «${row.name}» (выше по приоритету), правило сортировки удержит его там`, fomod: false, fomodSession: null, alreadyInBuild: false,
    plugins: [], strings: [], menus: [], otherFiles: { count: 0, examples: [] }, blocked: null, warnings: [], needsConsent: [], regenAfter: [],
  };
  if (/fomod/i.test(archive)) return { ...base, fomod: true };
  switch (row.modId) {
    case 9101: return { ...base,
      plugins: [check({ plugin: 'NorthernLanterns.esp', verdict: 'same-version', target: row.name, cyrillic: 1152, latin: 0, eslFix: true })],
      menus: [{ file: 'Interface\\Translations\\northernlanterns_RUSSIAN.txt', base: 'northernlanterns', keysTotal: 34, keysMissing: 0, encodingOk: true, pluginMatch: true, russian: true, identical: false }],
      warnings: ['Флаг ESL как у оригинала: DXMod поставит его на копию перевода (оригинал не меняется)'] };
    case 9102: return { ...base, existing: 'Hearth Tales - RU',
      plugins: [check({ plugin: 'HearthTales.esp', verdict: 'text-plus', target: row.name, nonTextDiff: 12, diffTypes: ['INFO', 'NPC_'], cyrillic: 850, latin: 6 })],
      menus: [{ file: 'Interface\\Translations\\hearthtales_RUSSIAN.txt', base: 'hearthtales', keysTotal: 52, keysMissing: 3, encodingOk: true, pluginMatch: true, russian: true, identical: false }],
      otherFiles: { count: 2, examples: ['Scripts\\HT_QuestScript.pex', 'Sound\\Voice\\HearthTales.esp\\hello.fuz'] },
      warnings: ['Нет перевода для 3 ключей меню MCM'],
      needsConsent: ['Мод «Hearth Tales - RU» уже есть — старый уйдёт в dxmod\\replaced', 'Есть отличия кроме текста: 12 записей (INFO, NPC_)', 'В архиве не только перевод: 2 файла (скрипты не проверяются)'],
      regenAfter: ['synthesis'] };
    case 9106: return { ...base,
      plugins: [check({ plugin: 'BetterSaddlebags.esp', verdict: 'other-version', target: row.name, recordCountSame: false, recordSetSame: false, cyrillic: 40, latin: 0 })],
      strings: [{ plugin: 'BetterSaddlebags.esp', files: 3, pluginLocalized: true, idsUsed: 41, idsMissing: 7, russian: true, identical: false }],
      blocked: 'Перевод от другой версии мода: другой набор записей — сохранения и патчи ссылаются на FormID' };
    case 9103: return { ...base,
      plugins: [check({ plugin: 'QuietRoads.esp', verdict: 'same-version', target: row.name, cyrillic: 96, latin: 0, hiddenBy: 'Patch Hub Output', aboveCopy: 'offer' })],
      warnings: ['Перевод будет скрыт копией в «Patch Hub Output»: поставьте перевод выше копии'] };
    default: return { ...base,
      plugins: [check({ plugin: `${row.name.replace(/[^A-Za-z]/g, '')}.esp`, verdict: 'same-version', target: row.name })] };
  }
};

export function createRuRadarMock() {
  let report: RuRadarReport | null = null;
  const listeners = new Set<(r: RuRadarReport) => void>();
  const recount = (r: RuRadarReport) => {
    const visible = r.mods;
    r.counts = { ru: 0, partial: 0, none: 0, nothing: 0, minor: 0 };
    for (const m of visible) { r.counts[m.status] += 1; if (m.minor) r.counts.minor += 1; }
    const menus = r.mods.flatMap(m => m.menus);
    r.menusDollarKeys = menus.filter(m => m.state === 'missing' && m.kind === 'txt' && m.pluginMatch).length;
    r.menusEnglish = menus.filter(m => m.state === 'english-copy').length;
    r.copyMod = menus.some(m => m.dxmodCopy) ? COPY_MOD : null;
    return r;
  };
  const searchCache: Record<number, RuSearchResult> = {};
  let stopFlag = false;
  const withSearch = (r: RuRadarReport) => {
    for (const m of r.mods) m.search = m.nexus ? searchCache[m.nexus.modId] ?? null : null;
    return r;
  };
  const fresh = (): RuRadarReport => recount({
    profile: 'Основной', language: 'RUSSIAN', notice: null, scannedAt: new Date().toISOString(), scanning: false, progress: null,
    counts: { ru: 0, partial: 0, none: 0, nothing: 0, minor: 0 }, mods: rows().map(m => ({ ...m, search: null })), regressions: regressions(),
    menusDollarKeys: 0, menusEnglish: 0, slots: { full: 254, maxFull: 254 }, copyMod: null,
    search: null, nexusConnected: true, translations: [], names: null,
  });
  // stage D: what the demo «built» (per winning plugin, records written) and what the owner unticked
  let names: { built: Record<string, number>; builtAt: string } | null = null;
  let excluded: string[] = [];
  let grow = 0;   // a rescan after a build: a patch «updated» and brings 4 more English names back
  const withNames = (r: RuRadarReport) => {
    const ex = new Set(excluded.map(fold));
    let fixed = 0, pending = 0, extra = 0, entries = 0;
    for (const g of r.regressions) {
      g.included = !ex.has(fold(g.plugin));
      const built = names?.built[fold(g.plugin)] ?? 0;
      g.fixed = Math.min(built, g.records);
      fixed += g.fixed;
      if (g.included) pending += g.records - g.fixed;
      entries += built;
      extra += Math.max(0, built - g.records);
    }
    const st: RuNamesState = { mod: names ? NAMES_MOD : null, enabled: names !== null, entries, builtAt: names?.builtAt ?? null,
      fixed, pending, extra, stale: names !== null && pending + extra > 0, excluded: [...excluded], dsd: { ...DSD } };
    r.names = st;
    return r;
  };
  const emit = () => { if (report) for (const cb of listeners) cb(copy(report)); };
  const current = () => (report ??= withNames(fresh()));
  const txtMenus = (bases: string[]) => current().mods.flatMap(m => m.menus).filter(m => bases.includes(m.base) && m.kind === 'txt');

  const namesPlan = (ex: string[]): RuNamesPlan => {
    const r = current();
    const set = new Set(ex.map(fold));
    const plugins = r.regressions.map(g => ({ plugin: g.plugin, mod: g.mod, records: g.records, byType: g.byType, examples: g.examples,
      toolOutput: g.toolOutput, included: !set.has(fold(g.plugin)) }));
    const on = plugins.filter(p => p.included);
    const lighting = on.some(p => p.plugin === 'LightingOverhaulPatch.esp');
    const entries = on.reduce((n, p) => n + p.records, 0) - (lighting ? 2 : 0);
    const own = names ? Object.values(names.built).reduce((n, x) => n + x, 0) : 0;
    const clearing = names !== null && own > 0 && entries === 0;
    return {
      mod: NAMES_MOD, exists: names !== null, dsd: { ...DSD }, plugins, entries, files: on.length,
      skipped: lighting ? [{ reason: 'Мастер записи не активен', count: 2 }] : [],
      // the mod is there with entries and nothing is left: a clearing rebuild, like the core
      blocked: clearing ? null
        : r.regressions.length === 0 ? 'Нечего возвращать — английских названий поверх русских нет'
        : on.length === 0 ? 'Не выбрано ни одного плагина — отметьте хотя бы один' : null,
      warnings: [
        ...(clearing ? ['Записей не останется: DXMod очистит файлы своего мода. Чтобы убрать мод совсем, нажмите «Убрать»'] : []),
        ...(on.some(p => p.toolOutput === 'synthesis')
          ? ['synthesis.esp — вывод Synthesis: если пересобрать Synthesis после переводов, эти названия станут русскими и без DSD'] : []),
      ],
    };
  };

  const api: Pick<DxApi, 'getRuRadar' | 'scanRuRadar' | 'setRuRadarHidden' | 'planRussianMenus' | 'makeRussianMenus' | 'removeRussianMenus' | 'findTranslations' | 'stopTranslationSearch' | 'planTranslationInstall' | 'installTranslation' | 'removeTranslation' | 'planRussianNames' | 'buildRussianNames' | 'removeRussianNames' | 'onRuRadar'> = {
    async getRuRadar() { await wait(80); return copy(current()); },
    async scanRuRadar() {
      const r = current();
      if (r.scanning) return copy(r);
      r.scanning = true; r.progress = { done: 0, total: 3709 }; emit();
      void (async () => {
        for (const done of [900, 1900, 2900, 3709]) { await wait(250); r.progress = { done, total: 3709 }; emit(); }
        const hidden = new Set(r.mods.filter(m => m.hidden).map(m => m.modId));
        const copies = new Set(r.mods.flatMap(m => m.menus).filter(m => m.dxmodCopy).map(m => m.base));
        const next = fresh();
        for (const m of next.mods) { m.hidden = hidden.has(m.modId); for (const x of m.menus) if (copies.has(x.base)) Object.assign(x, { state: 'english-copy', dxmodCopy: true, keysMissing: 0, provider: COPY_MOD }); }
        next.search = r.search;
        next.translations = r.translations;
        if (names) grow = 4;
        if (grow) next.regressions[0].records += grow;
        report = withNames(withSearch(recount(next))); emit();
      })();
      return copy(r);
    },
    async setRuRadarHidden(modIds, hidden) {
      const r = current();
      for (const m of r.mods) if (modIds.includes(m.modId)) m.hidden = hidden;
      emit(); return copy(r);
    },
    async planRussianMenus(bases) {
      await wait(120);
      const r = current();
      const items = txtMenus(bases).filter(m => m.state === 'missing' && m.source === 'loose')
        .map(m => ({ base: m.base, from: `Interface\\Translations\\${m.base}_ENGLISH.txt`, fromMod: m.provider, keys: m.keysTotal, to: `Interface\\Translations\\${m.base}_RUSSIAN.txt` }));
      const skipped = bases.filter(b => !items.some(i => i.base === b)).map(base => {
        const m = r.mods.flatMap(x => x.menus).find(x => x.base === base);
        return { base, reason: !m ? 'меню не найдено' : m.kind !== 'txt' ? 'меню без файла перевода (текст в config.json или скрипте)' : m.source === 'bsa' ? 'английский файл лежит в BSA — в демо не читается' : 'русский файл уже есть' };
      });
      return { mod: COPY_MOD, exists: r.copyMod !== null, items, skipped, blocked: null };
    },
    async makeRussianMenus(bases): Promise<InstallResult> {
      const plan = await api.planRussianMenus(bases);
      if (plan.items.length === 0) throw new Error('Нечего копировать: у этих меню уже есть русский файл или нет английского.');
      await wait(300);
      for (const m of txtMenus(plan.items.map(i => i.base))) Object.assign(m, { state: 'english-copy', dxmodCopy: true, keysMissing: 0, provider: COPY_MOD });
      for (const row of current().mods) row.reasons = row.reasons.map(x => x === 'Меню MCM без русского файла — будут видны $ключи' && row.menus.every(m => m.state !== 'missing' || m.kind !== 'txt') ? 'Меню MCM: копия английского от DXMod (вместо $ключей)' : x);
      recount(current()); emit();
      return { modName: COPY_MOD, files: plan.items.length, plugins: [], placement: 'В самом начале списка (самый низкий приоритет): перевод отдельными файлами, поставленный позже, будет важнее; перевод внутри архива радар покажет как скрытый копией',
        backup: 'demo', section: null, sectionCreated: false, requirements: [] };
    },
    async removeRussianMenus(bases) {
      await wait(150);
      for (const m of current().mods.flatMap(x => x.menus)) if (bases.includes(m.base) && m.dxmodCopy) Object.assign(m, { state: 'missing', dxmodCopy: false, keysMissing: m.keysTotal });
      recount(current()); emit(); return copy(current());
    },
    async findTranslations(modIds, refresh) {
      const r = current();
      if (r.search?.running) { r.search.notice = 'Поиск уже идёт'; emit(); return copy(r); }
      const demo = searchDemo();
      const ids = r.mods.filter(m => modIds.includes(m.modId) && m.nexus && !m.ownPatch).map(m => m.nexus!.modId);
      stopFlag = false;
      r.search = { running: true, done: 0, total: ids.length, requests: 0, notice: null }; emit();
      void (async () => {
        for (const [index, id] of ids.entries()) {
          if (stopFlag) break;
          const cached = Boolean(searchCache[id]) && !refresh;
          if (!cached) { await wait(260); r.search!.requests += 1; }
          const found = demo[id] ?? { state: 'none' as const, original: null, note: null, candidates: [] };
          if (!cached) searchCache[id] = { ...found, checkedAt: new Date().toISOString() };
          r.search!.done = index + 1; withSearch(r); emit();
        }
        const stopped = stopFlag && r.search!.done < ids.length;
        r.search = { ...r.search!, running: false, notice: stopped ? `Проверено ${r.search!.done} из ${ids.length} — нажмите ещё раз, чтобы продолжить` : null };
        withSearch(r); emit();
      })();
      return copy(r);
    },
    async stopTranslationSearch() { stopFlag = true; await wait(20); },
    async planTranslationInstall(archive, forModId, name, fomodSession) {
      await wait(400);
      const row = current().mods.find(m => m.modId === forModId);
      if (!row) throw new Error('Мод не найден в отчёте радара');
      return demoPlan(archive, row, name, current().mods.map(m => m.name), fomodSession ?? null);
    },
    async installTranslation(req): Promise<InstallResult> {
      const r = current();
      const row = r.mods.find(m => m.modId === req.forModId);
      if (!row) throw new Error('Мод не найден в отчёте радара');
      const plan = demoPlan(req.archive, row, req.name, r.mods.map(m => m.name), req.fomodSession);
      if (plan.fomod && !plan.fomodSession) throw new Error('Сначала выберите варианты установщика FOMOD');
      if (plan.blocked) throw new Error(plan.blocked);
      if (plan.needsConsent.length && !req.acceptWarnings) throw new Error('Подтвердите предупреждения перед установкой');
      await wait(700);
      r.translations = [...r.translations.filter(x => x.modName !== req.name), {
        modName: req.name, forMod: row.name, nexusModId: req.source?.nexusModId ?? null, fileId: req.source?.fileId ?? null,
        version: req.source?.version ?? null, originalVersion: row.nexus?.version ?? null, installedAt: new Date().toISOString(),
        enabled: true, stale: false, originalMissing: false,
      }];
      if (!row.translatedBy.includes(req.name)) row.translatedBy = [...row.translatedBy, req.name];
      row.status = 'ru'; row.weight = 0; row.minor = false;
      recount(r); emit();
      return { modName: req.name, files: 3 + plan.otherFiles.count, plugins: plan.plugins.map(p => p.plugin),
        placement: plan.placement, backup: 'demo', section: null, sectionCreated: false, requirements: [] };
    },
    async removeTranslation(modName) {
      await wait(200);
      const r = current();
      const tr = r.translations.find(x => x.modName === modName);
      if (!tr) throw new Error('Этот перевод ставил не DXMod — уберите его в списке модов');
      r.translations = r.translations.filter(x => x.modName !== modName);
      for (const m of r.mods) m.translatedBy = m.translatedBy.filter(x => x !== modName);
      recount(r); emit(); return copy(r);
    },
    async planRussianNames(ex) { await wait(300); return namesPlan(ex); },
    async buildRussianNames(ex): Promise<InstallResult> {
      const plan = namesPlan(ex);
      if (plan.blocked) throw new Error(plan.blocked);
      await wait(600);
      const built: Record<string, number> = {};
      for (const p of plan.plugins) if (p.included) built[fold(p.plugin)] = p.records;
      const created = names === null;
      excluded = [...ex];
      names = { built, builtAt: new Date().toISOString() };
      // the build covers what the last scan found (a later rescan finds the same records)
      const r = current();
      withNames(r); emit();
      return { modName: NAMES_MOD, files: plan.files, plugins: [],
        placement: created ? 'В самом начале списка (самый низкий приоритет): файлы DSD ни с чем не пересекаются' : null,
        backup: created ? 'demo' : null, section: null, sectionCreated: false, requirements: [] };
    },
    async removeRussianNames() {
      await wait(200);
      if (!names) throw new Error('Мода «Русские названия» нет');
      names = null; grow = 0;
      const r = current();
      r.regressions = regressions();
      withNames(r); emit(); return copy(r);
    },
    onRuRadar(cb) {
      let active = true; listeners.add(cb);
      void api.getRuRadar().then(r => { if (active) cb(r); });
      return () => { active = false; listeners.delete(cb); };
    },
  };
  return api;
}
