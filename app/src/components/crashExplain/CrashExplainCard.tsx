import { useId } from 'react';
import {
  AlertCircle,
  ArrowRight,
  CheckCircle2,
  ExternalLink,
  Search,
  Sparkles,
  X,
} from 'lucide-react';
import type {
  CrashAction,
  CrashBaseResult,
  ExplainConfidence,
  KnownCrashMatch,
} from '../../api/contract';

type ConfidenceInfo = { label: string; className: string };

const CONFIDENCE: Record<ExplainConfidence, ConfidenceInfo> = {
  high: { label: 'уверенно', className: 'cx-confidence--high' },
  medium: { label: 'вероятно', className: 'cx-confidence--medium' },
  low: { label: 'возможно', className: 'cx-confidence--low' },
};

function ConfidenceChip({ level }: { level: ExplainConfidence }) {
  const info = CONFIDENCE[level];
  return (
    <span className={`cx-confidence ${info.className}`}>
      {info.label}
    </span>
  );
}

function ActionButtons({
  actions,
  onAction,
  disabled,
  compact = false,
}: {
  actions: CrashAction[];
  onAction(a: CrashAction): void;
  disabled: boolean;
  compact?: boolean;
}) {
  if (actions.length === 0) return null;

  return (
    <div className={`cx-actions${compact ? ' cx-actions--compact' : ''}`}>
      {actions.map((action, index) => (
        <button
          key={`${action.kind}-${action.target ?? ''}-${index}`}
          type="button"
          className="button small-button cx-action"
          disabled={disabled}
          onClick={() => onAction(action)}
        >
          {action.label}
        </button>
      ))}
    </div>
  );
}

function safeWebUrl(value: string): string | null {
  try {
    const url = new URL(value);
    return url.protocol === 'https:' ? url.href : null;
  } catch {
    return null;
  }
}

