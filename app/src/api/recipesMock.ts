import type {
  BuildCompare, CompareSide, CompareSideInfo, CompareSnapshotOption, CompareSources, DxApi,
  RecipeCheck, RecipeCheckRow, RecipeCheckState, RecipeFileOption, RecipeExportOptions, RecipeExportPlan, RecipeExportResult, RecipeModClass, RecipeModDecision, RecipeModRow, TaskInfo,
  RecipeInstallAction, RecipeInstallOptions, RecipeInstallPlan, RecipeInstallRow, RecipeInstallRun, RecipeInstallRunState, RecipeFetch,
  RecipeVerify, RecipeVerifyRow, RecipeVerifyState,
} from './contract';

type RecipesApi = Pick<DxApi, 'listCompareSources' | 'compareBuilds' | 'planRecipeExport' | 'pickRecipeSavePath' | 'exportRecipe' | 'cancelRecipeExport' | 'getRecipeCheck' | 'checkRecipe' | 'stopRecipeCheck' | 'pickRecipeFile' | 'planRecipeInstall' | 'openRecipeLink' | 'installRecipe' | 'getRecipeInstall' | 'resumeRecipeInstall' | 'stopRecipeInstall' | 'undoRecipeInstall' | 'verifyRecipeInstall' | 'openRecipeFetchPage' | 'skipRecipeFetchFile'>;

// «Рецепты» A «Сравнение» demo: three profiles and snapshots of two of them. Invented, stable data.
const PROFILES = [
  { name: 'V5.4 NO-LORE', mods: 3492, enabled: 3424 },
  { name: 'V5.4 LORE', mods: 3492, enabled: 3298 },
  { name: 'V5.4 CLASSIC', mods: 3492, enabled: 2911 },
];

const SNAPSHOTS: CompareSnapshotOption[] = [
  { snapshotId: 'snap-2411-1403', eventId: 'ev-2411-1403', profile: 'V5.4 NO-LORE', at: '2026-11-24T14:03:00+02:00', title: 'Удалён «OApproach Reforged»', pinned: false, label: null },
  { snapshotId: 'snap-2411-1210', eventId: 'ev-2411-1210', profile: 'V5.4 NO-LORE', at: '2026-11-24T12:10:00+02:00', title: 'Установлен «OApproach Reforged»', pinned: false, label: null },
  { snapshotId: 'snap-2311-2140', eventId: 'ev-2311-2140', profile: 'V5.4 LORE', at: '2026-11-23T21:40:00+02:00', title: 'Сортировка плагинов', pinned: false, label: null },
  { snapshotId: 'snap-2211-1403', eventId: 'ev-2211-1403', profile: 'V5.4 NO-LORE', at: '2026-11-22T14:03:00+02:00', title: 'Русские названия: 2 043 записи', pinned: true, label: 'Рабочая сборка' },
  { snapshotId: 'snap-2011-0930', eventId: 'ev-2011-0930', profile: 'V5.4 LORE', at: '2026-11-20T09:30:00+02:00', title: 'Снимок вручную', pinned: true, label: 'Перед обновлением OStim' },
  { snapshotId: 'snap-1811-1800', eventId: 'ev-1811-1800', profile: 'V5.4 CLASSIC', at: '2026-11-18T18:00:00+02:00', title: 'Установлен «Improved Camera SE»', pinned: false, label: null },
];

