import { AlertOctagon, AlertTriangle, Info, Lightbulb } from 'lucide-react';
import type { FomodOptionHint, HintSeverity } from '../../api/contract';

const SEVERITY_ICON = {
  critical: AlertOctagon,
  warning: AlertTriangle,
  tip: Lightbulb,
  info: Info,
};

const SEVERITY_LABEL: Record<HintSeverity, string> = {
  critical: 'Критично',
  warning: 'Внимание',
  tip: 'Совет',
  info: 'Информация',
};

export function FomodOptionBadges({ hints }: { hints?: FomodOptionHint[] }) {
  if (!hints?.length) return null;

  return (
    <div className="ih-root ih-fomod-badges" aria-label="Подсказки для варианта">
      {hints.map((hint, index) => {
        const Icon = SEVERITY_ICON[hint.severity];
        return (
          <span
            className={`ih-fomod-badge ih-fomod-badge--${hint.severity}`}
            key={`${index}-${hint.severity}-${hint.text}`}
          >
            <Icon size={13} aria-hidden="true" />
            <span className="ih-sr-only">{SEVERITY_LABEL[hint.severity]}: </span>
            {hint.text}
          </span>
        );
      })}
    </div>
  );
}

export function FomodOptionHintDetails({ hints }: { hints?: FomodOptionHint[] }) {
  if (!hints?.length) return null;

  return (
    <ul className="ih-root ih-fomod-details" aria-label="Объяснения для варианта">
      {hints.map((hint, index) => {
        const Icon = SEVERITY_ICON[hint.severity];
        return (
          <li
            className={`ih-fomod-detail ih-fomod-detail--${hint.severity}`}
            key={`${index}-${hint.severity}-${hint.detail}`}
          >
            <Icon size={16} aria-hidden="true" />
            <span>
              <span className="ih-sr-only">{SEVERITY_LABEL[hint.severity]}: </span>
              {hint.detail}
            </span>
          </li>
        );
      })}
    </ul>
  );
}
