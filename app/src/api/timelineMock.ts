import type { DxApi, SnapshotDiff, TimelineEvent, TimelineEventKind } from './contract';
import { calmPulseBadge, overloadedPulseBadge } from './pulseMock';

export type TimelineProfileState = {
  mods: Record<string, { version: string; enabled: boolean; order: number; locked?: boolean }>;
  plugins: Record<string, { enabled: boolean; order: number; locked?: boolean }>;
  ini: Record<string, string>;
};
type State = TimelineProfileState;
type TimelineApi = Pick<DxApi, 'listTimeline' | 'diffSnapshots' | 'planRestore' | 'restoreSnapshot' | 'pinSnapshot' | 'markSnapshot' | 'onTimeline'>;
const copy = <T,>(value: T): T => structuredClone(value);
const camera = 'Improved Camera SE';
const legacy = 'SYS - OStim Compatibility';
const ostim = 'OStim Standalone';

/** A small, stateful profile history. Every diff and plan uses the same immutable snapshots. */
export function createTimelineMock(bridge?: { read: () => State; write: (state: State) => void; blocked: () => string | null }) {
  const listeners = new Set<(event: TimelineEvent) => void>();
  const snapshots = new Map<string, State>();
  const events: TimelineEvent[] = [];
  let state: State = { mods: {
    [ostim]: { version: '7.3', enabled: true, order: 0 },
    [camera]: { version: '1.1.0', enabled: false, order: 1 },
    [legacy]: { version: '1.0', enabled: true, order: 2 },
    'OStim Community Resource': { version: '1.4', enabled: true, order: 3 },
    'SYS - Legacy Animation Patch': { version: '0.9', enabled: true, order: 4 },
  }, plugins: { 'OStim.esp': { enabled: true, order: 0 }, 'OStimLegacy.esp': { enabled: true, order: 1 } },
  ini: { 'Skyrim.ini': 'baseline', 'SkyrimPrefs.ini': 'baseline', 'settings.ini': 'baseline' } };
  let serial = 0;
  const record = (id: string, at: string, kind: TimelineEventKind, title: string, detail: string | null, game: TimelineEvent['game'] = null) => {
    const event: TimelineEvent = { id, at, kind, title, detail, snapshotId: game || kind === 'dedup' || kind === 'try-on' ? null : `snapshot-${id}`, game, pinned: false, label: null };
    if (event.snapshotId) snapshots.set(event.snapshotId, copy(state));
    events.unshift(event);
    return event;
  };
  const at = (day: number, time: string) => `2026-11-${day}T${time}:00+02:00`;
  record('baseline', at(13, '18:10'), 'manual', 'Снимок перед обновлениями', 'Сохранены списки модов, плагинов и INI.');
  const session = (id: string, day: number, time: string, minutes: number, outcome: 'ok' | 'crash') => record(id, at(day, time), 'game',
    outcome === 'ok' ? 'Игра работала нормально' : 'Вылет Skyrim', outcome === 'ok' ? 'Сеанс завершён без вылета.' : 'Crash Logger сохранил отчёт о вылете.',
    { exe: 'Skyrim TrueAE V5.4 EXTENDED', durationMs: minutes * 60_000, outcome,
      crashLog: outcome === 'crash' ? `D:\\TrueAE\\logs\\crash-2026-11-${day}-${time.replace(':', '-')}.log` : null });
  session('game-old-ok', 13, '19:02', 52, 'ok');
  state.mods[ostim].version = '7.3.1';
  record('ostim-update', at(13, '19:40'), 'update', 'Обновлён OStim Standalone', '7.3 → 7.3.1 · предыдущая версия сохранена.');
  state.mods['Open Animations Romance'] = { version: '1.8', enabled: true, order: 5 };
  record('ostim-install', at(13, '20:05'), 'install', 'Установлен Open Animations Romance', 'Анимации для OStim · из архива в Загрузках.');
  state.mods['SYS - OStim Scenes Patch'] = { version: '1.2', enabled: true, order: 6 };
  state.plugins['SYS - OStim Scenes.esp'] = { enabled: true, order: 2 };
  record('sys-install', at(13, '20:18'), 'install', 'Установлен SYS - OStim Scenes Patch', 'Добавлен патч совместимости и его плагин.');
  delete state.mods['SYS - Legacy Animation Patch'];
  delete state.plugins['OStimLegacy.esp'];
  record('legacy-remove', at(13, '20:30'), 'uninstall', 'Отключён устаревший набор патчей', 'Удалён SYS - Legacy Animation Patch; архив не найден.');
  state.ini['SkyrimPrefs.ini'] = 'external-change';
  record('external', at(13, '21:10'), 'external', 'Изменён SkyrimPrefs.ini', 'Изменение найдено при открытии сборки.');
  const pinned = record('working-pinned', at(13, '21:25'), 'manual', 'Снимок вручную', 'Перед следующими изменениями.');
  pinned.pinned = true; pinned.label = 'Рабочая сборка';
  session('game-pinned-ok', 13, '22:06', 41, 'ok');
  const overloadedGame = session('pulse-overloaded', 13, '23:27', 41, 'crash');
  overloadedGame.game!.pulse = copy(overloadedPulseBadge);
  state.mods['SYS - Camera Compatibility'] = { version: '2.0', enabled: true, order: 7 };
  record('camera-patch', at(14, '18:22'), 'install', 'Установлен SYS - Camera Compatibility', 'Патч камеры для текущего профиля.');
  [state.mods[legacy].order, state.mods['Open Animations Romance'].order] = [5, 2];
  state.plugins['SYS - OStim Scenes.esp'].order = 1;
  record('sort', at(14, '19:10'), 'sort', 'Применена умная сортировка', 'Перемещены 2 мода и 1 плагин.');
  state.ini['Skyrim.ini'] = 'archive-invalidation-fixed';
  record('preflight', at(14, '19:34'), 'preflight-fix', 'Исправлена загрузка свободных файлов', 'Предполётная проверка · обновлён Skyrim.ini.');
  delete state.mods['OStim Community Resource'];
  record('resource-remove', at(14, '20:02'), 'uninstall', 'Удалён OStim Community Resource', 'Архив 1.4 сохранён в Загрузках.');
  state.mods[ostim].version = '7.4';
  record('latest-update', at(14, '20:10'), 'update', 'Обновлён OStim Standalone', '7.3.1 → 7.4 · перед проверкой в игре.');
  record('before-camera', at(14, '21:32'), 'manual', 'Снимок перед включением камеры', 'Сборка проверена в игре.');
  session('game-before-camera-ok', 14, '21:40', 28, 'ok');
  state.mods[camera].enabled = true;
  record('camera-enable', at(14, '21:45'), 'enable', 'Включён Improved Camera SE', 'Изменение сохранено мгновенно.');
  record('game-short-unknown', at(14, '21:50'), 'game', 'Игра закрылась через 5 с (код 1) — не похоже на нормальную игру', 'Crash-лог не найден.',
    { exe: 'Skyrim TrueAE V5.4 EXTENDED', durationMs: 5_000, outcome: 'unknown', crashLog: null });
  record('game-interrupted-unknown', at(14, '22:02'), 'game', 'Сеанс прерван: DXMod был закрыт', 'Питание отключилось во время игры; результат сеанса неизвестен.',
    { exe: 'Skyrim TrueAE V5.4 EXTENDED', durationMs: null, outcome: 'unknown', crashLog: null });
  session('crash-first', 14, '22:12', 27, 'crash');
  session('crash-second', 14, '23:15', 19, 'crash');
  state.mods[camera].enabled = false;
  record('camera-disable', at(14, '23:26'), 'disable', 'Отключён Improved Camera SE', 'Мод остался в сборке, но больше не загружается.');
  session('game-recovered', 14, '23:28', 41, 'ok');
  const calmGame = session('pulse-calm', 16, '17:35', 8.5, 'ok');
  calmGame.game!.pulse = copy(calmPulseBadge);
  // Available restore sources, keyed by exact name and version. One old patch has no archive.
  const sources = new Map<string, 'replaced' | 'archive'>([
    [`${ostim}@7.3`, 'replaced'], [`${ostim}@7.3.1`, 'archive'],
    ['OStim Community Resource@1.4', 'archive'],
  ]);
  sources.set(`${ostim}@7.4`, 'replaced');
  let current = copy(state);
  // Keep the rest of the owner's large mock build unchanged in every historical snapshot.
  if (bridge) {
    const baseline = bridge.read();
    const tracked = new Set([...snapshots.values()].flatMap(snapshot => Object.keys(snapshot.mods)));
    const trackedPlugins = new Set([...snapshots.values()].flatMap(snapshot => Object.keys(snapshot.plugins)));
    tracked.forEach(name => { delete baseline.mods[name]; });
    trackedPlugins.forEach(name => { delete baseline.plugins[name]; });
    const normalize = (snapshot: State) => {
      Object.values(snapshot.mods).sort((a, b) => a.order - b.order).forEach((mod, order) => { mod.order = order; });
      Object.values(snapshot.plugins).sort((a, b) => a.order - b.order).forEach((plugin, order) => { plugin.order = order; });
      return snapshot;
    };
    normalize(baseline);
    const withBaseline = (snapshot: State): State => normalize({
      mods: { ...copy(baseline.mods), ...Object.fromEntries(Object.entries(snapshot.mods).map(([name, mod]) => [name, { ...mod, order: mod.order + Object.keys(baseline.mods).length }])) },
      plugins: { ...copy(baseline.plugins), ...Object.fromEntries(Object.entries(snapshot.plugins).map(([name, plugin]) => [name, { ...plugin, order: plugin.order + Object.keys(baseline.plugins).length }])) }, ini: snapshot.ini,
    });
    for (const [id, snapshot] of snapshots) snapshots.set(id, withBaseline(snapshot));
    current = withBaseline(state);
    // The crash-hunter fixture: a batch update after the last good session leaves 40
    // changed candidates. Keep genuine snapshots, so setup counts and restore plans agree.
    const updated = [...Object.keys(baseline.mods).filter(name => baseline.mods[name].enabled && !name.endsWith('_separator')).slice(0, 39), camera];
    updated.forEach(name => { const mod = current.mods[name]; if (mod) sources.set(`${name}@${mod.version}`, 'replaced'); });
    const batchAt = at(14, '21:44');
    const updateVersions = (snapshot: State) => updated.forEach(name => {
      if (snapshot.mods[name]) snapshot.mods[name].version = `${snapshot.mods[name].version || '1.0'}-demo.2`;
    });
    events.filter(event => event.snapshotId && Date.parse(event.at) >= Date.parse(batchAt)).forEach(event => updateVersions(snapshots.get(event.snapshotId!)!));
    updateVersions(current);
    const batchState = copy(snapshots.get('snapshot-before-camera')!);
    updateVersions(batchState);
    snapshots.set('snapshot-hunt-batch-update', batchState);
    events.push({ id: 'hunt-batch-update', at: batchAt, kind: 'update', title: 'Обновлены 40 модов перед проверкой', detail: 'Пакетное обновление: камера, текстуры и исправления. Предыдущие версии сохранены.', snapshotId: 'snapshot-hunt-batch-update', game: null, pinned: false, label: null });
    events.sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
    bridge.write(copy(current));
  }
  let writing = false;
  const resolve = (id: string) => {
    if (id === 'current') return current;
    const snapshot = snapshots.get(id) ?? snapshots.get(events.find(event => event.id === id)?.snapshotId ?? '');
    if (!snapshot) throw new Error('Снимок не найден. Обновите историю.');
    return snapshot;
  };
  const diff = (from: string, to: string): SnapshotDiff => {
    const a = resolve(from), b = resolve(to);
    const keys = <T,>(obj: Record<string, T>) => Object.keys(obj);
    const added = keys(b.mods).filter(name => !a.mods[name]);
    const removed = keys(a.mods).filter(name => !b.mods[name]);
    const shared = keys(a.mods).filter(name => b.mods[name]);
    const pShared = keys(a.plugins).filter(name => b.plugins[name]);
    const result: SnapshotDiff = { from, to, modsAdded: added, modsRemoved: removed,
      modsEnabled: shared.filter(name => !a.mods[name].enabled && b.mods[name].enabled),
      modsDisabled: shared.filter(name => a.mods[name].enabled && !b.mods[name].enabled),
      modsUpdated: shared.filter(name => a.mods[name].version !== b.mods[name].version).map(mod => ({ mod, from: a.mods[mod].version, to: b.mods[mod].version })),
      modsMoved: shared.filter(name => a.mods[name].order !== b.mods[name].order).length,
      pluginsAdded: keys(b.plugins).filter(name => !a.plugins[name]), pluginsRemoved: keys(a.plugins).filter(name => !b.plugins[name]),
      pluginsEnabled: pShared.filter(name => !a.plugins[name].enabled && b.plugins[name].enabled),
      pluginsDisabled: pShared.filter(name => a.plugins[name].enabled && !b.plugins[name].enabled),
      pluginsMoved: pShared.filter(name => a.plugins[name].order !== b.plugins[name].order).length,
      iniChanged: [...new Set([...keys(a.ini), ...keys(b.ini)])].filter(name => a.ini[name] !== b.ini[name]), identical: false };
    result.identical = ![result.modsAdded, result.modsRemoved, result.modsEnabled, result.modsDisabled, result.modsUpdated,
      result.pluginsAdded, result.pluginsRemoved, result.pluginsEnabled, result.pluginsDisabled, result.iniChanged].some(rows => rows.length) && !result.modsMoved && !result.pluginsMoved;
    return result;
  };
  const emit = (event: TimelineEvent) => { listeners.forEach(cb => cb(copy(event))); return copy(event); };
  const now = () => new Date(Date.now() + serial++).toISOString();
  const push = (kind: TimelineEventKind, title: string, detail: string | null) => {
    state = copy(current);
    return emit(record(`live-${crypto.randomUUID()}`, now(), kind, title, detail));
  };
  const api: TimelineApi = {
    async listTimeline({ limit, before }) {
      if (new URLSearchParams(location.search).has('timelineOldCore')) throw new Error('Command list_timeline not found');
      const index = before ? events.findIndex(event => event.id === before) : -1;
      if (before && index < 0) throw new Error('Курсор истории устарел. Обновите историю.');
      return copy(events.slice(index + 1, index + 1 + limit));
    },
    async diffSnapshots(from, to) { return copy(diff(from, to)); },
    async planRestore(snapshotId) {
      const target = resolve(snapshotId);
      const changes = diff('current', snapshotId);
      const bringBack = [...changes.modsAdded, ...changes.modsUpdated.map(row => row.mod)];
      const missing = bringBack.filter(mod => !sources.has(`${mod}@${target.mods[mod].version}`));
      return { snapshotId, diff: changes, modsToDisable: changes.modsRemoved.filter(mod => current.mods[mod].enabled),
        modsToBringBack: bringBack.map(mod => ({ mod, from: sources.get(`${mod}@${target.mods[mod].version}`) ?? 'missing' })),
        warnings: missing.length ? [`Не вернуть: ${missing.length} — их старых папок нет в dxmod\\replaced, а архивов нет в загрузках. В списке модов их не будет.`] : [],
        blocked: bridge?.blocked() ?? (new URLSearchParams(location.search).has('timelineBlocked') ? 'Mod Organizer 2 запущен. Закройте MO2 перед откатом сборки.' : null) };
    },
    async restoreSnapshot(snapshotId) {
      const plan = await api.planRestore(snapshotId);
      if (plan.blocked) throw new Error(plan.blocked);
      const previous = copy(current), target = copy(resolve(snapshotId));
      // Files installed later stay on disk; absent archives never fabricate restored files.
      for (const [name, mod] of Object.entries(previous.mods)) {
        sources.set(`${name}@${mod.version}`, 'replaced');
        if (!target.mods[name]) target.mods[name] = { ...mod, enabled: false };
      }
      for (const row of plan.modsToBringBack) if (row.from === 'missing') {
        if (previous.mods[row.mod]) target.mods[row.mod] = { ...previous.mods[row.mod], enabled: false };
        else delete target.mods[row.mod];
        if (row.mod === 'SYS - Legacy Animation Patch') delete target.plugins['OStimLegacy.esp'];
      }
      current = target;
      writing = true;
      try { if (bridge) { bridge.write(copy(current)); current = { ...bridge.read(), ini: current.ini }; } } finally { writing = false; }
      return push('restore', `Откат к «${events.find(row => row.snapshotId === snapshotId)?.label || events.find(row => row.snapshotId === snapshotId)?.title || snapshotId}»`, 'Сборка восстановлена.');
    },
    async pinSnapshot(eventId, pinned, label) {
      const event = events.find(row => row.id === eventId);
      if (!event?.snapshotId) throw new Error('У этого события нет снимка.');
      event.pinned = pinned; event.label = pinned ? label?.trim() || null : null;
      return emit(event);
    },
    async markSnapshot(label) { state = copy(current);
      const stored = record(`live-${crypto.randomUUID()}`, now(), 'manual', 'Снимок вручную', 'Списки модов, плагинов и INI сохранены.');
      stored.label = label.trim() || null; return emit(stored); },
    onTimeline(cb) { listeners.add(cb); return () => { listeners.delete(cb); }; },
  };
  const recordProfileChange = (kind?: TimelineEventKind, title?: string) => {
    if (writing || !bridge) return;
    const previous = current;
    const live = bridge.read();
    current = { ...live, ini: { ...previous.ini } };
    if (kind === 'preflight-fix') current.ini['Skyrim.ini'] = `preflight-${serial}`;
    if (Object.keys(live.mods).some(name => !!live.mods[name].locked !== !!previous.mods[name]?.locked)
      || Object.keys(live.plugins).some(name => !!live.plugins[name].locked !== !!previous.plugins[name]?.locked)) current.ini['settings.ini'] = `locks-${serial}`;
    snapshots.set('__before-change', previous);
    const changes = diff('__before-change', 'current');
    snapshots.delete('__before-change');
    if (changes.identical && !kind) return;
    for (const [name, mod] of Object.entries(previous.mods)) {
      if (!current.mods[name] || mod.version !== current.mods[name].version) sources.set(`${name}@${mod.version}`, 'replaced');
    }
    const inferred: TimelineEventKind = changes.modsAdded.length ? 'install' : changes.modsRemoved.length ? 'uninstall' : changes.modsUpdated.length ? 'update' : changes.modsEnabled.length ? 'enable' : changes.modsDisabled.length ? 'disable' : changes.modsMoved ? 'order' : 'plugins';
    const changedNames = [...changes.modsAdded, ...changes.modsRemoved, ...changes.modsEnabled, ...changes.modsDisabled, ...changes.modsUpdated.map(row => row.mod), ...changes.pluginsEnabled, ...changes.pluginsDisabled];
    const titles: Partial<Record<TimelineEventKind, string>> = { install: 'Установлены моды', uninstall: 'Изменён набор модов', update: 'Обновлены моды', enable: 'Включены моды', disable: 'Отключены моды', order: 'Изменён порядок модов', plugins: 'Изменены плагины' };
    push(kind ?? inferred, title ?? titles[inferred] ?? 'Сборка обновлена', changedNames.slice(0, 3).join(' · ') || 'Состояние профиля сохранено мгновенно.');
  };
  const seedRegen = record('regen-pandora-16', '2026-11-16T20:41:44+02:00', 'tool', 'Пересборка: Pandora', '39 с · 4 новых, 150 изменённых файлов.');
  seedRegen.regen = { tool: 'pandora', result: 'ok', reasons: 1 };
  let liveGame: TimelineEvent | null = null;
  const recordGame = (game: TimelineEvent['game']) => {
    if (!game) return;
    if (!liveGame || liveGame.game?.outcome !== 'running') {
      liveGame = record(`game-${crypto.randomUUID()}`, now(), 'game', 'Игровой сеанс', null, game);
    } else { liveGame.game = copy(game); liveGame.title = game.outcome === 'crash' ? 'Вылет Skyrim' : game.outcome === 'ok' ? 'Игра работала нормально' : 'Игровой сеанс'; }
    emit(liveGame);
  };
  const recordRebuild = (badge: NonNullable<TimelineEvent['regen']>, detail: string) => {
    state = copy(current);
    const event = record(`regen-${crypto.randomUUID()}`, now(), 'tool', `Пересборка: ${badge.tool === 'pandora' ? 'Pandora' : badge.tool}`, detail);
    event.regen = copy(badge); emit(event); return event.id;
  };
  return { ...api, recordProfileChange, recordGame, recordRebuild, recordIni: (title: string, detail: string, files: TimelineEvent['fileEdits']) => {
    const created = push('ini', title, detail);
    const event = events.find(e => e.id === created.id)!; event.fileEdits = copy(files); emit(event); return copy(event);
  }, recordDedup: (title: string, detail: string) => {
    return push('dedup', title, detail);
  } };
}