const when = (iso: string) => {
  const d = new Date(iso);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getDate())}.${p(d.getMonth() + 1)} ${p(d.getHours())}:${p(d.getMinutes())}`;
};

function info(side: CompareSide): CompareSideInfo {
  if (side.kind === 'profile') {
    const p = PROFILES.find(x => x.name === side.profile);
    if (!p) throw new Error(`Профиль «${side.profile}» не найден.`);
    return { side, title: `Профиль «${p.name}» сейчас`, profile: p.name, at: null, mods: p.mods, enabled: p.enabled, plugins: 3630 - (3424 - p.enabled) };
  }
  const s = SNAPSHOTS.find(x => x.snapshotId === side.snapshotId);
  if (!s) throw new Error('Снимок не найден: его могли удалить при очистке истории.');
  const p = PROFILES.find(x => x.name === s.profile)!;
  return { side, title: `Снимок ${when(s.at)} — ${s.label ?? s.title}`, profile: s.profile, at: s.at, mods: p.mods - 1, enabled: p.enabled - 1, plugins: 3629 - (3424 - p.enabled) };
}

const same = (a: CompareSide, b: CompareSide) =>
  a.kind === b.kind && (a.kind === 'profile' ? a.profile === (b as typeof a).profile : a.snapshotId === (b as typeof a).snapshotId);

function compare(left: CompareSide, right: CompareSide): BuildCompare {
  const l = info(left), r = info(right);
  const empty: BuildCompare = {
    left: l, right: r, modsAdded: [], modsRemoved: [], modsEnabled: [], modsDisabled: [], modsUpdated: [], modsMoved: [],
    pluginsAdded: [], pluginsRemoved: [], pluginsEnabled: [], pluginsDisabled: [], pluginsMoved: [], ini: [], identical: true, notes: [], ms: 41,
  };
  if (same(left, right)) return { ...empty, notes: ['Слева и справа одно и то же состояние.'] };
  if (l.profile !== r.profile) {
    // Two profiles: mostly enabled / disabled, some moves, other INIs.
    const toLore = r.profile === 'V5.4 LORE';
    return {
      ...empty, identical: false, ms: 212,
      modsEnabled: toLore ? ['Lore Friendly Names', 'Immersive Lore Books', 'Lore Weapon Expansion'] : ['Classic Combat Tweaks'],
      modsDisabled: ['Legacy of the Dragonborn - NO-LORE Patch', 'SkyUI - Survival Mode Integration', 'Simple Activation SKSE', 'Better Third Person Selection', 'Ordinator - Perks of Skyrim'],
      modsMoved: [
        { mod: 'Precision', from: 1210, to: 1188, fromSection: 'БОЙ', toSection: 'БОЙ' },
        { mod: 'Wildcat - Combat of Skyrim', from: 1215, to: 1402, fromSection: 'БОЙ', toSection: 'ЛОР — БОЙ' },
        { mod: 'Immersive Armors', from: 845, to: 846, fromSection: 'БРОНЯ', toSection: 'БРОНЯ' },
      ],
      pluginsEnabled: toLore ? ['LoreFriendlyNames.esp', 'ImmersiveLoreBooks.esp'] : [],
      pluginsDisabled: ['LOTD_NoLore_Patch.esp', 'SimpleActivateSKSE.esp', 'Ordinator - Perks of Skyrim.esp'],
      pluginsMoved: [{ plugin: 'Wildcat - Combat of Skyrim.esp', from: 1880, to: 2012 }],
      ini: [
        { file: 'SkyrimPrefs.ini', changes: [{ section: 'Display', key: 'fGamma', left: '1.0000', right: '1.1000' }] },
        { file: 'Skyrim.ini', changes: [
          { section: 'General', key: 'sLanguage', left: 'RUSSIAN', right: 'ENGLISH' },
          { section: 'Papyrus', key: 'fUpdateBudgetMS', left: null, right: '1.6' },
        ] },
      ],
      notes: ['Разные профили: папка модов общая, поэтому разница — в основном включено / выключено.'],
    };
  }
  // Two states of one profile (a snapshot and now, or two snapshots).
  return {
    ...empty, identical: false, ms: 64,
    modsAdded: ['OApproach Reforged'],
    modsUpdated: [{ mod: 'OStim Standalone', from: '7.3.4', to: '7.3.5' }, { mod: 'Improved Camera SE', from: null, to: '1.1.0' }],
    modsMoved: [{ mod: 'OStim Standalone', from: 2210, to: 2208, fromSection: 'OSTIM', toSection: 'OSTIM' }],
    pluginsAdded: ['OApproach.esp'],
    ini: [{ file: 'settings.ini', changes: [{ section: 'General', key: 'LocalSaves', left: 'false', right: 'true' }] }],
    notes: [],
  };
}

// «Рецепты» B «Экспорт рецепта» demo: a small build with every class. Invented mod ids and links.
const GB = 1024 ** 3, MB = 1024 ** 2;
type Seed = [mod: string, section: string, enabled: boolean, cls: Exclude<RecipeModClass, 'base'>, day: string, bytes: number, extra?: Partial<RecipeModRow>];
const nx = (modId: number, fileId: number | null, fileIdFrom: 'installed-files' | 'download-meta' | null, fileName: string | null, version: string | null) =>
  ({ nexus: { modId, fileId, fileIdFrom, fileName, version } });
const SEEDS: Seed[] = [
  ['SKSE64', 'ОСНОВА', true, 'nexus', '2026-10-31', 3 * MB, nx(30379, 400101, 'installed-files', 'SKSE64-30379-2-2-6-1700000000.7z', '2.2.6')],
  ['Address Library for SKSE Plugins', 'ОСНОВА', true, 'nexus', '2026-10-31', 2 * MB, nx(32444, null, null, 'All in one (all game versions)-32444-11-1707741847.zip', '11')],
  ['SkyUI', 'ОСНОВА', true, 'nexus', '2026-10-31', 9 * MB, nx(12604, 35407, 'download-meta', 'SkyUI_5_2_SE-12604-5-2SE.7z', '5.2SE')],
  ['Unofficial Skyrim Special Edition Patch', 'ОСНОВА', true, 'nexus', '2026-10-31', 161 * MB, { ...nx(266, null, null, 'Unofficial Skyrim Special Edition Patch-266-4-3-6-1735000000.7z', '4.3.6'), fomod: 'recorded' }],
  ['Skyrim Anniversary Edition Content', 'ОСНОВА', true, 'game', '2026-10-31', 5.8 * GB],
  ['TRUE AE - Patch Collection', 'ПАТЧИ', true, 'unknown', '2026-10-31', 210 * MB],
  ['TRUE AE - MCM Presets', 'НАСТРОЙКИ', true, 'unknown', '2026-10-31', 2 * MB],
  ['Immersive Armors', 'БРОНЯ', true, 'nexus', '2026-10-31', 1.2 * GB, { ...nx(3479, null, null, 'Immersive Armors 3479 8.1 2026-08-02T10-11Z a1b2c3.7z', '8.1'), fomod: 'recorded' }],
  ['OStim Standalone', 'OSTIM', true, 'nexus', '2026-10-31', 640 * MB, { ...nx(98163, null, null, 'OStim Standalone-98163-7-3-5-1730000000.7z', '7.3.5'), editedFiles: { files: 37, examples: ['meshes\\actors\\character\\animations\\OStim\\scene_01.hkx', 'meshes\\actors\\character\\animations\\OStim\\scene_02.hkx'] } }],
  ['Legacy Animation Patch', 'OSTIM', false, 'nexus', '2026-10-31', 12 * MB, nx(91111, null, null, 'Legacy Animation Patch-91111-1-0-1720000000.zip', '1.0')],
  ['Seasonal DynDOLOD_Output', 'ВЫВОД', true, 'generated', '2026-10-31', 40 * GB],
  ['Grass Cache', 'ВЫВОД', true, 'generated', '2026-10-31', 31 * GB],
  ['Pandora_Output', 'ВЫВОД', true, 'generated', '2026-11-16', 180 * MB],
  ['Ivy Riverwood Overhaul', 'ГОРОДА', true, 'nexus', '2026-11-03', 420 * MB, nx(151441, null, null, "Ivy's Riverwood Overhaul 151441 1.6.4 2026-10-16T11-15Z 0a1b2c.7z", '1.6.4')],
  ['Improved Camera SE', 'ИНТЕРФЕЙС', true, 'nexus', '2026-11-12', 6 * MB, { ...nx(93962, 400123, 'download-meta', 'Improved Camera SE-93962-1-1-0-1731000000.7z', '1.1.0'), fomod: 'recorded' }],
  ['Snazzy Misc Locations AIO', 'ГОРОДА', true, 'nexus', '2026-11-18', 310 * MB, nx(147762, null, null, 'Snazzy Misc Locations AIO 147762 2.0 2026-11-01T09-00Z f00d.7z', '2.0')],
  ['OCreatures Reforged', 'OSTIM', true, 'other-site', '2026-11-09', 950 * MB, { url: 'https://www.loverslab.com/files/file/00000-ocreatures-reforged/' }],
  ['FunnyBiz OStim', 'OSTIM', true, 'unknown', '2026-11-21', 44 * MB],
  ['Werewolf and Vampire Lord OStim', 'OSTIM', true, 'unknown', '2026-11-16', 120 * MB],
  ['Моя сборка - патчи', 'СВОИ МОДЫ', true, 'unknown', '2026-11-20', 380 * MB, { foreignCopies: { files: 12, bytes: 340 * MB, examples: [{ file: 'textures\\terrain\\road01.dds', sameAs: 'Northern Roads\\textures\\terrain\\road01.dds' }, { file: 'textures\\terrain\\road02.dds', sameAs: 'Northern Roads\\textures\\terrain\\road02.dds' }] } }],
  ['Мои настройки MCM', 'СВОИ МОДЫ', true, 'unknown', '2026-11-22', 1 * MB],
  ['DXMod - Русские названия (DSD)', 'СВОИ МОДЫ', true, 'dxmod', '2026-11-22', 2 * MB],
  ['DXMod - MCM на английском (вместо $ключей)', 'СВОИ МОДЫ', true, 'dxmod', '2026-11-21', 1 * MB],
  ['BodySlide Output - Anatomica', 'ВЫВОД', true, 'generated', '2026-11-19', 260 * MB],
];
const CHOICES: Record<Exclude<RecipeModClass, 'base'>, RecipeModDecision[]> = {
  nexus: ['link', 'leave-out'], generated: ['rebuild', 'leave-out'], game: ['requirement', 'leave-out'], dxmod: ['dxmod', 'leave-out'],
  'other-site': ['manual', 'bundle', 'leave-out'], unknown: ['manual', 'bundle', 'leave-out'],
};
const DEFAULT: Record<RecipeModClass, RecipeModDecision> = { nexus: 'link', generated: 'rebuild', game: 'requirement', dxmod: 'dxmod', 'other-site': 'manual', unknown: 'manual', base: 'base' };
const BASE_DAY = '2026-10-31';

function planExport(opts: RecipeExportOptions): RecipeExportPlan {
  if (!PROFILES.some(p => p.name === opts.profile)) throw new Error(`Профиль «${opts.profile}» не найден.`);
  const baseDay = opts.scope === 'addon' ? (opts.baseDay ?? BASE_DAY) : null;
  const rows: RecipeModRow[] = SEEDS.map(([mod, section, enabled, realCls, day, bytes, extra], i) => {
    // `exclude` is stronger than `include`, as in the core.
    const excluded = baseDay !== null && day > baseDay && opts.exclude.includes(mod);
    const inAddon = baseDay === null || (!excluded && (day > baseDay || opts.include.includes(mod)));
    const cls: RecipeModClass = inAddon ? realCls : 'base';
    const choices: RecipeModDecision[] = excluded ? ['leave-out'] : cls === 'base' ? ['base'] : CHOICES[realCls];
    let def: RecipeModDecision = excluded ? 'leave-out' : DEFAULT[cls];
    if (!enabled && opts.onlyEnabled && cls !== 'base') def = 'leave-out';
    const own = opts.decisions[mod];
    const decision = own && choices.includes(own) ? own : def;
    const given = opts.manualLinks[mod];   // "" = the user took the link away
    const link = given === undefined ? extra?.url ?? null : /^https?:\/\/\S+$/i.test(given.trim()) ? given.trim() : null;
    const notes: string[] = [];
    if (cls === 'unknown' && decision === 'manual' && !link) notes.push('Нет ссылки: впишите, где игроку взять этот мод, или отметьте «Мой — целиком».');
    if (realCls === 'unknown' && day <= BASE_DAY && cls !== 'base') notes.push('Файл основной сборки: на выкладку нужно разрешение её автора.');
    return {
      mod, priority: i * 7 + 3, section, enabled, cls, decision, defaultDecision: def, choices,
      nexus: extra?.nexus ?? null, url: link, installedAt: `${day}T12:00:00+02:00`, bytes, files: Math.max(1, Math.round(bytes / (2 * MB))),
      fomod: extra?.fomod ?? 'none', foreignCopies: extra?.foreignCopies ?? null, editedFiles: extra?.editedFiles ?? null, notes,
    };
  });
  const sum = <K extends string>(key: (r: RecipeModRow) => K) => {
    const m = new Map<K, { mods: number; bytes: number }>();
    for (const r of rows) { const k = key(r); const v = m.get(k) ?? { mods: 0, bytes: 0 }; v.mods += 1; v.bytes += r.bytes; m.set(k, v); }
    return [...m.entries()];
  };
  const days = new Map<string, number>();
  for (const s of SEEDS) days.set(s[4], (days.get(s[4]) ?? 0) + (s[4] === BASE_DAY ? 280 : 1));
  const bundled = rows.filter(r => r.decision === 'bundle');
  const warnings: string[] = [];
  const linkless = rows.filter(r => r.decision === 'manual' && !r.url).length;
  if (linkless) warnings.push(`Без ссылки: ${linkless} — игрок не узнает, где ${linkless === 1 ? 'его' : 'их'} взять.`);
  const foreign = bundled.filter(r => r.foreignCopies);
  if (foreign.length) warnings.push(`В модах, которые вы кладёте целиком, есть копии чужих файлов: ${foreign.reduce((n, r) => n + (r.foreignCopies?.files ?? 0), 0)} (${foreign.map(r => r.mod).join(', ')}). На них нужно разрешение авторов.`);
  const edited = rows.filter(r => r.decision === 'link' && r.editedFiles);
  if (edited.length) warnings.push(`Правки внутри скачанных модов не перенесутся (${edited.length}): игрок получит файлы как на Nexus. Важные правки вынесите в свой мод — его рецепт переносит целиком.`);
  const authored = rows.filter(r => r.notes.some(n => n.startsWith('Файл основной сборки')));
  if (authored.length) warnings.push(opts.scope === 'full'
    ? `Полный рецепт повторяет основную сборку: ${authored.length} модов без страницы Nexus из дня её распаковки (${BASE_DAY.split('-').reverse().slice(0, 2).join('.')}). Выкладывать — только с письменного разрешения её автора.`
    : `В дополнении есть моды основной сборки без страницы Nexus (${authored.map(r => r.mod).join(', ')}): на их выкладку нужно разрешение её автора.`);
  if (bundled.length) warnings.push('Копии чужих файлов искались среди файлов от 64 КБ по индексу «Склада» и среди мелких с тем же путём: остальное проверьте сами.');
  if (opts.scope === 'addon' && !opts.baseName.trim()) warnings.push('Основная сборка не названа: игрок не узнает, что поставить первым.');
  if (opts.overwrite) warnings.push('Overwrite кладётся в рецепт целиком (1,3 ГБ): проверьте, что там нет чужих файлов.');
  return {
    profile: opts.profile, scope: opts.scope, baseDay, detectedBaseDay: BASE_DAY,
    days: [...days.entries()].sort((a, b) => b[1] - a[1]).slice(0, 12).map(([day, mods]) => ({ day, mods })),
    game: { runtime: '1.6.1170', needsAnniversary: true },
    rows,
    totals: sum(r => r.cls).map(([cls, v]) => ({ cls, ...v })),
    decided: sum(r => r.decision).map(([decision, v]) => ({ decision, ...v })),
    linklessManual: linkless,
    bundleBytes: bundled.reduce((n, r) => n + r.bytes, 0) + (opts.overwrite ? 1.3 * GB : 0),
    overwriteBytes: 1.3 * GB, plugins: 3630, warnings, ms: 840,
  };
}

function nexusPage(plan: RecipeExportPlan, opts: RecipeExportOptions): string {
  const linked = plan.rows.filter(r => r.decision === 'link' && r.nexus);
  const manual = plan.rows.filter(r => r.decision === 'manual');
  return [
    `[size=5][b]${opts.name}[/b][/size]`, `Версия ${opts.version} · автор ${opts.author || 'не указан'}`, '',
    opts.scope === 'addon' ? `Дополнение: сначала поставьте основную сборку${opts.baseName.trim() ? ` «${opts.baseName.trim()}»` : ''}, потом этот рецепт через DXMod.` : 'Полный рецепт: ставится через DXMod в новый профиль.', '',
    `[b]Моды с Nexus (${linked.length})[/b]`, '[list]',
    ...linked.map(r => `[*][url=https://www.nexusmods.com/skyrimspecialedition/mods/${r.nexus!.modId}]${r.mod}[/url]${r.nexus!.version ? ` ${r.nexus!.version}` : ''}`), '[/list]',
    ...(manual.length ? ['', `[b]Скачать вручную (${manual.length})[/b]`, '[list]', ...manual.map(r => `[*]${r.url ? `[url=${r.url}]${r.mod}[/url]` : `${r.mod} — ссылки нет`}`), '[/list]'] : []),
  ].join('\n');
}

