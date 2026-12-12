import type { CrashBaseResult, CrashExplainSettings, DxApi, KnownCrashMatch } from './contract';

const copy = <T,>(v: T): T => structuredClone(v);
const wait = (ms: number) => new Promise(r => setTimeout(r, ms));

const CRASH_LOGGER = { title: 'CrashLoggerSSE: исходный код и формат журнала (GitHub)', url: 'https://github.com/alandtse/CrashLoggerSSE' };
const PANDORA = { title: 'Pandora Behaviour Engine+ (Nexus Mods)', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/133232' };

/**
 * «База известных вылетов» demo: answers for the crash mock's three groups, worded like the
 * fact-checked entries of crates/doryx-insight/data/crash-signatures.json (20.11.2026), with the
 * scores and evidence lines the matcher gives (two crashes per group: the +0.05 repeat bonus).
 */
const actor: KnownCrashMatch = {
  id: 'actor-background-load-null', tier: 'class', level: 'medium', confidence: 0.79,
  title: 'Вылет при фоновой подгрузке существа или NPC',
  text: 'Похоже, игра упала, когда в фоне подгружала существо или NPC (в журнале есть задача фоновой загрузки): у него не нашлось нужной части данных (пустой указатель). В журнале это «Кролик». Возможно, виноваты модель, скелет или анимации такого существа из какого-то мода. Проверьте эти моды «Охотником»; если недавно меняли анимации — пересоберите Pandora.',
  evidence: ['вылет произошёл в SkyrimSE.exe+02B789A', 'в журнале объект: QueuedCharacter', 'базовый регистр rcx = 0x0: пустой указатель'],
  actions: [
    { kind: 'hunt', label: 'Найти виновника «Охотником»', target: null },
    { kind: 'rebuild-pandora', label: 'Пересобрать Pandora (если меняли анимации)', target: null },
  ],
  fixedBy: null,
  sources: [CRASH_LOGGER, { title: 'CommonLibSSE-NG: классы QueuedActor / QueuedCharacter (список RTTI)', url: 'https://github.com/alandtse/CommonLibVR/blob/ng/include/RE/Offsets_RTTI.h' }, PANDORA],
};
const mesh: KnownCrashMatch = {
  id: 'mesh-load-generic', tier: 'class', level: 'medium', confidence: 0.6,
  title: 'Вылет при загрузке меша',
  text: 'Игра упала, когда загружала или рисовала меш (3D-модель), но какой именно файл, журнал не говорит. Возможно, это повреждённый или не переделанный для SE/AE меш из какого-то мода. Найдите мод «Охотником».',
  evidence: ['вылет произошёл в SkyrimSE.exe+02B789A', 'в стеке вызовов: BSTriShape'],
  actions: [{ kind: 'hunt', label: 'Найти виновника «Охотником»', target: null }],
  fixedBy: null,
  sources: [{ title: 'SSE NIF Optimizer (Nexus Mods)', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/4089' }, { title: 'Cathedral Assets Optimizer (Nexus Mods)', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/23316' }],
};
const memory: KnownCrashMatch = {
  id: 'memory-pressure', tier: 'class', level: 'medium', confidence: 0.6,
  title: 'Памяти почти не оставалось',
  text: 'Оперативной памяти или видеопамяти почти не оставалось. Это не обязательно причина вылета, но нехватка памяти может приводить к вылетам. Помогает проверить, что в Windows включён файл подкачки, закрыть другие программы и заменить самые тяжёлые текстуры более лёгкими (например, 4K на 2K).',
  evidence: ['видеопамять: занято 7.6 из 8.0 ГБ (95 %)'],
  actions: [],
  fixedBy: null,
  sources: [CRASH_LOGGER],
};
const save: KnownCrashMatch = {
  id: 'skse-cosave-papyrus-overload', tier: 'class', level: 'high', confidence: 0.9,
  title: 'Перегрузка скриптов при сохранении или загрузке',
  text: 'Игра упала при сохранении или загрузке сейва: SKSE работал с данными скриптов в ко-сейве (файл .skse рядом с сейвом), а скриптовый движок Papyrus был перегружен. Работающих скриптов в журнале: 215. Сам SKSE здесь скорее пострадавший: перегрузку создают скрипты модов, которые работали в эту секунду. Сначала проверьте сейв и нагрузку скриптов, а уже потом ищите мод.',
  evidence: ['вылет произошёл в skse64_1_6_1170.dll+005D626', 'в журнале объект: SaveStorageWrapper', 'Overstressed = true, работающих стеков 215, Freeze State = kFrozen'],
  actions: [
    { kind: 'pulse', label: 'Посмотреть нагрузку в «Пульсе Papyrus»', target: null },
    { kind: 'save-doctor', label: 'Проверить сейв в «Докторе сейвов»', target: null },
    { kind: 'hunt', label: 'Искать мод «Охотником» (сначала сделайте копию сейва)', target: null },
  ],
  fixedBy: null,
  sources: [{ title: 'SKSE64 (официальная страница)', url: 'https://skse.silverlock.org/' }, CRASH_LOGGER],
};
const animation: KnownCrashMatch = {
  id: 'havok-behavior', tier: 'class', level: 'medium', confidence: 0.6,
  title: 'Вылет в движке анимаций',
  text: 'Игра упала в движке анимаций Havok Behavior — там, где решается, какую анимацию играть персонажу. Так бывает, когда после установки или удаления анимаций не пересобрали поведение (Pandora или Nemesis) или когда анимационные моды не подходят друг к другу. Пересоберите Pandora; если не помогло — найдите мод «Охотником».',
  evidence: ['вылет произошёл в SkyrimSE.exe+0C3E7A0', 'в стеке вызовов: hkbBehaviorGraph'],
  actions: [
    { kind: 'rebuild-pandora', label: 'Пересобрать Pandora', target: null },
    { kind: 'hunt', label: 'Найти виновника «Охотником»', target: null },
  ],
  fixedBy: null,
  sources: [PANDORA, { title: 'Open Animation Replacer (Nexus Mods)', url: 'https://www.nexusmods.com/skyrimspecialedition/mods/92109' }],
};

function resultFor(crashId: string, signature: string): CrashBaseResult {
  const base = { crashId, logSha256: `demo-${crashId}`, alternatives: [], secondary: [], sameEventAs: null, datasetVersion: 1, unchecked: 2 };
  if (/02B789A/.test(signature)) return { ...base, primary: actor, alternatives: [mesh], secondary: [memory] };
  if (/5D626/.test(signature)) return { ...base, primary: save };
  if (/0C3E7A0/.test(signature)) return { ...base, primary: animation };
  return { ...base, primary: null };
}

export function createCrashExplainMock(bridge: { signatureOf: (crashId: string) => Promise<string | null> }) {
  let settings: CrashExplainSettings = { source: 'base' };
  const api: Pick<DxApi, 'explainCrash' | 'getCrashExplainSettings' | 'setCrashExplainSettings'> = {
    async explainCrash(crashId) {
      await wait(150);
      if (settings.source === 'off') throw new Error('Разбор вылета выключен в настройках.');
      const signature = await bridge.signatureOf(crashId);
      if (signature === null) throw new Error('Вылет не найден — список вылетов обновился.');
      return copy(resultFor(crashId, signature));
    },
    async getCrashExplainSettings() { return copy(settings); },
    async setCrashExplainSettings(s) { settings = { ...s }; return copy(settings); },
  };
  return api;
}
