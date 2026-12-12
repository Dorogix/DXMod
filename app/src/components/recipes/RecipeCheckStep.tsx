import { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from 'react';
import { CircleAlert, ExternalLink, Info, Loader2, RefreshCw, Search, StopCircle, Undo2, X } from 'lucide-react';
import { api } from '../../api';
import type {
  RecipeCheck,
  RecipeCheckRow,
  RecipeCheckState,
  RecipeExportOptions,
  RecipeFileOption,
  TaskInfo,
} from '../../api/contract';
import { plural } from '../../format';
import '../../RecipeCheckStep.css';

type FilterValue = 'needs' | 'all' | RecipeCheckState;

const STATES: { state: RecipeCheckState; label: string }[] = [
  { state: 'ok', label: 'На месте' },
  { state: 'old', label: 'Старая версия' },
  { state: 'archived', label: 'В архиве' },
  { state: 'removed', label: 'Файл удалён' },
  { state: 'choose', label: 'Выберите файл' },
  { state: 'not-found', label: 'Не найден' },
  { state: 'page-gone', label: 'Страница закрыта' },
  { state: 'unchecked', label: 'Не проверено' },
];

/** What the user has to decide; the same rows may be left out of the recipe. */
const NEEDS_STATES: RecipeCheckState[] = ['archived', 'removed', 'choose', 'not-found', 'page-gone'];

const CATEGORY_LABELS: Record<string, string> = {
  main: 'основной',
  update: 'обновление',
  optional: 'дополнительный',
  old: 'старая версия',
  misc: 'прочее',
  archived: 'архив',
  removed: 'удалён',
  other: 'прочее',
};

const HOW_LABELS: Record<NonNullable<RecipeCheckRow['how']>, string> = {
  user: 'выбрали вы',
  'file-id': 'по номеру файла',
  'archive-name': 'по имени архива',
  'name-version': 'по имени и версии',
  version: 'по версии — проверьте',
};

/** A running press goes on while the step is away; how it ended waits for the step to come back. */
type Press = { options: RecipeExportOptions; refresh: boolean; promise: Promise<RecipeCheck> };
type Outcome = { stopped: RecipeCheck['stopped']; used: number; error: string | null; refresh: boolean };

let press: Press | null = null;
let missed: { options: RecipeExportOptions; outcome: Outcome } | null = null;

function startPress(options: RecipeExportOptions, refresh: boolean): Press {
  const started: Press = { options, refresh, promise: api.checkRecipe(options, refresh) };
  const ended = (outcome: Outcome) => {
    if (press === started) {
      press = null;
      missed = { options, outcome };
    }
  };
  press = started;
  missed = null;
  started.promise.then(
    (result) => ended({ stopped: result.stopped, used: result.requestsUsed, error: null, refresh }),
    (reason: unknown) => ended({ stopped: null, used: 0, error: errorMessage(reason), refresh }),
  );
  return started;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error || 'Не удалось выполнить запрос');
}

function formatDate(value: string | null, time = false): string {
  if (!value) return '';
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return date.toLocaleString('ru-RU', {
    day: '2-digit', month: '2-digit', year: 'numeric',
    ...(time ? { hour: '2-digit', minute: '2-digit' } : {}),
  });
}

