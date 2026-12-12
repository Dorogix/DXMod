// «Рецепты» D2 «Установка из скачанного»: the install of a planned recipe into a new profile, its progress, result,
// «Продолжить», «Отменить установку», «Сделать профиль активным». Component by ChatGPT (brief 52), wired by the lead.
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Clock3,
  Loader2,
  Play,
  RotateCcw,
  Square,
  Undo2,
  UserRoundCheck,
} from 'lucide-react';
import { api } from '../../api';
import type {
  RecipeInstallAction,
  RecipeInstallPlan,
  RecipeInstallRun as RecipeInstallRunData,
  TaskInfo,
} from '../../api/contract';
import '../../RecipeInstallRun.css';
import { RecipeVerify } from './RecipeVerify';
import { RecipeFetchPanel } from './RecipeFetchPanel';

type ConfirmAction = 'install' | 'undo' | null;

/** A running install / resume / undo goes on while the tab is away; its answer waits here by recipe path. */
const pendingOperations = new Map<string, Promise<RecipeInstallRunData>>();

function rememberOperation(
  path: string,
  promise: Promise<RecipeInstallRunData>,
  onDone: () => void,
) {
  pendingOperations.set(path, promise);

  const finish = () => {
    if (pendingOperations.get(path) === promise) pendingOperations.delete(path);
    try {
      onDone();
    } catch {
      // Родительский компонент мог размонтироваться.
    }
  };

  promise.then(finish, finish);
}

const ACTION_LABELS: Partial<Record<RecipeInstallAction, string>> = {
  download: 'Скачать',
  choose: 'Выбрать файл',
  manual: 'Вручную',
  missing: 'Нет в сборке',
  game: 'Нет в игре',
  generate: 'Пересобрать',
  dxmod: 'Сделает DXMod',
};

const STATE_LABELS: Record<RecipeInstallRunData['state'], string> = {
  running: 'Установка выполняется',
  done: 'Установлено',
  stopped: 'Остановлено',
  failed: 'Установка прервана',
  undone: 'Установка отменена',
};

function countOf(plan: RecipeInstallPlan, ...actions: RecipeInstallAction[]) {
  return plan.counts
    .filter((item) => actions.includes(item.action))
    .reduce((sum, item) => sum + item.mods, 0);
}

function numberText(value: number) {
  return Math.round(value).toLocaleString('ru-RU');
}

/** «файл» / «файла» / «файлов» for a count. */
function filesWord(n: number) {
  const m = Math.abs(n) % 100, l = m % 10;
  if (m > 10 && m < 20) return 'файлов';
  if (l === 1) return 'файл';
  if (l > 1 && l < 5) return 'файла';
  return 'файлов';
}

