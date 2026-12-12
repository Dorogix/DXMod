import type { LootAdvice } from './contract';

/** «Умные патчи» on an older core: the screen says so instead of failing silently. */
export const lootAdviceUnavailable = 'Старое ядро: «Умные патчи» ещё недоступны. Нужна новая версия ядра DXMod.';
/** Stage B on an older core. */
export const pairPatchesUnavailable = 'Старое ядро: поиск патчей на Nexus ещё недоступен. Нужна новая версия ядра DXMod.';

/** An empty result with the old-core notice. */
export const unavailableLootAdvice = (): LootAdvice => ({
  masterlist: { present: false, source: '', updated: null, revision: null },
  items: [], counts: { patches: 0, errors: 0, notes: 0, hidden: 0 },
  checkedAt: null, running: false, ms: 0, notes: [lootAdviceUnavailable],
});
