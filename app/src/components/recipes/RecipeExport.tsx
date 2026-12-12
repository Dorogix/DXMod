import {
  useCallback,
  useDeferredValue,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { LucideIcon } from 'lucide-react';
import {
  ArrowLeft,
  ArrowRight,
  Check,
  ChevronDown,
  CircleAlert,
  Clipboard,
  FileDown,
  Gamepad2,
  Globe,
  Info,
  Layers,
  Loader2,
  Link2,
  RefreshCw,
  Search,
  Star,
  StopCircle,
  Wand2,
  X,
  Cpu,
  CircleHelp,
} from 'lucide-react';

import { api } from '../../api';
import type {
  RecipeExportOptions,
  RecipeExportPlan,
  RecipeExportResult,
  RecipeModClass,
  RecipeModDecision,
  RecipeModRow,
  RecipeScope,
  TaskInfo,
} from '../../api/contract';
import { plural } from '../../format';
import '../../RecipeExport.css';
import { RecipeCheckStep } from './RecipeCheckStep';

type WizardStep = 1 | 2 | 3 | 4;
type ClassFilter = RecipeModClass | 'all' | 'addon';
type ExportStatus = 'idle' | 'running' | 'done' | 'cancelled' | 'error';

const DECISION_META: Record<
  RecipeModDecision,
  { label: string; shortLabel: string }
> = {
  link: {
    label: 'Ссылка на Nexus',
    shortLabel: 'Nexus',
  },
  bundle: {
    label: 'Положить целиком',
    shortLabel: 'Целиком',
  },
  manual: {
    label: 'Скачать вручную',
    shortLabel: 'Вручную',
  },
  rebuild: {
    label: 'Пересоберёт игрок',
    shortLabel: 'Пересборка',
  },
  requirement: {
    label: 'Нужно для игры (AE)',
    shortLabel: 'Игра (AE)',
  },
  dxmod: {
    label: 'Сделает DXMod',
    shortLabel: 'DXMod',
  },
  base: {
    label: 'Из основы',
    shortLabel: 'Основа',
  },
  'leave-out': {
    label: 'Не включать',
    shortLabel: 'Не включать',
  },
};

const DECISION_ORDER: RecipeModDecision[] = [
  'link',
  'bundle',
  'manual',
  'rebuild',
  'requirement',
  'dxmod',
  'base',
  'leave-out',
];

const CLASS_META: Record<
  RecipeModClass,
  { label: string; Icon: LucideIcon }
> = {
  nexus: {
    label: 'С Nexus',
    Icon: Globe,
  },
  generated: {
    label: 'Генераторы',
    Icon: Wand2,
  },
  game: {
    label: 'Игра (AE)',
    Icon: Gamepad2,
  },
  dxmod: {
    label: 'DXMod',
    Icon: Cpu,
  },
  'other-site': {
    label: 'Другой сайт',
    Icon: Link2,
  },
  unknown: {
    label: 'Не знаю откуда',
    Icon: CircleHelp,
  },
  base: {
    label: 'Основа',
    Icon: Layers,
  },
};

const CLASS_FILTERS: { value: ClassFilter; label: string }[] = [
  { value: 'all', label: 'Все классы' },
  { value: 'addon', label: 'Только дополнение' },
  { value: 'nexus', label: 'С Nexus' },
  { value: 'generated', label: 'Генераторы' },
  { value: 'game', label: 'Игра (AE)' },
  { value: 'dxmod', label: 'DXMod' },
  { value: 'other-site', label: 'Другой сайт' },
  { value: 'unknown', label: 'Не знаю откуда' },
  { value: 'base', label: 'Основа' },
];

function getErrorMessage(error: unknown): string {
  if (error instanceof Error && error.message.trim()) {
    return error.message;
  }

  if (typeof error === 'string' && error.trim()) {
    return error;
  }

  return 'Не удалось выполнить операцию. Попробуйте ещё раз.';
}

function formatNumber(value: number): string {
  return new Intl.NumberFormat('ru-RU').format(value);
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return '0 Б';
  }

  const units = ['Б', 'КБ', 'МБ', 'ГБ', 'ТБ'];
  const index = Math.min(
    Math.floor(Math.log(bytes) / Math.log(1024)),
    units.length - 1,
  );
  const value = bytes / Math.pow(1024, index);

  return `${value.toLocaleString('ru-RU', {
    maximumFractionDigits: index === 0 ? 0 : 1,
  })} ${units[index]}`;
}

function formatGigabytes(bytes: number): string {
  const value = Math.max(0, bytes) / 1024 ** 3;

  return `${value.toLocaleString('ru-RU', {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })} ГБ`;
}

function formatDay(day: string): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day);

  if (!match) {
    return day;
  }

  return `${match[3]}.${match[2]}.${match[1]}`;
}

function formatDuration(ms: number): string {
  return `${(Math.max(0, ms) / 1000).toFixed(1).replace('.', ',')} с`;
}

function isHttpLink(value: string): boolean {
  return /^https?:\/\/\S+$/i.test(value.trim());
}

function isAttentionRow(
  row: RecipeModRow,
  manualLinks: Record<string, string>,
): boolean {
  const manualLink = manualLinks[row.mod] ?? row.url ?? '';

  return (
    (row.decision === 'manual' && !isHttpLink(manualLink)) ||
    Boolean(row.foreignCopies?.files) ||
    Boolean(row.editedFiles?.files) ||
    row.notes.length > 0
  );
}

function warningTone(message: string): 'danger' | 'warning' {
  const value = message.toLocaleLowerCase('ru-RU');

  // What was checked is information, not a finding.
  if (value.includes('искались')) {
    return 'warning';
  }

  return value.includes('чуж') || value.includes('разреш') || value.includes('внимание')
    ? 'danger'
    : 'warning';
}

function makeInitialOptions(profile: string): RecipeExportOptions {
  return {
    profile,
    scope: 'full',
    baseDay: null,
    include: [],
    exclude: [],
    decisions: {},
    manualLinks: {},
    files: {},
    onlyEnabled: true,
    profileIni: true,
    overwrite: false,
    name: profile,
    baseName: '',
    author: '',
    version: '1.0',
  };
}

/** What the user has decided so far, by build and profile: kept while the screen is away and over a restart. */
type Draft = {
  step: WizardStep;
  options: RecipeExportOptions;
  nameTouched: boolean;
  savePath: string;
  classFilter: ClassFilter;
  onlyAttention: boolean;
  rowSearch: string;
  visibleLimit: number;
};

/** The export of a build: goes on (and its result waits) while the screen is away. */
type ExportSession = {
  promise: Promise<RecipeExportResult> | null;
  result: RecipeExportResult | null;
  error: string | null;
  cancelled: boolean;         // the user asked to stop it
  signature: string;          // the options and the path it was started with
};

const drafts = new Map<string, Draft>();
const sessions = new Map<string, ExportSession>();

function draftStorageKey(key: string): string {
  return `dx-recipe-export:${key}`;
}