// «Рецепты» C demo: what Nexus would say about the linked mods of the demo. Invented file ids and sizes.
const option = (fileId: number, name: string, version: string, category: string, mb: number, day: string): RecipeFileOption =>
  ({ fileId, name, fileName: `${name}-${fileId}.7z`, version, category, bytes: mb * MB, uploadedAt: `${day}T10:00:00+00:00` });
type DemoCheck = { page: string; adult?: boolean; state: Exclude<RecipeCheckState, 'unchecked'>; how: RecipeCheckRow['how']; file?: RecipeFileOption; options: RecipeFileOption[]; suggested?: number; note?: string };
const CHECKS: Record<string, DemoCheck> = {
  'SKSE64': { page: 'Skyrim Script Extender (SKSE64)', state: 'ok', how: 'file-id', file: option(400101, 'SKSE64 AE', '2.2.6', 'main', 1, '2026-01-12'), options: [] },
  'Address Library for SKSE Plugins': { page: 'Address Library for SKSE Plugins', state: 'ok', how: 'archive-name', file: option(400201, 'All in one', '11', 'main', 2, '2026-02-12'), options: [] },
  'SkyUI': { page: 'SkyUI', state: 'ok', how: 'file-id', file: option(35407, 'SkyUI', '5.2SE', 'main', 3, '2021-12-03'), options: [] },
  'Unofficial Skyrim Special Edition Patch': { page: 'Unofficial Skyrim Special Edition Patch - USSEP', state: 'archived', how: 'archive-name', file: option(515290, 'USSEP', '4.3.6', 'archived', 161, '2026-03-01'), options: [option(544001, 'USSEP', '4.3.8', 'main', 162, '2026-09-20')], suggested: 544001, note: 'Автор убрал файл в архив: на странице мода его больше нет.' },
  'Immersive Armors': { page: 'Immersive Armors', state: 'ok', how: 'archive-name', file: option(400301, 'Immersive Armors v8', '8.1', 'main', 520, '2026-08-02'), options: [] },
  'OStim Standalone': { page: 'OStim Standalone - Advanced Adult Animation Framework', adult: true, state: 'old', how: 'version', file: option(400401, 'OStim Standalone', '7.3.5', 'old', 300, '2026-07-01'), options: [option(400402, 'OStim Standalone', '7.5c', 'main', 310, '2026-10-30')], note: 'Файл найден по версии: проверьте, что это он.' },
  'Legacy Animation Patch': { page: '', state: 'page-gone', how: null, options: [], note: 'Nexus не показывает страницу: её скрыли, удалили, или она 18+ и закрыта для вашего аккаунта.' },
  'Ivy Riverwood Overhaul': { page: "Ivy's Riverwood Overhaul", state: 'choose', how: null, options: [option(400501, "Ivy's Riverwood Overhaul", '1.6.4', 'main', 190, '2026-10-16'), option(400502, "Ivy's Riverwood Overhaul - Lite", '1.6.4', 'optional', 120, '2026-10-16')], note: 'Подходят два файла версии 1.6.4: выберите, какой стоит у вас.' },
  'Improved Camera SE': { page: 'Improved Camera SE', state: 'ok', how: 'file-id', file: option(400123, 'Improved Camera SE', '1.1.0', 'main', 4, '2026-05-11'), options: [] },
  'Snazzy Misc Locations AIO': { page: 'Snazzy Misc Locations', state: 'not-found', how: null, options: [option(400601, 'Snazzy AIO', '2.3', 'main', 280, '2026-11-20'), option(400602, 'Snazzy AIO', '2.1', 'old', 270, '2026-11-02')], suggested: 400601, note: 'На странице нет файла версии 2.0: есть 2.3 и 2.1.' },
};

