import type { PreflightCategory, PreflightIssue, PreflightReport } from './contract';

/** Older running cores return only the four v0 fields. Never infer a safe file mutation. */
export function legacyReport(rows: PreflightIssue[]): PreflightReport {
  const category = (row: PreflightIssue): PreflightCategory => {
    const text = `${row.id} ${row.title}`.toLowerCase();
    if (/skse|dll|address/.test(text)) return 'skse';
    if (/plugin|master|плагин|мастер/.test(text)) return 'plugins';
    if (/ini|invalidate/.test(text)) return 'ini';
    if (/game|игр|crash|сохран/.test(text)) return 'game';
    return 'environment';
  };
  return { issues: rows.map(row => ({ ...row, category: row.category ?? category(row), items: row.items ?? [],
    itemCount: row.itemCount ?? 0, ignorable: row.ignorable ?? false, fixRisk: row.fixRisk ?? (row.fixLabel ? 'changes-files' : null) })),
    ignored: [], checkedAt: new Date().toISOString(), scanning: false, scanProgress: null, blocking: false, durationMs: 0 };
}
export const isMissingCommand = (error: unknown) => /(?:command|команда).*?(?:not found|unknown|not exist|не найден)|unknown command|not implemented/i.test(error instanceof Error ? error.message : String(error));
let legacy = false;
export const usesLegacyPreflight = () => legacy;
export const markLegacyPreflight = () => { legacy = true; };
