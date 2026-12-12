import type { DxApi, FetchPlan, FetchPlanItem, InstallHelperSettings, InstallHint, InstallHints, ModCard, ModRow, NexusAccount, NexusFile, ReadmeDoc } from './contract';
import { defaultInstallHelperSettings } from './installHelperCompat';

const copy = <T,>(v: T): T => structuredClone(v);
const wait = (ms: number) => new Promise(r => setTimeout(r, ms));
const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

/** Version from an archive name: «Mod-WIP-v0.2.7.zip» → 0.2.7, «Mod 1.4.2-1234-1-4-2-1700000000.7z» → 1.4.2. */
export function versionFromName(name: string): string | null {
  const base = fileName(name).replace(/\.(7z|zip|rar)$/i, '');
  const v = base.match(/[ _-]v?(\d+(?:\.\d+){1,3}[a-z]?)(?:\b|_|-)/i);
  return v ? v[1] : null;
}

const hint = (h: Partial<InstallHint> & Pick<InstallHint, 'id' | 'kind' | 'severity' | 'step' | 'title' | 'text'>): InstallHint =>
  ({ evidence: [], action: null, alwaysShown: h.severity === 'critical', ...h });

/** A made-up WIP quest mod with the shape of the real case of the design note §1.2 (no real mod names). */
const demoReadmeText = [
  'Vigil Patrols 0.2.7', '==================', '', 'W.I.P.', '',
  'Join the Vigil of Stendarr and walk the night roads of the Pale.', '',
  'REQUIREMENTS', '------------', '',
  '  Skyrim Special Edition / AE', '  SKSE64', '  Address Library for SKSE Plugins', '  PapyrusUtil SE', '  SkyUI',
  '  Dynamic Dialogue Framework 1.2+   (or Dialogue Framework NG)', '',
  'Optional: Immersive Patrols, Vigilant Voices.', '',
  'CONFLICTS', '---------', '', "Don't use it together with the old Vigil Patrols Reforged 0.1.", '',
  'HOW TO START', '------------', '',
  '1. Read the note "Orders of the Vigil" on the table in the Hall of the Vigil.',
  '2. Talk to Carcette and ask to join a patrol.',
  '3. Meet your patrol at the Dawnstar gate after dusk.', '',
  'BEFORE UNINSTALLING', '-------------------', '',
  'MCM > Maintenance > "Leave the Vigil now", then save and uninstall.',
].join('\n');
const line = (text: string) => demoReadmeText.split('\n').indexOf(text) + 1;

const demoReadme: ReadmeDoc = {
  path: 'README.txt', kind: 'readme', format: 'txt', encoding: 'utf-8', text: demoReadmeText,
  sections: [
    { category: 'requirements', heading: 'REQUIREMENTS', line: line('REQUIREMENTS'), lines: demoReadmeText.split('\n').slice(10, 16), items: [
      { text: 'SKSE64', alternatives: [], minVersion: null, match: { mod: 'SKSE64', status: 'ok', how: 'framework' } },
      { text: 'PapyrusUtil SE', alternatives: [], minVersion: null, match: { mod: 'PapyrusUtil SE', status: 'ok', how: 'framework' } },
      { text: 'SkyUI', alternatives: [], minVersion: null, match: { mod: 'SkyUI', status: 'ok', how: 'plugin' } },
      { text: 'Dynamic Dialogue Framework 1.2+   (or Dialogue Framework NG)', alternatives: ['Dynamic Dialogue Framework', 'Dialogue Framework NG'], minVersion: '1.2', match: { mod: 'Dialogue Framework NG', status: 'ok', how: 'name' } },
    ] },
    { category: 'optional', heading: null, line: line('Optional: Immersive Patrols, Vigilant Voices.'), lines: ['Optional: Immersive Patrols, Vigilant Voices.'], items: [
      { text: 'Immersive Patrols', alternatives: [], minVersion: null, match: { mod: 'Immersive Patrols', status: 'disabled', how: 'plugin' } },
      { text: 'Vigilant Voices', alternatives: [], minVersion: null, match: { mod: null, status: 'missing', how: null } },
    ] },
    { category: 'conflicts', heading: 'CONFLICTS', line: line('CONFLICTS'), lines: ["Don't use it together with the old Vigil Patrols Reforged 0.1."], items: [
      { text: 'Vigil Patrols Reforged 0.1', alternatives: [], minVersion: null, match: { mod: null, status: 'missing', how: null } },
    ] },
    { category: 'start', heading: 'HOW TO START', line: line('HOW TO START'), lines: demoReadmeText.split('\n').slice(line('HOW TO START') + 2, line('HOW TO START') + 5), items: [] },
    { category: 'uninstall', heading: 'BEFORE UNINSTALLING', line: line('BEFORE UNINSTALLING'), lines: ['MCM > Maintenance > "Leave the Vigil now", then save and uninstall.'], items: [] },
  ],
};

