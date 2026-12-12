import type { DxApi, PapyrusLogging, PapyrusLoggingPlan, PulseBadge, PulseMinute, PulseScript, PulseSessionDetail, PulseSignal, PulseSnapshot, PulseState, SaveInfo } from './contract';
import { emptyPulse, pulseSessionSummary } from './pulseCompat';

const copy = <T,>(value: T): T => structuredClone(value);
const collector = 'GMPL - The Collector';
const event = 'OCollectorMCM.OnConfigManagerReady';
const script = (values: Partial<PulseScript>): PulseScript => ({ script: '', event: null, mod: null, plugin: null, dumps: 0, dumpShare: 0, suspended: null, errors: 0, everySec: null, sample: null, isNew: false, ...values });
const holder = script({ script: 'OCollectorMCM', event: 'OnConfigManagerReady', mod: collector, dumps: 5893, dumpShare: .89, suspended: 193 });
export const overloadedPulseBadge: PulseBadge = { sessionId: 'pulse-overloaded', level: 'overloaded', dumps: 6644, topHolder: `${event} (${collector})` };
export const calmPulseBadge: PulseBadge = { sessionId: 'pulse-calm', level: 'calm', dumps: 0, topHolder: null };

/** Replays the owner's log aggregates. No real files or INIs are written. */
export function createPulseMock(bridge: { path: () => string; key: () => string; blocked: () => boolean; saves: () => Promise<SaveInfo[]> }) {
  const loggingStates = new Map<string, PapyrusLogging>();
  const baseLogging = (): PapyrusLogging => ({ logging: true, trace: true, debugInfo: true,
    decidedBy: 'мод «Legacy of the Dragonborn» (LegacyoftheDragonborn.ini)', logDir: 'C:\\Users\\Player\\Documents\\My Games\\Skyrim Special Edition\\Logs\\Script',
    note: 'Журнал Papyrus включает мод «Legacy of the Dragonborn» своим файлом LegacyoftheDragonborn.ini. Настройка в Skyrim.ini профиля на него не влияет: этот файл читается позже.',
    chain: [
      { file: `${bridge.path()}\\profiles\\V5.4 NO-LORE\\Skyrim.ini`, kind: 'profile', mod: null, values: { bEnableLogging: '0', bEnableTrace: '0' } },
      { file: `${bridge.path()}\\mods\\Legacy of the Dragonborn\\LegacyoftheDragonborn.ini`, kind: 'plugin-ini', mod: 'Legacy of the Dragonborn', values: { bEnableLogging: '1', bEnableTrace: '1' } },
      { file: `${bridge.path()}\\mods\\Mod Settings Preset\\SKSE\\Plugins\\PapyrusTweaks.ini`, kind: 'papyrus-tweaks', mod: 'Mod Settings Preset', values: { bEnableDebugInformation: 'true' } },
    ] });
  const logging = () => loggingStates.get(bridge.key()) ?? baseLogging();
  const supported = (cmd: string) => {
    const q = new URLSearchParams(location.search);
    if (q.has('pulseLegacy') || q.get('pulseMissing') === cmd) throw new Error(`Command ${cmd} not found`);
    if (q.get('pulseError') === cmd) throw new Error('Не удалось прочитать журнал: доступ к файлу закрыт.');
  };
  const fixtures = async () => {
    const saves = await bridge.saves();
    const file = (n: number) => saves.find(row => row.number === n)?.file ?? `${bridge.path()}\\saves\\Save${n}.ess`;
    const signal = (id: PulseSignal['id'], level: PulseSignal['level'], title: string, detail: string, at: string, scripts: string[] = [], save: string | null = null): PulseSignal => ({ id, level, title, detail, scripts, save, at });
    const bad = signal('save-bad', 'danger', 'Save35 перенесёт перегрузку в следующую игру', 'В сейве «Save35» 198 зависших стеков (OCollectorMCM.OnConfigManagerReady ×193). Если загрузить его, Papyrus будет перегружен с первой минуты — по журналу это может быть не видно.', '2026-11-14T00:06:34+02:00', [event], file(35));
    const snapshot = (n: number, count: number, at: string): PulseSnapshot => ({ file: file(n), at, threads: n === 35 ? 209 : count + 18, suspended: count + 5,
      top: { script: 'OCollectorMCM', event: 'OnConfigManagerReady', count, mod: collector }, health: count >= 50 ? 'bad' : 'warning' });
    const errors = [script({ script: 'XPMSELib', event: 'SetAnimGroupEX', mod: 'SYS - XPMSE Optimised FNIS Fix (TrueAE)', plugin: 'Nemesis_AA.esp', errors: 4080, dumps: 66, dumpShare: .01, everySec: 1, sample: 'Error: SetAnimGroupEX not found on object Nemesis_AA', isNew: true }),
      script({ script: 'onpcmain', event: 'OnUpdate', mod: 'GMPL - OStim NPCs - NPC Sex Lives Improved', plugin: 'OStim.esp', errors: 72, everySec: 27, sample: 'Error: Cannot call Is3DLoaded() on a None object, aborting function call' })];
    const minutes: PulseMinute[] = Array.from({ length: 41 }, (_, i) => ({ at: new Date(Date.parse('2026-11-13T23:27:00+02:00') + i * 60000).toISOString(),
      lines: i < 4 ? 2100 : 5070, errors: i < 4 ? 0 : 112, dumps: i < 4 ? 0 : 145 + (i * 19 % 70), marks: i === 3 ? ['load'] : [12, 24, 34, 39].includes(i) ? ['save'] : i === 40 ? ['crash'] : [] }));
    let delta = 6644 - minutes.reduce((sum, row) => sum + row.dumps, 0);
    for (const row of minutes.slice(4)) { const change = Math.max(145 - row.dumps, Math.min(214 - row.dumps, delta)); row.dumps += change; delta -= change; }
    const overloaded: PulseSessionDetail = { id: 'pulse-overloaded', timelineEventId: 'pulse-overloaded', profile: 'V5.4 NO-LORE', launchedBy: 'dxmod',
      startedAt: '2026-11-13T23:27:00+02:00', endedAt: '2026-11-14T00:07:22+02:00', outcome: 'crash', crashId: 'save-1', level: 'overloaded', loads: 1, saves: 4,
      lines: 196000, errorCount: errors.reduce((sum, row) => sum + row.errors, 0), dumps: 6644, maxDumpsPerMin: 214, maxSuspended: 198, topHolder: holder, newErrorKinds: 1, logArchived: true, minutes,
      holders: [holder, script({ script: 'ocollectorarsenal', event: 'ScanArmor', mod: collector, dumps: 685, dumpShare: .10, suspended: 3 }), errors[0]], errors,
      snapshots: [snapshot(20, 132, '2026-11-13T23:31:00+02:00'), snapshot(34, 188, '2026-11-14T00:01:00+02:00'), snapshot(35, 193, '2026-11-14T00:06:34+02:00')],
      signals: [signal('saved-overloaded', 'warning', 'Save35 записан при перегрузке', 'Сейв «Save35» записан, пока Papyrus был перегружен. Он может унести перегрузку в следующую игру — проверьте его в «Докторе сейвов».', '2026-11-14T00:06:34+02:00', [event], file(35)),
        signal('queue-growth', 'danger', 'Очередь The Collector растёт', 'Очередь OCollectorMCM.OnConfigManagerReady растёт от сейва к сейву: ×28 → ×56 → ×193 за 4 ч 01 мин (34 сейва подряд), а поток этого мода, который её держит, ещё работает. Сама она не рассосётся. «Доктор сейвов» может остановить этот поток — так чистят сейвы в ReSaver.', '2026-11-14T00:06:34+02:00', [event], file(35)),
        signal('stack-dumps', 'danger', 'Перегрузка держится уже 37 мин', '145–214 дампов в минуту; 6 644 за игру, в прошлой игре — 4 175. В этой сборке в таком состоянии игра уже падала при сохранении: 2 раза (31.10 и 14.11). Предсказать вылет нельзя. Если сохраняетесь, то в новый слот, не поверх старого.', '2026-11-13T23:36:00+02:00', [event]),
        signal('dominant-event', 'warning', '89 % дампов — The Collector', `Чаще всего в очереди — ${event} (89 % дампов), мод «${collector}».`, '2026-11-13T23:31:00+02:00', [event])], loadNoise: [{ entries: 1840, seconds: 11 }] };
    const calm: PulseSessionDetail = { ...copy(overloaded), id: 'pulse-calm', timelineEventId: 'pulse-calm', startedAt: '2026-11-16T17:35:02+02:00', endedAt: '2026-11-16T17:43:31+02:00',
      outcome: 'ok', crashId: null, level: 'calm', saves: 0, lines: 3104, errorCount: 4, dumps: 0, maxDumpsPerMin: 0, maxSuspended: 0, topHolder: null, newErrorKinds: 0, holders: [],
      errors: [script({ script: 'onpcmain', event: 'OnUpdate', mod: 'GMPL - OStim NPCs - NPC Sex Lives Improved', plugin: 'OStim.esp', errors: 4, everySec: 27, sample: 'Error: Cannot call Is3DLoaded() on a None object, aborting function call' })],
      snapshots: [{ file: file(41), at: '2026-11-16T17:42:35+02:00', threads: 8, suspended: 0, top: null, health: 'ok' }],
      minutes: Array.from({ length: 9 }, (_, i) => ({ at: new Date(Date.parse('2026-11-16T17:35:00+02:00') + i * 60000).toISOString(), lines: i === 7 ? 2089 : i === 8 ? 19 : i === 1 ? 182 : 0, errors: i === 8 ? 4 : 0, dumps: 0, marks: i === 7 ? ['load'] : [] })),
      signals: [signal('load-noise', 'info', 'Обычный шум загрузки', 'Загрузка сейва: 1 840 строк за 11 с. Это обычный шум загрузки (свойства, которых уже нет в скриптах, проверки модов) — на вылеты он не указывает. После загрузки: 19 строк за 80 с спокойной игры.', '2026-11-16T17:42:35+02:00'),
        signal('repeat-offender', 'info', 'Повторяющаяся ошибка onpcmain', 'onpcmain каждые ~27 с пишет одну и ту же ошибку. Обычно это шум, а не причина вылета.', '2026-11-16T17:43:08+02:00', ['onpcmain.OnUpdate'])] };
    const sessions = [calm, overloaded, ...Array.from({ length: 13 }, (_, i): PulseSessionDetail => {
      const dumps = i === 0 ? 4175 : i === 1 ? 1055 : 0, count = i === 0 ? 56 : 28;
      const pastHolder = { ...holder, dumps: Math.round(dumps * .89), suspended: count };
      const startedAt = new Date(Date.parse(overloaded.startedAt) - (i + 1) * 7200000).toISOString();
      return { ...copy(i < 2 ? overloaded : calm), id: `pulse-older-${i}`, timelineEventId: null, startedAt,
        endedAt: new Date(Date.parse(startedAt) + 2400000).toISOString(), dumps, lines: i === 0 ? 92000 : i === 1 ? 24000 : 2298,
        level: i < 2 ? 'overloaded' : 'calm', outcome: i < 2 ? 'crash' : 'ok', crashId: null, topHolder: i < 2 ? pastHolder : null,
        maxDumpsPerMin: i === 0 ? 174 : i === 1 ? 65 : 0, maxSuspended: i < 2 ? count + 5 : 0, saves: i < 2 ? 1 : 0,
        snapshots: i < 2 ? [snapshot(i === 0 ? 6 : 2, count, i === 0 ? '2026-11-13T21:25:00+02:00' : '2026-11-13T20:04:58+02:00')] : [],
        holders: i < 2 ? [pastHolder] : [], errorCount: 0, errors: [], signals: [], minutes: [], newErrorKinds: 0 };
    })];
    return { calm, overloaded, sessions, bad };
  };
  const service = {
    async getPulse(): Promise<PulseState> {
      supported('get_pulse');
      const data = await fixtures(), scenario = new URLSearchParams(location.search).get('pulse') ?? 'calm';
      if (scenario === 'idle' || scenario === 'off') return { ...emptyPulse(), level: 'overloaded', levelSource: 'save', logging: scenario === 'off' ? 'off' : 'on', signals: [data.bad], message: 'Перед запуском проверьте последний сейв персонажа.' };
      const selected = scenario === 'overloaded' ? data.overloaded : data.calm;
      const phase = ['waiting-log', 'main-menu', 'loading', 'saving', 'ended'].includes(scenario) ? scenario as PulseState['phase'] : 'playing';
      return { ...emptyPulse(), sessionId: selected.id, phase, level: phase === 'waiting-log' ? 'unknown' : selected.level,
        levelSource: phase === 'waiting-log' ? null : scenario === 'overloaded' ? 'both' : 'log', startedAt: selected.startedAt, logOpenedAt: phase === 'waiting-log' ? null : selected.minutes[1]?.at ?? null,
        launchedBy: 'dxmod', logging: logging().logging ? 'on' : 'off', live: phase !== 'ended',
        rates: phase === 'waiting-log' ? { linesPerMin: 0, errorsPerMin: 0, dumpsPerMin: 0 } : scenario === 'overloaded' ? { linesPerMin: 5070, errorsPerMin: 112, dumpsPerMin: 180 } : { linesPerMin: 14.25, errorsPerMin: 3, dumpsPerMin: 0 },
        minutes: phase === 'waiting-log' ? [] : selected.minutes, holders: selected.holders, errors: selected.errors, snapshots: selected.snapshots, signals: selected.signals,
        message: phase === 'waiting-log' ? 'Движок скриптов обычно запускается примерно через 90 с. Пока журнал относится к прошлой игре.' : scenario === 'overloaded' ? 'Очередь растёт. Если сохраняетесь, то в новый слот.' : 'Дампов нет. Шум загрузки отделён от спокойной игры.' };
    },
    async listPulseSessions(opts: { limit: number; before: string | null }) { supported('list_pulse_sessions'); return copy((await fixtures()).sessions.filter(row => !opts.before || Date.parse(row.startedAt) < Date.parse(opts.before)).slice(0, opts.limit).map(pulseSessionSummary)); },
    async getPulseSession(id: string) { supported('get_pulse_session'); const row = (await fixtures()).sessions.find(row => row.id === id); if (!row) throw new Error('Сеанс больше не найден. Обновите список.'); return copy(row); },
    async openPulseLog(id: string) { supported('open_pulse_log'); const row = await service.getPulseSession(id); if (!row.logArchived) throw new Error('Журнал этой игры не сохранён.'); },
    async getPapyrusLogging() { supported('get_papyrus_logging'); return copy(logging()); },
    async planPapyrusLogging(want: boolean, trace: boolean | null): Promise<PapyrusLoggingPlan> {
      supported('plan_papyrus_logging');
      const blocked = bridge.blocked() || new URLSearchParams(location.search).has('pulseBlocked') ? 'Закройте Skyrim и MO2 перед изменением журнала.' : null;
      if (logging().logging === want && (trace === null || logging().trace === trace)) return { want: { logging: want, trace }, action: 'nothing', file: null, backup: null, warnings: [], blocked };
      return { want: { logging: want, trace }, action: 'override-mod',
        file: `${bridge.path()}\\mods\\DXMod — настройки Papyrus\\LegacyoftheDragonborn.ini`, backup: 'Снимок Машины времени перед изменением modlist.txt',
        warnings: ['Будет создан свой мод «DXMod — настройки Papyrus» с копией INI. Остальные ключи Legacy of the Dragonborn сохранятся.', 'Изменение вступит в силу при следующем запуске игры. Отмена — отключить свой мод DXMod.'],
        blocked };
    },
    async setPapyrusLogging(want: boolean, trace: boolean | null) {
      supported('set_papyrus_logging'); const plan = await service.planPapyrusLogging(want, trace); if (plan.blocked) throw new Error(plan.blocked);
      if (plan.action === 'nothing') return copy(logging());
      const next = copy(logging()); next.logging = want; if (trace !== null) next.trace = trace;
      next.decidedBy = 'мод «DXMod — настройки Papyrus» (LegacyoftheDragonborn.ini)'; next.note = 'Настройки применятся при следующем запуске игры. Изменение сохранено в Машине времени.';
      next.chain = next.chain.filter(row => row.mod !== 'DXMod — настройки Papyrus');
      next.chain.push({ file: plan.file!, kind: 'plugin-ini', mod: 'DXMod — настройки Papyrus', values: { bEnableLogging: want ? '1' : '0', bEnableTrace: next.trace ? '1' : '0' } });
      loggingStates.set(bridge.key(), next); return copy(next);
    },
    onPulse(cb: (p: PulseState) => void) {
      let active = true;
      // Snapshot errors are handled by the screen's explicit read, as in the save mock.
      const emit = () => { void service.getPulse().then(state => { if (active) cb(state); }).catch(() => {}); };
      emit(); const timer = setInterval(emit, 500);
      return () => { active = false; clearInterval(timer); };
    },
  } satisfies Pick<DxApi, 'getPulse' | 'listPulseSessions' | 'getPulseSession' | 'openPulseLog' | 'getPapyrusLogging' | 'planPapyrusLogging' | 'setPapyrusLogging' | 'onPulse'>;
  return service;
}
