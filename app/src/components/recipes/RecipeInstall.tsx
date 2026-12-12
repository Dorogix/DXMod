// «Рецепты» D1 «План установки» (recipes-design.md §5 D): a .dxrecipe laid against this build. Offline;
// nothing is installed or downloaded here (D2, D3). Component by ChatGPT (brief 51), wired by the lead.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertCircle,
  Archive,
  CheckCircle2,
  CloudDownload,
  Cpu,
  ExternalLink,
  FileQuestion,
  FolderOpen,
  Gamepad2,
  Hand,
  Loader2,
  Minus,
  Package,
  Search,
  Wand2,
} from 'lucide-react';
import { api } from '../../api';
import type {
  RecipeInstallAction,
  RecipeInstallPlan,
  RecipeInstallRow,
  TaskInfo,
} from '../../api/contract';
import { plural } from '../../format';
import '../../RecipeInstall.css';
import { RecipeInstallRun } from './RecipeInstallRun';

type Draft = { path: string; profileName: string };
type Filter = 'attention' | 'all' | RecipeInstallAction;

const draftCache = new Map<string, Draft>();

function readDraft(key: string): Draft | null {
  const cached = draftCache.get(key);
  if (cached) return cached;

  try {
    const raw = localStorage.getItem(`dx-recipe-install:${key}`);
    if (!raw) return null;
    const value = JSON.parse(raw) as Partial<Draft>;
    if (typeof value.path !== 'string' || !value.path) return null;

    const draft = {
      path: value.path,
      profileName: typeof value.profileName === 'string' ? value.profileName : '',
    };
    draftCache.set(key, draft);
    return draft;
  } catch {
    return null;
  }
}

function saveDraft(key: string, draft: Draft) {
  draftCache.set(key, draft);
  try {
    localStorage.setItem(`dx-recipe-install:${key}`, JSON.stringify(draft));
  } catch {
    // Хранилище может быть недоступно или переполнено.
  }
}

const ACTION_LABELS: Record<RecipeInstallAction, string> = {
  have: 'Уже есть',
  install: 'Из Загрузок',
  download: 'Скачать с Nexus',
  choose: 'Выбрать файл',
  manual: 'Вручную',
  bundled: 'В рецепте',
  generate: 'Пересобрать',
  game: 'Часть игры',
  dxmod: 'Сделает DXMod',
  missing: 'Нет в сборке',
  separator: 'Раздел',
};

const ACTION_ORDER: RecipeInstallAction[] = [
  'have', 'install', 'download', 'choose', 'manual', 'bundled',
  'generate', 'game', 'dxmod', 'missing',
];

function isAttention(row: RecipeInstallRow) {
  return row.renamed || ['missing', 'choose', 'manual'].includes(row.action);
}

function errorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error || 'Неизвестная ошибка');
}

function numberText(value: number) {
  return Math.round(value).toLocaleString('ru-RU');
}

function counted(value: number, one: string, few: string, many: string) {
  return `${numberText(value)} ${plural(value, one, few, many)}`;
}

function formatBytes(value: number | null) {
  if (value === null) return null;
  if (value < 1024) return `${numberText(value)} Б`;

  const units = ['КБ', 'МБ', 'ГБ', 'ТБ'];
  let size = value / 1024;
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  return `${size.toLocaleString('ru-RU', { maximumFractionDigits: 1 })} ${units[unit]}`;
}

/** As the core's `duration_text`: under a minute, else minutes rounded up; no «0 мин». */
function formatDuration(seconds: number) {
  const s = Math.max(0, seconds);
  if (s < 60) return 'меньше минуты';
  const minutes = Math.ceil(s / 60);
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  if (!hours) return `около ${rest} мин`;
  return rest ? `около ${numberText(hours)} ч ${rest} мин` : `около ${numberText(hours)} ч`;
}