function demoHints(archive: string, session: string | null, full: number): InstallHints {
  const after = full + 1;
  const req = demoReadme.sections[0].line, conflicts = demoReadme.sections[2].line;
  const hints: InstallHint[] = [
    hint({ id: 'slots|VigilPatrols.esp', kind: 'slots', severity: after > 254 ? 'critical' : 'warning', step: 'needs',
      title: after > 254 ? `Слотов нет: ${after} из 254` : `Займёт последний слот: ${after} из 254`,
      text: after > 254 ? '«VigilPatrols.esp» — полный плагин, а в сборке уже 254 полных: игра его не загрузит. Выключите какой-нибудь полный плагин или не ставьте этот мод.'
        : '«VigilPatrols.esp» — полный плагин. Он займёт последний свободный слот: следующий полный плагин уже не поместится.',
      evidence: [`полных плагинов сейчас: ${full}`, 'VigilPatrols.esp: без флага ESL'] }),
    hint({ id: 'soft-deps|DialogueFramework', kind: 'soft-deps', severity: 'info', step: 'needs', title: 'Dynamic Dialogue Framework — через замену',
      text: 'Мод ждёт Dynamic Dialogue Framework. У вас стоит Dialogue Framework NG — автор пишет, что он подходит. Ничего делать не нужно.',
      evidence: ['Scripts/VigilPatrolsMain.pex → DDF_Native.StartTopic', `README.txt:${req + 8}`] }),
    hint({ id: 'readme|requirements', kind: 'readme', severity: 'info', step: 'needs', title: 'README: 6 требований — всё есть',
      text: 'Автор перечислил, что нужно моду: SKSE, Address Library, PapyrusUtil, SkyUI, Dynamic Dialogue Framework 1.2+. Всё это у вас стоит.',
      evidence: [`README.txt:${req}`], action: { kind: 'open-readme', doc: 'README.txt', line: req } }),
    hint({ id: 'readme|conflicts', kind: 'readme', severity: 'info', step: 'needs', title: 'README: конфликт со старой версией — её нет',
      text: 'Автор просит не ставить мод вместе с Vigil Patrols Reforged 0.1. В вашей сборке его нет.', evidence: [`README.txt:${conflicts}`],
      action: { kind: 'open-readme', doc: 'README.txt', line: conflicts } }),
    hint({ id: 'esl|VigilPatrols.esp', kind: 'esl', severity: 'info', step: 'choose', title: 'Сделать лёгким (ESL) нельзя без перенумерации',
      text: 'Плагин добавляет 467 записей с номерами до 0x05104B — для флага ESL их пришлось бы перенумеровать. DXMod этого не делает.',
      evidence: ['467 новых записей', 'ID 0x001834–0x05104B', 'HEDR 1.70'] }),
    hint({ id: 'naming|name', kind: 'naming', severity: 'tip', step: 'place', title: 'Имя «QUEST - Vigil Patrols»',
      text: 'Ваши квестовые моды называются «QUEST - …» и лежат в разделе «НОВЫЕ КВЕСТЫ». Предлагаю так же.',
      evidence: ['раздел «НОВЫЕ КВЕСТЫ»: 12 из 14 модов с приставкой QUEST'], action: { kind: 'set-name', name: 'QUEST - Vigil Patrols' } }),
    hint({ id: 'naming|section', kind: 'naming', severity: 'tip', step: 'place', title: 'Раздел «НОВЫЕ КВЕСТЫ»',
      text: 'Мод добавляет 20 квестов — у вас такие моды лежат в разделе «НОВЫЕ КВЕСТЫ».', action: { kind: 'set-section', section: 'НОВЫЕ КВЕСТЫ' } }),
    hint({ id: 'version|0.2.7', kind: 'version', severity: 'info', step: 'place', title: 'Версия 0.2.7',
      text: 'Версия взята из имени архива и первой строки README. Она запишется в сведения о моде вместо даты установки.',
      evidence: [fileName(archive), 'README.txt:1'], action: { kind: 'set-version', version: '0.2.7' } }),
    hint({ id: 'file-conflicts|none', kind: 'file-conflicts', severity: 'info', step: 'overrides', title: 'Ни один файл не перекрывает другие моды',
      text: 'Все 163 файла мода новые: ни один не совпадает с файлами других включённых модов.' }),
    hint({ id: 'translation|en', kind: 'translation', severity: 'info', step: 'after', title: 'Только английский',
      text: 'Русского перевода внутри нет: меню MCM, записки и диалоги будут на английском.' }),
    hint({ id: 'try-on|wip', kind: 'try-on', severity: 'tip', step: 'after', title: 'Мод в разработке — сначала примерьте',
      text: 'Это WIP-версия: 158 скриптов и 20 квестов. «Примерить» запустит игру с модом в тестовом профиле — ваш профиль и сейвы не изменятся.',
      action: { kind: 'try-on' } }),
  ];
  return {
    archive, session, pending: false, hints,
    suggestions: { name: 'QUEST - Vigil Patrols', section: 'НОВЫЕ КВЕСТЫ', version: '0.2.7', existingMod: null, mode: 'new' },
    slots: { fullBefore: full, fullAfter: after, maxFull: 254, lightAfter: 3455, maxLight: 4096, newFull: ['VigilPatrols.esp'], newLight: [],
      eslCandidates: [{ plugin: 'High Poly Head.esm', how: 'flag' }, { plugin: 'RaceMenu.esp', how: 'flag' }, { plugin: 'RaceMenuPlugin.esp', how: 'flag' }, { plugin: 'DemoPatch.esp', how: 'flag-1.71' }] },
    language: 'en', readme: [demoReadme],
    summary: `Слоты ${full} → ${after}/254 · README: 6 требований ✓, конфликт ✓ · Dialogue Framework через замену · EN · WIP`,
  };
}