function formatBytes(value: number) {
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

function formatTime(ms: number) {
  if (ms < 1000) return `${numberText(ms)} мс`;
  if (ms < 60_000) return `${(ms / 1000).toLocaleString('ru-RU', { maximumFractionDigits: 1 })} с`;
  const minutes = Math.floor(ms / 60_000);
  return `${numberText(minutes)} мин ${Math.round((ms % 60_000) / 1000)} с`;
}

function getError(error: unknown) {
  return error instanceof Error ? error.message : String(error || 'Неизвестная ошибка');
}

export function RecipeInstallRun({
  plan,
  profileName,
  onChanged,
  onShowMod,
}: {
  plan: RecipeInstallPlan;
  profileName: string;
  onChanged: () => void;
  onShowMod: (modFolder: string) => void;
}) {
  const [run, setRun] = useState<RecipeInstallRunData | null>(null);
  const [busy, setBusy] = useState(false);
  const [task, setTask] = useState<TaskInfo | null>(null);
  const [stopping, setStopping] = useState(false);
  const [working, setWorking] = useState(false);
  const [confirm, setConfirm] = useState<ConfirmAction>(null);
  // E3 «Скачивание»: the user's decisions 09.12 — one button, archives stay unless ticked.
  const [fetchMissing, setFetchMissing] = useState(true);
  const [deleteArchives, setDeleteArchives] = useState(false);
  // …and its live state while the install runs (the run itself arrives only at the end).
  const [liveFetch, setLiveFetch] = useState<RecipeInstallRunData['fetch'] | null>(null);
  const [readError, setReadError] = useState('');
  const [actionError, setActionError] = useState('');

  const mountedRef = useRef(false);
  const pathRef = useRef(plan.path);
  const readIdRef = useRef(0);
  const taskRef = useRef<TaskInfo | null>(null);
  const onChangedRef = useRef(onChanged);

  pathRef.current = plan.path;
  onChangedRef.current = onChanged;

  const readRun = useCallback(async (path: string, notify = false) => {
    const requestId = ++readIdRef.current;
    setReadError('');

    try {
      const result = await api.getRecipeInstall(path);
      if (!mountedRef.current || requestId !== readIdRef.current || pathRef.current !== path) return;

      setRun(result);
      setBusy(Boolean(taskRef.current || result?.state === 'running'));
      setStopping(false);

      if (notify) onChangedRef.current();
    } catch (error) {
      if (!mountedRef.current || requestId !== readIdRef.current || pathRef.current !== path) return;
      setReadError(getError(error));
      setBusy(false);
    }
  }, []);

  const watchPending = useCallback((promise: Promise<RecipeInstallRunData>, path: string) => {
    setBusy(true);
    promise.then(
      (result) => {
        if (!mountedRef.current || pathRef.current !== path) return;
        setRun(result);
        setBusy(result.state === 'running');
        setStopping(false);
        setActionError('');
      },
      (error) => {
        if (!mountedRef.current || pathRef.current !== path) return;
        setBusy(false);
        setStopping(false);
        setActionError(getError(error));
      },
    );
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      readIdRef.current += 1;
    };
  }, []);

  useEffect(() => {
    setRun(null);
    setTask(null);
    taskRef.current = null;
    setBusy(false);
    setStopping(false);
    setConfirm(null);
    setReadError('');
    setActionError('');

    const path = plan.path;
    const pending = pendingOperations.get(path);

    // The kept install is read even while an operation still runs.
    const readPromise = api.getRecipeInstall(path);

    if (pending) {
      watchPending(pending, path);
      void readPromise.catch(() => undefined);
    } else {
      const requestId = ++readIdRef.current;
      void readPromise.then(
        (result) => {
          if (!mountedRef.current || requestId !== readIdRef.current || pathRef.current !== path) return;
          setRun(result);
          setBusy(Boolean(taskRef.current || result?.state === 'running'));
        },
        (error) => {
          if (!mountedRef.current || requestId !== readIdRef.current || pathRef.current !== path) return;
          setReadError(getError(error));
        },
      );
    }

    return () => {
      readIdRef.current += 1;
    };
  }, [plan.path, watchPending]);

  useEffect(() => {
    if (!busy) { setLiveFetch(null); return; }
    const path = plan.path;
    let alive = true;
    // The next read is asked for only after the previous answer: a slow core never gets overlapping calls.
    let timer = 0;
    const read = () => void api.getRecipeInstall(path).then(
      (current) => { if (alive && mountedRef.current) setLiveFetch(current?.state === 'running' ? current.fetch ?? null : null); },
      () => undefined,
    ).finally(() => { if (alive) timer = window.setTimeout(read, 1000); });
    read();
    return () => { alive = false; window.clearTimeout(timer); };
  }, [busy, plan.path]);

  useEffect(() => {
    let hadTask = false;
    const path = plan.path;

    return api.onTasks((tasks) => {
      const active = tasks.find(
        (item) => item.id === 'recipe-install' && item.outcome === null,
      ) ?? null;

      taskRef.current = active;
      setTask(active);

      if (active) {
        hadTask = true;
        setBusy(true);
      } else if (hadTask) {
        hadTask = false;
        const pending = pendingOperations.get(path);

        if (pending) watchPending(pending, path);
        else void readRun(path, true);
      }
    });
  }, [plan.path, readRun, watchPending]);

  const startOperation = (operation: () => Promise<RecipeInstallRunData>) => {
    setConfirm(null);
    setActionError('');
    setReadError('');
    setStopping(false);
    setBusy(true);

    const path = plan.path;
    const promise = Promise.resolve().then(operation);

    rememberOperation(path, promise, () => onChangedRef.current());
    watchPending(promise, path);
  };

  const install = () => {
    const name = profileName.trim() || plan.profile.name;
    const fetch = fetchMissing && plan.download.files > 0;
    startOperation(() => api.installRecipe({
      path: plan.path,
      profileName: name,
      ...(fetch ? { fetch: true, deleteArchives } : {}),
    }));
  };

  const resume = () => {
    if (!run) return;
    startOperation(() => api.resumeRecipeInstall(run.id));
  };

  const undo = () => {
    if (!run) return;
    startOperation(() => api.undoRecipeInstall(run.id));
  };

  const stop = async () => {
    setStopping(true);
    setActionError('');

    try {
      await api.stopRecipeInstall();
    } catch (error) {
      setStopping(false);
      setActionError(getError(error));
    }
  };

  const activate = async () => {
    if (!run) return;

    setWorking(true);
    setActionError('');

    try {
      await api.setActiveProfile(run.profile);
      await readRun(plan.path);
      onChangedRef.current();
    } catch (error) {
      setActionError(getError(error));
    } finally {
      setWorking(false);
    }
  };

  const have = countOf(plan, 'have');
  const now = countOf(plan, 'install', 'bundled');
  const later = countOf(plan, 'download', 'choose', 'manual', 'missing');
  const toDownload = countOf(plan, 'download');
  const rest = countOf(plan, 'choose', 'manual', 'missing');
  const willFetch = fetchMissing && plan.download.files > 0;
  const installDisabled = Boolean(plan.profile.problem) || (have + now === 0 && !willFetch) || busy;
  const progress = task?.progress == null
    ? null
    : Math.round(Math.max(0, Math.min(1, task.progress)) * 100);

  const showInstall = !busy && (!run || run.state === 'undone');
  // While a new install runs, the previous run's result (often an undone one) would read as this run's: hide it.
  const showResult = Boolean(run && run.state !== 'running') && !busy;
  const leftTotal = run?.left.reduce((sum, item) => sum + item.mods, 0) ?? 0;
  const newName = profileName.trim() || plan.profile.name;

  return (
    <div className="rir-root" data-testid="rir-root">
      {busy && liveFetch && <RecipeFetchPanel fetch={liveFetch} running />}
      {busy && (
        <section className="rex-export-progress" data-testid="rir-progress" aria-live="polite">
          <div className="rex-export-progress__heading">
            <Loader2 className="rex-spinner" size={16} />
            <span>{task?.title || 'Подождите…'}</span>
            {stopping && <span className="rir-stopping">Останавливаю…</span>}
          </div>
          {task?.detail && <div className="rir-task-detail">{task.detail}</div>}
          <div className={`rex-progress ${progress === null ? 'rex-progress--indeterminate' : ''}`}>
            <div className="rex-progress__track">
              <div
                className="rex-progress__value"
                style={progress === null ? undefined : { width: `${progress}%` }}
              />
            </div>
            <div className="rex-progress__label">
              {progress === null ? 'Выполняется' : `${progress}%`}
            </div>
          </div>
          {task && (
            <button
              type="button"
              className="rex-button rex-button--secondary rex-button--small"
              data-testid="rir-stop"
              onClick={() => void stop()}
              disabled={stopping}
            >
              <Square size={14} />
              {stopping ? 'Останавливаю…' : 'Остановить'}
            </button>
          )}
        </section>
      )}

      {readError && (
        <div className="rex-error-card" data-testid="rir-error" role="alert">
          <AlertTriangle size={19} />
          <div>
            <strong>Не удалось прочитать прошлую установку</strong>
            <p>{readError}</p>
            <button
              type="button"
              className="rex-button rex-button--secondary rex-button--small"
              onClick={() => void readRun(plan.path)}
            >
              <RotateCcw size={14} />
              Повторить
            </button>
          </div>
        </div>
      )}

      {actionError && (
        <div className="rex-error-card" data-testid="rir-error" role="alert">
          <AlertTriangle size={19} />
          <div>
            <strong>Не получилось</strong>
            <p>{actionError}</p>
          </div>
        </div>
      )}

      {showInstall && (
        <section className="rex-card rir-install-card">
          <span className="rex-eyebrow">Установка</span>
          <h3>Установка в новый профиль</h3>

          <p className="rir-install-description">
            Создастся профиль «{newName}»:
            уже есть <strong>{numberText(have)}</strong>, поставится сейчас{' '}
            <strong>{numberText(now)}</strong> (из «Загрузок» и из рецепта),{' '}
            {willFetch ? (
              <>
                скачается и поставится <strong>{numberText(toDownload)}</strong>,
                останется на потом <strong>{numberText(rest)}</strong> (выбрать файл,
                вручную, нет в сборке).
              </>
            ) : (
              <>
                позже — <strong>{numberText(later)}</strong> (скачать, выбрать файл,
                вручную, нет в сборке).
              </>
            )}
          </p>
          <p className="rir-safety-note">
            Ваши профили, моды и Overwrite не меняются. MO2 должен быть закрыт.
          </p>

          {plan.download.files > 0 && (
            <div className="rir-fetch-options" data-testid="rir-fetch-options">
              <label>
                <input type="checkbox" data-testid="rir-fetch" checked={fetchMissing} onChange={e => setFetchMissing(e.currentTarget.checked)} disabled={busy} />
                <span>
                  Скачать недостающее с Nexus: {numberText(plan.download.files)} {filesWord(plan.download.files)}
                  {plan.download.bytes > 0 && `, ${plan.download.unknown ? 'не меньше ' : ''}${formatBytes(plan.download.bytes)}`}
                  {plan.download.premium === false
                    ? ' — бесплатный аккаунт: по одному нажатию «Slow download» на каждый файл, страницы DXMod откроет сам'
                    : plan.download.premium ? ' — Premium: само, без нажатий' : ''}
                </span>
              </label>
              {fetchMissing && (
                <label className="rir-fetch-sub">
                  <input type="checkbox" data-testid="rir-delete-archives" checked={deleteArchives} onChange={e => setDeleteArchives(e.currentTarget.checked)} disabled={busy} />
                  <span>Удалять скачанные архивы после установки (иначе остаются в «Загрузках», как в MO2)</span>
                </label>
              )}
            </div>
          )}

          {plan.profile.problem && (
            <div className="rir-profile-problem">{plan.profile.problem}</div>
          )}

          {confirm === 'install' ? (
            <div className="rir-confirm" data-testid="rir-confirm">
              <strong>Установить в новый профиль «{newName}»?</strong>
              <div className="rir-actions">
                <button
                  type="button"
                  className="rex-button rex-button--primary"
                  data-testid="rir-confirm-yes"
                  onClick={install}
                  disabled={busy}
                >
                  <Play size={15} />
                  Да, установить
                </button>
                <button
                  type="button"
                  className="rex-button rex-button--secondary"
                  data-testid="rir-confirm-no"
                  onClick={() => setConfirm(null)}
                >
                  Отмена
                </button>
              </div>
            </div>
          ) : (
            <button
              type="button"
              className="rex-button rex-button--primary rir-install-button"
              data-testid="rir-install"
              disabled={installDisabled}
              onClick={() => setConfirm('install')}
            >
              <Play size={15} />
              {willFetch ? 'Установить и скачать недостающее' : 'Установить'}
            </button>
          )}
        </section>
      )}

      {showResult && run && (
        <section className="rex-card rir-result-card" data-testid="rir-result" data-state={run.state}>
          <div className="rir-result-heading">
            <div>
              <span className="rex-eyebrow">Итог установки</span>
              <h3>{STATE_LABELS[run.state]}</h3>
              <div className="rir-result-profile">Профиль: {run.profile}{run.active ? ' · активный' : ''}</div>
            </div>
            {run.state === 'done' && <CheckCircle2 size={22} />}
            {run.state === 'failed' && <AlertTriangle size={22} />}
          </div>

          <div className="rex-decision-chips rir-result-chips">
            <span className="rex-decision-chip" data-testid="rir-chip" data-kind="installed">
              <span className="rex-decision-chip__name">Поставлено</span>
              <strong>{numberText(run.installed)}</strong>
            </span>
            <span className="rex-decision-chip" data-testid="rir-chip" data-kind="kept">
              <span className="rex-decision-chip__name">Уже было</span>
              <strong>{numberText(run.kept)}</strong>
            </span>
            <span className="rex-decision-chip" data-testid="rir-chip" data-kind="profile">
              <span className="rex-decision-chip__name">В профиле</span>
              <strong>{numberText(run.inProfile)}</strong>
            </span>
            {run.left.filter((item) => item.mods > 0).map((item) => (
              <span className="rex-decision-chip" data-testid="rir-chip" data-kind={item.action} key={item.action}>
                <span className="rex-decision-chip__name">{ACTION_LABELS[item.action] || item.action}</span>
                <strong>{numberText(item.mods)}</strong>
              </span>
            ))}
            {leftTotal > 0 && (
              <span className="rex-decision-chip" data-testid="rir-chip" data-kind="later">
                <span className="rex-decision-chip__name">Позже</span>
                <strong>{numberText(leftTotal)}</strong>
              </span>
            )}
          </div>

          <div className="rex-summary__bottom rir-result-stats">
            <div className="rex-summary-stat">
              <span>Записано</span>
              <strong>{formatBytes(run.bytes)}</strong>
            </div>
            <div className="rex-summary-stat">
              <span>Время</span>
              <strong><Clock3 size={13} /> {formatTime(run.ms)}</strong>
            </div>
            <div className="rex-summary-stat">
              <span>Плагины записаны</span>
              <strong>{numberText(run.plugins.written)}</strong>
            </div>
          </div>

          {run.failed.length > 0 && (
            <div className="rex-warnings rir-failed" data-testid="rir-failed">
              <div className="rex-warnings__heading">
                <AlertTriangle size={17} />
                <span>Не удалось установить</span>
              </div>
              <div className="rex-warnings__list">
                {run.failed.map((item, index) => (
                  <div className="rex-warning rex-warning--danger" key={`${item.name}:${index}`}>
                    <span className="rex-warning__dot" />
                    <span><strong>{item.name}</strong> — {item.error}</span>
                  </div>
                ))}
              </div>
            </div>
          )}

          {run.fetch && !busy && <RecipeFetchPanel fetch={run.fetch} running={false} />}

          {run.fomodAuto.length > 0 && (
            <div className="rex-warning rex-warning--warning rir-fomod" data-testid="rir-fomod">
              <span className="rex-warning__dot" />
              <div>
                <strong>FOMOD выбран DXMod:</strong>
                <ul>
                  {run.fomodAuto.map((item, index) => <li key={`${item}:${index}`}>{item}</li>)}
                </ul>
              </div>
            </div>
          )}

          {run.collection && (
            <div className="rex-card rir-collection" data-testid="rir-collection">
              <strong>Коллекция Nexus</strong>
              <ul>
                {run.collection.iniTweaks.applied.length > 0 && <li>Правки INI применены: {run.collection.iniTweaks.applied.join(', ')}</li>}
                {run.collection.iniTweaks.optionalSkipped.length > 0 && <li>Необязательные правки не применялись: {run.collection.iniTweaks.optionalSkipped.join(', ')}</li>}
                {run.collection.iniTweaks.failed.map((item, index) => (
                  <li key={`${item.name}:${index}`} className="rir-collection__failed">Правка «{item.name}» не применена: {item.reason}</li>
                ))}
                {run.collection.pluginsEnabled.length > 0 && (
                  <li>
                    Включено плагинов вне списка автора: {numberText(run.collection.pluginsEnabled.length)}
                    {run.collection.pluginsPlaced > 0 && `, расставлено «Умной сортировкой»: ${numberText(run.collection.pluginsPlaced)}`}
                  </li>
                )}
                {run.collection.rules > 0 && <li>Правил коллекции для этого профиля: {numberText(run.collection.rules)}</li>}
                {run.collection.fomodByIndex.length > 0 && <li>Выбор FOMOD найден по номеру варианта: {run.collection.fomodByIndex.join(', ')}</li>}
                {(run.collection.patches?.applied ?? 0) > 0 && <li data-testid="rir-patches-applied">Патчей автора применено: {numberText(run.collection.patches?.applied ?? 0)}</li>}
                {run.collection.patches?.skipped.map((item, index) => (
                  <li key={`ps:${item.mod}:${item.file}:${index}`}>Патч к «{item.file}» в «{item.mod}» пропущен: {item.reason}</li>
                ))}
                {run.collection.patches?.failed.map((item, index) => (
                  <li key={`pf:${item.mod}:${item.file}:${index}`} className="rir-collection__failed">Патч к «{item.file}» в «{item.mod}» не применён: {item.reason}</li>
                ))}
                {(run.collection.replicate?.mods.length ?? 0) > 0 && <li>Разложено по списку автора: {run.collection.replicate?.mods.join(', ')}</li>}
                {run.collection.replicate?.missing.map((item, index) => (
                  <li key={`rm:${item.mod}:${item.file}:${index}`} className="rir-collection__failed">В архиве «{item.mod}» нет файла из списка автора: {item.file}</li>
                ))}
                {run.collection.newer?.map((item, index) => (
                  <li key={`nw:${item.mod}:${index}`}>
                    «{item.mod}» — новее, чем в списке ({item.policy === 'latest' ? 'последняя версия' : 'файл из списка убран в архив Nexus или не скачался'}): {item.fromVersion ?? '?'} → {item.toVersion ?? '?'}
                  </li>
                ))}
                {!run.collection.iniTweaks.applied.length && !run.collection.iniTweaks.optionalSkipped.length && !run.collection.iniTweaks.failed.length
                  && !run.collection.pluginsEnabled.length && !run.collection.rules && !run.collection.fomodByIndex.length
                  && !run.collection.patches?.applied && !run.collection.patches?.skipped.length && !run.collection.patches?.failed.length
                  && !run.collection.replicate?.mods.length && !run.collection.newer?.length && (
                  <li>Сверх рецепта применять было нечего: у коллекции нет правок INI и правил плагинов, все плагины — из списка автора.</li>
                )}
              </ul>
            </div>
          )}

          {run.plugins.leftOut.length > 0 && (
            <details className="rir-plugins" data-testid="rir-plugins">
              <summary>Плагины без модов: {numberText(run.plugins.leftOut.length)}</summary>
              <ul>
                {run.plugins.leftOut.map((item, index) => <li key={`${item}:${index}`}>{item}</li>)}
              </ul>
            </details>
          )}

          {run.warnings.length > 0 && (
            <div className="rex-warnings rir-result-warnings">
              <div className="rex-warnings__heading">
                <AlertTriangle size={17} />
                <span>Обратите внимание</span>
              </div>
              <div className="rex-warnings__list">
                {run.warnings.map((warning, index) => (
                  <div className="rex-warning rex-warning--warning" key={`${index}:${warning}`}>
                    <span className="rex-warning__dot" />
                    <span>{warning}</span>
                  </div>
                ))}
              </div>
            </div>
          )}

          <div className="rir-actions rir-result-actions">
            {!run.active && run.state !== 'undone' && (
              <button
                type="button"
                className="rex-button rex-button--secondary"
                data-testid="rir-activate"
                onClick={() => void activate()}
                disabled={working || busy}
              >
                {working ? <Loader2 className="rex-spinner" size={15} /> : <UserRoundCheck size={15} />}
                Сделать профиль активным
              </button>
            )}
            {run.canResume && (
              <button
                type="button"
                className="rex-button rex-button--primary"
                data-testid="rir-resume"
                onClick={resume}
                disabled={busy || working}
              >
                <Play size={15} />
                Продолжить
              </button>
            )}
            {run.canUndo && confirm !== 'undo' && (
              <button
                type="button"
                className="rex-button rex-button--danger"
                data-testid="rir-undo"
                onClick={() => setConfirm('undo')}
                disabled={busy || working}
              >
                <Undo2 size={15} />
                Отменить установку
              </button>
            )}
          </div>

          {confirm === 'undo' && (
            <div className="rir-confirm rir-undo-confirm">
              <strong>
                Папки, которые поставила установка, и её профиль уйдут в dxmod\replaced —
                ничего не удаляется. Папки, которые включены в ваших других профилях, останутся на месте.
              </strong>
              <div className="rir-actions">
                <button
                  type="button"
                  className="rex-button rex-button--danger"
                  data-testid="rir-undo-yes"
                  onClick={undo}
                  disabled={busy}
                >
                  <Undo2 size={15} />
                  Да, отменить
                </button>
                <button
                  type="button"
                  className="rex-button rex-button--secondary"
                  data-testid="rir-undo-no"
                  onClick={() => setConfirm(null)}
                >
                  Нет
                </button>
              </div>
            </div>
          )}
        </section>
      )}

      {run && !busy && run.state !== 'undone' && run.state !== 'running' && run.inProfile > 0 && (
        <RecipeVerify path={plan.path} profile={run.profile} onShowMod={onShowMod} />
      )}

    </div>
  );
}
