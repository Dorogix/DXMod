// «Рецепты» D4 «Сверка с автором»: the recipe's mods in this build against the author's prints, and what to build
// again. Read-only. Component by ChatGPT (brief 53), wired and fixed by the lead.
import { useEffect, useMemo, useRef, useState } from 'react';
import { AlertTriangle, Loader2, RefreshCw, Search, ShieldCheck } from 'lucide-react';
import { api } from '../../api';
import type {
  RecipeVerify as RecipeVerifyData,
  RecipeVerifyState,
} from '../../api/contract';
import { plural } from '../../format';
import { GeneratorRegen } from '../Regen';
import '../../RecipeVerify.css';

type Filter = 'all' | RecipeVerifyState;

type VerifyTask = {
  title: string;
  progress: number | null;
  detail: string | null;
};

const STATE_LABELS: Record<RecipeVerifyState, string> = {
  same: 'Совпадает',
  differs: 'Отличается',
  'no-print': 'Без отпечатка',
  absent: 'Ещё нет',
};

const STATE_ORDER: RecipeVerifyState[] = ['same', 'differs', 'no-print', 'absent'];

/** Tools «Автоперегенерация» opens with their settings (no unattended «Пересобрать»). */
const LONG_TOOLS: string[] = ['texgen', 'dyndolod', 'xlodgen', 'synthesis'];

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function numberText(value: number) {
  return value.toLocaleString('ru-RU');
}