function genericHints(archive: string, session: string | null): InstallHints {
  const version = versionFromName(archive);
  const hints: InstallHint[] = [];
  if (version) hints.push(hint({ id: `version|${version}`, kind: 'version', severity: 'info', step: 'place', title: `Версия ${version}`,
    text: 'Версия взята из имени архива. Она запишется в сведения о моде вместо даты установки.', evidence: [fileName(archive)],
    action: { kind: 'set-version', version } }));
  if (/Movement|Sakura|animation/i.test(archive)) hints.push(hint({ id: 'regen|pandora', kind: 'regen', severity: 'warning', step: 'rebuild',
    title: 'После установки — Pandora', text: 'В моде есть анимации поведения: после установки запустите Pandora, иначе они не заиграют.',
    action: { kind: 'regen', tool: 'pandora' } }));
  if (/skse64/i.test(archive)) hints.push(hint({ id: 'program|root', kind: 'program', severity: 'critical', step: 'needs',
    title: 'Файлы рядом с игрой', text: 'Часть файлов ляжет рядом с SkyrimSE.exe (папка Root мода). Это нормально для SKSE, но такой мод нельзя «примерить».' }));
  return {
    archive, session, pending: false, hints,
    suggestions: { name: null, section: null, version, existingMod: null, mode: null },
    slots: { fullBefore: 120, fullAfter: 120, maxFull: 254, lightAfter: 410, maxLight: 4096, newFull: [], newLight: [], eslCandidates: [] },
    language: null, readme: [],
    summary: [version ? `Версия ${version}` : null, hints.some(h => h.kind === 'regen') ? 'Pandora' : null].filter(Boolean).join(' · ') || 'Замечаний нет',
  };
}

const isDemoQuest = (archive: string) => /Vigil|Patrol/i.test(archive);
/** «Докачать недостающее» demo: a camping mod that misses four things (the Nexus ids are the Nexus mock's catalog). */
const isDemoCamping = (archive: string) => /Hearth|Camp/i.test(archive);

