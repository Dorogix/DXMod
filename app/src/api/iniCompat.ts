import type { IniFileGroups } from './contract';

export const iniUnavailable = 'Старое ядро: команды INI ещё недоступны. Нужна новая версия ядра DXMod. Файлы не изменялись.';
export const unavailableIni = (): IniFileGroups => ({ generation: -1, profile: '', localSettings: true, groups: [] });
export const iniNumber = (n: number) => n.toLocaleString('ru-RU').replace(/[\u00a0\u202f]/g, '\u2009');

/** Match the core's ini::same_value: finite numbers, then trimmed case-insensitive text. */
export function sameIniValue(a: string, b: string): boolean {
  const number = (value: string) => {
    const text = value.trim().replace(/^"+|"+$/g, '').trim();
    return /^(?:[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?|0x[\da-f]+)$/i.test(text) ? Number(text) : NaN;
  };
  const x = number(a), y = number(b);
  return Number.isFinite(x) && Number.isFinite(y)
    ? Math.abs(x - y) <= Number.EPSILON * Math.max(Math.abs(x), Math.abs(y), 1) * 4
    : a.trim().toLowerCase() === b.trim().toLowerCase();
}