function formatDate(value: string) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return date.toLocaleDateString('ru-RU', { day: '2-digit', month: '2-digit', year: 'numeric' });
}

/** A warning about what is absent or lost reads red; «нет» only as a word (not inside «интернет»). */
function warningIsDanger(text: string) {
  return /(^|[^а-яё])нет([^а-яё]|$)|не\s*хват|отсутств|удал/i.test(text);
}

function ActionIcon({ action }: { action: RecipeInstallAction }) {
  const props = { size: 14, strokeWidth: 2 };
  switch (action) {
    case 'have': return <CheckCircle2 {...props} />;
    case 'install': return <Archive {...props} />;
    case 'download': return <CloudDownload {...props} />;
    case 'choose': return <FileQuestion {...props} />;
    case 'manual': return <Hand {...props} />;
    case 'bundled': return <Package {...props} />;
    case 'generate': return <Wand2 {...props} />;
    case 'game': return <Gamepad2 {...props} />;
    case 'dxmod': return <Cpu {...props} />;
    case 'missing': return <AlertCircle {...props} />;
    default: return <Minus {...props} />;
  }
}

function ActionMark({ action }: { action: RecipeInstallAction }) {
  return (
    <span className={`rin-action rin-action--${action}`}>
      <ActionIcon action={action} />
      <span>{ACTION_LABELS[action]}</span>
    </span>
  );
}

/** Hand-overs from «Коллекция Nexus» already opened (see `openPath`). */
const openedRecipeNonces = new Set<number>();