function demoCheck(opts: RecipeExportOptions, known: Set<string>, requestsUsed: number, stopped: RecipeCheck['stopped']): RecipeCheck {
  const plan = planExport(opts);
  const linked = plan.rows.filter(r => r.decision === 'link' && r.nexus);
  const rows: RecipeCheckRow[] = linked.map(r => {
    const base = { mod: r.mod, modId: r.nexus!.modId, section: r.section };
    const c = CHECKS[r.mod];
    if (!c || !known.has(r.mod)) return { ...base, pageName: null, adult: false, state: 'unchecked', how: null, file: null, options: [], suggested: null, notes: [] };
    const picked = [...(c.file ? [c.file] : []), ...c.options].find(o => o.fileId === opts.files[r.mod]);
    const state: RecipeCheckState = picked ? (picked.category === 'archived' ? 'archived' : picked.category === 'old' ? 'old' : 'ok') : c.state;
    return { ...base, pageName: c.page || null, adult: c.adult ?? false, state, how: picked ? 'user' : c.how, file: picked ?? c.file ?? null,
      options: c.options.length && c.file ? [c.file, ...c.options] : c.options, suggested: picked ? null : c.suggested ?? null, notes: picked || !c.note ? [] : [c.note] };
  });
  const counts = new Map<RecipeCheckState, number>();
  for (const r of rows) counts.set(r.state, (counts.get(r.state) ?? 0) + 1);
  const n = (s: RecipeCheckState) => counts.get(s) ?? 0;
  const found = rows.filter(r => r.file && (r.state === 'ok' || r.state === 'old'));   // what the player can still download
  const pages = new Set(rows.map(r => r.modId)).size;
  const pagesChecked = new Set(rows.filter(r => r.state !== 'unchecked').map(r => r.modId)).size;
  const adultMods = rows.filter(r => r.adult).length;
  const warnings: string[] = [];
  if (n('archived')) warnings.push(`В архиве: ${n('archived')} — на странице мода этих файлов больше нет, игрок на бесплатном аккаунте их, скорее всего, не скачает.`);
  if (n('removed') + n('page-gone') + n('not-found')) warnings.push(`Не найти на Nexus: ${n('removed') + n('page-gone') + n('not-found')} — выберите другой файл или уберите мод из рецепта.`);
  if (n('choose')) warnings.push(`Нужно выбрать файл: ${n('choose')}.`);
  if (adultMods) warnings.push(`Есть моды 18+: ${adultMods}. Страницу рецепта на Nexus нужно пометить «для взрослых».`);
  return {
    rows, counts: [...counts].map(([state, mods]) => ({ state, mods })), pages, pagesChecked, requestsNeeded: pages === pagesChecked ? 0 : 2, requestsUsed,
    adultMods, adult: adultMods ? true : pages === pagesChecked && pages > 0 && !n('page-gone') ? false : null,
    downloadBytes: found.reduce((s, r) => s + (r.file?.bytes ?? 0), 0), downloadFiles: found.length, freeSeconds: Math.round(found.reduce((s, r) => s + (r.file?.bytes ?? 0), 0) / (3 * MB)),
    manualMods: plan.rows.filter(r => r.decision === 'manual').length, stopped, checkedAt: pagesChecked ? '2026-11-25T09:00:00+02:00' : null, warnings,
  };
}


// «Рецепты» D1 demo: the plan of a recipe-addon laid against the demo build. Invented names, ids and sizes.
type DemoLine = Omit<RecipeInstallRow, 'folder' | 'renamed' | 'section' | 'enabled' | 'notes' | 'fomod' | 'url' | 'archive' | 'nexus' | 'bytes' | 'installedBytes'>
  & Partial<Pick<RecipeInstallRow, 'folder' | 'renamed' | 'enabled' | 'notes' | 'fomod' | 'url' | 'archive' | 'nexus' | 'bytes' | 'installedBytes'>>;