function campingHints(archive: string, session: string | null, disabled: string | null): InstallHints {
  const missing = (id: string, name: string, text: string) => hint({ id: `requirement|${id}`, kind: 'requirement', severity: 'critical', step: 'needs',
    title: `Нет: ${name}`, text, evidence: [`README.txt: Requirements — ${name}`] });
  const hints: InstallHint[] = [
    missing('oar', 'Open Animation Replacer', 'Без «Open Animation Replacer» анимации отдыха у костра не заиграют: мод ставит их через OAR. Его можно докачать автоматически.'),
    missing('skyland', 'Skyland AIO', 'Мод использует текстуры палаток из «Skyland AIO». Его можно докачать — на Nexus подходят два файла, DXMod спросит, какой взять.'),
    ...(disabled ? [hint({ id: 'requirement|disabled', kind: 'requirement', severity: 'warning', step: 'needs', title: `Выключен: ${disabled}`,
      text: `«${disabled}» уже установлен, но выключен. Его нужно включить — DXMod может сделать это сам.` })] : []),
    missing('blades', 'OldBlades.esm', '«HearthCamping.esp» требует мастер «OldBlades.esm». Откуда он — неизвестно: найдите его вручную, иначе игра не запустится.'),
    hint({ id: 'version|1.4', kind: 'version', severity: 'info', step: 'place', title: 'Версия 1.4', text: 'Версия взята из имени архива.',
      evidence: [fileName(archive)], action: { kind: 'set-version', version: '1.4' } }),
  ];
  return {
    archive, session, pending: false, hints,
    suggestions: { name: 'GMPL - Hearth Camping', section: null, version: '1.4', existingMod: null, mode: 'new' },
    slots: { fullBefore: 120, fullAfter: 121, maxFull: 254, lightAfter: 410, maxLight: 4096, newFull: ['HearthCamping.esp'], newLight: [], eslCandidates: [] },
    language: 'en', readme: [],
    summary: `Не хватает: Open Animation Replacer, Skyland AIO, OldBlades.esm${disabled ? ` · выключен ${disabled}` : ''} · EN`,
  };
}

