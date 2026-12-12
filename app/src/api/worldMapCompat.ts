import type { WorldList } from './contract';

/** «Карта мира конфликтов» on an older core: the screen says so instead of failing silently. */
export const worldMapUnavailable = 'Старое ядро: «Карта мира конфликтов» ещё недоступна. Нужна новая версия ядра DXMod.';

/** An empty list with the old-core notice. */
export const unavailableWorldList = (): WorldList => ({
  worlds: [], scannedAt: null, ms: 0, plugins: 0, pluginsWithWorld: 0, unreadable: [], notes: [worldMapUnavailable],
});
