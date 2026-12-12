import type { CrashGroup, CrashReport, CrashSuspect, DxApi, HuntOptions, HuntState, SaveSummary, TryOnState } from './contract';
import { idleHunt } from './crashCompat';
import { overloadedPulseBadge } from './pulseMock';

const copy = <T,>(value: T): T => structuredClone(value);
const at = (day: number, time: string) => `2026-11-${day}T${time}:00+02:00`;
const camera = 'Improved Camera SE';
const suspects: CrashSuspect[] = [
  { kind: 'dll', name: 'ImprovedCameraSE.dll', mod: camera, weight: .8, evidence: 'В вероятном стеке вызовов. Совпадает с недавним изменением камеры; это зацепка, а не доказательство.' },
  { kind: 'mesh', name: 'meshes\\actors\\canine\\character assets\\wolf.nif', mod: 'Bellyaches Animal and Creature Pack', weight: .46, evidence: 'Меш животного в объектах фоновой задачи загрузки. Регистр rcx равен 0.' },
  { kind: 'plugin', name: 'Skyrim Immersive Creatures Special Edition.esp', mod: 'Skyrim Immersive Creatures', weight: .28, evidence: 'Плагин указан у формы актёра в стеке. Само присутствие формы не доказывает причину.' },
];
const papyrus: CrashSuspect[] = [{ kind: 'script', name: 'Papyrus / SaveGame', mod: null, weight: .65, evidence: 'Сбой во время сериализации сохранения, очередь Papyrus перегружена. Нужна проверка повторяемости.' }];
const groups: CrashGroup[] = [
  { signature: 'skse64_1_6_1170.dll+005D626', count: 2, first: at(14, '00:07'), last: at(14, '00:34'), crashIds: ['save-2', 'save-1'], probableCause: 'Перегрузка Papyrus при сохранении', suspects: papyrus,
    startedAfter: [{ eventId: 'ostim-update', at: at(13, '19:40'), title: 'Обновлён OStim Standalone', mods: ['OStim Standalone'], score: .55, reason: 'Обновление скриптов предшествует сбоям сохранения. Временная связь требует проверки.' }], lastGoodEventId: 'working-pinned', historyNote: null },
  { signature: 'SkyrimSE.exe+02B789A', count: 2, first: at(14, '22:12'), last: at(14, '23:15'), crashIds: ['actor-2', 'actor-1'], probableCause: 'Падение при фоновой подгрузке актёра (животное), rcx = 0', suspects,
    startedAfter: [{ eventId: 'camera-enable', at: at(14, '21:45'), title: 'Включён «Improved Camera SE»', mods: [camera], score: .9, reason: 'До изменения камеры игра работала нормально. Через 27 минут появился первый вылет; DLL камеры есть в обоих логах.' }], lastGoodEventId: 'before-camera', historyNote: null },
  { signature: 'SkyrimSE.exe+0C3E7A0', count: 1, first: at(13, '16:08'), last: at(13, '16:08'), crashIds: ['old-1'], probableCause: 'Ошибка при загрузке анимации', suspects: [{ kind: 'dll', name: 'OpenAnimationReplacer.dll', mod: 'Open Animation Replacer', weight: .35, evidence: 'Встречается в стеке загрузки анимации. Для вывода о причине данных недостаточно.' }], startedAfter: [], lastGoodEventId: null, historyNote: 'История DXMod начинается 13.11 в 18:10 — для этого более раннего вылета изменений не видно. Лог сохранён и доступен для разбора.' },
];
groups.sort((a, b) => Date.parse(b.last) - Date.parse(a.last));
const reports: CrashReport[] = groups.flatMap(group => group.crashIds.map((id, i) => ({ id, file: `D:\\TrueAE\\logs\\crash-${id}.log`, time: i === 0 ? group.last : group.first,
  gameVersion: '1.6.1170', signature: group.signature, exception: 'EXCEPTION_ACCESS_VIOLATION', probableCause: group.probableCause, suspects: group.suspects,
  timelineEventId: id === 'actor-1' ? 'crash-first' : id === 'actor-2' ? 'crash-second' : null }))).sort((a, b) => Date.parse(b.time) - Date.parse(a.time));
const saves: SaveSummary[] = [
  { file: 'D:\\TrueAE\\profiles\\V5.4 NO-LORE\\saves\\Save143.ess', name: 'Save143', time: at(14, '21:38'), sizeBytes: 18_200_000, character: 'Лунарис', level: 38, location: 'Вайтран · Рынок' },
  { file: 'D:\\TrueAE\\profiles\\V5.4 NO-LORE\\saves\\Save142.ess', name: 'Save142', time: at(14, '20:51'), sizeBytes: 18_100_000, character: 'Лунарис', level: 38, location: 'Ривервуд' },
  { file: 'D:\\TrueAE\\profiles\\V5.4 NO-LORE\\saves\\Save141.ess', name: 'Save141', time: at(13, '21:02'), sizeBytes: 17_800_000, character: 'Лунарис', level: 37, location: 'Фолкрит · Таверна' },
];