/** Synthetic hints shaped like the design note's real case. No names or paths from the owner's build. */
export function createInstallHelperMock(bridge: { mods: () => ModRow[]; account: () => Promise<NexusAccount> } = { mods: () => [], account: async () => ({ connected: false, name: null, isPremium: false, isSupporter: false, avatar: null, dailyRemaining: null, hourlyRemaining: null, error: null }) }) {
  let settings: InstallHelperSettings = defaultInstallHelperSettings();
  const cards = new Map<number, ModCard>();
  const listeners = new Set<(h: InstallHints) => void>();
  // The demo's «installed but disabled» requirement: the first disabled real mod of the mock list.
  const disabledMod = () => bridge.mods().find(m => !m.isSeparator && !m.enabled) ?? null;
  const nexusFile = (modId: number, i: number, name: string, category: NexusFile['category'], sizeMb: number, description: string): NexusFile =>
    ({ fileId: modId * 10 + i, name, version: '2.3', category, sizeBytes: sizeMb * 1024 ** 2, uploadedAt: '2026-11-12T14:30:00Z', description, fileName: `${name.replace(/[^\w.-]+/g, '-')}.7z`, isPrimary: i === 0 });
  const api: Pick<DxApi, 'getInstallHints' | 'getModCard' | 'getInstallHelperSettings' | 'setInstallHelperSettings' | 'onInstallHints' | 'planFetchMissing'> = {
    async getInstallHints(archive, fomodSession) {
      await wait(120);
      const final = isDemoQuest(archive) ? demoHints(archive, fomodSession, 253)
        : isDemoCamping(archive) ? campingHints(archive, fomodSession, disabledMod()?.displayName ?? null)
        : genericHints(archive, fomodSession);
      // The README part of a «slow» archive arrives later by the event, as on the real core.
      if (final.readme.length) {
        const fast: InstallHints = { ...copy(final), pending: true, readme: [], hints: final.hints.filter(h => h.kind !== 'readme') };
        setTimeout(() => listeners.forEach(cb => cb(copy(final))), 1200);
        return fast;
      }
      return copy(final);
    },
    async getModCard(modId) { await wait(60); return copy(cards.get(modId) ?? null); },
    async getInstallHelperSettings() { return copy(settings); },
    async setInstallHelperSettings(s) { settings = { ...s }; return copy(settings); },
    onInstallHints(cb) { listeners.add(cb); return () => { listeners.delete(cb); }; },
    async planFetchMissing(archive, fomodSession) {
      await wait(450);
      const account = await bridge.account();
      const kind: FetchPlan['account'] = !account.connected ? 'none' : account.isPremium ? 'premium' : 'free';
      if (!isDemoCamping(archive)) return { archive, session: fomodSession, items: [], account: kind, totalBytes: 0, blocked: null };
      // File ids / sizes match the Nexus mock's catalog (id * 10 + index), so the demo chain really downloads.
      const oar = nexusFile(92109, 1, 'Open Animation Replacer 2.3', 'main', 5.2, 'Основной файл для Skyrim 1.6.1170 (AE).');
      const skyland = [
        nexusFile(34179, 2, 'Skyland AIO · 2K', 'main', 24, 'Текстуры 2K — для большинства видеокарт.'),
        nexusFile(34179, 3, 'Skyland AIO · 4K', 'optional', 36, 'Текстуры 4K — нужно 8 ГБ видеопамяти и больше.'),
      ];
      const roads = nexusFile(77530, 1, 'Northern Roads · основной архив', 'main', 5.2, 'Необязательно: дороги к стоянкам.');
      const disabled = disabledMod();
      const items: FetchPlanItem[] = [
        { requirementId: 'oar', name: 'Open Animation Replacer', action: 'download-install', source: 'starter-pack', optional: false, selected: true,
          modId: 92109, modName: 'Open Animation Replacer', file: oar, files: [], enableModId: null,
          reason: 'Файл для вашей игры 1.6.1170 взят из «Стартового пакета».', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/92109' },
        { requirementId: 'skyland', name: 'Skyland AIO', action: 'choose-file', source: 'nexus-requirements', optional: false, selected: true,
          modId: 34179, modName: 'Skyland AIO', file: null, files: skyland, enableModId: null,
          reason: 'На Nexus подходят два основных файла — выберите один.', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/34179' },
        ...(disabled ? [{ requirementId: 'disabled', name: disabled.displayName, action: 'enable' as const, source: null, optional: false, selected: true,
          modId: null, modName: null, file: null, files: [], enableModId: disabled.id,
          reason: 'Мод уже установлен, но выключен — DXMod просто включит его.', url: null }] : []),
        { requirementId: 'master:OldBlades.esm', name: 'OldBlades.esm', action: 'manual', source: null, optional: false, selected: false,
          modId: null, modName: null, file: null, files: [], enableModId: null,
          reason: 'Неизвестно, из какого мода этот мастер: ни README, ни Nexus его не называют. Найдите его вручную.', url: null },
        { requirementId: 'roads', name: 'Northern Roads', action: 'download-install', source: 'readme-link', optional: true, selected: false,
          modId: 77530, modName: 'Northern Roads', file: roads, files: [], enableModId: null,
          reason: 'Необязательно (README, раздел «Optional»).', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/77530' },
      ];
      const totalBytes = items.filter(i => i.selected && i.file?.sizeBytes).reduce((s, i) => s + (i.file!.sizeBytes ?? 0), 0);
      return copy({ archive, session: fomodSession, items, account: kind, totalBytes, blocked: null });
    },
  };
  /** Called by the mock installMod: the card for the mod just installed. */
  const writeCard = (modId: number, mod: string, archive: string, version: string | null): ModCard | null => {
    const quest = isDemoQuest(archive);
    const card: ModCard = {
      mod, version, archive: fileName(archive), savedAt: new Date().toISOString(),
      howToStart: quest ? demoReadme.sections.find(s => s.category === 'start')!.lines : [],
      beforeUninstall: quest ? demoReadme.sections.find(s => s.category === 'uninstall')!.lines : [],
      newGame: [], rebuild: /Movement|Sakura|animation/i.test(archive) ? ['pandora'] : [], readme: quest ? 'README.txt' : null,
    };
    cards.set(modId, card);
    return copy(card);
  };
  return { api, writeCard };
}