const inx = (modId: number, fileId: number | null, version: string | null, pageName: string, state: RecipeCheckState | null = 'ok'):
  RecipeInstallRow['nexus'] => ({ modId, fileId, fileName: fileId ? `${pageName}-${modId}-${(version ?? '1').replace(/\./g, '-')}-1763000000.7z` : null, version, pageName, state });
const INSTALL_LINES: (DemoLine | string)[] = [
  'ОСНОВА',
  { name: 'SKSE64', action: 'have', nexus: inx(30379, 400101, '2.2.6', 'Skyrim Script Extender (SKSE64)'), installedBytes: 3 * MB },
  { name: 'SkyUI', action: 'have', nexus: inx(12604, 35407, '5.2SE', 'SkyUI'), installedBytes: 9 * MB },
  { name: 'Unofficial Skyrim Special Edition Patch', action: 'missing', notes: ['Мода основной сборки нет в этой сборке: поставьте основу «TrueAE V5.4» или добавьте мод сами.'] },
  'ГОРОДА',
  { name: 'Ivy Riverwood Overhaul', action: 'install', nexus: inx(151441, 400501, '1.6.4', "Ivy's Riverwood Overhaul"), archive: "Ivy's Riverwood Overhaul-151441-1-6-4-1763000000.7z", installedBytes: 412 * MB, fomod: true },
  { name: 'Snazzy Misc Locations AIO', action: 'download', nexus: inx(147762, 400601, '2.3', 'Snazzy Misc Locations'), bytes: 280 * MB, installedBytes: 310 * MB },
  { name: 'Northern Roads', folder: 'Northern Roads (рецепт)', renamed: true, action: 'download', nexus: inx(77386, 401777, '3.1', 'Northern Roads'), bytes: 1.4 * GB, installedBytes: 1.6 * GB, fomod: true,
    notes: ['В сборке уже есть «Northern Roads» с другим файлом (версия 2.9): мод рецепта встанет рядом, ваш останется как был.'] },
  'OSTIM',
  { name: 'OStim Standalone', action: 'download', nexus: inx(98163, 400402, '7.5c', 'OStim Standalone - Advanced Adult Animation Framework'), bytes: 310 * MB, installedBytes: 640 * MB },
  { name: 'DDF NSFW Pack Vol.1 - NPC Voices', action: 'download', nexus: inx(189519, 840566, '1.5.0-bsa', 'Ostim NSFW Dialogue Pack Vol.1', 'archived'), bytes: 750 * MB, installedBytes: 760 * MB,
    notes: ['Автор отметил файл как «в архиве»: на бесплатном аккаунте его, скорее всего, не скачать.'] },
  { name: 'Eyes of Beauty Revamped 4K', action: 'choose', nexus: inx(130225, null, '1.0.1', 'The Eyes of Beauty - Revamped', 'choose'), installedBytes: 342 * MB,
    notes: ['Рецепт не называет файл: на странице подходят 4 файла версии 1.0.1, выберите нужный при скачивании.'] },
  { name: 'FunnyBiz OStim', action: 'manual', url: 'https://www.loverslab.com/files/file/00000-funnybiz-ostim/', instructions: 'Главный файл «FunnyBiz OStim 0.2.5» — нужен вход на LoversLab.', bytes: 48 * MB, installedBytes: 52 * MB,
    notes: ['Файла нет на Nexus: скачайте его по ссылке сами, DXMod подхватит архив из «Загрузок».'] },
  { name: 'Cinematic - Inari RaceMenu Integration', action: 'manual', bytes: null, installedBytes: 6 * MB, notes: ['Автор не оставил ссылку: спросите у автора рецепта, где взять файл.'] },
  'МОИ ФАЙЛЫ',
  { name: 'Моя сборка - патчи', action: 'bundled', installedBytes: 14 * MB },
  { name: 'Мои настройки MCM', action: 'have', installedBytes: 1 * MB, notes: ['Такие же файлы уже стоят: папка берётся как есть.'] },
  'ГЕНЕРАТОРЫ',
  { name: 'Bodyslide Output', action: 'generate', notes: ['Пересоберётся после установки: BodySlide.'] },
  { name: 'Creation Club - Survival Mode', action: 'game', notes: ['Часть игры: нужен Skyrim Special Edition с Anniversary Edition.'] },
  { name: 'DXMod - Русские названия', action: 'dxmod', notes: ['DXMod сделает этот мод сам: «Русификатор», русские названия.'] },
];

function demoInstallRows(): RecipeInstallRow[] {
  let section: string | null = null;
  return INSTALL_LINES.map(l => {
    if (typeof l === 'string') {
      section = l;
      return { name: l, folder: `${l}_separator`, renamed: false, section: null, enabled: true, action: 'separator', nexus: null, url: null, archive: null, bytes: null, installedBytes: null, fomod: false, notes: [] };
    }
    return { folder: l.name, renamed: false, enabled: true, notes: [], fomod: false, url: null, archive: null, nexus: null, bytes: null, installedBytes: null, ...l, section };
  });
}

