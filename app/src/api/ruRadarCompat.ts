import type { RuRadarReport } from './contract';

/** «Русификатор» on an old core: the screen says so instead of failing silently. */
export const ruRadarUnavailable = 'Старое ядро: «Русификатор» ещё недоступен. Нужна новая версия ядра DXMod.';

/** Stage C on an older core: the install buttons say so. */
export const ruInstallUnavailable = 'Старое ядро: установка переводов ещё недоступна. Нужна новая версия ядра DXMod.';

/** Stage B on a stage A core: the search buttons say so. */
export const ruSearchUnavailable = 'Старое ядро: поиск переводов на Nexus ещё недоступен. Нужна новая версия ядра DXMod.';

/** Stage D on an older core: «Русские названия» says so. */
export const ruNamesUnavailable = 'Старое ядро: «Русские названия» ещё недоступны. Нужна новая версия ядра DXMod.';

/** An empty report with the old-core notice (the screen shows it instead of rows). */
export const unavailableRuRadar = (): RuRadarReport => ({
  profile: '', language: '', notice: ruRadarUnavailable, scannedAt: null, scanning: false, progress: null,
  counts: { ru: 0, partial: 0, none: 0, nothing: 0, minor: 0 }, mods: [], regressions: [],
  menusDollarKeys: 0, menusEnglish: 0, slots: { full: 0, maxFull: 254 }, copyMod: null,
  search: null, nexusConnected: false, translations: [], names: null,
});

/** An older core sends no stage B / C / D fields: fill them, so the screen never reads undefined. */
export const withSearchFields = (r: RuRadarReport): RuRadarReport => ({
  ...r,
  search: r.search ?? null,
  nexusConnected: r.nexusConnected ?? false,
  translations: r.translations ?? [],
  names: r.names ?? null,
  regressions: r.regressions.map(g => ({ ...g, fixed: g.fixed ?? 0, included: g.included ?? true })),
  mods: r.mods.map(m => ({ ...m, search: m.search ?? null })),
});
