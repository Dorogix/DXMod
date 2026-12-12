import { useId, useMemo, useState, type ReactNode } from 'react';
import {
  AlertTriangle,
  ChevronDown,
  ExternalLink,
  Loader2,
  RefreshCw,
  Search,
} from 'lucide-react';
import type {
  RuRadarReport,
  RuModRow,
  RuSearchResult,
  RuCandidate,
  RuCandidateFile,
} from '../../api/contract';

type SearchState = RuSearchResult['state'];
type FileCategory = RuCandidateFile['category'];

const FILE_CATEGORY: Record<FileCategory, string> = {
  main: 'Основной',
  update: 'Обновление',
  optional: 'Дополнительный',
  old: 'Старый',
  misc: 'Разное',
  archived: 'Архив',
};

function formatNumber(value: number): string {
  return value.toLocaleString('ru-RU');
}

function plural(
  value: number,
  one: string,
  few: string,
  many: string,
): string {
  const n = Math.abs(Math.trunc(value));

  if (n % 100 >= 11 && n % 100 <= 14) return many;
  if (n % 10 === 1) return one;
  if (n % 10 >= 2 && n % 10 <= 4) return few;

  return many;
}

function count(
  value: number,
  one: string,
  few: string,
  many: string,
): string {
  return `${formatNumber(value)} ${plural(value, one, few, many)}`;
}

function formatDate(
  value: string | null,
  withTime = false,
): string {
  if (!value) return 'неизвестна';

  const date = new Date(value);

  if (!Number.isFinite(date.getTime())) {
    return 'неизвестна';
  }

  return new Intl.DateTimeFormat('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    year: 'numeric',
    ...(withTime
      ? { hour: '2-digit', minute: '2-digit' }
      : {}),
  }).format(date);
}

function formatBytes(bytes: number | null): string {
  if (
    bytes === null ||
    !Number.isFinite(bytes) ||
    bytes < 0
  ) {
    return 'размер неизвестен';
  }

  const units = ['Б', 'КБ', 'МБ', 'ГБ'];

  let value = bytes;
  let unit = 0;

  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }

  const formatted = value.toLocaleString('ru-RU', {
    maximumFractionDigits: unit === 0 ? 0 : 1,
  });

  return `${formatted} ${units[unit]}`;
}

function readableError(error: unknown): string {
  return error instanceof Error
    ? error.message
    : String(error);
}

function CandidateVersion({
  candidate,
  installedVersion,
}: {
  candidate: RuCandidate;
  installedVersion: string | null;
}) {
  const target = candidate.forVersion;
  const installed = installedVersion;

  let message: string;
  let tone = 'rr-tr-version--muted';

  switch (candidate.versionMatch) {
    case 'same':
      message = `Для вашей версии${
        target
          ? ` (${target})`
          : installed
            ? ` (${installed})`
            : ''
      }`;

      tone = 'rr-tr-version--good';
      break;

    case 'older':
      message = target
        ? `Перевод для версии ${target}`
        : 'Перевод для более старой версии';

      if (installed) {
        message += ` — у вас ${installed}`;
      }

      tone = 'rr-tr-version--warning';
      break;

    case 'newer':
      message = target
        ? `Перевод для более новой версии ${target}`
        : 'Перевод для более новой версии';

      if (installed) {
        message += ` — у вас ${installed}`;
      }

      tone = 'rr-tr-version--warning';
      break;

    case 'unknown':
      message = `Версию не сравнить${
        target ? ` · перевод для ${target}` : ''
      }`;
      break;
  }

  return (
    <span className={`rr-tr-version ${tone}`}>
      {message}
    </span>
  );
}

function Disclosure({
  label,
  initiallyOpen = false,
  children,
}: {
  label: string;
  initiallyOpen?: boolean;
  children: ReactNode;
}) {
  const [expanded, setExpanded] = useState(initiallyOpen);
  const contentId = useId();

  return (
    <div className="rr-tr-disclosure">
      <button
        type="button"
        className="rr-tr-disclosure__toggle"
        aria-expanded={expanded}
        aria-controls={contentId}
        onClick={() => setExpanded((current) => !current)}
      >
        <span>{label}</span>

        <ChevronDown
          size={15}
          aria-hidden="true"
          className={
            expanded
              ? 'rr-tr-disclosure__chevron rr-tr-disclosure__chevron--open'
              : 'rr-tr-disclosure__chevron'
          }
        />
      </button>

      <div
        className="rr-tr-disclosure__body"
        id={contentId}
        hidden={!expanded}
      >
        {children}
      </div>
    </div>
  );
}

