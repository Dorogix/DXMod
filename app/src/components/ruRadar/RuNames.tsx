import { useEffect, useMemo, useRef, useState, type ChangeEvent, type JSX } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ExternalLink,
  Languages,
  Loader2,
  RefreshCw,
  Search,
  Trash2,
} from 'lucide-react';
import { Modal } from '../Dialogs';
import type {
  InstallResult,
  RuNamesPlan,
  RuNamesState,
  RuRegression,
} from '../../api/contract';

type Phase = 'loading' | 'plan' | 'building' | 'success';
type PlanPlugin = RuNamesPlan['plugins'][number];

const TOOL_NAMES: Record<NonNullable<PlanPlugin['toolOutput']>, string> = {
  synthesis: 'Synthesis',
  dyndolod: 'DynDOLOD',
  eslifier: 'ESLifier',
};

function num(value: number): string {
  return value.toLocaleString('ru-RU');
}

function plural(value: number, one: string, few: string, many: string): string {
  const n = Math.abs(Math.trunc(value));

  if (n % 100 >= 11 && n % 100 <= 14) return many;

  const end = n % 10;

  if (end === 1) return one;
  if (end >= 2 && end <= 4) return few;

  return many;
}

function amount(value: number, one: string, few: string, many: string): string {
  return `${num(value)} ${plural(value, one, few, many)}`;
}

