import { useCallback, useEffect, useRef, useState } from 'react';
import {
  AlertCircle,
  CheckCircle2,
  ChevronDown,
  ExternalLink,
  Info,
  Loader2,
  RefreshCw,
  Search,
} from 'lucide-react';
import { api } from '../../api';
import type { PairPatchCandidate, PairPatchSearch } from '../../api/contract';
import { plural } from '../../format';
import '../../PairPatches.css';

type PairPatchFinderProps = {
  nexusModId: number;
  modName: string;
  compact?: boolean;
  /** «Карта мира»: patches that also require this Nexus mod (the pair's winner) come first, marked. */
  preferPartner?: number | null;
};

function formatDate(value: string | null): string | null {
  if (!value) return null;
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? null
    : date.toLocaleDateString('ru-RU');
}

function formatNumber(value: number): string {
  return value.toLocaleString('ru-RU');
}

/** «из 1 зависимого мода», «из 21 зависимого мода», «из 5 зависимых модов» (genitive after «из N»). */
function requirersOf(total: number): string {
  const n = Math.abs(total);
  return n % 10 === 1 && n % 100 !== 11 ? 'зависимого мода' : 'зависимых модов';
}

function InstalledMods({ mods }: { mods: PairPatchSearch['installed'] }) {
  const [expanded, setExpanded] = useState(false);

  if (mods.length === 0) return null;

  const visible = expanded ? mods : mods.slice(0, 3);
  const remaining = mods.length - 3;

  return (
    <div className="ppn-installed">
      <span className="ppn-installed__label">У вас уже стоят:</span>{' '}
      {visible.map((mod, index) => (
        <span className="ppn-installed__item" key={`${mod.nexusModId}-${mod.name}`}>
          {index > 0 ? ', ' : ''}
          <span className="ppn-break">{mod.name}</span>
          {!mod.enabled && <span className="ppn-disabled"> (выключен)</span>}
        </span>
      ))}
      {!expanded && remaining > 0 && (
        <>
          {' '}
          <button
            className="ppn-inline-button"
            type="button"
            onClick={() => setExpanded(true)}
            aria-expanded={false}
          >
            и ещё {formatNumber(remaining)}
          </button>
        </>
      )}
      {expanded && remaining > 0 && (
        <>
          {' '}
          <button
            className="ppn-inline-button"
            type="button"
            onClick={() => setExpanded(false)}
            aria-expanded={true}
          >
            Свернуть
          </button>
        </>
      )}
    </div>
  );
}

function CandidateCard({
  candidate,
  modName,
  preferred = false,
}: {
  candidate: PairPatchCandidate;
  modName: string;
  preferred?: boolean;
}) {
  const [openError, setOpenError] = useState<string | null>(null);
  const [opening, setOpening] = useState(false);
  const [whyExpanded, setWhyExpanded] = useState(false);
  const requestRef = useRef(0);

  useEffect(() => () => {
    requestRef.current += 1;
  }, []);

  const openPage = async () => {
    const request = ++requestRef.current;
    setOpening(true);
    setOpenError(null);

    try {
      await api.openNexusPage(candidate.nexusModId, true);
    } catch (error) {
      if (request === requestRef.current) {
        setOpenError(error instanceof Error ? error.message : 'Не удалось открыть страницу Nexus.');
      }
    } finally {
      if (request === requestRef.current) setOpening(false);
    }
  };

  const meta = [
    candidate.author,
    candidate.version,
    candidate.updatedAt ? `обновлён ${formatDate(candidate.updatedAt) ?? ''}` : null,
  ].filter(Boolean);

  return (
    <article className="ppn-card">
      <div className="ppn-card__heading">
        <h4 className="ppn-card__title">{candidate.title}</h4>
        {candidate.adult && <span className="ppn-adult">18+</span>}
        {preferred && <span className="ppn-preferred">для этой пары</span>}
      </div>

      {meta.length > 0 && <div className="ppn-meta">{meta.join(' · ')}</div>}

      <div className="ppn-partners">
        <strong>{candidate.looksLikePatch ? 'Патч для' : 'Требует'}</strong>
        {' «'}
        <span className="ppn-break">{modName}</span>
        {'»'}
        {candidate.partners.map((partner) => (
          <span key={`${partner.nexusModId}-${partner.name}`}>
            {' + «'}
            <span className="ppn-break">{partner.name}</span>
            {'»'}
            {!partner.enabled && <span className="ppn-disabled"> (выключен)</span>}
          </span>
        ))}
      </div>

      {candidate.missing.length > 0 && (
        <div className="ppn-warning">
          <AlertCircle size={15} aria-hidden="true" />
          <span>
            {candidate.missing.length === 1
              ? <>Нужен ещё: {candidate.missing[0].name} — его нет в сборке</>
              : <>Нужны ещё: {candidate.missing.map((item) => item.name).join(', ')} — их нет в сборке</>}
          </span>
        </div>
      )}

      {candidate.requirementsUnread > 0 && (
        <div className="ppn-subtle">
          И ещё {formatNumber(candidate.requirementsUnread)}{' '}
          {plural(candidate.requirementsUnread, 'требование', 'требования', 'требований')} не прочитано
        </div>
      )}

      {candidate.why.length > 0 && (
        <details
          className="ppn-why"
          open={whyExpanded}
          onToggle={(event) => setWhyExpanded(event.currentTarget.open)}
        >
          <summary>
            <ChevronDown size={14} aria-hidden="true" />
            Почему
          </summary>
          <ul>
            {candidate.why.map((reason, index) => <li key={`${index}-${reason}`}>{reason}</li>)}
          </ul>
        </details>
      )}

      {openError && (
        <div className="ppn-error" role="alert">
          {openError}
        </div>
      )}

      <div className="ppn-card__actions">
        <button
          className="button small-button"
          type="button"
          onClick={openPage}
          disabled={opening}
        >
          {opening
            ? <Loader2 size={14} className="ppn-spin" aria-hidden="true" />
            : <ExternalLink size={14} aria-hidden="true" />}
          Открыть на Nexus
        </button>
      </div>
    </article>
  );
}