function CandidateFiles({
  files,
}: {
  files: RuCandidateFile[] | null;
}) {
  if (files === null) {
    return (
      <p className="rr-tr-muted rr-tr-files__notice">
        Файлы не загружались — откройте страницу.
      </p>
    );
  }

  if (files.length === 0) {
    return (
      <p className="rr-tr-muted rr-tr-files__notice">
        Список файлов пуст.
      </p>
    );
  }

  const current = files.filter(
    (file) =>
      file.category !== 'old' &&
      file.category !== 'archived',
  );

  const old = files.filter(
    (file) =>
      file.category === 'old' ||
      file.category === 'archived',
  );

  const renderFile = (file: RuCandidateFile) => (
    <li className="rr-tr-file" key={file.fileId}>
      <div className="rr-tr-file__heading">
        <strong className="rr-tr-break">
          {file.name}
        </strong>

        <span className="rr-tr-file__category">
          {FILE_CATEGORY[file.category]}
        </span>
      </div>

      <div className="rr-tr-file__meta">
        {file.version && (
          <span>версия {file.version}</span>
        )}

        <span>{formatBytes(file.sizeBytes)}</span>

        {file.uploadedAt && (
          <span>{formatDate(file.uploadedAt)}</span>
        )}
      </div>

      {file.description && (
        <p className="rr-tr-file__description">
          {file.description}
        </p>
      )}
    </li>
  );

  return (
    <div className="rr-tr-files">
      <h5>Файлы на странице</h5>

      {current.length > 0 && (
        <ul className="rr-tr-file-list">
          {current.map(renderFile)}
        </ul>
      )}

      {old.length > 0 && (
        <Disclosure
          label={`Старые файлы (${formatNumber(old.length)})`}
        >
          <ul className="rr-tr-file-list">
            {old.map(renderFile)}
          </ul>
        </Disclosure>
      )}
    </div>
  );
}

function CandidateCard({
  candidate,
  installedVersion,
  onOpenPage,
  onInstall,
}: {
  candidate: RuCandidate;
  installedVersion: string | null;
  onOpenPage(nexusModId: number): void;
  onInstall?(candidate: RuCandidate): void;
}) {
  return (
    <article className="rr-detail-card rr-tr-candidate">
      <div className="rr-detail-card__top rr-tr-candidate__top">
        <button
          type="button"
          className="rr-tr-title-link"
          onClick={() => onOpenPage(candidate.nexusModId)}
          aria-label={`Открыть на Nexus: ${candidate.title}`}
        >
          <span>{candidate.title}</span>

          <ExternalLink
            size={15}
            aria-hidden="true"
          />
        </button>

        {candidate.adult && (
          <span className="rr-tr-adult">18+</span>
        )}
      </div>

      <div className="rr-tr-candidate__meta">
        {candidate.author && (
          <span>Автор: {candidate.author}</span>
        )}

        {candidate.version && (
          <span>
            Версия страницы: {candidate.version}
          </span>
        )}

        {candidate.updatedAt && (
          <span>
            Обновлено: {formatDate(candidate.updatedAt)}
          </span>
        )}

        {candidate.downloads !== null && (
          <span>
            {count(
              candidate.downloads,
              'загрузка',
              'загрузки',
              'загрузок',
            )}
          </span>
        )}
      </div>

      <div className="rr-tr-candidate__badges">
        <CandidateVersion
          candidate={candidate}
          installedVersion={installedVersion}
        />

        {candidate.requiresOriginal && (
          <span className="rr-tr-neutral-tag">
            требует оригинал
          </span>
        )}

        {candidate.installedAs && (
          <span className="rr-tag rr-tag--good rr-tr-installed">
            Уже стоит: {candidate.installedAs}
            {candidate.enabled ? '' : ' (выключен)'}
          </span>
        )}
      </div>

      {candidate.why.length > 0 && (
        <p className="rr-tr-why">
          {candidate.why.join(' · ')}
        </p>
      )}

      <CandidateFiles files={candidate.files} />

      <div className="rr-tr-candidate__actions">
        <button
          type="button"
          className="button small-button rr-tr-button"
          onClick={() => onOpenPage(candidate.nexusModId)}
        >
          <ExternalLink
            size={14}
            aria-hidden="true"
          />
          Открыть на Nexus
        </button>

        <button
          type="button"
          className="button primary small-button rr-tr-button"
          disabled={!onInstall}
          title={onInstall ? undefined : 'Старое ядро: установка переводов недоступна'}
          onClick={() => onInstall?.(candidate)}
        >
          Поставить перевод
        </button>

        {candidate.installedAs && (
          <span className="rr-tr-later">
            Уже стоит — установка заменит или добавит перевод
          </span>
        )}
      </div>
    </article>
  );
}

