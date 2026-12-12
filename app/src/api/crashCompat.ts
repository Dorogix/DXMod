import type { HuntState } from './contract';

/** «Разбор вылета» on an old core: the «Объяснить» button says so instead of failing silently. */
export const crashExplainUnavailable = 'Старое ядро: «Разбор вылета» ещё недоступен. Нужна новая версия ядра DXMod.';

export const idleHunt = (): HuntState => ({ active: false, signature: null, profile: null, save: null,
  candidates: [], cleared: [], step: 0, stepsLeftEstimate: 0, current: null, history: [], culprit: null, message: '' });