/** A folded group of candidates (nothing when empty). */
function CandidateGroup({
  title,
  candidates,
  modName,
  defaultOpen,
  isPreferred,
}: {
  title: string;
  candidates: PairPatchCandidate[];
  modName: string;
  defaultOpen: boolean;
  isPreferred: (c: PairPatchCandidate) => boolean;
}) {
  const [open, setOpen] = useState(defaultOpen);
  if (candidates.length === 0) return null;
  return (
    <details className="ppn-other" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary>
        <ChevronDown size={15} aria-hidden="true" />
        {title}: {formatNumber(candidates.length)}
      </summary>
      {open && (
        <div className="ppn-candidate-list">
          {candidates.map((candidate) => (
            <CandidateCard key={candidate.nexusModId} candidate={candidate} modName={modName} preferred={isPreferred(candidate)} />
          ))}
        </div>
      )}
    </details>
  );
}

export function PairPatchFinder({
  nexusModId,
  modName,
  compact = false,
  preferPartner = null,
}: PairPatchFinderProps) {
  const [result, setResult] = useState<PairPatchSearch | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const requestId = useRef(0);
  const alive = useRef(false);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      requestId.current += 1;
    };
  }, []);

  useEffect(() => {
    requestId.current += 1;
    setResult(null);
    setError(null);
    setLoading(false);
  }, [nexusModId]);

  const search = useCallback(async (refresh: boolean) => {
    const currentRequest = ++requestId.current;
    setLoading(true);
    setError(null);

    try {
      const response = await api.findPairPatches(nexusModId, refresh);
      if (!alive.current || currentRequest !== requestId.current) return;
      setResult(response);
    } catch (cause) {
      if (!alive.current || currentRequest !== requestId.current) return;
      setError(cause instanceof Error ? cause.message : 'Не удалось проверить Nexus.');
      setResult(null);
    } finally {
      if (alive.current && currentRequest === requestId.current) {
        setLoading(false);
      }
    }
  }, [nexusModId]);

  // Live on Northern Roads (23.11.2026): 10 ready patches, 50 patch collections for mods the build lacks, 20 add-ons —
  // only the ready ones are in view.
  const isPreferred = (c: PairPatchCandidate) => preferPartner != null && c.partners.some((p) => p.nexusModId === preferPartner);
  // The core's order, with the preferred partner's patches moved first (a stable sort).
  const candidates = [...(result?.candidates ?? [])].sort((a, b) => Number(isPreferred(b)) - Number(isPreferred(a)));
  const ready = candidates.filter((candidate) => candidate.looksLikePatch && candidate.missing.length === 0);
  const needMore = candidates.filter((candidate) => candidate.looksLikePatch && candidate.missing.length > 0);
  const addons = candidates.filter((candidate) => !candidate.looksLikePatch);

  const renderRefreshButton = (label: string) => (
    <button
      className="button small-button"
      type="button"
      onClick={() => void search(true)}
      disabled={loading}
    >
      {loading
        ? <Loader2 size={14} className="ppn-spin" aria-hidden="true" />
        : <RefreshCw size={14} aria-hidden="true" />}
      {label}
    </button>
  );

  return (
    <section
      className={`ppn-root${compact ? ' ppn-root--compact' : ''}`}
      aria-label="Патчи на Nexus"
      aria-busy={loading}
    >
      <div className="ppn-header">
        <div className="ppn-heading">
          {compact
            ? <h3>Патчи на Nexus для «{modName}»</h3>
            : <h3>Патчи на Nexus</h3>}
        </div>
      </div>

      {!compact && !result && !loading && !error && (
        <p className="ppn-description">
          DXMod спросит Nexus, какие моды требуют «{modName}» вместе с другими вашими модами.
          Обычно 2–5 запросов, ничего не скачивается.
        </p>
      )}

      {!result && !loading && !error && (
        <button
          className="button small-button ppn-find"
          type="button"
          onClick={() => void search(false)}
        >
          <Search size={15} aria-hidden="true" />
          Найти патчи на Nexus
        </button>
      )}

      <div className="ppn-live" aria-live="polite">
        {loading && (
          <div className="ppn-status">
            <Loader2 size={16} className="ppn-spin" aria-hidden="true" />
            Ищу на Nexus…
          </div>
        )}
      </div>

      {error && !loading && (
        <div className="ppn-error-block" role="alert">
          <AlertCircle size={16} aria-hidden="true" />
          <span>{error}</span>
          <button className="button small-button" type="button" onClick={() => void search(true)}>
            Повторить
          </button>
        </div>
      )}

      {result && !loading && (
        <div className="ppn-results">
          {result.state === 'found' && (
            <>
              <div className="ppn-summary">
                <div className={`ppn-summary__main${ready.length > 0 ? '' : ' ppn-summary__main--none'}`}>
                  {ready.length > 0 ? <CheckCircle2 size={17} aria-hidden="true" /> : <Info size={17} aria-hidden="true" />}
                  {ready.length > 0
                    ? <>Нашлось: {formatNumber(ready.length)}{' '}{plural(ready.length, 'патч', 'патча', 'патчей')} для пары</>
                    : <>Готовых патчей для вашей сборки нет</>}
                </div>
                {!result.note && <div className="ppn-subtle">
                  Проверено {formatNumber(result.requirersRead)} из {formatNumber(result.requirersTotal)} {requirersOf(result.requirersTotal)}
                </div>}
                {result.fromCache && (
                  <div className="ppn-subtle">
                    Из кэша, {formatDate(result.checkedAt) ?? 'дата неизвестна'}
                  </div>
                )}
                {result.note && <div className="ppn-note">{result.note}</div>}
              </div>

              {ready.length > 0 && (
                <div className="ppn-candidate-list">
                  {ready.map((candidate) => (
                    <CandidateCard key={candidate.nexusModId} candidate={candidate} modName={modName} preferred={isPreferred(candidate)} />
                  ))}
                </div>
              )}
              <CandidateGroup
                key={`more-${result.checkedAt}`}
                title="Патчи, которым нужны ещё моды (их нет в сборке)"
                candidates={needMore}
                modName={modName}
                defaultOpen={ready.length === 0}
                isPreferred={isPreferred}
              />
              <CandidateGroup
                key={`addons-${result.checkedAt}`}
                title="Ещё моды, которые требуют оба мода (дополнения и переводы)"
                candidates={addons}
                modName={modName}
                defaultOpen={ready.length === 0 && needMore.length === 0}
                isPreferred={isPreferred}
              />
              <InstalledMods mods={result.installed} />
              {renderRefreshButton('Обновить')}
            </>
          )}

          {result.state === 'none' && (
            <>
              <div className="ppn-empty">
                Подходящих патчей для «{modName}» на Nexus не нашлось.
              </div>
              <div className="ppn-subtle">
                Зависимых модов на Nexus: {formatNumber(result.requirersTotal)}
              </div>
              {result.fromCache && (
                <div className="ppn-subtle">
                  Из кэша, {formatDate(result.checkedAt) ?? 'дата неизвестна'}
                </div>
              )}
              {result.note && <div className="ppn-note">{result.note}</div>}
              <InstalledMods mods={result.installed} />
              {renderRefreshButton('Обновить')}
            </>
          )}

          {result.state === 'framework' && (
            <>
              <div className="ppn-note">
                {result.note ?? 'У этого мода слишком много зависимых модов для одной проверки. Ищите патч с кнопки у второго мода.'}
              </div>
              <div className="ppn-subtle">
                Зависимых модов на Nexus: {formatNumber(result.requirersTotal)}
              </div>
              {result.fromCache && (
                <div className="ppn-subtle">
                  Из кэша, {formatDate(result.checkedAt) ?? 'дата неизвестна'}
                </div>
              )}
            </>
          )}

          {result.state === 'error' && (
            <>
              <div className="ppn-error-block" role="alert">
                <AlertCircle size={16} aria-hidden="true" />
                <span>{result.note ?? 'Nexus не смог выполнить поиск. Попробуйте позже.'}</span>
              </div>
              {!result.note?.startsWith('Этот мод с Nexus другой игры') && renderRefreshButton('Повторить')}
            </>
          )}
        </div>
      )}
    </section>
  );
}