export function RuSearchBar(props: {
  report: RuRadarReport;
  eligibleIds: number[];
  disabledReason: string | null;
  onFind(modIds: number[], refresh: boolean): Promise<void>;
  onStop(): Promise<void>;
  onSettings(): void;
}) {
  const {
    report,
    eligibleIds,
    disabledReason,
    onFind,
    onStop,
    onSettings,
  } = props;

  const [actionError, setActionError] =
    useState<string | null>(null);

  const [finding, setFinding] = useState(false);
  const [stopping, setStopping] = useState(false);

  const status = report.search;
  const running = status?.running === true;

  const summary = useMemo(() => {
    const counts: Record<SearchState, number> = {
      found: 0,
      maybe: 0,
      none: 0,
      'not-original': 0,
      error: 0,
    };

    for (const row of report.mods) {
      if (row.search) {
        counts[row.search.state]++;
      }
    }

    return counts;
  }, [report.mods]);

  const hasCheckedEligible = useMemo(() => {
    const eligibleSet = new Set(eligibleIds);

    return report.mods.some(
      (row) =>
        eligibleSet.has(row.modId) &&
        row.search !== null,
    );
  }, [eligibleIds, report.mods]);

  const actionsDisabled =
    eligibleIds.length === 0 ||
    running ||
    finding ||
    stopping ||
    disabledReason !== null;

  const done = Math.max(0, status?.done ?? 0);
  const total = Math.max(0, status?.total ?? 0);

  const percent =
    total > 0
      ? Math.min(100, (done / total) * 100)
      : 0;

  async function find(refresh: boolean): Promise<void> {
    if (actionsDisabled) return;

    setActionError(null);
    setFinding(true);

    try {
      await onFind(eligibleIds, refresh);
    } catch (error) {
      setActionError(
        `Не удалось выполнить поиск: ${readableError(error)}`,
      );
    } finally {
      setFinding(false);
    }
  }

  async function stop(): Promise<void> {
    if (!running || stopping) return;

    setActionError(null);
    setStopping(true);

    try {
      await onStop();
    } catch (error) {
      setActionError(
        `Не удалось остановить поиск: ${readableError(error)}`,
      );
    } finally {
      setStopping(false);
    }
  }

  return (
    <section
      className="rr-tr-searchbar"
      aria-label="Поиск переводов на Nexus"
    >
      <div className="rr-tr-searchbar__intro">
        <h2>Переводы на Nexus</h2>

        <p>
          Ищем русские переводы через официальный API Nexus:
          язык страницы, название и связь «требует оригинал».
          Ничего не скачивается — только список со ссылками.
          Моды 18+ тоже ищутся и помечаются.
        </p>
      </div>

      {!report.nexusConnected ? (
        <div className="rr-tr-connect">
          <p>
            Подключите аккаунт Nexus — без него поиск недоступен
          </p>

          <button
            type="button"
            className="button primary small-button"
            onClick={onSettings}
          >
            Подключить Nexus
          </button>
        </div>
      ) : (
        <>
          <div className="rr-tr-searchbar__actions">
            <button
              type="button"
              className="button primary small-button rr-tr-button"
              disabled={actionsDisabled}
              onClick={() => void find(false)}
            >
              {finding || running ? (
                <Loader2
                  size={15}
                  className="rr-spin"
                  aria-hidden="true"
                />
              ) : (
                <Search
                  size={15}
                  aria-hidden="true"
                />
              )}

              Найти переводы ({formatNumber(eligibleIds.length)})
            </button>

            {hasCheckedEligible && (
              <button
                type="button"
                className="button small-button rr-tr-button"
                disabled={actionsDisabled}
                onClick={() => void find(true)}
              >
                <RefreshCw
                  size={15}
                  aria-hidden="true"
                />

                Проверить заново
              </button>
            )}

            {running && (
              <button
                type="button"
                className="button small-button rr-tr-button"
                disabled={stopping}
                onClick={() => void stop()}
              >
                {stopping && (
                  <Loader2
                    size={15}
                    className="rr-spin"
                    aria-hidden="true"
                  />
                )}

                Остановить
              </button>
            )}
          </div>

          {disabledReason && (
            <p className="rr-tr-disabled-reason">
              Поиск сейчас недоступен: {disabledReason}
            </p>
          )}

          <p className="rr-tr-cache-note">
            Уже проверенные берутся из кэша на 7 дней
          </p>

          {running && (
            <div
              className="rr-tr-search-progress"
              role="status"
              aria-live="polite"
            >
              <p>
                Проверено {formatNumber(done)} из{' '}
                {formatNumber(total)} · запросов к Nexus:{' '}
                {formatNumber(status?.requests ?? 0)}
              </p>

              <div
                className="rr-progress-track"
                role="progressbar"
                aria-label="Прогресс поиска переводов"
                aria-valuemin={0}
                aria-valuemax={Math.max(1, total)}
                aria-valuenow={Math.min(
                  done,
                  Math.max(1, total),
                )}
                aria-valuetext={`${done} из ${total}`}
              >
                <span
                  className="rr-progress-track__fill"
                  style={{ width: `${percent}%` }}
                />
              </div>
            </div>
          )}

          {Object.values(summary).some(
            (value) => value > 0,
          ) && (
            <div
              className="rr-tr-summary"
              aria-label="Итоги поиска переводов"
            >
              {summary.found > 0 && (
                <span className="rr-tag rr-tag--good">
                  Найден перевод: {formatNumber(summary.found)}
                </span>
              )}

              {summary.maybe > 0 && (
                <span className="rr-tag">
                  Возможно: {formatNumber(summary.maybe)}
                </span>
              )}

              {summary.none > 0 && (
                <span className="rr-tag">
                  Не найдено: {formatNumber(summary.none)}
                </span>
              )}

              {summary['not-original'] > 0 && (
                <span className="rr-tag rr-tag--warning">
                  Номер Nexus — это перевод:{' '}
                  {formatNumber(summary['not-original'])}
                </span>
              )}

              {summary.error > 0 && (
                <span className="rr-tag rr-tag--warning">
                  Ошибки: {formatNumber(summary.error)}
                </span>
              )}
            </div>
          )}

          {status?.notice && (
            <div
              className="rr-alert rr-alert--notice rr-tr-alert"
              role="status"
            >
              {status.notice}
            </div>
          )}

          {actionError && (
            <div
              className="rr-alert rr-alert--error rr-tr-alert"
              role="alert"
            >
              <AlertTriangle
                size={16}
                aria-hidden="true"
              />

              <span>{actionError}</span>
            </div>
          )}
        </>
      )}
    </section>
  );
}