function loadDraft(key: string, profile: string): Draft | null {
  const kept = drafts.get(key);

  if (kept) {
    return kept;
  }

  try {
    const raw = window.localStorage.getItem(draftStorageKey(key));
    const stored = raw ? (JSON.parse(raw) as Partial<Draft>) : null;

    if (!stored?.options || typeof stored.options !== 'object') {
      return null;
    }

    return {
      step: stored.step === 2 || stored.step === 3 || stored.step === 4 ? stored.step : 1,
      options: { ...makeInitialOptions(profile), ...stored.options },
      nameTouched: Boolean(stored.nameTouched),
      savePath: typeof stored.savePath === 'string' ? stored.savePath : '',
      classFilter: CLASS_FILTERS.some(({ value }) => value === stored.classFilter)
        ? (stored.classFilter as ClassFilter)
        : 'all',
      onlyAttention: Boolean(stored.onlyAttention),
      rowSearch: typeof stored.rowSearch === 'string' ? stored.rowSearch : '',
      visibleLimit: Math.max(100, Number(stored.visibleLimit) || 100),
    };
  } catch {
    return null;
  }
}

function saveDraft(key: string, draft: Draft): void {
  drafts.set(key, draft);

  try {
    window.localStorage.setItem(draftStorageKey(key), JSON.stringify(draft));
  } catch {
    // No storage: the draft lives until the app closes.
  }
}

function decisionLabel(decision: RecipeModDecision): string {
  return DECISION_META[decision]?.label ?? decision;
}

function ScopeCard({
  scope,
  selected,
  title,
  description,
  onClick,
  testId,
}: {
  scope: RecipeScope;
  selected: boolean;
  title: string;
  description: string;
  onClick: (scope: RecipeScope) => void;
  testId: string;
}) {
  return (
    <button
      type="button"
      className={`rex-scope-card${selected ? ' rex-scope-card--selected' : ''}`}
      onClick={() => onClick(scope)}
      aria-pressed={selected}
      data-testid={testId}
    >
      <span className="rex-scope-card__radio" aria-hidden="true">
        {selected ? <Check size={14} /> : null}
      </span>

      <span className="rex-scope-card__content">
        <span className="rex-scope-card__title">{title}</span>
        <span className="rex-scope-card__description">{description}</span>
      </span>
    </button>
  );
}

function WarningList({
  warnings,
  testId,
  title = 'Перед экспортом обратите внимание',
}: {
  warnings: string[];
  testId?: string;
  title?: string;
}) {
  if (warnings.length === 0) {
    return null;
  }

  return (
    <section
      className="rex-warnings"
      aria-label="Предупреждения"
      data-testid={testId}
    >
      <div className="rex-warnings__heading">
        <CircleAlert size={17} />
        <span>{title}</span>
      </div>

      <div className="rex-warnings__list">
        {warnings.map((warning, index) => (
          <div
            className={`rex-warning rex-warning--${warningTone(warning)}`}
            key={`${warning}-${index}`}
          >
            <span className="rex-warning__dot" aria-hidden="true" />
            <span>{warning}</span>
          </div>
        ))}
      </div>
    </section>
  );
}

function LoadingPlan({ task }: { task: TaskInfo | undefined }) {
  const progress =
    task?.progress == null
      ? null
      : Math.max(0, Math.min(100, Math.round(task.progress * 100)));

  return (
    <div className="rex-plan-loading" aria-busy="true" aria-live="polite">
      <div className="rex-plan-loading__message">
        <span className="rex-spinner">
          <Loader2 size={20} />
        </span>

        <div className="rex-plan-loading__copy">
          <strong>
            {task?.title || 'Анализируем сборку'}
          </strong>
          <span>
            {task?.detail ||
              'Собираем сведения о модах и источниках. Первая проверка большой сборки может занять несколько секунд.'}
          </span>
        </div>
      </div>

      {progress !== null ? (
        <div className="rex-progress">
          <div className="rex-progress__track">
            <div
              className="rex-progress__value"
              style={{ width: `${progress}%` }}
            />
          </div>
          <span className="rex-progress__label">{progress}%</span>
        </div>
      ) : (
        <div className="rex-progress rex-progress--indeterminate">
          <div className="rex-progress__track">
            <div className="rex-progress__value" />
          </div>
        </div>
      )}

      <div className="rex-skeleton-grid" aria-hidden="true">
        <div className="rex-skeleton rex-skeleton--wide" />
        <div className="rex-skeleton" />
        <div className="rex-skeleton" />
        <div className="rex-skeleton rex-skeleton--wide" />
      </div>
    </div>
  );
}

function DecisionSummary({ plan }: { plan: RecipeExportPlan }) {
  const counts = useMemo(() => {
    const map = new Map<RecipeModDecision, { mods: number; bytes: number }>();

    for (const item of plan.decided) {
      map.set(item.decision, {
        mods: item.mods,
        bytes: item.bytes,
      });
    }

    return map;
  }, [plan.decided]);

  return (
    <div className="rex-summary" data-testid="rex-summary">
      <div className="rex-summary__top">
        <div>
          <span className="rex-eyebrow">Решения по модам</span>
          <h3>Что попадёт в рецепт</h3>
        </div>

        <div className="rex-summary__total">
          <strong>{formatNumber(plan.rows.length)}</strong>
          <span>{plural(plan.rows.length, 'мод', 'мода', 'модов')}</span>
        </div>
      </div>

      <div className="rex-decision-chips">
        {DECISION_ORDER.map((decision) => {
          const value = counts.get(decision);

          if (!value || value.mods <= 0) {
            return null;
          }

          return (
            <div
              className={`rex-decision-chip rex-decision-chip--${decision.replace(
                /[^a-z-]/g,
                '',
              )}`}
              key={decision}
            >
              <span className="rex-decision-chip__name">
                {DECISION_META[decision].label}
              </span>
              <strong>{formatNumber(value.mods)}</strong>
              <span className="rex-decision-chip__size">
                {formatBytes(value.bytes)}
              </span>
            </div>
          );
        })}
      </div>

      <div className="rex-summary__bottom">
        <div
          className={`rex-summary-stat${
            plan.linklessManual > 0 ? ' rex-summary-stat--warning' : ''
          }`}
        >
          <span>Без ссылки</span>
          <strong>{formatNumber(plan.linklessManual)}</strong>
        </div>

        <div className="rex-summary-stat">
          <span>Свои файлы в рецепте</span>
          <strong>{formatGigabytes(plan.bundleBytes)}</strong>
        </div>

        <div className="rex-summary-stat">
          <span>Плагины</span>
          <strong>{formatNumber(plan.plugins)}</strong>
        </div>

        <span className="rex-summary__duration">
          План построен за {formatDuration(plan.ms)}
        </span>
      </div>

      {plan.linklessManual > 0 ? (
        <div className="rex-inline-warning">
          <Info size={15} />
          <span>
            Для {formatNumber(plan.linklessManual)}{' '}
            {plural(plan.linklessManual, 'мода', 'модов', 'модов')} не найдена
            ссылка. Укажите её вручную или выберите другое решение.
          </span>
        </div>
      ) : null}
    </div>
  );
}

