import type { PulseBadge as Badge } from '../api/contract';
import '../Pulse.css';

export const pulseLevels = { calm: 'Спокойно', busy: 'Есть нагрузка', overloaded: 'Papyrus перегружен', unknown: 'Нет данных' } as const;
export const pulseNumber = (n: number) => n.toLocaleString('ru-RU', { maximumFractionDigits: 1 });
export function PulseBadge({ badge }: { badge: Badge }) {
  return <span className={`pp-badge pp-${badge.level}`} data-testid="pulse-badge" title={badge.topHolder || pulseLevels[badge.level]}>
    <span><i />{pulseLevels[badge.level]} · {pulseNumber(badge.dumps)} дампов</span>
    {badge.topHolder && <span className="pp-badge-holder">{badge.topHolder}</span>}
  </span>;
}