export function RuSearchTag({
  search,
}: {
  search: RuSearchResult | null;
}) {
  if (search === null) return null;

  const installed = search.candidates.some(
    (candidate) => candidate.installedAs !== null,
  );

  const suffix = installed ? ' · уже стоит' : '';

  const translations = search.candidates.filter(
    (candidate) => candidate.confidence === 'translation',
  ).length;

  const possible = search.candidates.filter(
    (candidate) => candidate.confidence === 'maybe',
  ).length;

  switch (search.state) {
    case 'found':
      return (
        <span className="rr-tag rr-tag--good rr-tr-search-tag">
          Перевод на Nexus: {formatNumber(translations)}
          {suffix}
        </span>
      );

    case 'maybe':
      return (
        <span className="rr-tag rr-tr-search-tag">
          Возможно, перевод: {formatNumber(possible)}
          {suffix}
        </span>
      );

    case 'none':
      return (
        <span className="rr-tag rr-tr-search-tag">
          На Nexus перевода нет
          {suffix}
        </span>
      );

    case 'not-original':
      return (
        <span className="rr-tag rr-tag--warning rr-tr-search-tag">
          В meta.ini номер перевода
          {suffix}
        </span>
      );

    case 'error':
      return (
        <span className="rr-tag rr-tag--warning rr-tr-search-tag">
          Nexus: не проверен
          {suffix}
        </span>
      );
  }
}