const PROFILE_BAD = /[<>:"/\\|?*]/;

/** «Коллекции Nexus» E2 demo: a recipe the collection window made (its folder is `dxmod\\collections`). */
function fromCollection(path: string): boolean {
  return /\\dxmod\\collections\\/i.test(path);
}

/** E3 demo control for QA: the free account's click on «Slow download» for the waiting file. */
let fetchClickHook: (() => void) | null = null;
export const recipesMockControls = { fetchClick() { fetchClickHook?.(); } };

function demoInstallPlan(opts: RecipeInstallOptions): RecipeInstallPlan {
  const name = opts.profileName.trim() || 'Моя сборка — дополнение';
  const taken = PROFILES.some(p => p.name.toLowerCase() === name.toLowerCase());
  const problem = taken ? 'Профиль с таким именем уже есть: рецепт ставится только в новый профиль.'
    : PROFILE_BAD.test(name) ? 'В имени профиля нельзя использовать символы < > : " / \\ | ? *.'
    : name.length > 80 ? 'Имя профиля длиннее 80 символов.' : null;
  const rows = demoInstallRows();
  const counts = new Map<RecipeInstallAction, { mods: number; bytes: number }>();
  for (const r of rows) {
    const c = counts.get(r.action) ?? { mods: 0, bytes: 0 };
    c.mods += 1;
    c.bytes += (r.action === 'download' || r.action === 'manual' ? r.bytes : r.installedBytes) ?? 0;
    counts.set(r.action, c);
  }
  const fetch = rows.filter(r => r.action === 'download' || r.action === 'choose');
  const downloadBytes = fetch.reduce((s, r) => s + (r.bytes ?? 0), 0);
  const toInstall = rows.filter(r => ['install', 'download', 'choose', 'manual', 'bundled'].includes(r.action));
  const needBytes = downloadBytes + rows.filter(r => r.action === 'manual').reduce((s, r) => s + (r.bytes ?? 0), 0)
    + toInstall.reduce((s, r) => s + (r.installedBytes ?? 0), 0);
  return {
    path: opts.path,
    recipe: { name: 'Моя сборка — дополнение', version: '1.2', author: 'DoryX', created: '2026-11-28T20:15:00+02:00', dxmod: '0.1.0', scope: 'addon',
      baseName: 'TrueAE V5.4', baseMods: 3, adult: true, runtime: '1.6.1170',
      readme: 'Дополнение к TrueAE V5.4.\r\nСначала поставьте основную сборку, потом этот рецепт через DXMod.\r\nВопросы — в комментариях на странице.' },
    game: { runtime: '1.6.1170', same: true, note: null },
    profile: { name, taken, problem },
    rows,
    counts: [...counts].map(([action, c]) => ({ action, ...c })),
    download: { files: fetch.length, bytes: downloadBytes, unknown: fetch.filter(r => r.bytes === null).length, freeSeconds: Math.round(downloadBytes / (3 * MB)), premium: fromCollection(opts.path) },
    space: { needBytes, unknown: rows.filter(r => r.action === 'manual' && r.bytes === null).length, freeBytes: 412 * GB, drive: 'D:', enough: true },
    plugins: { total: 3708, active: 3426, locked: 12 },
    ini: ['Skyrim.ini', 'SkyrimPrefs.ini', 'SkyrimCustom.ini'],
    overwrite: false,
    collection: fromCollection(opts.path) ? {
      name: 'Северная классика', revision: 12,
      iniTweaks: [{ name: 'Северная классика [Skyrim].ini', target: 'Skyrim.ini', optional: false, applies: true }, { name: '(optional).Тени дальше [SkyrimPrefs].ini', target: 'SkyrimPrefs.ini', optional: true, applies: false }, { name: 'Ночь [Fallout4].ini', target: 'Fallout4.ini', optional: false, applies: false }],
      localSettings: true, localSaves: true,
      pluginRules: 14, pluginsOutside: 3,
      patches: { mods: ['Lux'], files: 2 },
      replicate: ['Northern Roads Patches'],
      newer: { latest: ['JK Skyrim'], prefer: ['Lux'] },
    } : null,
    warnings: [
      'Мод основной сборки отсутствует: 1 — поставьте основу «TrueAE V5.4», иначе часть модов дополнения не заработает.',
      'Скачать с Nexus: 5 файлов, на бесплатном аккаунте — 5 нажатий.',
      'Вручную: 2 — их нужно скачать самим, у одного нет ссылки.',
      'Одна папка уже занята другим файлом: мод рецепта встанет рядом под именем «… (рецепт)».',
      'В рецепте есть моды 18+.',
    ],
    ms: 640,
  };
}


// «Рецепты» D2 demo: an install of the demo plan — 1 archive, 1 bundled mod; 4 lines left for later; one FOMOD chosen by DXMod.
type DemoRun = { run: RecipeInstallRun; opts: RecipeInstallOptions };
const INSTALL_STEPS = ['Ivy Riverwood Overhaul', 'Моя сборка - патчи', 'Профиль: порядок модов и плагинов', 'Профиль: INI и настройки'];

function demoRun(opts: RecipeInstallOptions, done: number, state: RecipeInstallRunState): RecipeInstallRun {
  const plan = demoInstallPlan(opts);
  const installed = Math.min(done, 2);
  return {
    id: 'demo-recipe-1', path: opts.path, recipe: plan.recipe.name, profile: plan.profile.name, state,
    startedAt: '2026-11-29T21:10:00+02:00', endedAt: state === 'running' ? null : '2026-11-29T21:10:09+02:00',
    installed, kept: 4, inProfile: 4 + installed + (done >= 3 ? 4 : 0),
    left: [{ action: 'download', mods: 4 }, { action: 'choose', mods: 1 }, { action: 'manual', mods: 2 }, { action: 'missing', mods: 1 }, { action: 'generate', mods: 1 }, { action: 'dxmod', mods: 1 }],
    failed: [], fomodAuto: installed >= 1 ? ['Ivy Riverwood Overhaul'] : [],
    plugins: { written: done >= 3 ? 3702 : 0, leftOut: done >= 3 ? ['FunnyBiz.esp', 'Snazzy Misc Locations.esp', 'Northern Roads.esp', 'OStim.esp', 'DDF.esp', 'Eyes of Beauty.esp'] : [] },
    bytes: installed * 213 * MB,
    canResume: state === 'stopped' || state === 'failed', canUndo: state !== 'undone' && state !== 'running' && installed > 0,
    active: false,
    collection: fromCollection(opts.path) && done >= 4 ? {
      iniTweaks: { applied: ['Северная классика [Skyrim].ini'], optionalSkipped: ['(optional).Тени дальше [SkyrimPrefs].ini'], failed: [] },
      pluginsEnabled: ['Lux - Resources.esp', 'Northern Roads Patches.esp', 'JK Skyrim - Lux Patch.esp'], pluginsPlaced: 3, rules: 14,
      fomodByIndex: ['Northern Roads'],
      patches: { applied: 1, skipped: [{ mod: 'Lux', file: 'meshes\\lux\\bridge01.nif', reason: 'файл не тот, что правил автор (другая версия мода) — оставлен как есть' }], failed: [] },
      replicate: { mods: ['Northern Roads Patches'], missing: [] },
      newer: [{ mod: 'JK Skyrim', policy: 'latest', fromVersion: '1.2', toVersion: '1.4', fileId: 412377 }],
    } : null,
    warnings: state === 'done' ? [
      'Ещё не в профиле: 8 модов — скачайте их и поставьте основу, и они встанут на свои места.',
      'Пересоберите после установки: BodySlide, Русские названия — DXMod подскажет в «Автоперегенерации».',
      'Плагины без модов: 6 — профиль их пока не включает.',
    ] : state === 'stopped' ? ['Установка остановлена: сделанное сохранено, «Продолжить» продолжит с места остановки.'] : [],
    ms: 9100,
  };
}

// «Рецепты» D4 demo: the demo install laid against the author's prints.
function demoVerify(path: string, profile: string): RecipeVerify {
  const row = (name: string, state: RecipeVerifyState, extra: Partial<RecipeVerifyRow> = {}): RecipeVerifyRow =>
    ({ name, folder: state === 'absent' ? null : name, state, missing: 0, sized: 0, extra: 0, examples: [], fomod: false, notes: [], ...extra });
  const rows: RecipeVerifyRow[] = [
    row('SKSE64', 'same'),
    row('SkyUI', 'same'),
    row('Unofficial Skyrim Special Edition Patch', 'absent', { notes: ['Мода основной сборки нет в этой сборке.'] }),
    row('Ivy Riverwood Overhaul', 'differs', { missing: 3, sized: 1, extra: 0, fomod: true,
      examples: ['нет: textures\\ivy\\riverwood_wall01.dds', 'нет: textures\\ivy\\riverwood_wall01_n.dds', 'нет: meshes\\ivy\\bridge.nif', 'размер: Ivy Riverwood Overhaul.esp'],
      notes: ['FOMOD: другой выбор вариантов даёт другие файлы — у автора выбрано иначе.'] }),
    row('Snazzy Misc Locations AIO', 'absent'),
    row('Northern Roads', 'absent'),
    row('OStim Standalone', 'absent'),
    row('DDF NSFW Pack Vol.1 - NPC Voices', 'absent'),
    row('Eyes of Beauty Revamped 4K', 'absent'),
    row('FunnyBiz OStim', 'absent'),
    row('Cinematic - Inari RaceMenu Integration', 'absent'),
    row('Моя сборка - патчи', 'same', { notes: ['Свои файлы автора: сверены по размерам из рецепта.'] }),
    row('Мои настройки MCM', 'differs', { extra: 2, examples: ['лишний: MCM\\Settings\\SkyUI.ini', 'лишний: MCM\\Settings\\TrueHUD.ini'],
      notes: ['Лишние файлы обычно пишет сама игра (настройки MCM, данные плагинов, журналы).'] }),
    row('Bodyslide Output', 'no-print', { folder: null, notes: ['Вывод генератора: соберите его заново.'] }),
    row('Creation Club - Survival Mode', 'no-print', { notes: ['Часть игры: не сверяется.'] }),
    row('DXMod - Русские названия', 'no-print', { folder: null, notes: ['Делает DXMod: не сверяется.'] }),
  ];
  const counts = new Map<RecipeVerifyState, number>();
  for (const r of rows) counts.set(r.state, (counts.get(r.state) ?? 0) + 1);
  return {
    path, profile, active: false, rows,
    counts: [...counts].map(([state, mods]) => ({ state, mods })),
    files: { checked: 1842, missing: 3, sized: 1, extra: 2 },
    generators: [
      { tool: 'bodyslide', label: 'BodySlide', mods: ['Bodyslide Output'], regenTool: 'bodyslide', note: 'Соберите заново: «Пересобрать» в «Автоперегенерации» — когда профиль активен.' },
      { tool: 'dyndolod', label: 'DynDOLOD', mods: ['Seasonal DynDOLOD_Output'], regenTool: 'dyndolod', note: 'Долгая сборка: откройте DynDOLOD кнопкой «Открыть с настройками» в «Автоперегенерации», когда всё остальное встанет.' },
    ],
    warnings: [
      'Отличаются: 2 мода — у «Ivy Riverwood Overhaul» не хватает 3 файлов, 1 файл другого размера (FOMOD: выбран другой вариант).',
      'Ещё не в профиле: 8 модов — сверка их пропустила.',
    ],
    ms: 1840,
  };
}

export function createRecipesMock(task?: (t: TaskInfo) => void): RecipesApi {
  // D2: the last install of the session and whether it is being stopped.
  let lastRun: DemoRun | null = null;
  let stopInstall = false;
  // E3 demo: the free account's «Slow download» (recipesMockControls.fetchClick) or «Пропустить файл».
  let freeAnswer: ((answer: 'click' | 'skip' | 'stop') => void) | null = null;
  fetchClickHook = () => { const f = freeAnswer; freeAnswer = null; f?.('click'); };
  const FETCH_FILES = [
    { name: 'Northern Roads', modId: 77530, fileId: 380001, bytes: 820 * MB },
    { name: 'Lux Via', modId: 75700, fileId: 371120, bytes: 68 * MB },
    { name: 'Ivy Riverwood Overhaul', modId: 81234, fileId: 391002, bytes: 213 * MB },
    { name: 'Snazzy Furniture and Clutter Overhaul', modId: 61210, fileId: 290455, bytes: 1210 * MB },
  ];
  async function fetchDemo(opts: RecipeInstallOptions): Promise<RecipeInstallRun> {
    const premium = fromCollection(opts.path);
    const f: RecipeFetch = {
      state: premium ? 'downloading' : 'waiting-click', premium, total: FETCH_FILES.length,
      totalBytes: FETCH_FILES.reduce((s, x) => s + x.bytes, 0), fromDownloads: 0, downloaded: 0, installed: 0, bytes: 0,
      speedBps: premium ? 24 * MB : null, etaSeconds: premium ? 96 : null, failed: [], skipped: [], waiting: null,
      deleteArchives: !!opts.deleteArchives, rate: { daily: 19950, hourly: 1990 },
    };
    const publish = (state: RecipeInstallRunState) => { lastRun = { opts, run: { ...demoRun(opts, INSTALL_STEPS.length, state), canResume: state === 'stopped', fetch: structuredClone(f) } }; };
    for (let i = 0; i < FETCH_FILES.length; i++) {
      const file = FETCH_FILES[i];
      if (!premium) {
        f.state = 'waiting-click';
        f.waiting = { name: file.name, modId: file.modId, fileId: file.fileId, page: `https://www.nexusmods.com/skyrimspecialedition/mods/${file.modId}?tab=files&file_id=${file.fileId}&nmm=1`, index: i + 1 };
        publish('running');
        task?.({ id: 'recipe-install', title: 'Скачивание · ждём «Slow download»', progress: i / FETCH_FILES.length, detail: `${file.name} · ${i + 1} из ${FETCH_FILES.length}`, outcome: null });
        const answer = await new Promise<'click' | 'skip' | 'stop'>(resolve => { freeAnswer = resolve; });
        f.waiting = null;
        if (answer === 'stop') break;
        if (answer === 'skip') { f.skipped.push(file.name); continue; }
      }
      f.state = 'downloading'; publish('running');
      task?.({ id: 'recipe-install', title: 'Скачивание недостающего', progress: (i + 0.5) / FETCH_FILES.length, detail: `${file.name} · ${i + 1} из ${FETCH_FILES.length}`, outcome: null });
      await new Promise(r => setTimeout(r, 250));
      if (stopInstall) break;
      if (premium && i === 2) { f.failed.push({ name: file.name, reason: 'MD5 скачанного архива не совпал с коллекцией — файл не поставлен, архив оставлен в «Загрузках».' }); continue; }
      f.downloaded += 1; f.installed += 1; f.bytes += file.bytes; f.etaSeconds = premium ? Math.max(0, 96 - (i + 1) * 24) : null;
    }
    if (stopInstall) {
      f.state = 'stopped'; f.speedBps = null; f.etaSeconds = null; publish('stopped');
      task?.({ id: 'recipe-install', title: 'Скачивание · остановлено', progress: null, detail: null, outcome: 'cancelled' });
      return structuredClone(lastRun!.run);
    }
    f.state = 'done'; f.speedBps = null; f.etaSeconds = null; publish('done');
    task?.({ id: 'recipe-install', title: 'Скачивание · готово', progress: 1, detail: null, outcome: 'done' });
    return structuredClone(lastRun!.run);
  }
  async function runDemo(opts: RecipeInstallOptions, from: number): Promise<RecipeInstallRun> {
    lastRun = { opts, run: demoRun(opts, from, 'running') };
    for (let i = from; i < INSTALL_STEPS.length; i++) {
      task?.({ id: 'recipe-install', title: 'Установка рецепта', progress: i / INSTALL_STEPS.length, detail: `${INSTALL_STEPS[i]} · ${i + 1} из ${INSTALL_STEPS.length}`, outcome: null });
      await new Promise(r => setTimeout(r, 260));
      if (stopInstall) {
        task?.({ id: 'recipe-install', title: 'Установка рецепта · остановлено', progress: i / INSTALL_STEPS.length, detail: null, outcome: 'cancelled' });
        lastRun.run = demoRun(opts, i, 'stopped');
        return structuredClone(lastRun.run);
      }
      lastRun.run = demoRun(opts, i + 1, 'running');
    }
    task?.({ id: 'recipe-install', title: 'Установка рецепта · готово', progress: 1, detail: null, outcome: 'done' });
    lastRun.run = demoRun(opts, INSTALL_STEPS.length, 'done');
    return structuredClone(lastRun.run);
  }
  let cancelled = false;
  // Stage C: what was "answered" (kept for the session) and whether the demo check is being stopped.
  const checked = new Set<string>();
  let stopCheck = false;
  return {
    async planRecipeExport(opts) {
      await new Promise(r => setTimeout(r, 300));
      return structuredClone(planExport(opts));
    },
    async pickRecipeSavePath(suggestedName) {
      return `D:\\DXMod\\Рецепты\\${suggestedName.replace(/[<>:"/\\|?*]/g, '_')}.dxrecipe`;
    },
    async exportRecipe(opts, path): Promise<RecipeExportResult> {
      cancelled = false;
      const plan = planExport(opts);
      for (let i = 1; i <= 5; i++) {
        task?.({ id: 'recipe-export', title: 'Экспорт рецепта', progress: i / 5, detail: ['Список модов', 'Отпечатки файлов', 'Свои файлы', 'Настройки профиля', 'Запись файла'][i - 1], outcome: null });
        await new Promise(r => setTimeout(r, 180));
        if (cancelled) {
          task?.({ id: 'recipe-export', title: 'Экспорт рецепта · остановлено', progress: i / 5, detail: null, outcome: 'cancelled' });
          throw new Error('Экспорт остановлен: файл рецепта не записан.');
        }
      }
      task?.({ id: 'recipe-export', title: 'Экспорт рецепта · готово', progress: 1, detail: path, outcome: 'done' });
      const inRecipe = plan.rows.filter(r => r.decision !== 'leave-out');
      return {
        path, bytes: Math.round(plan.bundleBytes + 4.6 * MB), mods: inRecipe.length,
        counts: plan.decided.filter(d => d.decision !== 'leave-out').map(({ decision, mods }) => ({ decision, mods })),
        nexusPage: nexusPage(plan, opts), warnings: plan.warnings, ms: 1100,
      };
    },
    async cancelRecipeExport() { cancelled = true; },
    async getRecipeCheck(opts) {
      await new Promise(r => setTimeout(r, 150));
      return structuredClone(demoCheck(opts, checked, 0, null));
    },
    async checkRecipe(opts, refresh) {
      stopCheck = false;
      if (refresh) checked.clear();
      const mods = planExport(opts).rows.filter(r => r.decision === 'link' && r.nexus).map(r => r.mod).filter(m => !checked.has(m));
      for (let i = 0; i < mods.length; i++) {
        task?.({ id: 'recipe-check', title: 'Проверка на Nexus', progress: i / mods.length, detail: `${i} из ${mods.length} модов`, outcome: null });
        await new Promise(r => setTimeout(r, 160));
        if (stopCheck) {
          task?.({ id: 'recipe-check', title: 'Проверка на Nexus · остановлено', progress: i / mods.length, detail: null, outcome: 'cancelled' });
          return structuredClone(demoCheck(opts, checked, 1, 'cancelled'));
        }
        checked.add(mods[i]);
      }
      task?.({ id: 'recipe-check', title: 'Проверка на Nexus · готово', progress: 1, detail: null, outcome: 'done' });
      return structuredClone(demoCheck(opts, checked, mods.length ? 2 : 0, null));
    },
    async stopRecipeCheck() { stopCheck = true; },
    async pickRecipeFile() {
      return 'D:\\Downloads\\Моя сборка — дополнение.dxrecipe';
    },
    async planRecipeInstall(opts) {
      task?.({ id: 'recipe-open', title: 'Чтение рецепта', progress: 0.5, detail: 'Сверка со сборкой', outcome: null });
      await new Promise(r => setTimeout(r, 400));
      if (!/\.dxrecipe$/i.test(opts.path)) {
        task?.({ id: 'recipe-open', title: 'Чтение рецепта · ошибка', progress: null, detail: null, outcome: 'failed' });
        throw new Error('Это не рецепт DXMod: нужен файл .dxrecipe.');
      }
      task?.({ id: 'recipe-open', title: 'Чтение рецепта · готово', progress: 1, detail: null, outcome: 'done' });
      return structuredClone(demoInstallPlan(opts));
    },
    async installRecipe(opts) {
      const plan = demoInstallPlan(opts);
      if (plan.profile.problem) throw new Error(plan.profile.problem);
      if (lastRun?.run.state === 'running') throw new Error('Установка рецепта уже идёт.');
      stopInstall = false;
      const run = await runDemo(opts, 0);
      return opts.fetch && run.state === 'done' ? fetchDemo(opts) : run;
    },
    async openRecipeFetchPage() {
      if (!lastRun?.run.fetch?.waiting) throw new Error('Сейчас ни один файл не ждёт нажатия.');
    },
    async skipRecipeFetchFile() {
      if (!freeAnswer) throw new Error('Сейчас ни один файл не ждёт нажатия.');
      const f = freeAnswer; freeAnswer = null; f('skip');
    },
    async getRecipeInstall(path) {
      await new Promise(r => setTimeout(r, 80));
      return lastRun && lastRun.opts.path === path ? structuredClone(lastRun.run) : null;
    },
    async resumeRecipeInstall(id) {
      if (!lastRun || lastRun.run.id !== id || !lastRun.run.canResume) throw new Error('Продолжать нечего.');
      stopInstall = false;
      return runDemo(lastRun.opts, Math.min(lastRun.run.installed + (lastRun.run.plugins.written ? 1 : 0), INSTALL_STEPS.length));
    },
    async stopRecipeInstall() { stopInstall = true; const f = freeAnswer; freeAnswer = null; f?.('stop'); },
    async verifyRecipeInstall(path) {
      if (!lastRun || lastRun.opts.path !== path || lastRun.run.state === 'undone') throw new Error('Этот рецепт в сборке не установлен: сверять нечего.');
      for (let i = 1; i <= 3; i++) {
        task?.({ id: 'recipe-verify', title: 'Сверка с автором', progress: i / 3, detail: `Моды: ${i * 5} из 16`, outcome: null });
        await new Promise(r => setTimeout(r, 150));
      }
      task?.({ id: 'recipe-verify', title: 'Сверка с автором · готово', progress: 1, detail: null, outcome: 'done' });
      return structuredClone(demoVerify(path, lastRun.run.profile));
    },
    async undoRecipeInstall(id) {
      if (!lastRun || lastRun.run.id !== id || !lastRun.run.canUndo) throw new Error('Отменять нечего.');
      await new Promise(r => setTimeout(r, 300));
      lastRun.run = { ...lastRun.run, state: 'undone', canUndo: false, canResume: false, active: false,
        warnings: ['Установка отменена: 2 папки и профиль «Моя сборка — дополнение» убраны в dxmod\\replaced.'] };
      return structuredClone(lastRun.run);
    },
    async openRecipeLink(url) {
      if (!/^https?:\/\//i.test(url)) throw new Error('Открываются только ссылки http и https.');
      window.open(url, '_blank', 'noopener,noreferrer');
    },
    async listCompareSources(): Promise<CompareSources> {
      await new Promise(r => setTimeout(r, 120));
      return structuredClone({ activeProfile: 'V5.4 NO-LORE', profiles: PROFILES, snapshots: SNAPSHOTS });
    },
    async compareBuilds(left, right) {
      await new Promise(r => setTimeout(r, 260));
      return structuredClone(compare(left, right));
    },
  };
}