function EvidenceAndSources({ match, onAction }: { match: KnownCrashMatch; onAction(a: CrashAction): void }) {
  const sources = match.sources
    .map((source) => ({ title: source.title, url: safeWebUrl(source.url) }))
    .filter((source): source is { title: string; url: string } => source.url !== null);

  return (
    <div className="cx-references">
      {match.evidence.length > 0 && (
        <details className="cx-details">
          <summary>Что в логе на это указывает</summary>
          <ul className="cx-evidence">
            {match.evidence.map((line, index) => (
              <li key={`${index}-${line}`}>{line}</li>
            ))}
          </ul>
        </details>
      )}
      {sources.length > 0 && (
        <details className="cx-details">
          <summary>Откуда это известно</summary>
          <ul className="cx-sources">
            {sources.map((source, index) => (
              <li key={`${source.url}-${index}`}>
                {/* DXMod opens pages in the system browser (the app window does not follow links). */}
                <a
                  href={source.url}
                  onClick={(event) => {
                    event.preventDefault();
                    onAction({ kind: 'open-url', label: source.title, target: source.url });
                  }}
                >
                  <span>{source.title || source.url}</span>
                  <ExternalLink size={13} aria-hidden="true" />
                </a>
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}

export function CrashExplainCard(props: {
  result: CrashBaseResult | null;
  loading: boolean;
  error: string | null;
  onAction(a: CrashAction): void;
  onExplainOther?(crashId: string): void;
  onClose(): void;
  disabled?: boolean;
}) {
  const {
    result,
    loading,
    error,
    onAction,
    onExplainOther,
    onClose,
    disabled = false,
  } = props;
  const headingId = useId();

  if (!result && !loading && error === null) return null;

  return (
    <section className="cx-root cx-card" aria-labelledby={headingId}>
      <header className="cx-card__header">
        <span className="cx-card__symbol" aria-hidden="true">
          <Sparkles size={19} />
        </span>
        <h2 className="cx-card__heading" id={headingId}>Что случилось</h2>
        <button
          type="button"
          className="icon-button cx-card__close"
          aria-label="Скрыть"
          title="Скрыть"
          disabled={disabled}
          onClick={onClose}
        >
          <X size={19} aria-hidden="true" />
        </button>
      </header>

      {loading ? (
        <div className="cx-skeleton" role="status" aria-label="Ищем объяснение в базе вылетов">
          <span />
          <span />
          <span />
        </div>
      ) : error !== null ? (
        <div className="cx-error" role="alert">
          <AlertCircle size={18} aria-hidden="true" />
          <span>{error}</span>
        </div>
      ) : result ? (
        <div className="cx-card__content">
          {result.primary === null ? (
            <section className="cx-unknown" aria-label="Неизвестный вылет">
              <div className="cx-unknown__title">
                <AlertCircle size={19} aria-hidden="true" />
                <h3>База этот вылет не знает</h3>
              </div>
              <p>Посмотрите подозреваемых ниже или найдите виновника «Охотником».</p>
              <button
                type="button"
                className="button small-button cx-action cx-unknown__action"
                disabled={disabled}
                onClick={() => onAction({ kind: 'hunt', label: 'Найти виновника', target: null })}
              >
                <Search size={15} aria-hidden="true" />
                Найти виновника
              </button>
            </section>
          ) : (
            <article className="cx-primary">
              <div className="cx-primary__meta">
                {result.primary.tier === 'class' && (
                  <span className="cx-type-label">тип вылета</span>
                )}
                <ConfidenceChip level={result.primary.level} />
              </div>
              <h3 className="cx-primary__title">{result.primary.title}</h3>
              <p className="cx-primary__text">{result.primary.text}</p>
              <ActionButtons actions={result.primary.actions} onAction={onAction} disabled={disabled} />
              {result.primary.fixedBy !== null && (
                <div className="cx-fixed">
                  <CheckCircle2 size={17} aria-hidden="true" />
                  <span>Похоже, уже исправлено: {result.primary.fixedBy}</span>
                </div>
              )}
              <EvidenceAndSources match={result.primary} onAction={onAction} />
            </article>
          )}

          {result.alternatives.length > 0 && (
            <section className="cx-group" aria-labelledby={`${headingId}-alternatives`}>
              <h3 className="cx-group__heading" id={`${headingId}-alternatives`}>Также возможно</h3>
              <div className="cx-alternatives">
                {result.alternatives.map((match, index) => (
                  <article className="cx-alternative" key={`${match.id}-${index}`}>
                    <div className="cx-alternative__top">
                      <h4>{match.title}</h4>
                      <ConfidenceChip level={match.level} />
                    </div>
                    <ActionButtons
                      actions={match.actions}
                      onAction={onAction}
                      disabled={disabled}
                      compact
                    />
                  </article>
                ))}
              </div>
            </section>
          )}

          {result.secondary.length > 0 && (
            <section className="cx-group" aria-labelledby={`${headingId}-secondary`}>
              <h3 className="cx-group__heading" id={`${headingId}-secondary`}>Ещё замечено</h3>
              <div className="cx-secondary-list">
                {result.secondary.map((match, index) => (
                  <article className="cx-secondary" key={`${match.id}-${index}`}>
                    <h4>{match.title}</h4>
                    <p>{match.text}</p>
                  </article>
                ))}
              </div>
            </section>
          )}

          {result.sameEventAs !== null && (
            <div className="cx-related">
              <p>Это продолжение вылета, записанного чуть раньше.</p>
              <button
                type="button"
                className="button small-button cx-related__button"
                disabled={disabled || !onExplainOther}
                onClick={() => {
                  if (result.sameEventAs !== null) onExplainOther?.(result.sameEventAs);
                }}
              >
                Объяснить тот вылет
                <ArrowRight size={15} aria-hidden="true" />
              </button>
            </div>
          )}

          <footer className="cx-footer">
            Объяснение из базы DXMod (версия {result.datasetVersion}). Это подсказка, не приговор:
            проверьте «Охотником».
          </footer>
        </div>
      ) : null}
    </section>
  );
}