export function RuCandidates(props: {
  row: RuModRow;
  searching: boolean;
  disabledReason: string | null;
  onFind(refresh: boolean): void;
  onOpenPage(nexusModId: number): void;
  onInstall?(candidate: RuCandidate): void;
}) {
  const {
    row,
    searching,
    disabledReason,
    onFind,
    onOpenPage,
    onInstall,
  } = props;

  const search = row.search;

  const translations =
    search?.candidates.filter(
      (candidate) => candidate.confidence === 'translation',
    ) ?? [];

  const possible =
    search?.candidates.filter(
      (candidate) => candidate.confidence === 'maybe',
    ) ?? [];

  const cannotSearch =
    searching || disabledReason !== null;

  return (
    <section
      className="rr-detail-section rr-tr-candidates"
      aria-label={`Переводы для ${row.name}`}
    >
      <h3>Переводы на Nexus</h3>

      {row.nexus === null ? (
        <p className="rr-detail-note">
          Нет номера Nexus — искать нечего.
        </p>
      ) : row.ownPatch ? (
        <p className="rr-detail-note">
          Своя правка сборки — на Nexus её нет.
        </p>
      ) : search === null ? (
        <div className="rr-tr-candidates__empty">
          <p className="rr-detail-note">
            Ещё не искали
          </p>

          <button
            type="button"
            className="button small-button rr-tr-button"
            disabled={cannotSearch}
            title={disabledReason ?? undefined}
            onClick={() => onFind(false)}
          >
            {searching ? (
              <Loader2
                size={14}
                className="rr-spin"
                aria-hidden="true"
              />
            ) : (
              <Search
                size={14}
                aria-hidden="true"
              />
            )}

            Найти перевод
          </button>

          {disabledReason && (
            <p className="rr-tr-disabled-reason">
              {disabledReason}
            </p>
          )}
        </div>
      ) : (
        <>
          <div className="rr-tr-candidates__checked">
            <span>
              Проверено: {formatDate(search.checkedAt, true)}
            </span>

            <button
              type="button"
              className="button small-button rr-tr-button"
              disabled={cannotSearch}
              title={disabledReason ?? undefined}
              onClick={() => onFind(true)}
            >
              {searching ? (
                <Loader2
                  size={14}
                  className="rr-spin"
                  aria-hidden="true"
                />
              ) : (
                <RefreshCw
                  size={14}
                  aria-hidden="true"
                />
              )}

              Искать снова
            </button>
          </div>

          {disabledReason && (
            <p className="rr-tr-disabled-reason">
              {disabledReason}
            </p>
          )}

          {search.note && (
            <p
              className={`rr-detail-note${
                search.state === 'error'
                  ? ' rr-detail-note--warning'
                  : ''
              }`}
            >
              {search.note}
            </p>
          )}

          {search.original && (
            <p className="rr-tr-original">
              Оригинал на Nexus:{' '}
              <strong>{search.original.title}</strong>

              {search.original.version && (
                <> · версия {search.original.version}</>
              )}

              {row.nexus.version && (
                <> · у вас {row.nexus.version}</>
              )}
            </p>
          )}

          {search.state === 'none' && (
            <p className="rr-tr-muted">
              Русских переводов на Nexus не нашлось.
            </p>
          )}

          {search.state === 'error' && !search.note && (
            <p className="rr-detail-note rr-detail-note--warning">
              Не удалось проверить Nexus. Попробуйте снова.
            </p>
          )}

          {search.state === 'not-original' && (
            <p className="rr-detail-note rr-detail-note--warning">
              В meta.ini указан номер страницы перевода,
              а не оригинального мода.
            </p>
          )}

          {translations.length > 0 && (
            <div className="rr-tr-candidate-list">
              {translations.map((candidate) => (
                <CandidateCard
                  key={candidate.nexusModId}
                  candidate={candidate}
                  installedVersion={
                    row.nexus?.version ?? null
                  }
                  onOpenPage={onOpenPage}
                  onInstall={onInstall}
                />
              ))}
            </div>
          )}

          {possible.length > 0 && (
            <Disclosure
              key={`${row.modId}-${search.checkedAt}-${translations.length}-possible`}
              label={`Возможно, перевод (${formatNumber(possible.length)})`}
              initiallyOpen={translations.length === 0}
            >
              <p className="rr-tr-muted rr-tr-candidates__guess">
                Это догадки по названию — проверьте страницу
                перед установкой.
              </p>

              <div className="rr-tr-candidate-list">
                {possible.map((candidate) => (
                  <CandidateCard
                    key={candidate.nexusModId}
                    candidate={candidate}
                    installedVersion={
                      row.nexus?.version ?? null
                    }
                    onOpenPage={onOpenPage}
                    onInstall={onInstall}
                  />
                ))}
              </div>
            </Disclosure>
          )}
        </>
      )}
    </section>
  );
}