export function RecipeVerify({
  path,
  profile,
  onShowMod,
}: {
  path: string;
  profile: string;
  onShowMod: (modFolder: string) => void;
}) {
  const requestRef = useRef(0);
  const pathRef = useRef(path);
  pathRef.current = path;

  const [result, setResult] = useState<RecipeVerifyData | null>(null);
  const [loading, setLoading] = useState(false);
  const [task, setTask] = useState<VerifyTask | null>(null);
  const [error, setError] = useState('');
  const [filter, setFilter] = useState<Filter>('differs');
  const [search, setSearch] = useState('');
  const [visible, setVisible] = useState(100);

  useEffect(() => {
    requestRef.current += 1;
    setResult(null);
    setLoading(false);
    setTask(null);
    setError('');
    setFilter('differs');
    setSearch('');
    setVisible(100);

    return () => {
      requestRef.current += 1;
    };
  }, [path]);

  useEffect(() => api.onTasks((tasks) => {
    const active = tasks.find((item) => item.id === 'recipe-verify' && item.outcome === null);
    setTask(active ? { title: active.title, progress: active.progress, detail: active.detail } : null);
  }), []);

  async function runVerify() {
    const requestId = ++requestRef.current;
    const requestedPath = path;

    setLoading(true);
    setError('');

    try {
      const data = await api.verifyRecipeInstall(requestedPath);
      if (requestId !== requestRef.current || pathRef.current !== requestedPath) return;

      setResult(data);
      setFilter(data.rows.some((row) => row.state === 'differs') ? 'differs' : 'all');
      setVisible(100);
    } catch (reason) {
      if (requestId === requestRef.current && pathRef.current === requestedPath) {
        setError(errorMessage(reason));
      }
    } finally {
      if (requestId === requestRef.current && pathRef.current === requestedPath) {
        setLoading(false);
      }
    }
  }

  const rows = useMemo(() => result?.rows ?? [], [result]);

  const filteredRows = useMemo(() => {
    const query = search.trim().toLocaleLowerCase('ru-RU');
    return rows.filter((row) => {
      if (filter !== 'all' && row.state !== filter) return false;
      if (!query) return true;
      return row.name.toLocaleLowerCase('ru-RU').includes(query)
        || (row.folder?.toLocaleLowerCase('ru-RU').includes(query) ?? false);
    });
  }, [rows, filter, search]);

  const shownRows = filteredRows.slice(0, visible);

  function countFor(state: RecipeVerifyState): number {
    return result?.counts.find((item) => item.state === state)?.mods ?? 0;
  }

  function toggleChip(state: RecipeVerifyState) {
    setFilter((current) => (current === state ? 'all' : state));
    setVisible(100);
  }

  const progress = task?.progress == null ? null : Math.max(0, Math.min(1, task.progress));

  return (
    <div className="rvf-root" data-testid="rvf-root">
      <section className="rex-card rvf-intro">
        <div className="rvf-intro__copy">
          <div className="rex-eyebrow">Проверка рецепта</div>
          <h3>Сверка с автором</h3>
          <p>
            Сравнить файлы модов с тем, что было у автора рецепта. Только чтение — сборка не меняется.
          </p>
        </div>

        {!result && (
          <button
            type="button"
            className="rex-button rex-button--primary rvf-run"
            data-testid="rvf-run"
            disabled={loading || !path}
            onClick={() => void runVerify()}
          >
            {loading ? <Loader2 className="rex-spinner" size={15} /> : <ShieldCheck size={15} />}
            {loading ? 'Сверяю…' : 'Сверить с автором'}
          </button>
        )}

        {loading && (
          <div className="rex-export-progress rvf-progress" data-testid="rvf-progress" aria-live="polite">
            <div className="rex-export-progress__heading">
              <span className="rex-spinner"><Loader2 size={17} /></span>
              <div>
                <strong>{task?.title || 'Сверка с автором'}</strong>
                {task?.detail && <span>{task.detail}</span>}
              </div>
            </div>
            <div className={`rex-progress${progress === null ? ' rex-progress--indeterminate' : ''}`}>
              <div className="rex-progress__track">
                <div
                  className="rex-progress__value"
                  style={progress === null ? undefined : { width: `${progress * 100}%` }}
                />
              </div>
              <span className="rex-progress__label">
                {progress === null ? 'Выполняется' : `${Math.round(progress * 100)}%`}
              </span>
            </div>
          </div>
        )}
      </section>

      {error && (
        <div className="rex-error-card" data-testid="rvf-error" role="alert">
          <AlertTriangle size={19} />
          <div>
            <strong>Сверка не удалась</strong>
            <p>{error}</p>
            <button
              type="button"
              className="rex-button rex-button--secondary rex-button--small"
              disabled={loading}
              onClick={() => void runVerify()}
            >
              <RefreshCw size={14} /> Повторить
            </button>
          </div>
        </div>
      )}

      {result && (
        <>
          <section className="rex-card rvf-summary-card" data-testid="rvf-summary">
            <div className="rvf-summary-head">
              <div>
                <div className="rex-eyebrow">Результат сверки</div>
                <strong className="rvf-summary-title">Профиль: {result.profile || profile}</strong>
              </div>
              <button
                type="button"
                className="rex-button rex-button--secondary rex-button--small"
                data-testid="rvf-again"
                disabled={loading}
                onClick={() => void runVerify()}
              >
                <RefreshCw size={14} /> Сверить заново
              </button>
            </div>

            <div className="rex-decision-chips">
              {STATE_ORDER.map((state) => {
                const count = countFor(state);
                if (!count) return null;
                return (
                  <button
                    type="button"
                    key={state}
                    className={`rex-decision-chip rvf-chip${filter === state ? ' rvf-chip-active' : ''}`}
                    data-testid="rvf-chip"
                    data-state={state}
                    aria-pressed={filter === state}
                    onClick={() => toggleChip(state)}
                  >
                    <span className="rvf-state-dot" data-state={state} aria-hidden="true" />
                    <span className="rex-decision-chip__name">{STATE_LABELS[state]}</span>
                    <strong>{numberText(count)}</strong>
                  </button>
                );
              })}
            </div>

            <div className="rvf-files" data-testid="rvf-files">
              Проверено файлов: {numberText(result.files.checked)} · нет: {numberText(result.files.missing)}
              {' · '}другой размер: {numberText(result.files.sized)} · лишних: {numberText(result.files.extra)}
            </div>
          </section>

          {result.warnings.length > 0 && (
            <section className="rex-warnings" aria-label="Предупреждения">
              <div className="rex-warnings__heading">
                <AlertTriangle size={17} />
                <span>Что отличается</span>
              </div>
              <div className="rex-warnings__list">
                {result.warnings.map((warning, index) => (
                  <div className="rex-warning rex-warning--warning" key={`${index}-${warning}`}>
                    <span className="rex-warning__dot" />
                    <span>{warning}</span>
                  </div>
                ))}
              </div>
            </section>
          )}

          <section className="rex-card rvf-list-card">
            <div className="rex-list-toolbar">
              <div className="rex-list-toolbar__title">
                <div>
                  <h3>Моды</h3>
                  <span>{numberText(filteredRows.length)} {plural(filteredRows.length, 'мод', 'мода', 'модов')}</span>
                </div>
              </div>

              <div className="rex-list-filters">
                <label className="rex-search">
                  <Search size={16} />
                  <input
                    data-testid="rvf-search"
                    type="search"
                    value={search}
                    placeholder="Поиск мода…"
                    aria-label="Поиск мода"
                    onChange={(event) => {
                      setSearch(event.currentTarget.value);
                      setVisible(100);
                    }}
                  />
                </label>
                <select
                  className="rex-select rex-filter-select"
                  data-testid="rvf-filter"
                  aria-label="Какие моды показать"
                  value={filter}
                  onChange={(event) => {
                    setFilter(event.currentTarget.value as Filter);
                    setVisible(100);
                  }}
                >
                  <option value="differs">Отличаются</option>
                  <option value="all">Все</option>
                  <option value="same">Совпадает</option>
                  <option value="no-print">Без отпечатка</option>
                  <option value="absent">Ещё нет</option>
                </select>
              </div>
            </div>

            <div className="rex-mod-list" data-testid="rvf-list">
              {shownRows.map((row) => (
                <article
                  className="rex-mod-row rvf-row"
                  key={`${row.name}:${row.folder ?? ''}`}
                  data-testid="rvf-row"
                  data-name={row.name}
                  data-state={row.state}
                >
                  <div className="rvf-row__head">
                    {row.folder !== null ? (
                      <button
                        type="button"
                        className="rex-mod-row__name rvf-mod-button"
                        onClick={() => onShowMod(row.folder!)}
                        title="Показать в «Модах»"
                      >
                        {row.name}
                      </button>
                    ) : (
                      <span className="rex-mod-row__name rvf-mod-name">{row.name}</span>
                    )}
                    <span className="rvf-state" data-state={row.state}>
                      <span className="rvf-state-dot" data-state={row.state} aria-hidden="true" />
                      {STATE_LABELS[row.state]}
                    </span>
                    {row.fomod && <span className="rvf-fomod">FOMOD</span>}
                  </div>

                  {row.folder !== null && row.folder !== row.name && (
                    <div className="rex-mod-row__meta rvf-folder">папка: {row.folder}</div>
                  )}

                  {row.state === 'differs' && (
                    <div className="rvf-diff">
                      {(row.missing > 0 || row.sized > 0 || row.extra > 0) && <div className="rex-mod-row__meta">
                        нет: {numberText(row.missing)} · размер: {numberText(row.sized)} · лишних: {numberText(row.extra)}
                      </div>}
                      {row.examples.length > 0 && (
                        <ul className="rvf-examples">
                          {row.examples.map((example, index) => (
                            <li key={`${index}-${example}`}><code>{example}</code></li>
                          ))}
                        </ul>
                      )}
                    </div>
                  )}

                  {row.notes.length > 0 && (
                    <div className="rex-mod-row__notes rvf-notes">
                      {row.notes.map((note, index) => <span key={`${index}-${note}`}>{note}</span>)}
                    </div>
                  )}
                </article>
              ))}

              {shownRows.length === 0 && (
                <div className="rex-empty-state">
                  {rows.length
                    ? (filter === 'differs' && !search ? 'Отличий нет: всё, что сверено, совпадает с автором.' : 'По этим условиям ничего не найдено.')
                    : 'В рецепте нет модов для сверки.'}
                </div>
              )}
            </div>

            {visible < filteredRows.length && (
              <button
                type="button"
                className="rex-button rex-button--load-more"
                data-testid="rvf-more"
                onClick={() => setVisible((current) => current + 100)}
              >
                Показать ещё ({numberText(filteredRows.length - visible)})
              </button>
            )}
          </section>

          {result.generators.length > 0 && (
            <section className="rex-card rvf-generators" data-testid="rvf-generators">
              <div className="rvf-section-heading">
                <div className="rex-eyebrow">После установки</div>
                <h3>Собрать заново</h3>
              </div>

              <div className="rvf-generator-list">
                {result.generators.map((generator) => (
                  <article
                    className="rvf-generator"
                    key={`${generator.tool}:${generator.label}`}
                    data-testid="rvf-generator"
                    data-tool={generator.tool}
                  >
                    <div className="rvf-generator__head">
                      <strong>{generator.label}</strong>
                      {!generator.regenTool && <span className="rvf-manual">Вручную</span>}
                    </div>

                    {generator.mods.length > 0 && (
                      <div className="rvf-generator__mods">
                        <span className="rex-field-caption">Папки вывода:</span>
                        <span>{generator.mods.join(' · ')}</span>
                      </div>
                    )}

                    {generator.note && <p className="rvf-generator__note">{generator.note}</p>}

                    {generator.regenTool && result.active && (
                      <div className="rvf-generator__regen">
                        <GeneratorRegen tool={generator.regenTool} onShowMod={onShowMod} />
                      </div>
                    )}

                    {generator.regenTool && !result.active && (
                      <div className="rex-info-note rvf-activate-note">
                        Сделайте профиль «{result.profile || profile}» активным — здесь появится
                        {LONG_TOOLS.includes(generator.regenTool) ? ' запуск с настройками.' : ' «Пересобрать».'}
                      </div>
                    )}
                  </article>
                ))}
              </div>
            </section>
          )}
        </>
      )}
    </div>
  );
}
