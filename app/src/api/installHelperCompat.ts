import type { FetchPlan, InstallHelperSettings, InstallHints } from './contract';

/** «Помощник установки» on an old core: no hints (the installer works as before), settings kept locally. */
export const installHelperUnavailable = 'Старое ядро: подсказки «Помощника установки» ещё недоступны. Установка работает как раньше.';
export const defaultInstallHelperSettings = (): InstallHelperSettings => ({ mode: 'beginner', nexusLookups: true });
export const unavailableInstallHints = (archive: string, session: string | null): InstallHints => ({
  archive, session, pending: false, hints: [],
  suggestions: { name: null, section: null, version: null, existingMod: null, mode: null },
  slots: { fullBefore: 0, fullAfter: 0, maxFull: 0, lightAfter: 0, maxLight: 0, newFull: [], newLight: [], eslCandidates: [] },
  language: null, readme: [], summary: '',
});
export const fetchUnavailable = 'Старое ядро: «Докачать недостающее» ещё недоступно. Поставьте недостающее вручную.';
export const unavailableFetchPlan = (archive: string, session: string | null): FetchPlan =>
  ({ archive, session, items: [], account: 'none', totalBytes: 0, blocked: fetchUnavailable });
/** True for the empty answer of an old core: the UI hides the helper panel and the «Я опытный» switch. */
export const helperUnavailable = (h: InstallHints | null | undefined) => !h || h.slots.maxFull === 0;

const settingsKey = 'dx-install-helper';
export function loadLocalHelperSettings(): InstallHelperSettings {
  try {
    const raw = localStorage.getItem(settingsKey);
    const v = raw ? JSON.parse(raw) as Partial<InstallHelperSettings> : {};
    return { ...defaultInstallHelperSettings(), ...(v.mode === 'experienced' || v.mode === 'beginner' ? { mode: v.mode } : {}), ...(typeof v.nexusLookups === 'boolean' ? { nexusLookups: v.nexusLookups } : {}) };
  } catch { return defaultInstallHelperSettings(); }
}
export function saveLocalHelperSettings(s: InstallHelperSettings): InstallHelperSettings {
  try { localStorage.setItem(settingsKey, JSON.stringify(s)); } catch { /* private window: keep it for this session only */ }
  return s;
}
