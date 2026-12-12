import type { PreflightIssue, PreflightItem, PreflightMode, PreflightReport, PreflightFixResult } from './contract';

const root = 'D:\\TrueAE\\TRUEAE_V54_EXT';
const item = (mod: string, file: string, note: string): PreflightItem => ({
  label: file, mod, path: `${root}\\mods\\${mod}\\${file}`, note,
});
const issue = (id: string, category: PreflightIssue['category'], severity: PreflightIssue['severity'], title: string, detail: string,
  items: PreflightItem[], fixLabel: string | null = null, fixRisk: PreflightIssue['fixRisk'] = null, ignorable = true, itemCount = items.length): PreflightIssue =>
  ({ id, category, severity, title, detail, items, itemCount, fixLabel, fixRisk, ignorable });

const samples: PreflightIssue[] = [
  issue('skse:slack', 'skse', 'error', 'S.L.A.C.K.: скрипты есть, DLL отсутствует',
    'SLACK.pex использует функции, которые должна дать DLL, но нужная DLL не найдена среди включённых модов. Восстановление вернёт SLACK.dll из установленного архива.',
    [item('S.L.A.C.K.', 'Scripts\\SLACK.pex', 'Функции, которые должна дать DLL, недоступны · ожидается SKSE\\Plugins\\SLACK.dll')], 'Восстановить из архива', 'changes-files', false),
  issue('skse:runtime', 'skse', 'error', '2 DLL рассчитаны на Skyrim 1.5.97',
    'В сборке Skyrim 1.6.1170. Эти DLL сделаны для Skyrim 1.5.97 и не загрузятся на 1.6.1170. Замените их совместимыми версиями или скройте несовместимые DLL.',
    [item('Classic Combat SKSE', 'SKSE\\Plugins\\ClassicCombat.dll', 'DLL сделана для Skyrim 1.5.97 и не загрузится на 1.6.1170'),
      item('Old Camera Plugin', 'SKSE\\Plugins\\OldCamera.dll', 'DLL сделана для Skyrim 1.5.97 и не загрузится на 1.6.1170')], 'Скрыть несовместимые DLL', 'changes-files'),
  issue('skse:scripts', 'skse', 'warning', 'Скрипты SKSE перекрыты старой копией',
    'Загружаются старые скрипты из мода Campfire вместо SKSE 2.2.6. Устаревшие копии будут скрыты, и загрузится актуальная версия.',
    [item('Campfire - Complete Camping System', 'Scripts\\SKSE.pex', 'Загружается копия из Campfire · актуальная копия в SKSE 2.2.6'),
      item('Campfire - Complete Camping System', 'Scripts\\Actor.pex', 'Копия старше установленного SKSE')], 'Скрыть устаревшие копии', 'changes-files'),
  issue('plugins:limit', 'plugins', 'warning', 'Полные плагины: 253 из 254',
    'Можно включить ещё один полный плагин. Перед установкой новых ESP проверьте в редакторе, можно ли сделать их лёгкими (ESL); автоматически мы их не преобразуем.',
    [{ label: '3 707 плагинов · 253 полных · 3 454 лёгких', mod: null, path: null, note: 'Лимит полных плагинов — 254' }]),
  issue('plugins:master', 'plugins', 'error', 'У патча отсутствует мастер-файл',
    'Northern Roads - COTN Falkreath Patch.esp требует COTN - Falkreath.esp. Патч будет отключён только в активном профиле.',
    [item('Northern Roads - COTN Patch Collection', 'Northern Roads - COTN Falkreath Patch.esp', 'Не найден мастер COTN - Falkreath.esp')], 'Отключить плагин', 'safe', false),
  issue('requirements:papyrus', 'requirements', 'warning', 'PapyrusUtil установлен, но отключён',
    'Campfire требует PapyrusUtil AE. Включите установленный мод в активном профиле.',
    [item('PapyrusUtil AE', 'SKSE\\Plugins\\PapyrusUtil.dll', 'Зависимость Campfire · мод отключён')], 'Включить зависимость', 'safe'),
  issue('distributions:spid', 'distributions', 'warning', 'Ошибки в правилах SPID и KID',
    'SPID и KID пропустят эти правила: в одном неверно указан тип «Spel» вместо «Spell», в другом не найден нужный плагин. Исправьте строки в файлах правил.',
    [item('Cold Coast Encounters', 'SKSE\\Plugins\\CCE_TAB01_DISTR.ini', 'Строка 4: Spel = 0x801~CCE.esp|ActorTypeNPC|NONE|NONE|NONE|100'),
      item('Armor Balance Adjustments - OCF Keywords', 'SKSE\\Plugins\\ABA_KW-OCF_ARMO_KID.ini', 'ABA_KW-OCF_ARMO_KID.ini — KID, строка 1279: не найден плагин ArmorBalanceAdjustments_Optional_ClothingAndArmorKeywords_CompatibilityPatch.esp, указанный в правиле распределения ключевого слова OCF_ArmorTypeHeavy. Правило пропущено: проверьте, установлен ли нужный мод и включён ли его плагин в текущем профиле. Если мод больше не используется, удалите из файла только это правило, сохранив остальные строки.')]),
  issue('animations:le', 'animations', 'warning', '3 анимации для старого Skyrim (LE)',
    'Эти анимации сделаны для Skyrim LE и не подходят для Skyrim Special Edition. Замените их версиями для Special Edition или преобразуйте перед запуском Pandora.',
    ['idle.hkx', 'walkforward.hkx', 'runforward.hkx'].map(file => item('Legacy Animation Pack', `meshes\\actors\\character\\animations\\${file}`, 'Старый формат анимации · Skyrim LE'))),
  issue('animations:empty', 'animations', 'info', '9 пустых файлов HKX',
    'Файлы размером 0 байт могут быть намеренными заглушками. Проверьте назначение в описании мода.',
    ['mt_idle.hkx', 'mt_walk.hkx', 'mt_run.hkx'].map(file => item('Animation Overrides', `meshes\\actors\\character\\animations\\${file}`, '0 байт · возможная заглушка')), null, null, true, 9),
  issue('animations:xml', 'animations', 'error', 'Текстовый XML вместо готовой анимации HKX',
    'В файле HKX находится текст XML, который игра не может использовать как анимацию. Скрытие файла позволит загрузить предыдущую копию из другого мода.',
    [item('Custom Dodge Animations', 'meshes\\actors\\character\\animations\\dodge.hkx', '<?xml version="1.0"?> · текст вместо готовой анимации')], 'Скрыть XML-файл', 'changes-files'),
  issue('meshes:le', 'meshes', 'warning', 'Модели для старого Skyrim в meshes\\actors',
    'Модели существ сделаны для Skyrim LE и могут вызывать сбои в Special Edition. Замените их совместимыми версиями или преобразуйте для Special Edition.',
    [item('Legacy Creatures', 'meshes\\actors\\wolf\\wolf.nif', 'Модель волка для Skyrim LE'), item('Legacy Creatures', 'meshes\\actors\\bear\\bear.nif', 'Модель медведя для Skyrim LE')]),
  issue('generators:pandora', 'generators', 'warning', 'Результат сборки Pandora старше двух модов анимаций',
    'После последней сборки анимаций изменились MCO Universal Support и Custom Dodge Animations. Запустите Pandora и соберите анимации заново.',
    [item('MCO Universal Support', 'meshes\\actors\\character\\animations', 'Изменён сегодня, 14:32 · последняя сборка Pandora: вчера, 21:08'),
      item('Custom Dodge Animations', 'meshes\\actors\\character\\animations', 'Изменён сегодня, 14:40 · последняя сборка Pandora: вчера, 21:08')]),
  issue('ini:archives', 'ini', 'warning', 'Загрузка свободных файлов отключена',
    'В Skyrim.ini параметр bInvalidateOlderFiles равен 0. Установим bInvalidateOlderFiles=1 в секции [Archive] активного профиля.',
    [{ label: 'Skyrim.ini · [Archive]', mod: null, path: `${root}\\profiles\\V5.4 NO-LORE\\Skyrim.ini`, note: 'bInvalidateOlderFiles=0 → 1' }], 'Включить загрузку файлов', 'safe'),
  // «Карта мира» stage C: the line the core adds after the map was opened for this list.
  issue('world-map', 'plugins', 'info', 'Карта мира: 2 020 ячеек с потерянными правками',
    'Моды перезаписывают правки друг друга в мире игры. Откройте «Карту мира», чтобы увидеть, где и что потеряно.',
    [{ label: 'Скайрим: 1 811 ячеек', mod: null, path: null, note: null }, { label: 'Солстейм: 64 ячейки', mod: null, path: null, note: null }]),
  issue('environment:space', 'environment', 'info', 'Мало свободного места на диске D:',
    'Осталось 18,6 ГБ. Для распаковки крупных архивов и резервных копий желательно освободить больше места.',
    [{ label: 'D: · свободно 18,6 ГБ из 1,81 ТБ', mod: null, path: null, note: '3 486 модов в активной сборке' }]),
  issue('game:crashlogger', 'game', 'info', 'Crash Logger не установлен',
    'Игра может запускаться без него, но при вылете будет сложнее найти причину. Для Skyrim 1.6.1170 нужна версия Crash Logger SSE AE VR.',
    [{ label: 'Crash Logger SSE AE VR', mod: null, path: null, note: 'SKSE\\Plugins\\CrashLogger.dll не найден' }]),
];
const heavy = new Set(['skse', 'distributions', 'animations', 'meshes', 'generators']);
const weight = { error: 0, warning: 1, info: 2 };
const copy = <T>(value: T): T => structuredClone(value);
let mode: PreflightMode = 'warn';
let fixed = new Set<string>();
let ignored = new Set<string>();
let scanned = false;
let scanning = false;
let progress = 0;
let timer: ReturnType<typeof setInterval> | undefined;
let checkedAt = new Date().toISOString();
const listeners = new Set<(report: PreflightReport) => void>();
let generatorIssues: (() => PreflightIssue[]) | null = null;
export function setMockGeneratorIssues(read: () => PreflightIssue[]) { generatorIssues = read; }
function report(): PreflightReport {
  const source = generatorIssues ? [...samples.filter(row => row.category !== 'generators'), ...generatorIssues()] : samples;
  const visible = source.filter(row => !fixed.has(row.id) && (scanned || !heavy.has(row.category)))
    .sort((a, b) => weight[a.severity] - weight[b.severity] || a.category.localeCompare(b.category));
  const issues = visible.filter(row => !ignored.has(row.id));
  return copy({ issues, ignored: visible.filter(row => ignored.has(row.id)), checkedAt, scanning,
    scanProgress: scanning ? progress : null, blocking: mode === 'block' && issues.some(row => row.severity === 'error'), durationMs: 42 });
}
const emit = () => { const value = report(); listeners.forEach(cb => cb(copy(value))); };
function scan() {
  if (scanning) return;
  scanning = true; progress = 0; checkedAt = new Date().toISOString(); emit();
  const started = Date.now();
  timer = setInterval(() => {
    progress = Math.min(1, (Date.now() - started) / 3000);
    if (progress === 1) { clearInterval(timer); timer = undefined; scanned = true; scanning = false; }
    emit();
  }, 180);
}
async function fix(ids: string[]): Promise<PreflightFixResult> {
  await new Promise(resolve => setTimeout(resolve, 420));
  ids.forEach(id => fixed.add(id));
  checkedAt = new Date().toISOString(); emit();
  return { message: ids.length ? `Исправлено: ${ids.length}. Резервная копия создана.` : 'Безопасных исправлений нет.',
    backup: ids.length ? `${root}\\DXMod Backups\\preflight-${Date.now()}` : null, report: report() };
}
export const preflightMock = {
  async preflight() { return (await this.preflightReport()).issues; },
  async preflightReport() { scan(); return report(); },
  async fixPreflight(id: string) {
    const row = report().issues.find(row => row.id === id);
    if (!row?.fixLabel || !row.fixRisk) throw new Error('Для этой проблемы нет автоматического исправления.');
    const result = await fix([id]);
    return { ...result, message: `${row.fixLabel}: готово. Резервная копия создана.` };
  },
  async fixAllSafePreflight() { return fix(report().issues.filter(row => row.fixRisk === 'safe' && row.fixLabel).map(row => row.id)); },
  async ignorePreflight(id: string, ignore: boolean) {
    const row = [...report().issues, ...report().ignored].find(row => row.id === id);
    if (!row?.ignorable) throw new Error('Это замечание должно показываться всегда.');
    if (ignore) ignored.add(id); else ignored.delete(id);
    emit(); return report();
  },
  async getPreflightMode() { return mode; },
  async setPreflightMode(value: PreflightMode) { mode = value; emit(); },
  onPreflight(cb: (report: PreflightReport) => void) { listeners.add(cb); cb(report()); return () => { listeners.delete(cb); }; },
};
export const preflightMockBlocked = () => report().blocking;
/** Browser QA only. These controls are never selected by the Tauri adapter. */
export const preflightMockControls = {
  ready() { clearInterval(timer); timer = undefined; fixed = new Set(); ignored = new Set(); mode = 'warn'; scanned = true; scanning = false; progress = 1; emit(); },
  clean() { clearInterval(timer); timer = undefined; samples.forEach(row => fixed.add(row.id)); scanned = true; scanning = false; emit(); },
  reset() { this.ready(); scanned = false; scan(); },
  snapshot: report,
};