function RecipeModItem({
  row,
  options,
  onDecision,
  onManualLink,
  onShowMod,
  onAddonToggle,
}: {
  row: RecipeModRow;
  options: RecipeExportOptions;
  onDecision: (mod: string, decision: RecipeModDecision) => void;
  onManualLink: (mod: string, value: string) => void;
  onShowMod: (modFolder: string) => void;
  onAddonToggle: (row: RecipeModRow) => void;
}) {
  const classInfo = CLASS_META[row.cls];
  const ClassIcon = classInfo.Icon;
  const manualLink = options.manualLinks[row.mod] ?? row.url ?? '';
  // The user's choice shows at once; the plan with its consequences follows.
  const chosen = options.decisions[row.mod];
  const decision = chosen && row.choices.includes(chosen) ? chosen : row.decision;
  const manualLinkInvalid =
    decision === 'manual' &&
    manualLink.length > 0 &&
    !isHttpLink(manualLink);

  const included = options.include.includes(row.mod);
  const excluded = options.exclude.includes(row.mod) && row.decision !== 'base';
  const addonState = excluded
    ? 'Убран из дополнения'
    : row.cls === 'base'
      ? 'В основе'
      : included
        ? 'Добавлен в дополнение вами'
        : 'В дополнении';
  const addonAction = excluded
    ? 'Вернуть в дополнение'
    : row.cls === 'base'
      ? 'Добавить в дополнение'
      : included
        ? 'Вернуть в основу'
        : 'Убрать из дополнения';

  return (
    <article className="rex-mod-row" data-testid="rex-row" data-mod={row.mod}>
      <div className="rex-mod-row__main">
        <div className="rex-mod-row__identity">
          <button
            type="button"
            className="rex-mod-row__name"
            onClick={() => onShowMod(row.mod)}
            title={`Открыть мод ${row.mod}`}
          >
            {row.mod}
          </button>

          <div className="rex-mod-row__meta">
            <span className={`rex-class-badge rex-class-badge--${row.cls}`}>
              <ClassIcon size={13} />
              {classInfo.label}
            </span>

            <span className="rex-mod-row__section">
              {row.section || 'Без раздела'}
            </span>

            <span className="rex-mod-row__priority">
              Приоритет {String(row.priority).padStart(4, '0')}
            </span>
          </div>

          <div className="rex-mod-row__size">
            <span>{formatBytes(row.bytes)}</span>
            <span>{formatNumber(row.files)} {plural(row.files, 'файл', 'файла', 'файлов')}</span>
          </div>
        </div>

        <div className="rex-mod-row__decision">
          <span className="rex-field-caption">Решение</span>

          {row.choices.length > 1 ? (
            <select
              className="rex-select rex-decision-select"
              value={decision}
              onChange={(event) =>
                onDecision(
                  row.mod,
                  event.target.value as RecipeModDecision,
                )
              }
              aria-label={`Решение для ${row.mod}`}
              data-testid="rex-decision"
            >
              {row.choices.map((choice) => (
                <option value={choice} key={choice}>
                  {decisionLabel(choice)}
                </option>
              ))}
            </select>
          ) : (
            <span className="rex-decision-static">
              {decisionLabel(decision)}
            </span>
          )}
        </div>
      </div>

      {decision === 'manual' ? (
        <div className="rex-mod-row__link">
          <label className="rex-field-caption" htmlFor={`rex-link-${row.mod}`}>
            Ссылка для скачивания
          </label>

          <input
            id={`rex-link-${row.mod}`}
            className={`rex-input rex-link-input${
              manualLinkInvalid ? ' rex-input--invalid' : ''
            }`}
            type="url"
            inputMode="url"
            placeholder="https://..."
            value={manualLink}
            onChange={(event) => onManualLink(row.mod, event.target.value)}
            aria-invalid={manualLinkInvalid}
            data-testid="rex-link"
          />

          {manualLinkInvalid ? (
            <span className="rex-field-error">
              Ссылка должна начинаться с http:// или https://
            </span>
          ) : null}
        </div>
      ) : null}

      {row.nexus ? (
        <div className="rex-nexus-meta">
          <span>Страница Nexus #{row.nexus.modId}</span>
          <span>
            {row.nexus.fileId !== null
              ? `Файл #${row.nexus.fileId}`
              : 'Номер файла уточнит проверка'}
          </span>
          {row.nexus.version ? (
            <span>Версия {row.nexus.version}</span>
          ) : null}
          {row.nexus.fileName ? (
            <span className="rex-nexus-meta__filename">
              {row.nexus.fileName}
            </span>
          ) : null}
        </div>
      ) : null}

      <div className="rex-mod-row__badges">
        {row.fomod === 'recorded' ? (
          <span className="rex-status-badge rex-status-badge--good">
            <Check size={12} />
            FOMOD записан
          </span>
        ) : null}

        {row.foreignCopies && row.foreignCopies.files > 0 ? (
          <details className="rex-row-details rex-row-details--danger">
            <summary>
              Копии чужих файлов: {formatNumber(row.foreignCopies.files)}
              <ChevronDown size={13} />
            </summary>
            <div className="rex-row-details__content">
              <span>
                {formatBytes(row.foreignCopies.bytes)} совпадающих файлов
              </span>
              {row.foreignCopies.examples.map((example, index) => (
                <div
                  className="rex-example"
                  key={`${example.file}-${example.sameAs}-${index}`}
                >
                  <code>{example.file}</code>
                  <span>→</span>
                  <code>{example.sameAs}</code>
                </div>
              ))}
            </div>
          </details>
        ) : null}

        {row.editedFiles && row.editedFiles.files > 0 ? (
          <details className="rex-row-details rex-row-details--warning">
            <summary>
              Правки: {formatNumber(row.editedFiles.files)} {plural(row.editedFiles.files, 'файл', 'файла', 'файлов')}
              <ChevronDown size={13} />
            </summary>
            <div className="rex-row-details__content">
              {row.editedFiles.examples.map((file, index) => (
                <code className="rex-example-file" key={`${file}-${index}`}>
                  {file}
                </code>
              ))}
            </div>
          </details>
        ) : null}
      </div>

      {row.notes.length > 0 ? (
        <div className="rex-mod-row__notes">
          {row.notes.map((note, index) => (
            <span key={`${note}-${index}`}>{note}</span>
          ))}
        </div>
      ) : null}

      {options.scope === 'addon' ? (
        <div className="rex-mod-row__addon">
          <span className="rex-addon-state">
            {addonState}
          </span>

          <button
            type="button"
            className="rex-button rex-button--subtle rex-button--small"
            onClick={() => onAddonToggle(row)}
          >
            {addonAction}
          </button>
        </div>
      ) : null}
    </article>
  );
}

function ExportResult({
  result,
  copied,
  copyError,
  onCopy,
}: {
  result: RecipeExportResult;
  copied: boolean;
  copyError: string | null;
  onCopy: () => void;
}) {
  return (
    <section className="rex-result" data-testid="rex-result">
      <div className="rex-result__heading">
        <span className="rex-result__icon">
          <Check size={21} />
        </span>

        <div>
          <h3>Рецепт сохранён</h3>
          <p>Файл готов. Сборка не изменялась.</p>
        </div>
      </div>

      <div className="rex-result__file">
        <FileDown size={18} />
        <div className="rex-result__file-copy">
          <strong>{result.path}</strong>
          <span>
            {formatBytes(result.bytes)} · {formatNumber(result.mods)}{' '}
            {plural(result.mods, 'мод', 'мода', 'модов')} ·{' '}
            {formatDuration(result.ms)}
          </span>
        </div>
      </div>

      <div className="rex-result__counts">
        {result.counts
          .filter((item) => item.mods > 0)
          .map((item) => (
            <div className="rex-result-count" key={item.decision}>
              <span>{decisionLabel(item.decision)}</span>
              <strong>{formatNumber(item.mods)}</strong>
            </div>
          ))}
      </div>

      <WarningList warnings={result.warnings} title="Что учесть перед публикацией" />

      <div className="rex-nexus-page">
        <div className="rex-nexus-page__heading">
          <div>
            <h4>Текст для страницы Nexus</h4>
            <p>BBCode с требованиями и ссылками на моды.</p>
          </div>

          <button
            type="button"
            className="rex-button rex-button--secondary rex-copy-button"
            onClick={onCopy}
            data-testid="rex-copy-nexus"
          >
            {copied ? <Check size={15} /> : <Clipboard size={15} />}
            {copied ? 'Скопировано' : 'Скопировать'}
          </button>
        </div>

        <textarea
          className="rex-textarea rex-nexus-page__text"
          value={result.nexusPage}
          readOnly
          rows={12}
          aria-label="Текст для страницы Nexus"
        />

        {copyError ? (
          <span className="rex-field-error">{copyError}</span>
        ) : null}
      </div>
    </section>
  );
}

