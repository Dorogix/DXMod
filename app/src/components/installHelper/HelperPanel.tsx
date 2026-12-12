import { useEffect, useId, useState } from 'react';
import {
  AlertOctagon,
  AlertTriangle,
  ChevronDown,
  Info,
  Lightbulb,
  Loader2,
} from 'lucide-react';
import type {
  HintAction,
  HintSeverity,
  HintStep,
  InstallHint,
  InstallHints,
  RegenToolKind,
} from '../../api/contract';

const STEPS: { key: HintStep; label: string }[] = [
  { key: 'needs', label: 'Чего не хватает' },
  { key: 'choose', label: 'Что выбрать' },
  { key: 'place', label: 'Куда встанет' },
  { key: 'overrides', label: 'Что перекроет' },
  { key: 'rebuild', label: 'Что пересобрать' },
  { key: 'after', label: 'После установки' },
];

const SEVERITY_RANK: Record<HintSeverity, number> = {
  critical: 3,
  warning: 2,
  tip: 1,
  info: 0,
};

const SEVERITY_LABEL: Record<HintSeverity, string> = {
  critical: 'Критично',
  warning: 'Внимание',
  tip: 'Совет',
  info: 'Информация',
};

const SEVERITY_ICON = {
  critical: AlertOctagon,
  warning: AlertTriangle,
  tip: Lightbulb,
  info: Info,
};

const REGEN_LABEL: Record<RegenToolKind, string> = {
  pandora: 'Pandora',
  bodyslide: 'BodySlide',
  lod: 'LOD',
  synthesis: 'Synthesis',
};

function actionLabel(action: HintAction): string {
  switch (action.kind) {
    case 'set-name':
      return 'Принять имя';
    case 'set-section':
      return 'Принять раздел';
    case 'set-version':
      return 'Принять версию';
    case 'replace':
      return `Заменить «${action.existing}»`;
    case 'try-on':
      return 'Примерить';
    case 'open-readme':
      return 'Открыть README';
    case 'open-url':
      return 'Открыть страницу';
    case 'regen':
      return REGEN_LABEL[action.tool];
  }
}

function worstSeverity(hints: InstallHint[]): HintSeverity {
  return hints.reduce<HintSeverity>(
    (worst, hint) =>
      SEVERITY_RANK[hint.severity] > SEVERITY_RANK[worst]
        ? hint.severity
        : worst,
    'info',
  );
}

