import type { ModRow, TryOnRole, TryOnState } from './contract';

export const tryOnUnavailable = 'Старое ядро: команды примерочной ещё недоступны. Нужна новая версия ядра DXMod. Файлы не изменялись.';
export const idleTryOn = (): TryOnState => ({ active: false, id: null, phase: 'idle', title: null, profile: null, realProfile: null, items: [], save: null, runs: [], playedMs: 0, newSaves: [], files: [], filesTotal: 0, generators: [], crash: null, guardNotes: [], baseChanged: false, message: '', startedAt: null, recovery: null });
export const unavailableTryOn = (): TryOnState => ({ ...idleTryOn(), message: tryOnUnavailable });
export const tryOnRole: Record<TryOnRole, string> = { tried: 'примерка', requirement: 'на время примерки', instead: 'выключен на время примерки' };
export function tryOnReason(mod: ModRow, outputs: string[] = []): string | null {
  if (mod.isSeparator) return 'Это раздел';
  if (outputs.includes(mod.name) || /output|bodyslide_remodeled/i.test(mod.name)) return 'Это вывод генератора — его пересобирают';
  if (/^(DLC|Creation Club|Unmanaged): /.test(mod.name)) return 'Файлы игры — отдельного мода для примерки нет';
  if (/^CREATION KIT$/i.test(mod.name)) return 'Это инструмент — его не примеряют';
  if (/СЮДА КИДАЙ/i.test(mod.name)) return 'Пустая папка — примерять нечего';
  return mod.enabled ? 'Мод уже включён' : null;
}
export const tryOnDuration = (ms: number) => { const seconds = Math.max(0, Math.floor(ms / 1000)); return seconds < 60 ? `${seconds} с` : `${Math.floor(seconds / 60)} мин ${seconds % 60} с`; };
