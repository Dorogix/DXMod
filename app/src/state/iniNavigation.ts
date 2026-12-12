import type { PreflightItem } from '../api/contract';

export interface IniTarget { file?: string; section?: string; key?: string; query?: string; nonce: number }
export const iniNavigationEvent = 'dxmod-open-ini';
export const iniTimelineEvent = 'dxmod-ini-timeline';
export function openIniKey(target: Omit<IniTarget, 'nonce'>) {
  window.dispatchEvent(new CustomEvent<IniTarget>(iniNavigationEvent, { detail: { ...target, nonce: Date.now() } }));
}
export function openIniTimeline(eventId: string) {
  window.dispatchEvent(new CustomEvent(iniTimelineEvent, { detail: eventId }));
}
export function iniTargetForItem(item: PreflightItem): Omit<IniTarget, 'nonce'> {
  const text = `${item.label} ${item.note ?? ''}`;
  const section = text.match(/\[([^\]]+)\]/)?.[1];
  const key = text.match(/\b([bfius][A-Z][A-Za-z0-9_]*)\b/)?.[1]
    ?? text.match(/\b([A-Za-z_][A-Za-z0-9_]*)\s*=/)?.[1]
    ?? (text.includes('MaxStdio') ? 'MaxStdio' : undefined);
  return { file: item.path ?? undefined, section, key, query: key || item.label };
}