export function RecipeInstall({
  draftKey,
  onShowMod,
  openPath,
}: {
  draftKey: string;
  onShowMod: (modFolder: string) => void;
  /** «Коллекции Nexus» E1: a recipe made from a collection, opened as if picked (a new nonce opens it again). */
  openPath?: { path: string; nonce: number } | null;
}) {
  const [path, setPath] = useState('');
  const [profileName, setProfileName] = useState('');
  const [profileRevision, setProfileRevision] = useState(0);
  const [plan, setPlan] = useState<RecipeInstallPlan | null>(null);
  const [loading, setLoading] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [picking, setPicking] = useState(false);
  const [error, setError] = useState('');
  const [task, setTask] = useState<TaskInfo | null>(null);
  const [filter, setFilter] = useState<Filter>('attention');
  const [search, setSearch] = useState('');
  const [limit, setLimit] = useState(100);
  const [linkError, setLinkError] = useState<{ key: string; message: string } | null>(null);

  const requestRef = useRef(0);
  const mountedRef = useRef(false);
  const planRef = useRef<RecipeInstallPlan | null>(null);
  const filterTouchedRef = useRef(false);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      requestRef.current += 1;
    };
  }, []);

  useEffect(() => api.onTasks((tasks) => {
    setTask(tasks.find((item) => item.id === 'recipe-open' && item.outcome === null) ?? null);
  }), []);

  const loadPlan = useCallback(async (
    nextPath: string,
    nextProfileName: string,
    clearPrevious: boolean,
  ) => {
    const requestId = ++requestRef.current;
    const keepPrevious = !clearPrevious && Boolean(planRef.current);

    if (clearPrevious) {
      planRef.current = null;
      setPlan(null);
    }

    setError('');
    setLoading(!keepPrevious);
    setUpdating(keepPrevious);

    try {
      const result = await api.planRecipeInstall({
        path: nextPath,
        profileName: nextProfileName,
      });

      if (!mountedRef.current || requestId !== requestRef.current) return;

      planRef.current = result;
      setPlan(result);
      setLoading(false);
      setUpdating(false);

      if (clearPrevious && !nextProfileName.trim() && result.profile.name) {
        setProfileName(result.profile.name);
        setProfileRevision(0);
        saveDraft(draftKey, { path: nextPath, profileName: result.profile.name });
      }

      if (!filterTouchedRef.current) {
        setFilter(result.rows.some(isAttention) ? 'attention' : 'all');
      }
    } catch (reason) {
      if (!mountedRef.current || requestId !== requestRef.current) return;
      setError(errorMessage(reason));
      setLoading(false);
      setUpdating(false);
    }
  }, [draftKey]);

  useEffect(() => {
    const saved = readDraft(draftKey);

    planRef.current = null;
    filterTouchedRef.current = false;
    setPath(saved?.path ?? '');
    setProfileName(saved?.profileName ?? '');
    setProfileRevision(0);
    setPlan(null);
    setLoading(false);
    setUpdating(false);
    setError('');
    setFilter('attention');
    setSearch('');
    setLimit(100);
    setLinkError(null);

    if (saved?.path) {
      void loadPlan(saved.path, saved.profileName, true);
    }

    return () => {
      requestRef.current += 1;
    };
  }, [draftKey, loadPlan]);

  useEffect(() => {
    if (!path || profileRevision === 0) return;

    const timer = window.setTimeout(() => {
      saveDraft(draftKey, { path, profileName });
      void loadPlan(path, profileName, false);
    }, 300);

    return () => window.clearTimeout(timer);
  }, [draftKey, loadPlan, path, profileName, profileRevision]);

  const openRecipe = useCallback(async () => {
    setPicking(true);
    try {
      const selectedPath = await api.pickRecipeFile();
      if (!selectedPath) return;

      setPath(selectedPath);
      setProfileName('');
      setProfileRevision(0);
      setPlan(null);
      planRef.current = null;
      setError('');
      setSearch('');
      setLimit(100);
      setFilter('attention');
      filterTouchedRef.current = false;
      setLinkError(null);
      saveDraft(draftKey, { path: selectedPath, profileName: '' });
      void loadPlan(selectedPath, '', true);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setPicking(false);
    }
  }, [draftKey, loadPlan]);

  // «Коллекции Nexus» E1: the recipe the collection became, opened like a picked file — once per hand-over (the nonce is
  // remembered outside the component: «Рецепты» is mounted again on every visit and must not reopen it over the user's choice).
  useEffect(() => {
    if (!openPath || openedRecipeNonces.has(openPath.nonce)) return;
    openedRecipeNonces.add(openPath.nonce);
    setPath(openPath.path);
    setProfileName('');
    setProfileRevision(0);
    setPlan(null);
    planRef.current = null;
    setError('');
    setSearch('');
    setLimit(100);
    setFilter('attention');
    filterTouchedRef.current = false;
    setLinkError(null);
    saveDraft(draftKey, { path: openPath.path, profileName: '' });
    void loadPlan(openPath.path, '', true);
  }, [openPath, draftKey, loadPlan]);

  const handleProfileChange = (value: string) => {
    setProfileName(value);
    setProfileRevision((revision) => revision + 1);
    if (path) saveDraft(draftKey, { path, profileName: value });
  };

  const openNexus = async (modId: number, key: string) => {
    setLinkError(null);
    try {
      await api.openNexusPage(modId, true);
    } catch (reason) {
      setLinkError({ key, message: errorMessage(reason) });
    }
  };

  const openLink = async (url: string, key: string) => {
    setLinkError(null);
    try {
      await api.openRecipeLink(url);
    } catch (reason) {
      setLinkError({ key, message: errorMessage(reason) });
    }
  };

  const rows = useMemo(() => plan?.rows ?? [], [plan]);
  const modRows = useMemo(() => rows.filter((row) => row.action !== 'separator'), [rows]);
  const totalMods = modRows.length;
  const progress = task?.progress == null
    ? null
    : Math.max(0, Math.min(100, Math.round(task.progress * 100)));

  const filteredRows = useMemo(() => {
    const query = search.trim().toLocaleLowerCase('ru-RU');

    return rows.filter((row) => {
      if (row.action === 'separator') {
        return filter === 'all' && !query;
      }

      if (filter === 'attention' && !isAttention(row)) return false;
      if (filter !== 'attention' && filter !== 'all' && row.action !== filter) return false;
      if (!query) return true;

      return [
        row.name,
        row.folder,
        row.nexus?.pageName ?? '',
      ].some((value) => value.toLocaleLowerCase('ru-RU').includes(query));
    });
  }, [filter, rows, search]);

  const visibleRows = filteredRows.slice(0, limit);
  // The download's size and time as the core says them: nothing known — no size and no time.
  const download = plan?.download;
  const downloadSize = !download || download.files === 0 ? ''
    : download.bytes === 0
      ? (download.unknown >= download.files ? ', размер неизвестен' : `, без размера: ${numberText(download.unknown)}`)
      : `, ${download.unknown > 0 ? 'не меньше ' : ''}${formatBytes(download.bytes)}${download.unknown > 0 ? ` (без размера: ${numberText(download.unknown)})` : ''}`;
  const downloadTime = !download || download.bytes === 0 ? null
    : download.unknown === 0 ? formatDuration(download.freeSeconds)
      : download.freeSeconds >= 60 ? formatDuration(download.freeSeconds).replace(/^около /, 'не меньше ') : null;
  const hasMore = filteredRows.length > visibleRows.length;
  const hasMods = totalMods > 0;

  const handleFilterChange = (value: Filter) => {
    filterTouchedRef.current = true;
    setFilter(value);
    setLimit(100);
  };

  const handleSearchChange = (value: string) => {
    setSearch(value);
    setLimit(100);
  };

  const renderRow = (row: RecipeInstallRow, index: number) => {
    const rowKey = `${row.action}:${row.name}:${index}`;
    const nexus = row.nexus;

    if (row.action === 'separator') {
      return (
        <div className="rin-separator" key={rowKey}>
          {row.section || row.name}
        </div>
      );
    }

    return (
      <article
        className="rex-mod-row rin-row"
        data-testid="rin-row"
        data-name={row.name}
        data-action={row.action}
        key={rowKey}
      >
        <div className="rex-mod-row__main">
          <div className="rin-row-content">
            {row.action === 'have' ? (
              <button
                type="button"
                className="rex-mod-row__name rin-name-button"
                onClick={() => onShowMod(row.folder)}
              >
                {row.name}
              </button>
            ) : (
              <div className="rex-mod-row__name">{row.name}</div>
            )}

            <div className="rex-mod-row__meta">
              {row.section && <span>{row.section}</span>}
              <span>{row.enabled ? 'Включён' : 'Отключён'}</span>
            </div>

            {row.renamed && (
              <div className="rin-row-note">Встанет рядом: {row.folder}</div>
            )}

            {nexus && (
              <div className="rex-nexus-meta">
                <button
                  type="button"
                  className="rex-text-button"
                  data-testid="rin-page"
                  onClick={() => void openNexus(nexus.modId, rowKey)}
                >
                  {nexus.pageName || `Страница Nexus #${nexus.modId}`}
                  <ExternalLink size={12} />
                </button>
                {nexus.version && <span>Версия: {nexus.version}</span>}
                {nexus.fileName && <span>Файл: {nexus.fileName}</span>}
                {nexus.state === 'archived' && <span>у автора: в архиве</span>}
                {nexus.state && ['removed', 'not-found', 'page-gone'].includes(nexus.state) && (
                  <span>у автора: не найден</span>
                )}
                {nexus.state === 'old' && <span>у автора: старая версия</span>}
              </div>
            )}

            {row.archive && (
              <div className="rin-row-note">Архив в Загрузках: {row.archive}</div>
            )}

            <div className="rex-mod-row__badges">
              {row.bytes !== null && <span>скачать {formatBytes(row.bytes)}</span>}
              {row.installedBytes !== null && <span>место {formatBytes(row.installedBytes)}</span>}
              {row.fomod && <span>Выбор FOMOD из рецепта</span>}
            </div>

            {row.instructions && (
              <div className="rin-row-instructions" data-testid="rin-instructions">
                <strong>Указания автора:</strong> {row.instructions}
              </div>
            )}

            {row.url && (
              <div className="rin-row-link">
                <button
                  type="button"
                  className="rex-text-button"
                  data-testid="rin-link"
                  onClick={() => void openLink(row.url!, rowKey)}
                >
                  Открыть ссылку <ExternalLink size={12} />
                </button>
              </div>
            )}

            {linkError?.key === rowKey && (
              <div className="rin-link-error" role="alert">{linkError.message}</div>
            )}

            {row.notes.length > 0 && (
              <div className="rex-mod-row__notes">
                {row.notes.map((note, noteIndex) => <div key={noteIndex}>{note}</div>)}
              </div>
            )}
          </div>

          <div className="rex-mod-row__decision">
            <ActionMark action={row.action} />
          </div>
        </div>
      </article>
    );
  };

  return (
    <div className="rex-root rin-root" data-testid="rin-root">
      {!path && !loading && (
        <section className="rex-card rin-empty-card">
          <FolderOpen size={30} />
          <h3>Откройте рецепт DXMod</h3>
          <p>Выберите файл .dxrecipe, чтобы посмотреть план установки и сверить его с этой сборкой. Сборка не меняется.</p>
          <button
            type="button"
            className="rex-button rex-button--primary"
            data-testid="rin-open"
            onClick={() => void openRecipe()}
            disabled={picking}
          >
            {picking ? <Loader2 className="rex-spinner" size={16} /> : <FolderOpen size={16} />}
            Открыть рецепт…
          </button>
        </section>
      )}

      {loading && (
        <section className="rex-export-progress rin-progress" data-testid="rin-progress" aria-live="polite">
          <div className="rex-export-progress__heading">
            <Loader2 className="rex-spinner" size={16} />
            <span>{task?.title || 'Читаю рецепт и сверяю со сборкой…'}</span>
          </div>
          <div className={`rex-progress ${progress === null ? 'rex-progress--indeterminate' : ''}`}>
            <div className="rex-progress__track">
              <div
                className="rex-progress__value"
                style={progress === null ? undefined : { width: `${progress}%` }}
              />
            </div>
            <div className="rex-progress__label">
              {progress === null ? (task?.detail || 'Подождите немного') : `${progress}%`}
            </div>
          </div>
        </section>
      )}

      {error && (
        <div className="rex-error-card" data-testid="rin-error" role="alert">
          <AlertCircle size={19} />
          <div>
            <strong>Не удалось открыть рецепт</strong>
            <p>{error}</p>
            <button
              type="button"
              className="rex-button rex-button--secondary rex-button--small"
              data-testid="rin-open-other"
              onClick={() => void openRecipe()}
              disabled={picking}
            >
              Открыть другой рецепт
            </button>
          </div>
        </div>
      )}

      {plan && (
        <>
          <section className="rex-card rin-recipe" data-testid="rin-recipe">
            <div className="rin-recipe-heading">
              <div className="rin-recipe-title">
                <span className="rex-eyebrow">Рецепт DXMod</span>
                <h2>{plan.recipe.name}</h2>
              </div>
              {!error && (
                <button
                  type="button"
                  className="rex-button rex-button--secondary rex-button--small"
                  data-testid="rin-open-other"
                  onClick={() => void openRecipe()}
                  disabled={picking}
                >
                  Открыть другой рецепт
                </button>
              )}
            </div>

            <div className="rin-recipe-meta">
              {plan.recipe.version.trim() && <span>Версия {plan.recipe.version}</span>}
              {plan.recipe.author && <span>Автор: {plan.recipe.author}</span>}
              {plan.recipe.created && <span>{formatDate(plan.recipe.created)}</span>}
              <span>{plan.recipe.scope === 'addon'
                ? `Дополнение к «${plan.recipe.baseName || 'основной сборке'}»`
                : 'Полная сборка'}
              </span>
              {plan.recipe.adult === true && <span className="rin-adult">18+</span>}
              {plan.recipe.dxmod && <span>Сделан в DXMod {plan.recipe.dxmod}</span>}
            </div>

            <div className="rin-file-path">{plan.path || path}</div>

            {plan.recipe.readme && (
              <details className="rin-readme" data-testid="rin-readme">
                <summary>Описание от автора</summary>
                <div className="rin-readme__body">{plan.recipe.readme}</div>
              </details>
            )}
          </section>

          <section className="rex-card rin-profile-card">
            <div className="rin-profile-heading">
              <label htmlFor="rin-profile-input">Имя нового профиля</label>
              {updating && (
                <span className="rex-updating" role="status">
                  <Loader2 className="rex-spinner" size={13} />
                  Обновляю…
                </span>
              )}
            </div>
            <input
              id="rin-profile-input"
              className="rex-input rin-profile-input"
              data-testid="rin-profile"
              value={profileName}
              onChange={(event) => handleProfileChange(event.target.value)}
              placeholder={plan.profile.name || 'Имя профиля'}
            />
            {(plan.profile.problem || plan.profile.taken) && (
              <div className="rin-profile-problem" data-testid="rin-profile-problem">
                {plan.profile.problem || 'Профиль с таким именем уже есть.'}
              </div>
            )}
            <div className="rex-field-caption">
              Рецепт ставится в новый профиль этой сборки, ваши профили не меняются. Пустое поле — имя рецепта.
            </div>
          </section>

          {plan.game.note && (
            <div
              className={`rex-warning ${plan.game.same === false ? 'rex-warning--danger' : 'rex-warning--warning'}`}
              data-testid="rin-game"
            >
              <span className="rex-warning__dot" />
              <span>{plan.game.note}</span>
            </div>
          )}

          <section className="rin-summary-card" data-testid="rin-summary">
            <div className="rex-summary">
              <div className="rex-summary__top">
                <div className="rin-summary-heading">
                  <strong>
                    {numberText(totalMods)} {plural(totalMods, 'мод', 'мода', 'модов')} в рецепте
                  </strong>
                </div>
                <div className="rex-decision-chips">
                  {plan.counts
                    .filter((item) => item.action !== 'separator' && item.mods > 0)
                    .map((item) => (
                      <button
                        type="button"
                        className={`rex-decision-chip ${filter === item.action ? 'rin-chip-active' : ''}`}
                        data-testid="rin-chip"
                        data-action={item.action}
                        aria-pressed={filter === item.action}
                        key={item.action}
                        onClick={() => handleFilterChange(filter === item.action ? 'all' : item.action)}
                      >
                        <span className="rex-decision-chip__name">{ACTION_LABELS[item.action]}</span>
                        <strong>{numberText(item.mods)}</strong>
                      </button>
                    ))}
                </div>
              </div>

              <div className="rex-summary__bottom">
                <div className="rex-summary-stat">
                  <span>Скачать с Nexus</span>
                  <strong>
                    {counted(plan.download.files, 'файл', 'файла', 'файлов')}{downloadSize}
                  </strong>
                </div>
                <div className="rex-summary-stat">
                  <span>Нажатия и время</span>
                  <strong>{plan.download.files === 0
                    ? 'Скачивать с Nexus нечего'
                    : plan.download.premium === true
                      ? 'Premium: само, без нажатий'
                      : `${plan.download.premium === false ? 'На бесплатном аккаунте' : 'Если аккаунт бесплатный'}: ${counted(plan.download.files, 'нажатие', 'нажатия', 'нажатий')}${downloadTime ? `, ${downloadTime}` : ''}`}
                  </strong>
                </div>
                <div className={`rex-summary-stat ${plan.space.enough === false ? 'rex-summary-stat--warning' : ''}`}>
                  <span>Место</span>
                  <strong>
                    нужно {plan.space.needBytes === 0 && plan.space.unknown > 0 ? 'неизвестно сколько' : `${plan.space.unknown > 0 ? 'не меньше ' : ''}${formatBytes(plan.space.needBytes)}`}, свободно {plan.space.freeBytes === null
                      ? '—'
                      : formatBytes(plan.space.freeBytes)} на {plan.space.drive || 'диске'}
                  </strong>
                </div>
                <div className={`rex-summary-stat ${plan.game.same === false ? 'rex-summary-stat--warning' : ''}`} data-testid="rin-game-stat">
                  <span>Игра</span>
                  <strong>
                    у вас {plan.game.runtime ?? 'не определена'} · в рецепте {plan.recipe.runtime ?? 'не указана'}
                    {plan.game.same === true ? ' — совпадает' : plan.game.same === false ? ' — отличается' : ''}
                  </strong>
                </div>
                <div className="rex-summary-stat">
                  <span>Плагины</span>
                  <strong>
                    {numberText(plan.plugins.total)}, включено {numberText(plan.plugins.active)}
                    {plan.plugins.locked > 0 && `, закреплено ${numberText(plan.plugins.locked)}`}
                  </strong>
                </div>
                <div className="rex-summary-stat">
                  <span>Настройки профиля</span>
                  <strong>
                    {plan.ini.length ? plan.ini.join(', ') : 'INI нет'}
                    {plan.overwrite && ' · файлы Overwrite'}
                  </strong>
                </div>
              </div>
            </div>
          </section>

          {plan.collection && (
            <section className="rex-card rin-collection" data-testid="rin-collection">
              <div className="rin-collection__heading">
                Коллекция Nexus «{plan.collection.name}» · ревизия {numberText(plan.collection.revision)}
              </div>
              <ul>
                <li>
                  {plan.collection.localSettings
                    ? `У нового профиля будут свои INI (копии нынешних)${plan.collection.localSaves ? ' и свои сейвы' : ''} — другие профили и «Мои документы» не меняются.`
                    : 'Рецепт просит общие INI из «Моих документов»: правки INI коллекции применяться не будут.'}
                  {plan.collection.localSettings && !plan.collection.localSaves && ' Сейвы — общие с другими профилями.'}
                </li>
                {plan.collection.iniTweaks.length > 0 && (
                  <li>
                    Правки INI коллекции:
                    <ul className="rin-collection__tweaks">
                      {plan.collection.iniTweaks.map((tweak, index) => (
                        <li key={`${tweak.name}:${index}`} className={tweak.applies ? undefined : 'rin-collection__optional'}>
                          {tweak.name} → {tweak.target}
                          {tweak.optional ? ' — необязательная, не применяется' : !tweak.applies ? (plan.collection?.localSettings ? ' — такого INI у профиля нет, не применится' : ' — у профиля не будет своих INI, не применится') : ''}
                        </li>
                      ))}
                    </ul>
                  </li>
                )}
                {plan.collection.pluginsOutside > 0 && (
                  <li>Плагинов вне списка автора: {numberText(plan.collection.pluginsOutside)} — включатся и встанут по «Умной сортировке».</li>
                )}
                {plan.collection.pluginRules > 0 && (
                  <li>Правил порядка плагинов: {numberText(plan.collection.pluginRules)} — только для этого профиля.</li>
                )}
                {plan.collection.patches && plan.collection.patches.files > 0 && (
                  <li data-testid="rin-collection-patches">
                    Бинарные патчи автора: {numberText(plan.collection.patches.files)} — в модах {plan.collection.patches.mods.join(', ')}.
                    Применятся после установки, если файл тот же, что правил автор; эти моды встанут своими папками.
                  </li>
                )}
                {plan.collection.replicate && plan.collection.replicate.length > 0 && (
                  <li data-testid="rin-collection-replicate">
                    Как у автора: {plan.collection.replicate.join(', ')} — без установщика, файлы по списку автора.
                  </li>
                )}
                {plan.collection.newer && (plan.collection.newer.latest.length > 0 || plan.collection.newer.prefer.length > 0) && (
                  <li data-testid="rin-collection-newer">
                    Новее, чем в списке, по правилу автора:
                    {plan.collection.newer.latest.length > 0 && ` последняя версия — ${plan.collection.newer.latest.join(', ')};`}
                    {plan.collection.newer.prefer.length > 0 && ` новая, только если файл убран в архив Nexus или не скачается — ${plan.collection.newer.prefer.join(', ')};`}
                    {' '}выбор FOMOD повторится по именам, патчи автора для новой версии пропустятся.
                  </li>
                )}
              </ul>
            </section>
          )}

          {plan.warnings.length > 0 && (
            <section className="rex-warnings" data-testid="rin-warnings">
              <div className="rex-warnings__heading">
                <AlertCircle size={17} />
                <span>Перед установкой обратите внимание</span>
              </div>
              <div className="rex-warnings__list">
                {plan.warnings.map((warning, index) => (
                  <div
                    className={`rex-warning ${warningIsDanger(warning) ? 'rex-warning--danger' : 'rex-warning--warning'}`}
                    key={`${index}:${warning}`}
                  >
                    <span className="rex-warning__dot" />
                    <span>{warning}</span>
                  </div>
                ))}
              </div>
            </section>
          )}

          {hasMods ? (
            <section className="rex-card rin-list-card">
              <div className="rex-list-toolbar">
                <div className="rex-list-toolbar__title">
                  Состав рецепта
                  <span className="rin-list-count">{numberText(filteredRows.filter((row) => row.action !== 'separator').length)}</span>
                </div>
                <div className="rex-list-filters">
                  <select
                    className="rex-select rex-filter-select rin-filter"
                    data-testid="rin-filter"
                    value={filter}
                    aria-label="Какие моды показать"
                    onChange={(event) => handleFilterChange(event.target.value as Filter)}
                  >
                    <option value="attention">Требуют внимания</option>
                    <option value="all">Все</option>
                    {ACTION_ORDER.map((action) => (
                      <option value={action} key={action}>{ACTION_LABELS[action]}</option>
                    ))}
                  </select>
                  <label className="rex-search rin-search-wrap">
                    <Search size={14} />
                    <input
                      data-testid="rin-search"
                      value={search}
                      onChange={(event) => handleSearchChange(event.target.value)}
                      placeholder="Поиск по имени, папке или странице"
                      aria-label="Поиск по имени, папке или странице"
                    />
                  </label>
                </div>
              </div>

              {filteredRows.length > 0 ? (
                <div className="rex-mod-list" data-testid="rin-list">
                  {visibleRows.map(renderRow)}
                </div>
              ) : (
                <div className="rex-empty-state">
                  {filter === 'attention' && !search ? 'Требующих внимания модов нет' : 'Ничего не найдено по выбранному фильтру'}
                </div>
              )}

              {hasMore && (
                <button
                  type="button"
                  className="rex-button rex-button--load-more rin-more"
                  data-testid="rin-more"
                  onClick={() => setLimit((value) => value + 100)}
                >
                  Показать ещё ({numberText(filteredRows.length - visibleRows.length)})
                </button>
              )}
            </section>
          ) : (
            <section className="rex-card">
              <div className="rex-empty-state">В рецепте нет модов</div>
            </section>
          )}

          <RecipeInstallRun
            plan={plan}
            profileName={profileName}
            onChanged={() => void loadPlan(path, profileName, false)}
            onShowMod={onShowMod}
          />
        </>
      )}
    </div>
  );
}