export function HelperPanel(props: {
  hints: InstallHints | null;
  loading: boolean;
  mode: 'beginner' | 'experienced';
  onModeChange(m: 'beginner' | 'experienced'): void;
  onAction(a: HintAction): void;
  disabled?: boolean;
}) {
  const { hints, loading, mode, onModeChange, onAction, disabled = false } = props;
  const idPrefix = useId();
  const scope = hints ? `${hints.archive}\u0000${hints.session ?? ''}` : '';
  const [stepState, setStepState] = useState<{
    scope: string;
    expanded: Partial<Record<HintStep, boolean>>;
  }>({ scope: '', expanded: {} });
  const [showExperiencedDetails, setShowExperiencedDetails] = useState(false);

  useEffect(() => {
    setShowExperiencedDetails(false);
  }, [mode, scope]);

  if (!hints && !loading) return null;

  const languageLabel = hints?.language
    ? { ru: 'RU', en: 'EN', 'ru-partial': 'RU частично' }[hints.language]
    : null;

  const expandedOverrides: Partial<Record<HintStep, boolean>> =
    stepState.scope === scope ? stepState.expanded : {};
  const importantHints = hints?.hints.filter((hint) => hint.alwaysShown) ?? [];

  const slots = hints?.slots;
  const showSlots = Boolean(
    slots &&
      (slots.newFull.length > 0 ||
        slots.newLight.length > 0 ||
        slots.fullBefore !== slots.fullAfter),
  );
  const slotRatio = slots
    ? Math.max(0, Math.min(100, (slots.fullAfter / Math.max(1, slots.maxFull)) * 100))
    : 0;
  const slotStatus = !slots
    ? 'normal'
    : slots.fullAfter > slots.maxFull
      ? 'critical'
      : slots.fullAfter === slots.maxFull
        ? 'warning'
        : 'normal';

  const fullView = hints ? (
    <div className="ih-full-view">
      {showSlots && slots && (
        <section className="ih-slots" aria-label="Слоты плагинов">
          <div className="ih-slots__label">
            Полные плагины: <strong>{slots.fullBefore} → {slots.fullAfter}</strong> из{' '}
            <strong>{slots.maxFull}</strong>
          </div>
          <div
            className={`ih-slots__track ih-slots__track--${slotStatus}`}
            role="progressbar"
            aria-label="Занятые слоты полных плагинов"
            aria-valuemin={0}
            aria-valuemax={Math.max(1, slots.maxFull)}
            aria-valuenow={Math.min(Math.max(0, slots.fullAfter), Math.max(1, slots.maxFull))}
            aria-valuetext={`${slots.fullAfter} из ${slots.maxFull}`}
          >
            <span className="ih-slots__fill" style={{ width: `${slotRatio}%` }} />
          </div>
          {slots.eslCandidates.length > 0 && (
            <details className="ih-slots__candidates">
              <summary>
                Можно сделать лёгкими без перенумерации: {slots.eslCandidates.length}
              </summary>
              <ul>
                {slots.eslCandidates.map((candidate) => (
                  <li key={`${candidate.plugin}|${candidate.how}`}>
                    <span className="ih-break-anywhere">{candidate.plugin}</span>
                    {candidate.how === 'flag-1.71' && (
                      <span className="ih-muted"> (нужен формат 1.71)</span>
                    )}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </section>
      )}

      <div className="ih-steps">
        {STEPS.map(({ key, label }) => {
          const stepHints = hints.hints.filter((hint) => hint.step === key);
          const empty = stepHints.length === 0;
          const defaultExpanded = stepHints.some(
            (hint) => hint.severity === 'critical' || hint.severity === 'warning',
          );
          const expanded = !empty && (expandedOverrides[key] ?? defaultExpanded);
          const severity = worstSeverity(stepHints);
          const contentId = `${idPrefix}-${key}`;

          return (
            <section className="ih-step" key={key}>
              <button
                type="button"
                className={`ih-step__header${empty ? ' ih-step__header--empty' : ''}`}
                aria-expanded={expanded}
                aria-controls={!empty ? contentId : undefined}
                disabled={empty}
                onClick={() => {
                  setStepState((previous) => ({
                    scope,
                    expanded: {
                      ...(previous.scope === scope ? previous.expanded : {}),
                      [key]: !expanded,
                    },
                  }));
                }}
              >
                <span
                  className={`ih-step__dot ${empty ? 'ih-step__dot--empty' : `ih-severity--${severity}`}`}
                  aria-hidden="true"
                />
                <span className="ih-step__name">{label}</span>
                <span className="ih-step__count" aria-label={`Подсказок: ${stepHints.length}`}>
                  {stepHints.length}
                </span>
                {empty ? (
                  <span className="ih-step__empty-text">Всё в порядке</span>
                ) : (
                  <ChevronDown
                    className={`ih-step__chevron${expanded ? ' ih-step__chevron--open' : ''}`}
                    size={17}
                    aria-hidden="true"
                  />
                )}
              </button>
              {expanded && (
                <div className="ih-step__body" id={contentId}>
                  {stepHints.map((hint) => {
                    const Icon = SEVERITY_ICON[hint.severity];
                    const action = hint.action;
                    return (
                      <article
                        className={`ih-hint ih-hint--${hint.severity}`}
                        key={hint.id}
                      >
                        <div className="ih-hint__heading">
                          <Icon size={17} className="ih-hint__icon" aria-hidden="true" />
                          <strong>{hint.title}</strong>
                          <span className="ih-sr-only">{SEVERITY_LABEL[hint.severity]}</span>
                        </div>
                        <p className="ih-hint__text">{hint.text}</p>
                        {action && (
                          <button
                            type="button"
                            className="button small-button ih-hint__action"
                            disabled={disabled}
                            onClick={() => onAction(action)}
                          >
                            {actionLabel(action)}
                          </button>
                        )}
                        {hint.evidence.length > 0 && (
                          <details className="ih-evidence">
                            <summary>Почему так</summary>
                            <ul>
                              {hint.evidence.map((item, index) => (
                                <li key={`${index}-${item}`}>{item}</li>
                              ))}
                            </ul>
                          </details>
                        )}
                      </article>
                    );
                  })}
                </div>
              )}
            </section>
          );
        })}
      </div>
    </div>
  ) : null;

  return (
    <section className="ih-root ih-panel" aria-label="Помощник установки">
      <header className="ih-panel__header">
        <div className="ih-panel__heading-group">
          <h2 className="ih-panel__title">Помощник установки</h2>
          {languageLabel && <span className="ih-language">{languageLabel}</span>}
        </div>
        <button
          type="button"
          role="switch"
          aria-checked={mode === 'experienced'}
          className="ih-mode-switch"
          onClick={() => onModeChange(mode === 'experienced' ? 'beginner' : 'experienced')}
        >
          <span>Я опытный</span>
          <span className="ih-mode-switch__track" aria-hidden="true">
            <span className="ih-mode-switch__thumb" />
          </span>
        </button>
      </header>

      {hints?.pending && (
        <div className="ih-pending" role="status">
          <Loader2 className="ih-spin" size={15} aria-hidden="true" />
          Читаем README и плагин…
        </div>
      )}

      {!hints ? (
        <div className="ih-skeleton" aria-label="Загружаем подсказки" role="status">
          <span />
          <span />
          <span />
        </div>
      ) : mode === 'beginner' ? (
        fullView
      ) : (
        <div className="ih-experienced">
          <p className="ih-experienced__summary" title={hints.summary}>
            {hints.summary}
          </p>
          {importantHints.length > 0 && (
            <div className="ih-priority" role="region" aria-label="Важные подсказки">
              {importantHints.map((hint) => (
                <div className="ih-priority__item" key={hint.id}>
                  <AlertOctagon size={17} aria-hidden="true" />
                  <strong>{hint.title}</strong>
                  {hint.action && (
                    <button
                      type="button"
                      className="button small-button ih-priority__action"
                      disabled={disabled}
                      onClick={() => onAction(hint.action!)}
                    >
                      {actionLabel(hint.action)}
                    </button>
                  )}
                </div>
              ))}
            </div>
          )}
          <button
            type="button"
            className="button small-button ih-experienced__toggle"
            aria-expanded={showExperiencedDetails}
            aria-controls={`${idPrefix}-experienced-details`}
            onClick={() => setShowExperiencedDetails((value) => !value)}
          >
            {showExperiencedDetails ? 'Свернуть' : 'Подробнее'}
            <ChevronDown
              size={15}
              className={showExperiencedDetails ? 'ih-step__chevron--open' : ''}
              aria-hidden="true"
            />
          </button>
          {showExperiencedDetails && (
            <div id={`${idPrefix}-experienced-details`}>{fullView}</div>
          )}
        </div>
      )}
    </section>
  );
}