export function RecipeExport({
  activeProfile,
  profiles,
  draftKey,
  onShowMod,
}: {
  activeProfile: string;
  profiles: string[];
  /** The build and the profile the screen is open for: the draft and the running export belong to it. */
  draftKey: string;
  onShowMod: (modFolder: string) => void;
}) {
  const [draft] = useState(() => loadDraft(draftKey, activeProfile));
  const [step, setStep] = useState<WizardStep>(draft?.step ?? 1);
  const [options, setOptions] = useState<RecipeExportOptions>(() =>
    draft?.options ?? makeInitialOptions(activeProfile),
  );
  const [nameTouched, setNameTouched] = useState(draft?.nameTouched ?? false);

  const [plan, setPlan] = useState<RecipeExportPlan | null>(null);
  const [planLoading, setPlanLoading] = useState(false);
  const [planError, setPlanError] = useState<string | null>(null);
  const [planRetry, setPlanRetry] = useState(0);

  const [tasks, setTasks] = useState<TaskInfo[]>([]);
  const [exportStatus, setExportStatus] = useState<ExportStatus>('idle');
  const [exportError, setExportError] = useState<string | null>(null);
  const [result, setResult] = useState<RecipeExportResult | null>(null);
  const [stopping, setStopping] = useState(false);
  const [savePath, setSavePath] = useState(draft?.savePath ?? '');
  const [pathError, setPathError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [copyError, setCopyError] = useState<string | null>(null);

  const [classFilter, setClassFilter] = useState<ClassFilter>(draft?.classFilter ?? 'all');
  const [onlyAttention, setOnlyAttention] = useState(draft?.onlyAttention ?? false);
  const [rowSearch, setRowSearch] = useState(draft?.rowSearch ?? '');
  const [visibleLimit, setVisibleLimit] = useState(draft?.visibleLimit ?? 100);

  const alive = useRef(false);
  const planRequest = useRef(0);
  const plannedKey = useRef('');

  const optionsKey = useMemo(() => JSON.stringify(options), [options]);
  // The files picked on the check step do not change the plan.
  const planKey = useMemo(() => JSON.stringify({ ...options, files: {} }), [options]);
  const signature = useMemo(() => `${optionsKey}|${savePath}`, [optionsKey, savePath]);

  useEffect(() => {
    saveDraft(draftKey, {
      step, options, nameTouched, savePath, classFilter, onlyAttention, rowSearch, visibleLimit,
    });
  }, [draftKey, step, options, nameTouched, savePath, classFilter, onlyAttention, rowSearch, visibleLimit]);

  const updateOptions = useCallback(
    (patch: Partial<RecipeExportOptions>) => {
      setOptions((current) => ({
        ...current,
        ...patch,
      }));
    },
    [],
  );

  useEffect(() => {
    alive.current = true;

    const unsubscribe = api.onTasks((nextTasks) => {
      if (alive.current) {
        setTasks(nextTasks);
      }
    });

    const session = sessions.get(draftKey);

    if (session?.promise) {
      setStep(4);
      setStopping(session.cancelled);
      followExport(session, session.promise);
    } else if (session?.result) {
      setResult(session.result);
      setExportStatus('done');
    } else if (session?.cancelled) {
      setExportStatus('cancelled');
    } else if (session?.error) {
      setExportError(session.error);
      setExportStatus('error');
    }

    return () => {
      alive.current = false;
      unsubscribe();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    setOptions((current) => {
      if (profiles.length === 0 || profiles.includes(current.profile)) {
        return current;
      }

      const nextProfile = profiles.includes(activeProfile)
        ? activeProfile
        : profiles[0];

      return {
        ...current,
        profile: nextProfile,
        name: nameTouched
          ? current.name
          : current.scope === 'addon'
            ? `${nextProfile} — дополнение`
            : nextProfile,
      };
    });
  }, [activeProfile, profiles, nameTouched]);

  useEffect(() => {
    const shouldBuildPlan = step !== 1 || options.scope === 'addon';
    const key = `${planKey}|${planRetry}`;

    if (!shouldBuildPlan || plannedKey.current === key) {
      // Nothing to ask (a change was taken back at once): the request it started was dropped.
      setPlanLoading(false);
      setPlanError(null);
      return;
    }

    const request = ++planRequest.current;

    setPlanLoading(true);
    setPlanError(null);

    const timer = window.setTimeout(() => {
      void api
        .planRecipeExport(options)
        .then((nextPlan) => {
          if (alive.current && request === planRequest.current) {
            plannedKey.current = key;
            setPlan(nextPlan);
          }
        })
        .catch((error: unknown) => {
          if (alive.current && request === planRequest.current) {
            setPlanError(getErrorMessage(error));
          }
        })
        .finally(() => {
          if (alive.current && request === planRequest.current) {
            setPlanLoading(false);
          }
        });
    }, 300);

    return () => {
      window.clearTimeout(timer);

      if (planRequest.current === request) {
        planRequest.current += 1;
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [planKey, step, planRetry]);

  // Another filter starts from the first rows; a refreshed plan does not.
  const filtersKey = `${classFilter}|${onlyAttention}|${rowSearch}`;
  const lastFilters = useRef(filtersKey);

  useEffect(() => {
    if (lastFilters.current === filtersKey) {
      return;
    }

    lastFilters.current = filtersKey;
    touched.current = { filters: filtersKey, mods: new Set() };
    setVisibleLimit(100);
  }, [filtersKey]);

  const deferredRowSearch = useDeferredValue(
    rowSearch.trim().toLocaleLowerCase('ru-RU'),
  );

  // A row the user changes stays in the list till the filter changes: a half-typed link that already
  // looks right must not drop out of «Только требующие внимания» under the cursor.
  const touched = useRef<{ filters: string; mods: Set<string> }>({ filters: filtersKey, mods: new Set() });

  const touch = (mod: string) => {
    if (touched.current.filters !== filtersKey) {
      touched.current = { filters: filtersKey, mods: new Set() };
    }

    touched.current.mods.add(mod);
  };

  const filteredRows = useMemo(() => {
    if (!plan) {
      return [];
    }

    const kept = touched.current.filters === filtersKey ? touched.current.mods : null;

    return plan.rows.filter((row) => {
      if (kept?.has(row.mod)) {
        return true;
      }

      // «Только дополнение»: without the base build's mods; a mod taken out of the addon stays in sight.
      if (classFilter === 'addon'
        ? row.cls === 'base' && !options.exclude.includes(row.mod)
        : classFilter !== 'all' && row.cls !== classFilter) {
        return false;
      }

      if (onlyAttention && !isAttentionRow(row, options.manualLinks)) {
        return false;
      }

      if (deferredRowSearch) {
        const searchable = [
          row.mod,
          row.section ?? '',
          row.url ?? '',
          row.nexus?.fileName ?? '',
          ...row.notes,
        ]
          .join(' ')
          .toLocaleLowerCase('ru-RU');

        if (!searchable.includes(deferredRowSearch)) {
          return false;
        }
      }

      return true;
    });
  }, [
    plan,
    classFilter,
    onlyAttention,
    options.manualLinks,
    options.exclude,
    deferredRowSearch,
    filtersKey,
  ]);

  const visibleRows = useMemo(
    () => filteredRows.slice(0, visibleLimit),
    [filteredRows, visibleLimit],
  );

  const invalidManualLinks = useMemo(() => {
    if (!plan) {
      return false;
    }

    return plan.rows.some((row) => {
      if (row.decision !== 'manual') {
        return false;
      }

      const link = options.manualLinks[row.mod] ?? row.url ?? '';

      return link.length > 0 && !isHttpLink(link);
    });
  }, [plan, options.manualLinks]);

  // Only running tasks: a finished one is the notice of an earlier run.
  const planTask = tasks.find((task) => task.id === 'recipe-plan' && task.outcome === null);
  const exportTask = tasks.find((task) => task.id === 'recipe-export' && task.outcome === null);

  // A plan of this profile and scope stays on the screen while a newer one is made.
  const planIsCurrent =
    plan !== null && plan.profile === options.profile && plan.scope === options.scope;
  const showSkeleton = planLoading && !planIsCurrent;
  const daysPlan = plan !== null && plan.profile === options.profile ? plan : null;
  const resultIsFresh =
    exportStatus === 'done' && result !== null && sessions.get(draftKey)?.signature === signature;

  const selectProfile = (profile: string) => {
    updateOptions({
      profile,
      name: nameTouched
        ? options.name
        : options.scope === 'addon'
          ? `${profile} — дополнение`
          : profile,
    });
  };

  const selectScope = (scope: RecipeScope) => {
    if (scope === options.scope) {
      return;
    }

    // The user's own mods first: in an addon they are a small part of a long list.
    setClassFilter(scope === 'addon' ? 'addon' : 'all');
    updateOptions({
      scope,
      name: nameTouched
        ? options.name
        : scope === 'addon'
          ? `${options.profile} — дополнение`
          : options.profile,
      baseDay: null,
      include: [],
      exclude: [],
    });
  };

  const setDecision = (mod: string, decision: RecipeModDecision) => {
    touch(mod);
    updateOptions({
      decisions: {
        ...options.decisions,
        [mod]: decision,
      },
    });
  };

  const pickFile = (mod: string, fileId: number | null) => {
    setOptions((current) => {
      const files = { ...current.files };

      if (fileId === null) {
        delete files[mod];
      } else {
        files[mod] = fileId;
      }

      return { ...current, files };
    });
  };

  const setManualLink = (mod: string, value: string) => {
    touch(mod);
    // An empty string is kept: the user took the link away (meta.ini's does not come back).
    updateOptions({
      manualLinks: { ...options.manualLinks, [mod]: value },
    });
  };

  const toggleAddonMod = (row: RecipeModRow) => {
    const without = (list: string[]) => list.filter((mod) => mod !== row.mod);
    touch(row.mod);

    if (options.exclude.includes(row.mod) && row.decision !== 'base') {
      updateOptions({ exclude: without(options.exclude) });
    } else if (row.cls === 'base') {
      updateOptions({ include: [...without(options.include), row.mod], exclude: without(options.exclude) });
    } else if (options.include.includes(row.mod)) {
      updateOptions({ include: without(options.include) });
    } else {
      updateOptions({ exclude: [...without(options.exclude), row.mod] });
    }
  };

  const retryPlan = () => {
    setPlanError(null);
    setPlanRetry((current) => current + 1);
  };

  const chooseSavePath = async () => {
    setPathError(null);

    try {
      const path = await api.pickRecipeSavePath(options.name);

      if (path) {
        setSavePath(path);
      }
    } catch (error) {
      setPathError(getErrorMessage(error));
    }
  };

  function followExport(session: ExportSession, promise: Promise<RecipeExportResult>) {
    setExportStatus('running');

    promise
      .then((nextResult) => {
        if (alive.current) {
          setResult(nextResult);
          setExportStatus('done');
        }
      })
      .catch((error: unknown) => {
        if (!alive.current) {
          return;
        }

        if (session.cancelled) {
          setExportStatus('cancelled');
        } else {
          setExportError(getErrorMessage(error));
          setExportStatus('error');
        }
      })
      .finally(() => {
        if (alive.current) {
          setStopping(false);
        }
      });
  }

  const runExport = () => {
    if (!canExport || exportStatus === 'running') {
      return;
    }

    setStopping(false);
    setExportError(null);
    setResult(null);
    setCopied(false);
    setCopyError(null);

    const promise = api.exportRecipe(options, savePath);
    const session: ExportSession = { promise, result: null, error: null, cancelled: false, signature };
    sessions.set(draftKey, session);
    promise.then(
      (nextResult) => {
        session.promise = null;
        session.result = nextResult;
      },
      (error: unknown) => {
        session.promise = null;
        session.error = getErrorMessage(error);
      },
    );
    followExport(session, promise);
  };

  const cancelExport = async () => {
    const session = sessions.get(draftKey);

    if (!session?.promise) {
      return;
    }

    session.cancelled = true;
    setStopping(true);

    try {
      await api.cancelRecipeExport();
    } catch (error) {
      session.cancelled = false;
      setStopping(false);
      setExportError(getErrorMessage(error));
    }
  };

  const copyNexusPage = async () => {
    if (!result) {
      return;
    }

    setCopyError(null);

    try {
      await navigator.clipboard.writeText(result.nexusPage);
      setCopied(true);
    } catch {
      setCopied(false);
      setCopyError('Не удалось скопировать текст. Проверьте разрешение на буфер обмена.');
    }
  };

  const goToStep = (nextStep: WizardStep) => {
    if (nextStep < step) {
      setStep(nextStep);
    }
  };

  const canContinueToStepThree =
    planIsCurrent && !planLoading && !planError && !invalidManualLinks;

  const canExport =
    savePath !== '' && planIsCurrent && !planLoading && !planError && !invalidManualLinks;

  const exportProgress =
    exportTask?.progress == null
      ? null
      : Math.max(0, Math.min(100, Math.round(exportTask.progress * 100)));

  // What the recipe's mods take installed: their folders in this build (the base build's, the left out ones
  // and the game's own content aside: the recipe does not install those).
  const installBytes = plan && planIsCurrent
    ? plan.decided
      .filter((item) => item.decision !== 'leave-out' && item.decision !== 'base' && item.decision !== 'requirement')
      .reduce((sum, item) => sum + item.bytes, 0)
    : null;

  const stepItems: { value: WizardStep; title: string }[] = [
    { value: 1, title: 'Что войдёт' },
    { value: 2, title: 'Откуда каждый мод' },
    { value: 3, title: 'Проверка на Nexus' },
    { value: 4, title: 'Сохранить' },
  ];

  return (
    <div className="rex-root" data-testid="rex-root">
      <header className="rex-header">
        <div className="rex-header__title">
          <span className="rex-header__icon">
            <FileDown size={21} />
          </span>

          <div>
            <span className="rex-eyebrow">Рецепты</span>
            <h2>Экспорт рецепта</h2>
            <p>Соберите файл .dxrecipe для передачи своей сборки.</p>
          </div>
        </div>

        <span className="rex-offline">
          <span />
          {step === 3 ? 'Интернет — только по нажатию' : 'Без интернета'}
        </span>
      </header>

      <nav className="rex-steps" aria-label="Шаги экспорта">
        {stepItems.map((item, index) => {
          const isCurrent = step === item.value;
          const isComplete = step > item.value;
          const isAvailable = item.value < step;

          return (
            <div className="rex-step-item" key={item.value}>
              <button
                type="button"
                className={`rex-step-button${
                  isCurrent ? ' rex-step-button--active' : ''
                }${isComplete ? ' rex-step-button--complete' : ''}`}
                onClick={() => goToStep(item.value)}
                disabled={!isAvailable && !isCurrent}
                aria-current={isCurrent ? 'step' : undefined}
              >
                <span className="rex-step-button__number">
                  {isComplete ? <Check size={14} /> : item.value}
                </span>
                <span>{item.title}</span>
              </button>

              {index < stepItems.length - 1 ? (
                <span className="rex-step-divider" aria-hidden="true" />
              ) : null}
            </div>
          );
        })}
      </nav>

      {step === 1 ? (
        <section
          className="rex-step-content rex-step-content--enter"
          data-testid="rex-step-1"
        >
          <div className="rex-section-heading">
            <div>
              <span className="rex-eyebrow">Шаг 1 из 4</span>
              <h3>Что войдёт в рецепт</h3>
              <p>Выберите профиль и определите состав будущего файла.</p>
            </div>
          </div>

          <div className="rex-card rex-card--form">
            <div className="rex-form-field">
              <label htmlFor="rex-profile">Профиль</label>
              <select
                id="rex-profile"
                className="rex-select"
                value={options.profile}
                onChange={(event) => selectProfile(event.target.value)}
              >
                {profiles.length === 0 ? (
                  <option value={options.profile}>{options.profile}</option>
                ) : (
                  profiles.map((profile) => (
                    <option value={profile} key={profile}>
                      {profile}
                    </option>
                  ))
                )}
              </select>
            </div>

            <div className="rex-form-field">
              <span className="rex-field-caption">Что экспортировать</span>

              <div className="rex-scope-grid">
                <ScopeCard
                  scope="full"
                  selected={options.scope === 'full'}
                  title="Полный рецепт"
                  description="Для себя и друзей: вся сборка"
                  onClick={selectScope}
                  testId="rex-scope-full"
                />

                <ScopeCard
                  scope="addon"
                  selected={options.scope === 'addon'}
                  title="Дополнение поверх основной сборки"
                  description="Для публикации: только ваши моды поверх основы"
                  onClick={selectScope}
                  testId="rex-scope-addon"
                />
              </div>
            </div>

            {options.scope === 'addon' ? (
              <div className="rex-base-day">
                <div className="rex-base-day__heading">
                  <div>
                    <label htmlFor="rex-base-day">
                      Основа — моды, появившиеся по день (включительно)
                    </label>
                    <span>
                      Моды, установленные после выбранного дня, попадут в
                      дополнение.
                    </span>
                  </div>

                  {plan?.detectedBaseDay ? (
                    <span className="rex-detected-badge">
                      <Star size={12} />
                      Найдено DXMod
                    </span>
                  ) : null}
                </div>

                <select
                  id="rex-base-day"
                  className="rex-select"
                  value={options.baseDay ?? daysPlan?.detectedBaseDay ?? ''}
                  onChange={(event) =>
                    updateOptions({
                      baseDay: event.target.value || null,
                    })
                  }
                  disabled={!daysPlan || daysPlan.days.length === 0}
                  data-testid="rex-base-day"
                >
                  {!daysPlan ? (
                    <option value="">
                      {planLoading
                        ? 'Определяем даты установки…'
                        : 'Данные о датах пока не загружены'}
                    </option>
                  ) : null}

                  {daysPlan?.days.map((day) => (
                    <option value={day.day} key={day.day}>
                      {formatDay(day.day)} · {formatNumber(day.mods)}{' '}
                      {plural(day.mods, 'мод', 'мода', 'модов')}
                      {day.day === daysPlan.detectedBaseDay
                        ? ' · найдено DXMod'
                        : ''}
                    </option>
                  ))}
                </select>

                {planError ? (
                  <div className="rex-inline-error">
                    <span>{planError}</span>
                    <button
                      type="button"
                      className="rex-text-button"
                      onClick={retryPlan}
                    >
                      Повторить
                    </button>
                  </div>
                ) : null}

                {!planLoading && daysPlan && daysPlan.days.length === 0 ? (
                  <span className="rex-field-hint">
                    В профиле пока нет данных о датах появления папок модов.
                  </span>
                ) : null}

                <div className="rex-form-field">
                  <label htmlFor="rex-base-name">Название основной сборки</label>
                  <input
                    id="rex-base-name"
                    className="rex-input"
                    value={options.baseName}
                    onChange={(event) =>
                      updateOptions({ baseName: event.target.value })
                    }
                    placeholder="Что игрок ставит первым"
                  />
                  <span className="rex-field-hint">
                    Игрок поставит её до вашего дополнения: назовите сборку и её
                    версию.
                  </span>
                </div>
              </div>
            ) : null}

            <div className="rex-options-list">
              <label className="rex-check-row">
                <input
                  type="checkbox"
                  checked={options.onlyEnabled}
                  onChange={(event) =>
                    updateOptions({ onlyEnabled: event.target.checked })
                  }
                />
                <span className="rex-check-row__box" aria-hidden="true">
                  <Check size={13} />
                </span>
                <span className="rex-check-row__text">
                  <strong>Только включённые моды</strong>
                  <small>Выключенные моды не будут добавлены в рецепт.</small>
                </span>
              </label>

              <label className="rex-check-row">
                <input
                  type="checkbox"
                  checked={options.profileIni}
                  onChange={(event) =>
                    updateOptions({ profileIni: event.target.checked })
                  }
                />
                <span className="rex-check-row__box" aria-hidden="true">
                  <Check size={13} />
                </span>
                <span className="rex-check-row__text">
                  <strong>Настройки профиля (INI)</strong>
                  <small>Добавить настройки выбранного профиля.</small>
                </span>
              </label>

              <label className="rex-check-row rex-check-row--overwrite">
                <input
                  type="checkbox"
                  checked={options.overwrite}
                  onChange={(event) =>
                    updateOptions({ overwrite: event.target.checked })
                  }
                />
                <span className="rex-check-row__box" aria-hidden="true">
                  <Check size={13} />
                </span>
                <span className="rex-check-row__text">
                  <strong>Overwrite целиком</strong>
                  <small>
                    {plan
                      ? `Размер: ${formatBytes(plan.overwriteBytes)}. Там бывают чужие файлы.`
                      : 'В Overwrite могут находиться чужие файлы.'}
                  </small>
                </span>
                <span className="rex-overwrite-warning">
                  <CircleAlert size={14} />
                  Проверьте содержимое
                </span>
              </label>
            </div>
          </div>

          <div className="rex-card rex-card--form">
            <div className="rex-section-heading rex-section-heading--compact">
              <div>
                <h3>Информация о рецепте</h3>
                <p>Эти сведения будут записаны в файл.</p>
              </div>
            </div>

            <div className="rex-form-grid">
              <div className="rex-form-field rex-form-field--wide">
                <label htmlFor="rex-name">Название рецепта</label>
                <input
                  id="rex-name"
                  className="rex-input"
                  value={options.name}
                  onChange={(event) => {
                    setNameTouched(true);
                    updateOptions({ name: event.target.value });
                  }}
                  placeholder="Название рецепта"
                />
              </div>

              <div className="rex-form-field">
                <label htmlFor="rex-author">Автор</label>
                <input
                  id="rex-author"
                  className="rex-input"
                  value={options.author}
                  onChange={(event) =>
                    updateOptions({ author: event.target.value })
                  }
                  placeholder="Имя автора"
                />
              </div>

              <div className="rex-form-field">
                <label htmlFor="rex-version">Версия</label>
                <input
                  id="rex-version"
                  className="rex-input"
                  value={options.version}
                  onChange={(event) =>
                    updateOptions({ version: event.target.value })
                  }
                  placeholder="1.0"
                />
              </div>
            </div>
          </div>

          <div className="rex-info-note">
            <Info size={17} />
            <span>
              Без интернета. Точные номера файлов, удалённые и архивные файлы и
              пометка 18+ — на шаге «Проверка на Nexus», его можно пропустить.
            </span>
          </div>

          <div className="rex-footer-actions rex-footer-actions--end">
            <button
              type="button"
              className="rex-button rex-button--primary"
              onClick={() => setStep(2)}
              disabled={!options.profile.trim() || !options.name.trim()}
              data-testid="rex-next"
            >
              Далее
              <ArrowRight size={16} />
            </button>
          </div>
        </section>
      ) : null}

      {step === 2 ? (
        <section
          className="rex-step-content rex-step-content--enter"
          data-testid="rex-step-2"
        >
          <div className="rex-section-heading">
            <div>
              <span className="rex-eyebrow">Шаг 2 из 4</span>
              <h3>Откуда каждый мод</h3>
              <p>
                Проверьте источники и решите, как каждый мод попадёт в рецепт.
              </p>
            </div>

            <button
              type="button"
              className="rex-button rex-button--secondary rex-refresh-button"
              onClick={retryPlan}
              disabled={planLoading}
              title="Пересчитать план"
            >
              <RefreshCw size={15} />
              Пересчитать
            </button>
          </div>

          {showSkeleton ? <LoadingPlan task={planTask} /> : null}

          {!showSkeleton && planError ? (
            <div className="rex-error-card" role="alert">
              <CircleAlert size={19} />
              <div>
                <strong>Не удалось построить план</strong>
                <p>{planError}</p>
                <button
                  type="button"
                  className="rex-button rex-button--secondary"
                  onClick={retryPlan}
                >
                  <RefreshCw size={14} />
                  Повторить
                </button>
              </div>
            </div>
          ) : null}

          {!showSkeleton && plan && planIsCurrent ? (
            <>
              <DecisionSummary plan={plan} />

              <WarningList warnings={plan.warnings} testId="rex-warnings" />

              <div className="rex-list-toolbar">
                <div className="rex-list-toolbar__title">
                  <div>
                    <h3>Состав рецепта</h3>
                    <span>
                      Показано {formatNumber(visibleRows.length)} из{' '}
                      {formatNumber(filteredRows.length)}
                    </span>
                  </div>

                  {planLoading ? (
                    <span className="rex-updating" role="status">
                      <Loader2 size={13} />
                      Обновляю…
                    </span>
                  ) : null}
                </div>

                <div className="rex-list-filters">
                  <label className="rex-search">
                    <Search size={16} />
                    <input
                      type="search"
                      value={rowSearch}
                      onChange={(event) => setRowSearch(event.target.value)}
                      placeholder="Найти мод…"
                      aria-label="Поиск по модам"
                    />
                    {rowSearch ? (
                      <button
                        type="button"
                        onClick={() => setRowSearch('')}
                        aria-label="Очистить поиск"
                      >
                        <X size={14} />
                      </button>
                    ) : null}
                  </label>

                  <select
                    className="rex-select rex-filter-select"
                    value={classFilter}
                    onChange={(event) =>
                      setClassFilter(event.target.value as ClassFilter)
                    }
                    aria-label="Фильтр по классу"
                  >
                    {CLASS_FILTERS.filter(({ value }) => value !== 'addon' || options.scope === 'addon').map((filter) => (
                      <option value={filter.value} key={filter.value}>
                        {filter.label}
                      </option>
                    ))}
                  </select>

                  <label className="rex-attention-filter">
                    <input
                      type="checkbox"
                      checked={onlyAttention}
                      onChange={(event) =>
                        setOnlyAttention(event.target.checked)
                      }
                    />
                    <span>Только требующие внимания</span>
                  </label>
                </div>
              </div>

              <div className="rex-mod-list" data-testid="rex-list">
                {visibleRows.length === 0 ? (
                  <div className="rex-empty-state">
                    <Search size={22} />
                    <strong>Ничего не найдено</strong>
                    <span>
                      {classFilter === 'addon'
                        ? 'Моды основы скрыты: чтобы найти мод основы, выберите «Все классы».'
                        : 'Измените фильтры или поисковый запрос.'}
                    </span>
                  </div>
                ) : (
                  visibleRows.map((row) => (
                    <RecipeModItem
                      key={row.mod}
                      row={row}
                      options={options}
                      onDecision={setDecision}
                      onManualLink={setManualLink}
                      onShowMod={onShowMod}
                      onAddonToggle={toggleAddonMod}
                    />
                  ))
                )}
              </div>

              {visibleRows.length < filteredRows.length ? (
                <button
                  type="button"
                  className="rex-button rex-button--load-more"
                  onClick={() =>
                    setVisibleLimit((current) =>
                      Math.min(current + 100, filteredRows.length),
                    )
                  }
                >
                  Показать ещё (
                  {formatNumber(filteredRows.length - visibleRows.length)})
                </button>
              ) : null}

              {invalidManualLinks ? (
                <div className="rex-inline-error rex-inline-error--bottom">
                  <CircleAlert size={15} />
                  <span>
                    Исправьте ссылки: они должны начинаться с http:// или
                    https://.
                  </span>
                </div>
              ) : null}

              <div className="rex-footer-actions">
                <button
                  type="button"
                  className="rex-button rex-button--secondary"
                  onClick={() => setStep(1)}
                  data-testid="rex-back"
                >
                  <ArrowLeft size={16} />
                  Назад
                </button>

                <button
                  type="button"
                  className="rex-button rex-button--primary"
                  onClick={() => setStep(3)}
                  disabled={!canContinueToStepThree}
                  data-testid="rex-next"
                >
                  К проверке на Nexus
                  <ArrowRight size={16} />
                </button>
              </div>
            </>
          ) : null}
        </section>
      ) : null}

      {step === 3 ? (
        <section
          className="rex-step-content rex-step-content--enter"
          data-testid="rex-step-3"
        >
          <div className="rex-section-heading">
            <div>
              <span className="rex-eyebrow">Шаг 3 из 4</span>
              <h3>Проверка на Nexus</h3>
              <p>
                Есть ли ещё на Nexus файлы, на которые ссылается рецепт, и какие именно. Шаг можно
                пропустить.
              </p>
            </div>
          </div>

          <RecipeCheckStep
            options={options}
            installBytes={installBytes}
            onPick={pickFile}
            onLeaveOut={(mod) => setDecision(mod, 'leave-out')}
            onBringBack={(mod) => setDecision(mod, 'link')}
            onShowMod={onShowMod}
          />

          <div className="rex-footer-actions">
            <button
              type="button"
              className="rex-button rex-button--secondary"
              onClick={() => setStep(2)}
              data-testid="rex-back"
            >
              <ArrowLeft size={16} />
              Назад
            </button>

            <button
              type="button"
              className="rex-button rex-button--primary"
              onClick={() => setStep(4)}
              data-testid="rex-next"
            >
              К сохранению
              <ArrowRight size={16} />
            </button>
          </div>
        </section>
      ) : null}

      {step === 4 ? (
        <section
          className="rex-step-content rex-step-content--enter"
          data-testid="rex-step-4"
        >
          <div className="rex-section-heading">
            <div>
              <span className="rex-eyebrow">Шаг 4 из 4</span>
              <h3>Сохранить рецепт</h3>
              <p>Проверьте итог и выберите место для файла .dxrecipe.</p>
            </div>
          </div>

          {showSkeleton ? <LoadingPlan task={planTask} /> : null}

          {!showSkeleton && planError ? (
            <div className="rex-error-card" role="alert">
              <CircleAlert size={19} />
              <div>
                <strong>Не удалось построить план</strong>
                <p>{planError}</p>
                <button
                  type="button"
                  className="rex-button rex-button--secondary"
                  onClick={retryPlan}
                >
                  <RefreshCw size={14} />
                  Повторить
                </button>
              </div>
            </div>
          ) : null}

          {plan && planIsCurrent ? (
            <div className="rex-save-summary">
              <div className="rex-save-summary__main">
                <span className="rex-eyebrow">Итоговый план</span>
                <strong>{formatNumber(plan.rows.length)}</strong>
                <span>{plural(plan.rows.length, 'мод', 'мода', 'модов')}</span>
              </div>

              <div className="rex-save-summary__decisions">
                {DECISION_ORDER.map((decision) => {
                  const item = plan.decided.find(
                    (entry) => entry.decision === decision,
                  );

                  if (!item || item.mods <= 0) {
                    return null;
                  }

                  return (
                    <div className="rex-save-summary__decision" key={decision}>
                      <span>{DECISION_META[decision].label}</span>
                      <strong>{formatNumber(item.mods)}</strong>
                    </div>
                  );
                })}
              </div>

              <div className="rex-save-summary__size">
                <span>Свои файлы в рецепте</span>
                <strong>{formatGigabytes(plan.bundleBytes)}</strong>
              </div>
            </div>
          ) : null}

          {plan && planIsCurrent && !resultIsFresh && exportStatus !== 'running' ? (
            <WarningList warnings={plan.warnings} />
          ) : null}

          <div className="rex-card rex-save-card">
            <div className="rex-save-card__heading">
              <div className="rex-save-card__icon">
                <FileDown size={19} />
              </div>
              <div>
                <h3>Куда сохранить</h3>
                <p>Выберите место, где будет создан файл рецепта.</p>
              </div>
            </div>

            <div className="rex-save-path">
              <div className="rex-save-path__value">
                {savePath ? (
                  <>
                    <Check size={16} />
                    <span title={savePath}>{savePath}</span>
                  </>
                ) : (
                  <span className="rex-save-path__placeholder">
                    Файл ещё не выбран
                  </span>
                )}
              </div>

              <button
                type="button"
                className="rex-button rex-button--secondary"
                onClick={chooseSavePath}
                disabled={exportStatus === 'running'}
                data-testid="rex-pick-path"
              >
                Выбрать файл…
              </button>
            </div>

            {pathError ? (
              <div className="rex-field-error">{pathError}</div>
            ) : null}
          </div>

          {exportStatus === 'running' ? (
            <div className="rex-export-progress" aria-live="polite">
              <div className="rex-export-progress__heading">
                <span className="rex-spinner">
                  <Loader2 size={19} />
                </span>

                <div>
                  <strong>
                    {exportTask?.title || 'Создаём файл рецепта'}
                  </strong>
                  <span>
                    {exportTask?.detail || 'Подготавливаем данные и файлы…'}
                  </span>
                </div>
              </div>

              <div className="rex-progress">
                <div className="rex-progress__track">
                  {exportProgress === null ? (
                    <div className="rex-progress__value" />
                  ) : (
                    <div
                      className="rex-progress__value"
                      style={{ width: `${exportProgress}%` }}
                    />
                  )}
                </div>

                <span className="rex-progress__label">
                  {exportProgress === null ? 'Выполняется' : `${exportProgress}%`}
                </span>
              </div>

              <button
                type="button"
                className="rex-button rex-button--danger"
                onClick={cancelExport}
                disabled={stopping}
                data-testid="rex-cancel"
              >
                <StopCircle size={15} />
                {stopping ? 'Останавливаю…' : 'Остановить'}
              </button>
            </div>
          ) : null}

          {exportStatus === 'error' ? (
            <div className="rex-error-card" role="alert">
              <CircleAlert size={19} />
              <div>
                <strong>Не удалось экспортировать рецепт</strong>
                <p>{exportError}</p>
              </div>
            </div>
          ) : null}

          {exportStatus === 'cancelled' ? (
            <div className="rex-info-note" role="status" data-testid="rex-cancelled">
              <Info size={17} />
              <span>Экспорт остановлен: файл рецепта не записан.</span>
            </div>
          ) : null}

          {exportStatus === 'done' && !resultIsFresh ? (
            <div className="rex-info-note" role="status" data-testid="rex-stale">
              <Info size={17} />
              <span>
                После прошлого экспорта решения или файл изменились: экспортируйте
                ещё раз.
              </span>
            </div>
          ) : null}

          {exportStatus !== 'running' ? (
            <div className="rex-export-actions">
              <button
                type="button"
                className="rex-button rex-button--primary rex-export-button"
                onClick={runExport}
                disabled={!canExport}
                data-testid="rex-export"
              >
                <FileDown size={16} />
                {resultIsFresh ? 'Экспортировать ещё раз' : 'Экспортировать'}
              </button>

              {!savePath ? (
                <span>Сначала выберите файл для сохранения.</span>
              ) : planLoading ? (
                <span>Проверяю состав рецепта…</span>
              ) : invalidManualLinks ? (
                <span>Исправьте ссылки на шаге 2.</span>
              ) : null}
            </div>
          ) : null}

          {resultIsFresh && result ? (
            <ExportResult
              result={result}
              copied={copied}
              copyError={copyError}
              onCopy={copyNexusPage}
            />
          ) : null}

          <div className="rex-footer-actions">
            <button
              type="button"
              className="rex-button rex-button--secondary"
              onClick={() => setStep(3)}
              disabled={exportStatus === 'running'}
              data-testid="rex-back"
            >
              <ArrowLeft size={16} />
              Назад
            </button>
          </div>
        </section>
      ) : null}
    </div>
  );
}
