import type { RegenBadge, RegenBasis, RegenReport, RegenSettings, RegenStatus, RegenTool } from './contract';

export const regenDefaults: RegenSettings = { autoPandora: false, toast: true, offerBeforeLaunch: true };
export const regenNames: Record<RegenTool, string> = { pandora: 'Pandora', bodyslide: 'BodySlide', synthesis: 'Synthesis', texgen: 'TexGen', dyndolod: 'DynDOLOD', xlodgen: 'xLODGen' };
export const regenBasis: Record<RegenBasis, string> = { record: 'по записи DXMod', log: 'по журналу инструмента', times: 'по времени файлов', none: 'нет данных для проверки' };
export const oldRegenCore = 'Автоперегенерация недоступна: старое ядро. Обновите ядро DXMod.';
export const emptyRegen = (): RegenReport => ({ profile: '', items: [], scanning: false, running: null, queued: null, recovery: null, notice: null, checkedAt: new Date().toISOString(), durationMs: 0 });
export function regenBadge(s: RegenStatus): RegenBadge {
  const labels = { fresh: 'Свежий', stale: `Устарел: ${s.reasonCount} ${s.reasonCount % 10 === 1 && s.reasonCount % 100 !== 11 ? 'причина' : s.reasonCount % 10 >= 2 && s.reasonCount % 10 <= 4 && (s.reasonCount % 100 < 12 || s.reasonCount % 100 > 14) ? 'причины' : 'причин'}`, 'likely-stale': 'Вероятно устарел', 'maybe-stale': 'Может быть устаревшим', unknown: 'Не проверить', 'no-output': 'Нет вывода', 'output-off': 'Вывод выключен' };
  return { tool: s.tool, verdict: s.verdict, reasonCount: s.reasonCount, label: labels[s.verdict], canRebuild: s.rebuild.mode !== 'none' && !s.rebuild.blocked };
}
