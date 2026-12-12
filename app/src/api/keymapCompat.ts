import type { KeyMap } from './contract';

export const keymapUnavailable = 'Старое ядро: команды карты клавиш ещё недоступны. Нужна новая версия ядра DXMod. Файлы не изменялись.';
export const unavailableKeyMap = (): KeyMap => ({ generation: -1, profile: '', game: { source: '', custom: false }, bindings: [], possible: [], conflicts: [], invisible: [], missingKeys: [], stats: { bindings: 0, mods: 0, conflicts: 0, overlaps: 0, invisibleMods: 0, numpad: 0 }, building: false });