function localDate(value: string | null): string {
  if (!value) return 'дата неизвестна';

  const date = new Date(value);

  if (Number.isNaN(date.getTime())) return 'дата неизвестна';

  return date.toLocaleString('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    year: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function foldName(value: string): string {
  return value.toLowerCase();
}

function unique(values: string[]): string[] {
  return [...new Set(values)];
}

function sameItems(a: string[], b: string[]): boolean {
  return (
    a.length === b.length &&
    a.every((value, index) => value === b[index])
  );
}

export function RuNamesPanel(props: {
  names: RuNamesState | null;
  regressions: RuRegression[];
  writeBlocked: string | null;
  busy: boolean;
  onOpen: () => void;
  onRemove: () => void;
  onOpenDsdPage: () => void;
}): JSX.Element {
  const {
    names,
    regressions,
    writeBlocked,
    busy,
    onOpen,
    onRemove,
    onOpenDsdPage,
  } = props;

  const included = regressions.filter((item) => item.included);

  const records = included.reduce(
    (total, item) => total + item.records,
    0,
  );

  const disabled = Boolean(writeBlocked) || busy;
  const hasMod = Boolean(names?.mod);

  return (
    <section
      className="rr-nm-panel"
      aria-label="Русские названия через DSD"
    >
      <div className="rr-nm-panel__heading">
        <Languages size={19} aria-hidden="true" />
        <h2>Русские названия</h2>
      </div>

      {names === null ? (
        <p className="rr-nm-muted">
          Старое ядро: «Русские названия» ещё недоступны.
        </p>
      ) : !names.dsd.installed ? (
        <>
          <p>
            Нужен Dynamic String Distributor — SKSE-плагин,
            который меняет названия в игре.
          </p>

          <button
            type="button"
            className="button small-button rr-nm-button"
            onClick={onOpenDsdPage}
          >
            <ExternalLink size={15} aria-hidden="true" />
            Открыть DSD на Nexus
          </button>
        </>
      ) : !hasMod ? (
        regressions.length === 0 ? (
          <p className="rr-nm-muted">
            Английских названий поверх русских нет —
            возвращать нечего.
          </p>
        ) : (
          <>
            <p className="rr-nm-panel__key">
              Можно вернуть русские названия:{' '}
              {amount(records, 'запись', 'записи', 'записей')}{' '}
              в{' '}
              {amount(
                included.length,
                'плагине',
                'плагинах',
                'плагинах',
              )}.
            </p>

            <p className="rr-nm-muted">
              DXMod запишет их в файлы DSD — без нового плагина
              в порядке загрузки.
            </p>

            <div className="rr-nm-panel__actions">
              <button
                type="button"
                className="button primary small-button rr-nm-button"
                disabled={disabled}
                title={writeBlocked ?? undefined}
                onClick={onOpen}
              >
                Вернуть русские названия
              </button>
            </div>
          </>
        )
      ) : (
        <>
          {names.stale ? (
            <div
              className="rr-nm-notice rr-nm-notice--warning"
              role="status"
            >
              <AlertTriangle size={17} aria-hidden="true" />

              <div>
                <strong>Сборка изменилась</strong>

                <p>
                  {[
                    names.pending > 0
                      ? `новых английских названий: ${num(names.pending)}`
                      : null,
                    names.extra > 0
                      ? `лишних записей: ${num(names.extra)}`
                      : null,
                  ]
                    .filter(Boolean)
                    .join(' · ') || 'Нужно обновить файлы DSD.'}
                </p>
              </div>
            </div>
          ) : (
            <p className="rr-nm-panel__key">
              Русские названия возвращены:{' '}
              {amount(names.fixed, 'запись', 'записи', 'записей')}.
            </p>
          )}

          <div className="rr-nm-panel__meta">
            <span>Обновлено: {localDate(names.builtAt)}</span>

            <span>
              Записей в файлах DSD: {num(names.entries)}
            </span>

            {names.excluded.length > 0 && (
              <span>
                Не включено плагинов: {num(names.excluded.length)}
              </span>
            )}
          </div>

          {!names.enabled && (
            <p className="rr-nm-notice rr-nm-notice--warning">
              Мод «{names.mod}» выключен в списке модов —
              DSD его не читает.
            </p>
          )}

          <div className="rr-nm-panel__actions">
            <button
              type="button"
              className={`button ${
                names.stale ? 'primary ' : ''
              }small-button rr-nm-button`}
              disabled={disabled}
              title={writeBlocked ?? undefined}
              onClick={onOpen}
            >
              {names.stale && (
                <RefreshCw size={15} aria-hidden="true" />
              )}

              {names.stale
                ? 'Обновить русские названия'
                : 'Изменить'}
            </button>

            <button
              type="button"
              className="button small-button rr-nm-button"
              disabled={disabled}
              title={writeBlocked ?? undefined}
              onClick={onRemove}
            >
              {busy ? (
                <Loader2
                  size={15}
                  className="rr-nm-spin"
                  aria-hidden="true"
                />
              ) : (
                <Trash2 size={15} aria-hidden="true" />
              )}

              Убрать
            </button>
          </div>

          <p className="rr-nm-footnote">
            DSD меняет названия при запуске игры.
            Проверьте в игре 2–3 названия из списка ниже.
          </p>
        </>
      )}

      {names &&
        names.dsd.installed &&
        writeBlocked &&
        (hasMod || regressions.length > 0) && (
          <p className="rr-nm-blocked" role="status">
            {writeBlocked}
          </p>
        )}
    </section>
  );
}

export function RuNamesDialog(props: {
  initialExcluded: string[];
  exists: boolean;
  onPlan: (excluded: string[]) => Promise<RuNamesPlan>;
  onBuild: (excluded: string[]) => Promise<InstallResult>;
  onClose: () => void;
  onOpenDsdPage: () => void;
}): JSX.Element {
  const {
    initialExcluded,
    exists,
    onPlan,
    onBuild,
    onClose,
    onOpenDsdPage,
  } = props;

  const [phase, setPhase] = useState<Phase>('loading');

  const [excluded, setExcluded] = useState<string[]>(
    () => unique(initialExcluded),
  );

  const [plan, setPlan] = useState<RuNamesPlan | null>(null);
  const [filter, setFilter] = useState('');
  const [replanning, setReplanning] = useState(true);

  const [planError, setPlanError] = useState<string | null>(null);
  const [buildError, setBuildError] = useState<string | null>(null);

  const [result, setResult] = useState<InstallResult | null>(null);
  const [retry, setRetry] = useState(0);

  const requestSeq = useRef(0);
  const lastExcluded = useRef<string[] | null>(null);
  const mounted = useRef(false);

  const planHandler = useRef(onPlan);
  planHandler.current = onPlan;

  useEffect(() => {
    mounted.current = true;

    return () => {
      mounted.current = false;
      requestSeq.current++;
    };
  }, []);

  useEffect(() => {
    const previous = lastExcluded.current;

    const changed =
      previous !== null &&
      !sameItems(previous, excluded);

    lastExcluded.current = excluded;

    const seq = ++requestSeq.current;

    setReplanning(true);
    setPlanError(null);

    const timer = window.setTimeout(() => {
      void planHandler.current([...excluded])
        .then((next) => {
          if (!mounted.current || seq !== requestSeq.current) {
            return;
          }

          setPlan(next);
          setPlanError(null);
          setReplanning(false);
          setPhase('plan');
        })
        .catch((error: unknown) => {
          if (!mounted.current || seq !== requestSeq.current) {
            return;
          }

          setPlanError(
            `Не удалось подготовить план: ${message(error)}`,
          );

          setReplanning(false);
          setPhase('plan');
        });
    }, changed ? 400 : 0);

    return () => {
      window.clearTimeout(timer);
      requestSeq.current++;
    };
  }, [excluded, retry]);

  // The core compares plugin names case-insensitively: so does the dialog.
  const excludedSet = useMemo(
    () => new Set(excluded.map(foldName)),
    [excluded],
  );

  const filtered = useMemo(() => {
    const query = filter.trim().toLocaleLowerCase('ru-RU');

    return (plan?.plugins ?? []).filter(
      (plugin) =>
        !query ||
        plugin.plugin.toLocaleLowerCase('ru-RU').includes(query) ||
        plugin.mod.toLocaleLowerCase('ru-RU').includes(query),
    );
  }, [plan, filter]);

  function changeSelection(next: string[]): void {
    if (!plan || phase !== 'plan') return;

    const ids = new Set(next.map(foldName));
    const inPlan = new Set(plan.plugins.map((plugin) => foldName(plugin.plugin)));

    // Plan order (the plan's spelling); unticked plugins this plan does not show (their mod is
    // off now) stay remembered.
    const ordered = unique([
      ...plan.plugins
        .map((plugin) => plugin.plugin)
        .filter((id) => ids.has(foldName(id))),
      ...next.filter((id) => !inPlan.has(foldName(id))),
    ]);

    if (sameItems(excluded, ordered)) return;

    requestSeq.current++;
    setReplanning(true);
    setPlanError(null);
    setExcluded(ordered);
  }

  function togglePlugin(plugin: string, checked: boolean): void {
    const rest = excluded.filter((id) => foldName(id) !== foldName(plugin));

    changeSelection(checked ? rest : [...rest, plugin]);
  }

  function retryPlan(): void {
    if (phase === 'building') return;

    requestSeq.current++;
    setReplanning(true);
    setPlanError(null);
    setRetry((value) => value + 1);
  }

  async function build(): Promise<void> {
    if (
      phase !== 'plan' ||
      replanning ||
      planError ||
      !plan ||
      plan.blocked ||
      (plan.entries <= 0 && !plan.exists)
    ) {
      return;
    }

    const inPlan = new Set(plan.plugins.map((plugin) => foldName(plugin.plugin)));
    const snapshot = unique([
      ...plan.plugins
        .filter((plugin) => excludedSet.has(foldName(plugin.plugin)))
        .map((plugin) => plugin.plugin),
      ...excluded.filter((id) => !inPlan.has(foldName(id))),
    ]);

    setBuildError(null);
    setPhase('building');

    try {
      const installed = await onBuild(snapshot);

      if (!mounted.current) return;

      setResult(installed);
      setPhase('success');
    } catch (error) {
      if (!mounted.current) return;

      setBuildError(
        `Не удалось записать файлы DSD: ${message(error)}`,
      );

      setPhase('plan');
    }
  }

  const close = () => {
    if (phase !== 'building') {
      onClose();
    }
  };

  return (
    <Modal
      title={
        exists
          ? 'Обновить русские названия'
          : 'Вернуть русские названия'
      }
      subtitle="Через Dynamic String Distributor — без нового плагина"
      wide
      onClose={close}
    >
      <div className="rr-nm-dialog">
        {phase === 'loading' && (
          <div
            className="rr-nm-loading"
            role="status"
            aria-live="polite"
          >
            <Loader2
              className="rr-nm-spin"
              size={19}
              aria-hidden="true"
            />

            Готовим план русских названий…
          </div>
        )}

        {phase === 'building' && (
          <div
            className="rr-nm-loading"
            role="status"
            aria-live="polite"
          >
            <Loader2
              className="rr-nm-spin"
              size={21}
              aria-hidden="true"
            />

            <div>
              <strong>Записываю файлы DSD…</strong>

              <p>
                Файлы мода обновляются. Не закрывайте окно.
              </p>
            </div>
          </div>
        )}

        {phase === 'success' && result && (
          <div className="rr-nm-success" role="status">
            <div className="rr-nm-success__heading">
              <CheckCircle2 size={23} aria-hidden="true" />

              <h3>
                Готово:{' '}
                {amount(
                  result.files,
                  'файл',
                  'файла',
                  'файлов',
                )}{' '}
                DSD в моде «{result.modName}»
              </h3>
            </div>

            {result.placement && (
              <p>Расположение: {result.placement}</p>
            )}

            {result.backup && (
              <p>
                Резервная копия списков: {result.backup}
              </p>
            )}

            <p>
              Проверьте в игре 2–3 названия из списка —
              DSD применяет их при запуске игры.
            </p>

            <div className="rr-nm-actions rr-nm-actions--end">
              <button
                type="button"
                className="button primary small-button"
                onClick={onClose}
              >
                Закрыть
              </button>
            </div>
          </div>
        )}

        {phase === 'plan' && (
          <>
            {replanning && (
              <div
                className="rr-nm-replanning"
                role="status"
                aria-live="polite"
              >
                <Loader2
                  size={15}
                  className="rr-nm-spin"
                  aria-hidden="true"
                />

                Пересчитываю…
              </div>
            )}

            {planError && (
              <div
                className="rr-nm-error"
                role="alert"
                aria-live="assertive"
              >
                <AlertTriangle
                  size={17}
                  aria-hidden="true"
                />

                <span>{planError}</span>

                <button
                  type="button"
                  className="button small-button"
                  onClick={retryPlan}
                  disabled={replanning}
                >
                  Повторить
                </button>
              </div>
            )}

            {plan ? (
              <>
                <section
                  className="rr-nm-summary"
                  aria-label="Сводка плана"
                >
                  <p className="rr-nm-summary__main">
                    Будет записано:{' '}
                    {amount(
                      plan.entries,
                      'запись',
                      'записи',
                      'записей',
                    )}{' '}
                    в{' '}
                    {amount(
                      plan.files,
                      'файле',
                      'файлах',
                      'файлах',
                    )}{' '}
                    DSD
                  </p>

                  <p>
                    Мод: <strong>{plan.mod}</strong>
                    {plan.exists
                      ? ' (будет обновлён)'
                      : ' (будет создан)'}
                  </p>

                  <p>
                    Dynamic String Distributor
                    {plan.dsd.version
                      ? ` ${plan.dsd.version}`
                      : ''}
                    {' '}— мод «{plan.dsd.mod ?? 'не найден'}»
                  </p>
                </section>

                {plan.blocked && (
                  <div
                    className="rr-nm-error"
                    role="alert"
                  >
                    <AlertTriangle
                      size={18}
                      aria-hidden="true"
                    />

                    <span>{plan.blocked}</span>

                    {!plan.dsd.installed && (
                      <button
                        type="button"
                        className="button small-button rr-nm-button"
                        onClick={onOpenDsdPage}
                      >
                        <ExternalLink
                          size={14}
                          aria-hidden="true"
                        />
                        Открыть DSD на Nexus
                      </button>
                    )}
                  </div>
                )}

                {plan.warnings.length > 0 && (
                  <section
                    className="rr-nm-messages rr-nm-messages--warning"
                    aria-label="Предупреждения"
                  >
                    <h3>Предупреждения</h3>

                    <ul>
                      {plan.warnings.map(
                        (warning, index) => (
                          <li key={`${index}-${warning}`}>
                            {warning}
                          </li>
                        ),
                      )}
                    </ul>
                  </section>
                )}

                {plan.skipped.length > 0 && (
                  <section
                    className="rr-nm-messages"
                    aria-label="Пропущенные записи"
                  >
                    <h3>Пропущено</h3>

                    <ul>
                      {plan.skipped.map(
                        (item, index) => (
                          <li
                            key={`${index}-${item.reason}`}
                          >
                            {item.reason} — {num(item.count)}
                          </li>
                        ),
                      )}
                    </ul>
                  </section>
                )}

                <section
                  className="rr-nm-plugins"
                  aria-label="Плагины для восстановления названий"
                >
                  <div className="rr-nm-plugins__header">
                    <h3>
                      Плагины ({num(plan.plugins.length)})
                    </h3>

                    <div className="rr-nm-actions">
                      <button
                        type="button"
                        className="button small-button"
                        onClick={() => changeSelection([])}
                        disabled={
                          replanning ||
                          excluded.length === 0
                        }
                      >
                        Отметить все
                      </button>

                      <button
                        type="button"
                        className="button small-button"
                        onClick={() =>
                          changeSelection([
                            // unticked plugins this plan does not show stay remembered
                            ...excluded,
                            ...plan.plugins.map(
                              (item) => item.plugin,
                            ),
                          ])
                        }
                        disabled={
                          replanning ||
                          plan.plugins.every(
                            (item) =>
                              excludedSet.has(foldName(item.plugin)),
                          )
                        }
                      >
                        Снять все
                      </button>
                    </div>
                  </div>

                  <label className="rr-nm-search">
                    <Search size={15} aria-hidden="true" />

                    <input
                      type="search"
                      value={filter}
                      onChange={(
                        event: ChangeEvent<HTMLInputElement>,
                      ) => setFilter(event.target.value)}
                      placeholder="Найти плагин"
                      aria-label="Найти плагин"
                    />
                  </label>

                  <div
                    className="rr-nm-plugin-list"
                    role="group"
                    aria-label="Выбор плагинов"
                  >
                    {filtered.length === 0 ? (
                      <p className="rr-nm-empty">
                        Ничего не найдено.
                      </p>
                    ) : (
                      filtered.map((item) => (
                        <article
                          className="rr-nm-plugin"
                          key={item.plugin}
                        >
                          <div className="rr-nm-plugin__top">
                            <label className="rr-nm-plugin__select">
                              <input
                                type="checkbox"
                                checked={
                                  !excludedSet.has(foldName(item.plugin))
                                }
                                onChange={(
                                  event: ChangeEvent<HTMLInputElement>,
                                ) =>
                                  togglePlugin(
                                    item.plugin,
                                    event.target.checked,
                                  )
                                }
                              />

                              <strong>{item.plugin}</strong>
                            </label>

                            <span className="rr-nm-plugin__count">
                              {amount(
                                item.records,
                                'запись',
                                'записи',
                                'записей',
                              )}
                            </span>
                          </div>

                          <p className="rr-nm-plugin__mod">
                            Мод: {item.mod}
                          </p>

                          {(item.byType.length > 0 ||
                            item.toolOutput) && (
                            <div className="rr-nm-plugin__tags">
                              {item.byType.map(
                                (type, index) => (
                                  <span
                                    className="rr-nm-chip"
                                    key={`${type.type}-${index}`}
                                  >
                                    {type.label}{' '}
                                    {num(type.count)}
                                  </span>
                                ),
                              )}

                              {item.toolOutput && (
                                <span className="rr-nm-chip rr-nm-chip--tool">
                                  вывод{' '}
                                  {TOOL_NAMES[item.toolOutput]}
                                </span>
                              )}
                            </div>
                          )}

                          {item.examples.length > 0 && (
                            <ul className="rr-nm-examples">
                              {item.examples
                                .slice(0, 3)
                                .map((example, index) => (
                                  <li
                                    key={`${index}-${example.english}`}
                                  >
                                    {example.english} →{' '}
                                    {example.russian}{' '}
                                    <span>
                                      (из {example.russianFrom})
                                    </span>
                                  </li>
                                ))}
                            </ul>
                          )}
                        </article>
                      ))
                    )}
                  </div>
                </section>

                {buildError && (
                  <div
                    className="rr-nm-error"
                    role="alert"
                    aria-live="assertive"
                  >
                    <AlertTriangle
                      size={17}
                      aria-hidden="true"
                    />

                    {buildError}
                  </div>
                )}

                <footer className="rr-nm-actions rr-nm-actions--end rr-nm-dialog__footer">
                  <button
                    type="button"
                    className="button small-button"
                    onClick={close}
                  >
                    Отмена
                  </button>

                  <button
                    type="button"
                    className="button primary small-button rr-nm-button"
                    disabled={
                      replanning ||
                      Boolean(planError) ||
                      Boolean(plan.blocked) ||
                      (plan.entries === 0 && !plan.exists)
                    }
                    onClick={() => void build()}
                  >
                    {exists
                      ? 'Обновить названия'
                      : 'Вернуть названия'}
                  </button>
                </footer>
              </>
            ) : (
              <div className="rr-nm-actions rr-nm-actions--end">
                <button
                  type="button"
                  className="button small-button"
                  onClick={close}
                >
                  Отмена
                </button>
              </div>
            )}
          </>
        )}
      </div>
    </Modal>
  );
}

export function RuNamesTag(props: {
  regression: RuRegression;
  names: RuNamesState | null;
}): JSX.Element | null {
  const { regression, names } = props;

  if (!names?.mod) return null;

  if (!regression.included) {
    return (
      <span className="rr-nm-tag">
        Не включено
      </span>
    );
  }

  if (regression.fixed >= regression.records) {
    return (
      <span className="rr-nm-tag rr-nm-tag--good">
        Возвращено через DSD
      </span>
    );
  }

  if (regression.fixed > 0) {
    return (
      <span className="rr-nm-tag">
        Возвращено {num(regression.fixed)} из{' '}
        {num(regression.records)}
      </span>
    );
  }

  return (
    <span className="rr-nm-tag rr-nm-tag--warning">
      Ещё не возвращено
    </span>
  );
}