function formatBytes(bytes: number | null): string {
  if (bytes === null || !Number.isFinite(bytes)) return '';
  const units = ['Б', 'КБ', 'МБ', 'ГБ', 'ТБ'];
  let value = Math.max(0, bytes);
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toLocaleString('ru-RU', { maximumFractionDigits: unit === 0 ? 0 : 1 })} ${units[unit]}`;
}

function formatDuration(seconds: number): string {
  const minutes = Math.round(seconds / 60);
  if (minutes < 1) return 'меньше минуты';
  const hours = Math.floor(minutes / 60);
  return `≈ ${hours ? `${hours.toLocaleString('ru-RU')} ч ` : ''}${minutes % 60} мин`;
}

function counted(count: number, one: string, few: string, many: string): string {
  return `${count.toLocaleString('ru-RU')} ${plural(count, one, few, many)}`;
}

function requests(count: number): string {
  return counted(count, 'запрос', 'запроса', 'запросов');
}

function fileDetails(file: RecipeFileOption): string {
  return [
    file.version || 'без версии',
    CATEGORY_LABELS[file.category] || file.category,
    formatDate(file.uploadedAt),
    formatBytes(file.bytes),
  ].filter(Boolean).join(' · ');
}

function stoppedMessage(stopped: RecipeCheck['stopped'], needed: number): string | null {
  switch (stopped) {
    case 'budget': return needed > 0
      ? `Нажмите ещё раз: осталось примерно ${requests(needed)}`
      : 'Проверено не всё: нажмите ещё раз, чтобы продолжить';
    case 'rate-limit': return 'Nexus просит подождать: лимит запросов';
    case 'cancelled': return 'Проверка остановлена, проверенное сохранено';
    case 'network': return 'Нет связи с Nexus';
    case 'auth': return 'Nexus не принял ключ: проверьте аккаунт в Настройках';
    default: return null;
  }
}

function warningIsDanger(text: string): boolean {
  const value = text.toLocaleLowerCase('ru-RU');
  return ['не найти', 'архив', 'закрыт'].some((word) => value.includes(word));
}

export function RecipeCheckStep({ options, installBytes, onPick, onLeaveOut, onBringBack, onShowMod }: {
  options: RecipeExportOptions;
  /** The space the recipe's mods take installed (their folders in this build); null: not known yet. */
  installBytes: number | null;
  onPick: (mod: string, fileId: number | null) => void;
  onLeaveOut: (mod: string) => void;
  onBringBack: (mod: string) => void;
  onShowMod: (modFolder: string) => void;
}) {
  const [check, setCheck] = useState<RecipeCheck | null>(null);
  const [loading, setLoading] = useState(true);
  const [updating, setUpdating] = useState(false);
  const [checking, setChecking] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [task, setTask] = useState<TaskInfo | null>(null);
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState<FilterValue>('all');
  const [query, setQuery] = useState('');
  const [limit, setLimit] = useState(100);
  const [stickyMods, setStickyMods] = useState<string[]>([]);
  const [leftOut, setLeftOut] = useState<string[]>([]);

  const alive = useRef(false);
  const readRequest = useRef(0);
  const checkRef = useRef<RecipeCheck | null>(null);
  const taskRunning = useRef(false);
  const optionsRef = useRef(options);
  const filterTouched = useRef(false);

  optionsRef.current = options;
  checkRef.current = check;

  const readCheck = useCallback(async () => {
    const request = ++readRequest.current;
    if (checkRef.current) setUpdating(true);
    else setLoading(true);

    try {
      const result = await api.getRecipeCheck(optionsRef.current);
      if (alive.current && request === readRequest.current) {
        setCheck(result);
        setError(null);
      }
    } catch (reason) {
      if (alive.current && request === readRequest.current) setError(errorMessage(reason));
    } finally {
      if (alive.current && request === readRequest.current) {
        setLoading(false);
        setUpdating(false);
      }
    }
  }, []);

  const follow = useCallback((current: Press) => {
    const finish = (result: RecipeCheck | null, ended: Outcome) => {
      if (!alive.current) return;
      missed = null;
      setChecking(false);
      setStopping(false);
      setOutcome(ended);
      if (result && optionsRef.current === current.options) {
        readRequest.current += 1;
        setCheck(result);
        setLoading(false);
        setUpdating(false);
      } else {
        void readCheck();
      }
    };
    setChecking(true);
    current.promise.then(
      (result) => finish(result, { stopped: result.stopped, used: result.requestsUsed, error: null, refresh: current.refresh }),
      (reason: unknown) => finish(null, { stopped: null, used: 0, error: errorMessage(reason), refresh: current.refresh }),
    );
  }, [readCheck]);

  useEffect(() => {
    alive.current = true;
    if (press) {
      follow(press);
    } else if (missed && missed.options.profile === optionsRef.current.profile) {
      setOutcome(missed.outcome);
      missed = null;
    }
    return () => {
      alive.current = false;
      readRequest.current += 1;
    };
  }, [follow]);

  useEffect(() => {
    // The first look at once, the next ones when the changes settle.
    const timer = window.setTimeout(() => void readCheck(), checkRef.current ? 300 : 0);
    return () => {
      window.clearTimeout(timer);
      readRequest.current += 1;
      setUpdating(false);
    };
  }, [options, readCheck]);

  useEffect(() => api.onTasks((tasks) => {
    const active = tasks.find((item) => item.id === 'recipe-check' && item.outcome === null) ?? null;
    const ended = taskRunning.current && !active;
    taskRunning.current = Boolean(active);
    setTask(active);
    if (ended && !press) {
      // Not a press of this window (it was reloaded): only the kept answers are known.
      setStopping(false);
      void readCheck();
    }
  }), [readCheck]);

  useEffect(() => {
    if (!check || filterTouched.current) return;
    setFilter(check.rows.some((row) => NEEDS_STATES.includes(row.state)) ? 'needs' : 'all');
  }, [check]);

  const isRunning = checking || task !== null;

  const runCheck = (refresh: boolean) => {
    if (isRunning || press) return;
    readRequest.current += 1;
    setUpdating(false);
    setError(null);
    setOutcome(null);
    follow(startPress(options, refresh));
  };

  const stopCheck = async () => {
    setStopping(true);
    try {
      await api.stopRecipeCheck();
    } catch (reason) {
      setStopping(false);
      setError(errorMessage(reason));
    }
  };

  const openPage = (row: RecipeCheckRow) => {
    void api.openNexusPage(row.modId, true).catch((reason: unknown) => setError(errorMessage(reason)));
  };

  const deferredQuery = useDeferredValue(query.trim().toLocaleLowerCase('ru-RU'));

  const filteredRows = useMemo(() => (check?.rows ?? []).filter((row) => {
    const matchesFilter = filter === 'all'
      || (filter === 'needs' && NEEDS_STATES.includes(row.state))
      || filter === row.state
      || stickyMods.includes(row.mod);
    const searchText = `${row.mod} ${row.pageName || ''}`.toLocaleLowerCase('ru-RU');
    return matchesFilter && (!deferredQuery || searchText.includes(deferredQuery));
  }), [check, filter, deferredQuery, stickyMods]);

  useEffect(() => setLimit(100), [filter, deferredQuery]);

  const changeFilter = (value: FilterValue) => {
    filterTouched.current = true;
    setStickyMods([]);
    setFilter(value);
  };

  const handlePick = (mod: string, fileId: number | null) => {
    // The row stays where it is till the filter changes, and the filter does not change by itself.
    filterTouched.current = true;
    setStickyMods((current) => (current.includes(mod) ? current : [...current, mod]));
    onPick(mod, fileId);
  };

  const handleLeaveOut = (mod: string) => {
    filterTouched.current = true;
    setLeftOut((current) => [...current.filter((item) => item !== mod), mod]);
    onLeaveOut(mod);
  };

  const handleBringBack = (mod: string) => {
    setLeftOut((current) => current.filter((item) => item !== mod));
    setStickyMods((current) => (current.includes(mod) ? current : [...current, mod]));
    onBringBack(mod);
  };

  const countFor = (state: RecipeCheckState) => check?.counts.find((item) => item.state === state)?.mods ?? 0;
  const notCounted = NEEDS_STATES.reduce((sum, state) => sum + countFor(state), 0);

  const fullyChecked = Boolean(check && check.pages > 0 && check.pagesChecked >= check.pages);
  const visibleRows = filteredRows.slice(0, limit);
  const stopped = check && outcome ? stoppedMessage(outcome.stopped, check.requestsNeeded) : null;
  const failure = error ?? outcome?.error ?? null;
  const progress = task?.progress == null ? null : Math.max(0, Math.min(100, Math.round(task.progress * 100)));

  return (
    <div className="rck-root" data-testid="rck-root" aria-busy={loading || updating}>
      {failure && (
        <div className="rex-error-card" data-testid="rck-error" role="alert">
          <CircleAlert size={19} />
          <div>
            <strong>{error ? 'Не удалось показать проверку' : 'Проверка не удалась'}</strong>
            <p>{failure}</p>
            {error && !isRunning && (
              <button type="button" className="rex-button rex-button--secondary" onClick={() => void readCheck()}>
                <RefreshCw size={14} /> Повторить
              </button>
            )}
          </div>
        </div>
      )}

      {loading && !check && !error && (
        <div className="rex-info-note" role="status">
          <Loader2 className="rck-spin" size={17} />
          <span>Читаю, что уже проверено…</span>
        </div>
      )}

      {check && (
        <>
          <div className="rex-summary" data-testid="rck-summary">
            <div className="rex-summary__top">
              <div>
                <span className="rex-eyebrow">Файлы на Nexus</span>
                <h3>Проверено страниц: {check.pagesChecked.toLocaleString('ru-RU')} из {check.pages.toLocaleString('ru-RU')}</h3>
              </div>

              <div className="rck-actions">
                {fullyChecked ? (
                  <>
                    <span className="rck-checked">Проверено: {formatDate(check.checkedAt, true)}</span>
                    <button
                      type="button"
                      className="rex-button rex-button--secondary"
                      data-testid="rck-refresh"
                      disabled={isRunning}
                      onClick={() => runCheck(true)}
                    >
                      <RefreshCw size={15} /> Проверить заново
                    </button>
                  </>
                ) : (
                  <button
                    type="button"
                    className="rex-button rex-button--primary"
                    data-testid="rck-run"
                    disabled={isRunning || check.rows.length === 0}
                    onClick={() => runCheck(false)}
                  >
                    <Search size={15} /> {check.pagesChecked > 0 ? 'Проверить остальное' : 'Проверить на Nexus'}
                  </button>
                )}
              </div>
            </div>

            {!fullyChecked && check.rows.length > 0 && (
              <p className="rck-hint">
                Нужно примерно {requests(check.requestsNeeded)}, за одно нажатие — не больше 40. Ничего не скачивается.
              </p>
            )}
            {outcome && outcome.used > 0 && (
              <p className="rck-hint">Потрачено за последнее нажатие: {requests(outcome.used)}.</p>
            )}

            <div className="rex-decision-chips">
              {STATES.filter(({ state }) => countFor(state) > 0).map(({ state, label }) => (
                <button
                  type="button"
                  key={state}
                  className="rex-decision-chip rck-chip"
                  data-state={state}
                  aria-pressed={filter === state}
                  title={filter === state ? 'Показать все моды' : `Показать только «${label}»`}
                  onClick={() => changeFilter(filter === state ? 'all' : state)}
                >
                  <span className="rck-tone" data-state={state} aria-hidden="true"><span className="rck-dot" /></span>
                  <span className="rex-decision-chip__name">{label}</span>
                  <strong>{countFor(state).toLocaleString('ru-RU')}</strong>
                </button>
              ))}
            </div>

            <div className="rex-summary__bottom">
              <div className="rex-summary-stat">
                <span>Скачать с Nexus</span>
                <strong>
                  {check.pagesChecked > 0
                    ? `${counted(check.downloadFiles, 'файл', 'файла', 'файлов')}${check.downloadBytes > 0 ? `, ${formatBytes(check.downloadBytes)}` : ''}`
                    : '—'}
                </strong>
              </div>
              <div className="rex-summary-stat">
                <span>На бесплатном аккаунте</span>
                <strong>
                  {check.downloadFiles > 0
                    ? `${counted(check.downloadFiles, 'нажатие', 'нажатия', 'нажатий')}, ${formatDuration(check.freeSeconds)}`
                    : '—'}
                </strong>
              </div>
              <div className={`rex-summary-stat${check.manualMods > 0 ? ' rex-summary-stat--warning' : ''}`}>
                <span>Вручную</span>
                <strong>{check.manualMods.toLocaleString('ru-RU')}</strong>
              </div>
              <div className={`rex-summary-stat${check.adultMods > 0 ? ' rex-summary-stat--warning' : ''}`}>
                <span>18+</span>
                <strong>{check.pagesChecked > 0 ? check.adultMods.toLocaleString('ru-RU') : '—'}</strong>
              </div>
              <div className="rex-summary-stat" title="Сколько займут моды рецепта после установки: по размерам их папок в вашей сборке">
                <span>Место после установки</span>
                <strong>{installBytes === null ? '—' : `≈ ${formatBytes(installBytes)}`}</strong>
              </div>
            </div>
            {check.pagesChecked > 0 && (notCounted > 0 || check.pagesChecked < check.pages) && (
              <p className="rck-hint" data-testid="rck-partial">
                {[
                  check.pagesChecked < check.pages
                    ? `Загрузка посчитана по проверенным страницам: ${check.pagesChecked.toLocaleString('ru-RU')} из ${check.pages.toLocaleString('ru-RU')}.`
                    : '',
                  notCounted > 0
                    ? `Не посчитано ${counted(notCounted, 'мод', 'мода', 'модов')}: файл не выбран, в архиве, удалён, не найден или страница закрыта.`
                    : '',
                ].filter(Boolean).join(' ')}
              </p>
            )}
          </div>

          {isRunning && (
            <div className="rex-export-progress" data-testid="rck-progress" aria-live="polite">
              <div className="rex-export-progress__heading">
                <span className="rex-spinner"><Loader2 size={19} /></span>
                <div>
                  <strong>{stopping ? 'Останавливаю…' : task?.title || 'Проверка на Nexus'}</strong>
                  <span>{task?.detail || 'Спрашиваю у Nexus о страницах и файлах…'}</span>
                </div>
              </div>
              <div className={`rex-progress${progress === null ? ' rex-progress--indeterminate' : ''}`}>
                <div className="rex-progress__track">
                  <div className="rex-progress__value" style={progress === null ? undefined : { width: `${progress}%` }} />
                </div>
                <span className="rex-progress__label">{progress === null ? 'Выполняется' : `${progress}%`}</span>
              </div>
              <button
                type="button"
                className="rex-button rex-button--secondary"
                data-testid="rck-stop"
                disabled={stopping}
                onClick={() => void stopCheck()}
              >
                <StopCircle size={15} /> {stopping ? 'Останавливаю…' : 'Остановить'}
              </button>
            </div>
          )}

          {stopped && !isRunning && (
            <div className="rex-info-note" data-testid="rck-stopped" role="status">
              <Info size={17} />
              <span>{stopped}</span>
            </div>
          )}

          {check.warnings.length > 0 && (
            <section className="rex-warnings" aria-label="Предупреждения" data-testid="rck-warnings">
              <div className="rex-warnings__heading">
                <CircleAlert size={17} />
                <span>Перед публикацией обратите внимание</span>
              </div>
              <div className="rex-warnings__list">
                {check.warnings.map((warning, index) => (
                  <div
                    className={`rex-warning rex-warning--${warningIsDanger(warning) ? 'danger' : 'warning'}`}
                    key={`${warning}-${index}`}
                  >
                    <span className="rex-warning__dot" aria-hidden="true" />
                    <span>{warning}</span>
                  </div>
                ))}
              </div>
            </section>
          )}

          {leftOut.length > 0 && (
            <div className="rex-info-note rck-left-out" data-testid="rck-left-out">
              <Info size={17} />
              <div>
                <span>Не войдут в рецепт:</span>
                {leftOut.map((mod) => (
                  <span className="rck-left-out__mod" key={mod}>
                    {mod}
                    <button
                      type="button"
                      className="rex-text-button"
                      data-testid="rck-bring-back"
                      data-mod={mod}
                      onClick={() => handleBringBack(mod)}
                    >
                      <Undo2 size={13} /> Вернуть
                    </button>
                  </span>
                ))}
              </div>
            </div>
          )}

          {check.rows.length === 0 ? (
            <div className="rex-empty-state">
              <Info size={22} />
              <strong>Проверять нечего</strong>
              <span>В рецепте нет модов с Nexus.</span>
            </div>
          ) : (
            <>
              <div className="rex-list-toolbar">
                <div className="rex-list-toolbar__title">
                  <div>
                    <h3>Моды с Nexus</h3>
                    <span>
                      Показано {visibleRows.length.toLocaleString('ru-RU')} из {filteredRows.length.toLocaleString('ru-RU')}
                    </span>
                  </div>
                  {updating && (
                    <span className="rex-updating" role="status"><Loader2 size={13} /> Обновляю…</span>
                  )}
                </div>

                <div className="rex-list-filters">
                  <label className="rex-search">
                    <Search size={16} />
                    <input
                      type="search"
                      data-testid="rck-search"
                      value={query}
                      onChange={(event) => setQuery(event.target.value)}
                      placeholder="Мод или страница…"
                      aria-label="Поиск по имени мода или страницы"
                    />
                    {query && (
                      <button type="button" onClick={() => setQuery('')} aria-label="Очистить поиск"><X size={14} /></button>
                    )}
                  </label>
                  <select
                    className="rex-select rex-filter-select"
                    data-testid="rck-filter"
                    value={filter}
                    aria-label="Какие моды показать"
                    onChange={(event) => changeFilter(event.target.value as FilterValue)}
                  >
                    <option value="needs">Требуют решения</option>
                    <option value="all">Все</option>
                    {STATES.map((item) => <option key={item.state} value={item.state}>{item.label}</option>)}
                  </select>
                </div>
              </div>

              <div className="rex-mod-list" data-testid="rck-list">
                {filteredRows.length === 0 ? (
                  <div className="rex-empty-state">
                    <Search size={22} />
                    <strong>{filter === 'needs' && !query ? 'Решать нечего' : 'Ничего не найдено'}</strong>
                    <span>
                      {filter === 'needs' && !query
                        ? 'Среди проверенных нет модов, которым нужно ваше решение.'
                        : 'Измените фильтр или поисковый запрос.'}
                    </span>
                  </div>
                ) : visibleRows.map((row) => (
                  <CheckRow
                    key={row.mod}
                    row={row}
                    selectedId={options.files[row.mod] ?? null}
                    onPick={handlePick}
                    onLeaveOut={handleLeaveOut}
                    onOpenPage={openPage}
                    onShowMod={onShowMod}
                  />
                ))}
              </div>

              {filteredRows.length > limit && (
                <button
                  type="button"
                  className="rex-button rex-button--load-more"
                  onClick={() => setLimit((current) => current + 100)}
                >
                  Показать ещё ({(filteredRows.length - limit).toLocaleString('ru-RU')})
                </button>
              )}
            </>
          )}
        </>
      )}
    </div>
  );
}

function CheckRow({ row, selectedId, onPick, onLeaveOut, onOpenPage, onShowMod }: {
  row: RecipeCheckRow;
  selectedId: number | null;
  onPick: (mod: string, fileId: number | null) => void;
  onLeaveOut: (mod: string) => void;
  onOpenPage: (row: RecipeCheckRow) => void;
  onShowMod: (modFolder: string) => void;
}) {
  const picked = selectedId === null ? null : row.options.find((item) => item.fileId === selectedId) ?? null;
  const file = picked ?? row.file;
  // A pick the page does not have is not taken (the core notes it): the rules' file is shown as found.
  const how = picked ? 'user' : row.how;
  const suggested = row.suggested === null || row.suggested === selectedId ? null : row.suggested;
  const suggestedFile = row.options.find((item) => item.fileId === suggested);

  return (
    <article className="rex-mod-row rck-row" data-testid="rck-row" data-mod={row.mod} data-state={row.state}>
      <div className="rex-mod-row__main">
        <div className="rck-row__content">
          <div className="rck-row__title">
            <button type="button" className="rex-mod-row__name" onClick={() => onShowMod(row.mod)} title="Показать в «Модах»">
              {row.mod}
            </button>
            <span className="rck-state rck-tone" data-state={row.state}>
              <span className="rck-dot" aria-hidden="true" />
              {STATES.find((item) => item.state === row.state)?.label ?? row.state}
            </span>
            {row.adult && <span className="rck-adult">18+</span>}
          </div>

          <div className="rck-row__line">
            <span className="rck-muted">{row.section || 'Без раздела'}</span>
            <button
              type="button"
              className="rex-text-button rck-page"
              onClick={() => onOpenPage(row)}
              title="Открыть файлы страницы на Nexus"
            >
              {row.pageName || `Страница Nexus #${row.modId}`} <ExternalLink size={12} />
            </button>
          </div>

          {file && (
            <div className="rck-row__line">
              <strong className="rck-file-name">{file.name}</strong>
              <span className="rck-muted">{fileDetails(file)}</span>
              {how && <span className="rck-how" data-how={how}>{HOW_LABELS[how]}</span>}
            </div>
          )}

          {row.notes.length > 0 && (
            <div className="rex-mod-row__notes">
              {row.notes.map((note, index) => <span key={`${note}-${index}`}>{note}</span>)}
            </div>
          )}
        </div>

        <div className="rex-mod-row__decision rck-row__decision">
          {(row.options.length > 0 || selectedId !== null) && (
            <label className="rck-picker">
              <span className="rex-field-caption">Файл для рецепта</span>
              <select
                className="rex-select"
                data-testid="rck-file"
                value={selectedId === null ? '' : String(selectedId)}
                aria-label={`Файл для рецепта: ${row.mod}`}
                onChange={(event) => onPick(row.mod, event.target.value ? Number(event.target.value) : null)}
              >
                <option value="">
                  {selectedId !== null ? 'Отменить выбор' : row.file ? 'Как найдено' : 'Выберите файл…'}
                </option>
                {selectedId !== null && !picked && <option value={String(selectedId)}>Выбранный файл №{selectedId}</option>}
                {row.options.map((item) => (
                  <option key={item.fileId} value={String(item.fileId)}>{item.name} · {fileDetails(item)}</option>
                ))}
              </select>
            </label>
          )}

          {suggested !== null && (
            <button
              type="button"
              className="rex-button rex-button--secondary rex-button--small"
              data-testid="rck-suggested"
              title={suggestedFile ? `${suggestedFile.name} · ${fileDetails(suggestedFile)}` : undefined}
              onClick={() => onPick(row.mod, suggested)}
            >
              Взять предложенный{suggestedFile?.version ? `: ${suggestedFile.version}` : ''}
            </button>
          )}

          {NEEDS_STATES.includes(row.state) && (
            <button
              type="button"
              className="rex-button rex-button--subtle rex-button--small"
              data-testid="rck-leave-out"
              onClick={() => onLeaveOut(row.mod)}
            >
              Не включать в рецепт
            </button>
          )}
        </div>
      </div>
    </article>
  );
}