export function createCrashMock(bridge: { key: () => string; candidates: (opts: HuntOptions) => Promise<string[]>; blocked: () => boolean; tryOn?: () => Promise<TryOnState> }) {
  const listeners = new Set<(state: HuntState) => void>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const storageKey = () => `dx-mock-hunt-v22:${bridge.key()}`;
  const read = (): HuntState => { try { return JSON.parse(localStorage.getItem(storageKey()) || 'null') ?? idleHunt(); } catch { return idleHunt(); } };
  const emit = (state: HuntState) => { localStorage.setItem(storageKey(), JSON.stringify(state)); listeners.forEach(cb => cb(copy(state))); return copy(state); };
  const supported = () => { if (new URLSearchParams(location.search).has('crashLegacy')) throw new Error('Command get_crash_groups not found'); };
  const prepare = (state: HuntState) => {
    state.current = { step: state.step, disabled: state.candidates.slice(0, Math.ceil(state.candidates.length / 2)), at: new Date().toISOString(), detected: null, outcome: null };
    state.stepsLeftEstimate = Math.ceil(Math.log2(Math.max(1, state.candidates.length)));
    state.message = 'Загрузите тестовое сохранение и повторите действия, после которых игра вылетала. Не сохраняйтесь во время проверки.';
    return state;
  };
  return {
    async listCrashReports() { supported(); const s = await bridge.tryOn?.(); return copy([...(s?.crash ? [{ id: s.crash.crashId, file: `D:\\TrueAE\\logs\\${s.crash.crashId}`, time: s.crash.time, gameVersion: '1.6.1170', signature: s.crash.signature, exception: 'EXCEPTION_ACCESS_VIOLATION', probableCause: s.crash.probableCause, suspects: s.crash.suspects, timelineEventId: null, tryOn: { id: s.id!, title: s.title! } }] : []), ...reports.map(row => row.id === 'save-1' ? { ...row, timelineEventId: 'pulse-overloaded', pulse: overloadedPulseBadge } : row)]); },
    async getCrashGroups() { supported(); const s = await bridge.tryOn?.(); return copy([...(s?.crash ? [{ signature: s.crash.signature, count: 1, first: s.crash.time, last: s.crash.time, crashIds: [s.crash.crashId], probableCause: s.crash.probableCause, suspects: s.crash.suspects, startedAfter: [], lastGoodEventId: null, historyNote: 'Вылет во время примерки. Сравните с вылетами без этого мода.' }] : []), ...groups]); },
    async listSaves() { supported(); return copy(saves); },
    async getHunt() { return read(); },
    onHunt(cb) { listeners.add(cb); cb(read()); return () => { listeners.delete(cb); }; },
    async startHunt(opts) {
      supported();
      if (read().active || bridge.blocked() || (await bridge.tryOn?.())?.active) throw new Error('Завершите текущий сеанс или примерку перед началом охоты.');
      const candidates = [...new Set(await bridge.candidates(opts))];
      const cameraIndex = candidates.indexOf(camera);
      if (cameraIndex >= 0) { candidates.splice(cameraIndex, 1); candidates.splice(Math.min(15, candidates.length), 0, camera); }
      if (!candidates.length) throw new Error('В выбранном наборе нет кандидатов.');
      return emit(prepare({ ...idleHunt(), active: true, signature: opts.signature, profile: 'DXMod — Охотник', save: opts.save, candidates, step: 1 }));
    },
    async huntLaunch() {
      const state = read();
      if (!state.active || !state.current || state.culprit || bridge.blocked() || timer) throw new Error('Тестовый запуск сейчас недоступен.');
      const key = storageKey();
      state.current.detected = null;
      state.message = 'Игра запущена в тестовом профиле. Повторите сбой и закройте игру. Не сохраняйтесь.';
      emit(state);
      timer = setTimeout(() => {
        timer = undefined;
        if (key !== storageKey()) return;
        const latest = read();
        if (!latest.active || latest.step !== state.step || !latest.current) return;
        const target = latest.candidates.includes(camera) ? camera : latest.candidates[latest.candidates.length - 1];
        latest.current.detected = latest.current.disabled.includes(target) ? 'no-crash' : 'crash';
        latest.message = latest.current.detected === 'crash' ? 'Игра завершилась: найден новый лог вылета с той же сигнатурой. Подтвердите результат проверки.' : 'Игра завершилась без нового crash-лога. Вы успели проверить момент, в котором возникал вылет?';
        emit(latest);
      }, 3000);
    },
    async huntAnswer(outcome) {
      const state = read();
      if (!state.active || !state.current || !state.current.detected || timer || bridge.blocked()) throw new Error('Сначала завершите тестовый запуск.');
      state.current.outcome = outcome; state.history.push(copy(state.current));
      if (outcome !== 'unsure') {
        const disabled = new Set(state.current.disabled);
        const remain = state.candidates.filter(name => outcome === 'crash' ? !disabled.has(name) : disabled.has(name));
        state.cleared.push(...state.candidates.filter(name => !remain.includes(name)));
        state.candidates = remain;
      }
      if (state.candidates.length <= 1) {
        state.culprit = state.candidates; state.current = null; state.stepsLeftEstimate = 0;
        state.message = 'Круг сужен до одного мода. Проверьте совместимость и обновления перед изменением основной сборки.';
      } else { state.step++; prepare(state); }
      return emit(state);
    },
    async stopHunt(keepProfile) {
      if (timer) clearTimeout(timer); timer = undefined;
      return emit({ ...idleHunt(), message: keepProfile ? 'Тестовый профиль сохранён.' : 'Охота завершена. Тестовый профиль убран в dxmod\\replaced.' });
    },
  } satisfies Pick<DxApi, 'listCrashReports' | 'getCrashGroups' | 'listSaves' | 'getHunt' | 'onHunt' | 'startHunt' | 'huntLaunch' | 'huntAnswer' | 'stopHunt'>;
}
