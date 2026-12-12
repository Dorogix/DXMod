import { useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle, CheckCircle2, ChevronDown, Copy, Eye,
  EyeOff, FileText, Info, Languages, Loader2,
  RefreshCw, Search, Trash2, Wrench,
} from 'lucide-react';
import { Modal } from '../Dialogs';
import { RuCandidates, RuSearchBar, RuSearchTag } from './RuTranslations';
import { RuInstalledTranslations } from './RuInstallDialog';
import { RuNamesPanel, RuNamesTag } from './RuNames';
import '../../RuNames.css';
import '../../RuInstall.css';
import '../../RuTranslations.css';
import type {
  InstallResult,
  RuMenu,
  RuMenuCopyPlan,
  RuModRow,
  RuPlugin,
  RuRadarReport,
  RuRegression,
  RuStatus,
  RuCandidate,
} from '../../api/contract';

type ScreenTab = 'mods' | 'regressions';
type ModFilter = 'needs' | 'none' | 'partial' | 'ru' | 'nexus' | 'all';
type RebuildTool = 'synthesis' | 'dyndolod' | 'eslifier';

type CopyDialog = {
  kind: 'copy';
  bases: string[];
  planning: boolean;
  plan: RuMenuCopyPlan | null;
  saving: boolean;
  result: InstallResult | null;
  error: string | null;
};

type RemoveDialog = {
  kind: 'remove';
  bases: string[];
  saving: boolean;
  finished: boolean;
  error: string | null;
};

type DialogState = CopyDialog | RemoveDialog;

const FILTERS: { value: ModFilter; label: string }[] = [
  { value: 'needs', label: 'Нужен перевод' },
  { value: 'none', label: 'Нет русского' },
  { value: 'partial', label: 'Частично' },
  { value: 'ru', label: 'Есть русский' },
  { value: 'nexus', label: 'Есть перевод на Nexus' },
  { value: 'all', label: 'Все' },
];

const STATUS_LABEL: Record<RuStatus, string> = {
  ru: 'Есть русский',
  partial: 'Частично',
  none: 'Нет русского',
  nothing: 'Нечего переводить',
};

const TEXT_LABEL: Record<RuPlugin['text'], string> = {
  ru: 'русский',
  mixed: 'смешанный',
  'mostly-en': 'почти весь английский',
  en: 'английский',
  'no-text': 'без текста',
};

const MENU_LABEL: Record<RuMenu['state'], string> = {
  ru: 'русское',
  mixed: 'частично',
  'english-copy': 'копия английского',
  missing: 'нет русского файла — $ключи',
  'other-only': 'только другой язык',
};

const STRINGS_LABEL: Record<NonNullable<RuPlugin['strings']>, string> = {
  full: 'русские строки есть',
  partial: 'русских строк не хватает',
  missing: 'нет русских строк',
  english: 'в русских строках английский текст',
};

const REBUILD_LABEL: Record<RebuildTool, string> = {
  synthesis: 'Пересобрать Synthesis',
  dyndolod: 'Пересобрать DynDOLOD',
  eslifier: 'Пересобрать ESLifier',
};

function number(value: number): string {
  return value.toLocaleString('ru-RU');
}

function plural(value: number, one: string, few: string, many: string): string {
  const absolute = Math.abs(Math.trunc(value));
  const lastTwo = absolute % 100;
  const last = absolute % 10;

  if (lastTwo >= 11 && lastTwo <= 14) return many;
  if (last === 1) return one;
  if (last >= 2 && last <= 4) return few;
  return many;
}

function quantity(
  value: number,
  one: string,
  few: string,
  many: string,
): string {
  return `${number(value)} ${plural(value, one, few, many)}`;
}

function scannedDate(value: string | null): string {
  if (!value) return 'ещё не проверяли';

  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return 'дата неизвестна';

  const two = (part: number) => String(part).padStart(2, '0');

  return `${two(date.getDate())}.${two(date.getMonth() + 1)}, ${two(date.getHours())}:${two(date.getMinutes())}`;
}

function uniqueBases(bases: string[]): string[] {
  const seen = new Set<string>();

  return bases.filter((base) => {
    const normalized = base.toLocaleLowerCase();

    if (!base.trim() || seen.has(normalized)) return false;

    seen.add(normalized);
    return true;
  });
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function statusClass(status: RuStatus): string {
  return `rr-status--${status}`;
}

function StatusChip({ status }: { status: RuStatus }) {
  return (
    <span className={`rr-status ${statusClass(status)}`}>
      {STATUS_LABEL[status]}
    </span>
  );
}

function TypeChips({
  entries,
}: {
  entries: { type: string; label: string; count: number }[];
}) {
  if (entries.length === 0) return null;

  return (
    <div className="rr-tags rr-type-tags">
      {entries.map((item, index) => (
        <span className="rr-tag" key={`${item.type}-${index}`}>
          {item.label} {number(item.count)}
        </span>
      ))}
    </div>
  );
}

function PluginDetails({ plugin }: { plugin: RuPlugin }) {
  const byType = plugin.byType.map((entry) => ({
    type: entry.type,
    label: entry.label,
    count: entry.latin > 0 ? entry.latin : entry.cyrillic,
  }));

  return (
    <article className="rr-detail-card">
      <div className="rr-detail-card__top">
        <FileText size={16} aria-hidden="true" />
        <strong className="rr-break">{plugin.name}</strong>
        {plugin.light && <span className="rr-tag">лёгкий</span>}
        {plugin.localized && <span className="rr-tag">локализованный</span>}
      </div>

      <div className="rr-detail-card__line">
        <span className={`rr-verdict rr-verdict--${plugin.text}`}>
          {TEXT_LABEL[plugin.text]}
        </span>
        <span>
          кириллица {number(plugin.cyrillic)} · латиница {number(plugin.latin)}
        </span>
        {plugin.chargenLatin > 0 && (
          <span className="rr-subtle">
            причёски и глаза: {number(plugin.chargenLatin)} латинских строк
          </span>
        )}
      </div>

      <TypeChips entries={byType} />

      {plugin.examples.length > 0 && (
        <div className="rr-examples" aria-label="Примеры английских строк">
          {plugin.examples.slice(0, 3).map((example, index) => (
            <q key={`${index}-${example}`}>{example}</q>
          ))}
        </div>
      )}

      {plugin.winnerMod && (
        <p className="rr-detail-note">
          Файл берётся из мода «{plugin.winnerMod}»
        </p>
      )}

      {plugin.localized && plugin.strings !== null && (
        <p className="rr-detail-note">
          {STRINGS_LABEL[plugin.strings]}
          {plugin.stringsIn &&
            ` · ${plugin.stringsIn === 'loose' ? 'в папке' : 'в BSA'}`}
        </p>
      )}

      {plugin.hiddenRussianIn && (
        <p className="rr-detail-note rr-detail-note--warning">
          {/* hiddenRussianIn: the mod with the Russian copy; winnerMod: the copy the game loads instead. */}
          Русский перевод из «{plugin.hiddenRussianIn}» скрыт копией из «{plugin.winnerMod}»
        </p>
      )}
    </article>
  );
}

function MenuDetails({
  menu,
  onCopy,
  onRemove,
  writeBlocked,
}: {
  menu: RuMenu;
  onCopy(base: string): void;
  onRemove(base: string): void;
  writeBlocked: string | null;
}) {
  const canCopy =
    menu.state === 'missing' &&
    menu.kind === 'txt' &&
    menu.pluginMatch &&
    !menu.dxmodCopy;

  return (
    <article className="rr-detail-card rr-menu-card">
      <div className="rr-detail-card__top">
        <Languages size={16} aria-hidden="true" />
        <strong className="rr-break">{menu.base}</strong>
        <span className={`rr-menu-state rr-menu-state--${menu.state}`}>
          {MENU_LABEL[menu.state]}
        </span>
      </div>

      <p className="rr-detail-note">
        {menu.source === 'loose' ? 'в папке' : 'в BSA'} · из мода «{menu.provider}»
        {' · '}{quantity(menu.keysTotal, 'ключ', 'ключа', 'ключей')}
      </p>

      {menu.keysMissing > 0 && (
        <p className="rr-detail-note rr-detail-note--warning">
          нет перевода для {quantity(menu.keysMissing, 'ключ', 'ключа', 'ключей')}
        </p>
      )}

      {menu.kind === 'mcm-helper' && (
        <p className="rr-detail-note">
          текст в config.json — копией не исправить
        </p>
      )}

      {menu.kind === 'script' && (
        <p className="rr-detail-note">
          текст в скрипте — копией не исправить
        </p>
      )}

      {canCopy && (
        <button
          className="button small-button rr-detail-action"
          type="button"
          onClick={() => onCopy(menu.base)}
          title={writeBlocked ?? undefined}
        >
          <Copy size={14} aria-hidden="true" />
          Сделать русский файл из английского
        </button>
      )}

      {menu.dxmodCopy && (menu.state === 'ru' || menu.state === 'mixed') && (
        <p className="rr-detail-note rr-detail-note--warning">
          В копии уже есть русский текст — похоже, её правили вручную.
          При «Убрать копию» файл переедет в dxmod\replaced.
        </p>
      )}

      {menu.dxmodCopy && (
        <button
          className="button small-button rr-detail-action"
          type="button"
          onClick={() => onRemove(menu.base)}
          title={writeBlocked ?? undefined}
        >
          <Trash2 size={14} aria-hidden="true" />
          Убрать копию
        </button>
      )}
    </article>
  );
}

export function RuRadarScreen(props: {
  report: RuRadarReport | null;
  loading: boolean;
  error: string | null;
  writeBlocked: string | null;
  onScan(): void;
  onHide(modIds: number[], hidden: boolean): Promise<void>;
  onShowMod(name: string): void;
  onPlanMenus(bases: string[]): Promise<RuMenuCopyPlan>;
  onMakeMenus(bases: string[]): Promise<InstallResult>;
  onRemoveMenus(bases: string[]): Promise<void>;
  onRebuild(tool: 'synthesis' | 'dyndolod' | 'eslifier'): void;
  onFindTranslations(modIds: number[], refresh: boolean): Promise<void>;
  onStopSearch(): Promise<void>;
  onOpenNexusPage(nexusModId: number): void;
  onSettings(): void;
  onInstallTranslation(row: RuModRow, candidate: RuCandidate): void;
  onRemoveTranslation(modName: string): Promise<void>;
  namesBusy: boolean;
  onOpenNames(): void;
  onRemoveNames(): void;
  onOpenDsdPage(): void;
}) {
  const {
    report,
    loading,
    error,
    writeBlocked,
    onScan,
    onHide,
    onShowMod,
    onPlanMenus,
    onMakeMenus,
    onRemoveMenus,
    onRebuild,
    onFindTranslations,
    onStopSearch,
    onOpenNexusPage,
    onSettings,
    onInstallTranslation,
    onRemoveTranslation,
    namesBusy,
    onOpenNames,
    onRemoveNames,
    onOpenDsdPage,
  } = props;

  const id = useId();
  const requestToken = useRef(0);

  const [tab, setTab] = useState<ScreenTab>('mods');
  const [filter, setFilter] = useState<ModFilter>('needs');
  const [hideMinor, setHideMinor] = useState(true);
  const [showHidden, setShowHidden] = useState(false);
  const [query, setQuery] = useState('');
  const [expanded, setExpanded] = useState<Set<number>>(() => new Set());
  const [hiddenOverrides, setHiddenOverrides] =
    useState<Record<number, boolean>>({});
  const [hiding, setHiding] = useState<Set<number>>(() => new Set());
  const [hideError, setHideError] = useState<string | null>(null);
  const [rowSearchError, setRowSearchError] = useState<string | null>(null);
  const [dialog, setDialog] = useState<DialogState | null>(null);

  useEffect(() => () => {
    requestToken.current += 1;
  }, []);

  useEffect(() => {
    if (!report) return;

    setHiddenOverrides((previous) => {
      let changed = false;
      const next = { ...previous };

      for (const mod of report.mods) {
        if (
          Object.prototype.hasOwnProperty.call(next, mod.modId) &&
          next[mod.modId] === mod.hidden
        ) {
          delete next[mod.modId];
          changed = true;
        }
      }

      return changed ? next : previous;
    });
  }, [report?.mods]);

  const allCopyable = useMemo(
    () => uniqueBases(
      (report?.mods ?? []).flatMap((mod) =>
        mod.menus
          .filter(
            (menu) =>
              menu.state === 'missing' &&
              menu.kind === 'txt' &&
              menu.pluginMatch &&
              !menu.dxmodCopy,
          )
          .map((menu) => menu.base),
      ),
    ),
    [report?.mods],
  );

  const allCopied = useMemo(
    () => uniqueBases(
      (report?.mods ?? []).flatMap((mod) =>
        mod.menus
          .filter((menu) => menu.dxmodCopy)
          .map((menu) => menu.base),
      ),
    ),
    [report?.mods],
  );

  const visibleMods = useMemo(() => {
    const term = query.trim().toLocaleLowerCase();

    return (report?.mods ?? [])
      .filter((mod) => {
        const currentHidden = hiddenOverrides[mod.modId] ?? mod.hidden;

        if (!showHidden && currentHidden) return false;
        // «мелочь» is the core's flag (≤ 3 English strings); weight 0 (Russian, nothing to do) is not a trifle.
        if (hideMinor && mod.minor) return false;

        if (
          filter === 'needs' &&
          mod.status !== 'none' &&
          mod.status !== 'partial'
        ) return false;

        if (
          filter === 'nexus' &&
          mod.search?.state !== 'found' &&
          mod.search?.state !== 'maybe'
        ) return false;

        if (
          filter !== 'all' &&
          filter !== 'needs' &&
          filter !== 'nexus' &&
          mod.status !== filter
        ) return false;

        if (
          term &&
          !mod.name.toLocaleLowerCase().includes(term) &&
          !mod.plugins.some((plugin) =>
            plugin.name.toLocaleLowerCase().includes(term)
          )
        ) return false;

        return true;
      })
      .sort(
        (a, b) =>
          b.weight - a.weight ||
          a.name.localeCompare(b.name, 'ru'),
      );
  }, [report?.mods, hiddenOverrides, showHidden, hideMinor, filter, query]);

  // «Найти переводы»: the rows on screen that need Russian and have a Nexus page of their own.
  const searchEligible = useMemo(
    () => visibleMods
      .filter((mod) =>
        mod.nexus !== null &&
        !mod.ownPatch &&
        (mod.status === 'none' || mod.status === 'partial'),
      )
      .map((mod) => mod.modId),
    [visibleMods],
  );

  const searchOne = (modId: number, refresh: boolean) => {
    setRowSearchError(null);
    onFindTranslations([modId], refresh).catch((failure: unknown) =>
      setRowSearchError(`Не удалось начать поиск: ${errorMessage(failure)}`),
    );
  };

  const closeDialog = () => {
    requestToken.current += 1;
    setDialog(null);
  };

  const openCopyDialog = (bases: string[]) => {
    const requested = uniqueBases(bases);
    if (requested.length === 0) return;

    const token = ++requestToken.current;

    setDialog({
      kind: 'copy',
      bases: requested,
      planning: true,
      plan: null,
      saving: false,
      result: null,
      error: null,
    });

    void (async () => {
      try {
        const plan = await onPlanMenus(requested);
        if (token !== requestToken.current) return;

        setDialog((current) =>
          current?.kind === 'copy'
            ? { ...current, plan, planning: false }
            : current,
        );
      } catch (cause) {
        if (token !== requestToken.current) return;

        setDialog((current) =>
          current?.kind === 'copy'
            ? {
                ...current,
                planning: false,
                error: errorMessage(cause),
              }
            : current,
        );
      }
    })();
  };

  const openRemoveDialog = (bases: string[]) => {
    const requested = uniqueBases(bases);
    if (requested.length === 0) return;

    requestToken.current += 1;

    setDialog({
      kind: 'remove',
      bases: requested,
      saving: false,
      finished: false,
      error: null,
    });
  };

  const makeMenus = async () => {
    if (
      dialog?.kind !== 'copy' ||
      !dialog.plan ||
      dialog.saving ||
      dialog.result ||
      dialog.plan.blocked ||
      writeBlocked ||
      dialog.plan.items.length === 0
    ) return;

    const token = requestToken.current;
    const bases = uniqueBases(dialog.plan.items.map((item) => item.base));

    setDialog((current) =>
      current?.kind === 'copy'
        ? { ...current, saving: true, error: null }
        : current,
    );

    try {
      const result = await onMakeMenus(bases);
      if (token !== requestToken.current) return;

      setDialog((current) =>
        current?.kind === 'copy'
          ? { ...current, saving: false, result }
          : current,
      );
    } catch (cause) {
      if (token !== requestToken.current) return;

      setDialog((current) =>
        current?.kind === 'copy'
          ? {
              ...current,
              saving: false,
              error: errorMessage(cause),
            }
          : current,
      );
    }
  };

  const removeMenus = async () => {
    if (
      dialog?.kind !== 'remove' ||
      dialog.saving ||
      dialog.finished ||
      writeBlocked
    ) return;

    const token = requestToken.current;
    const bases = dialog.bases;

    setDialog((current) =>
      current?.kind === 'remove'
        ? { ...current, saving: true, error: null }
        : current,
    );

    try {
      await onRemoveMenus(bases);
      if (token !== requestToken.current) return;

      setDialog((current) =>
        current?.kind === 'remove'
          ? { ...current, saving: false, finished: true }
          : current,
      );
    } catch (cause) {
      if (token !== requestToken.current) return;

      setDialog((current) =>
        current?.kind === 'remove'
          ? {
              ...current,
              saving: false,
              error: errorMessage(cause),
            }
          : current,
      );
    }
  };

  const changeHidden = async (mod: RuModRow) => {
    // Hiding writes only DXMod's own dxmod-data\ru-radar\hidden.json: allowed while the game or a tool runs.
    if (hiding.has(mod.modId)) return;

    const nextHidden = !(hiddenOverrides[mod.modId] ?? mod.hidden);

    setHiding((previous) => new Set(previous).add(mod.modId));
    setHideError(null);

    try {
      await onHide([mod.modId], nextHidden);
      setHiddenOverrides((previous) => ({
        ...previous,
        [mod.modId]: nextHidden,
      }));
    } catch (cause) {
      setHideError(
        `Не удалось изменить видимость «${mod.name}»: ${errorMessage(cause)}`,
      );
    } finally {
      setHiding((previous) => {
        const next = new Set(previous);
        next.delete(mod.modId);
        return next;
      });
    }
  };

  const toggleExpanded = (modId: number) => {
    setExpanded((previous) => {
      const next = new Set(previous);
      if (next.has(modId)) next.delete(modId);
      else next.add(modId);
      return next;
    });
  };

  const scanning = loading || report?.scanning === true;
  const scanProgress = report?.progress;

  const progressFraction =
    scanProgress && scanProgress.total > 0
      ? Math.max(
          0,
          Math.min(100, (scanProgress.done / scanProgress.total) * 100),
        )
      : 0;

  const isRussian =
    report?.language.trim().toUpperCase() === 'RUSSIAN';

  const languageLine = report
    ? isRussian
      ? `Игра на русском (sLanguage=${report.language})`
      : `Язык игры: sLanguage=${report.language}`
    : 'Язык игры ещё не проверен';

  const hasMcmBanner = Boolean(
    report &&
      (report.menusDollarKeys > 0 ||
        report.menusEnglish > 0 ||
        report.copyMod),
  );

  return (
    <section className="rr-root rr-screen" aria-label="Русификатор">
      <header className="rr-header">
        <div className="rr-header__heading">
          <p className="rr-overline">РУССКИЙ ВО ВСЕЙ СБОРКЕ</p>
          {/* The window heading already says «Русификатор» (workspace h1); the section is labelled by aria-label. */}
          <div className="rr-header__meta">
            <span>{languageLine}</span>
            <span>
              Проверено: {scannedDate(report?.scannedAt ?? null)}
            </span>
          </div>
        </div>

        <button
          type="button"
          className="button rr-rescan"
          onClick={onScan}
          disabled={scanning}
        >
          {scanning ? (
            <Loader2 className="rr-spin" size={16} aria-hidden="true" />
          ) : (
            <RefreshCw size={16} aria-hidden="true" />
          )}
          Проверить снова
        </button>
      </header>

      {scanning && (
        <div className="rr-scan-progress" role="status" aria-live="polite">
          <div className="rr-scan-progress__label">
            {scanProgress
              ? `Проверено ${number(scanProgress.done)} из ${number(scanProgress.total)} плагинов`
              : 'Проверяем плагины сборки…'}
          </div>

          <div
            className={`rr-progress-track${
              scanProgress ? '' : ' rr-progress-track--indeterminate'
            }`}
            role="progressbar"
            aria-label="Проверка плагинов"
            aria-valuemin={0}
            aria-valuemax={Math.max(1, scanProgress?.total ?? 100)}
            aria-valuenow={
              scanProgress
                ? Math.min(
                    scanProgress.total,
                    Math.max(0, scanProgress.done),
                  )
                : undefined
            }
          >
            <span
              className="rr-progress-track__fill"
              style={
                scanProgress
                  ? { width: `${progressFraction}%` }
                  : undefined
              }
            />
          </div>
        </div>
      )}

      {error && (
        <div className="rr-alert rr-alert--error" role="alert">
          <AlertTriangle size={18} aria-hidden="true" />
          <span>{error}</span>
        </div>
      )}

      {hideError && (
        <div className="rr-alert rr-alert--error" role="alert">
          <AlertTriangle size={18} aria-hidden="true" />
          <span>{hideError}</span>
        </div>
      )}

      {writeBlocked && report && !report.notice && (
        <div className="rr-alert rr-alert--error" role="status">
          <AlertTriangle size={18} aria-hidden="true" />
          <span>Изменения сейчас недоступны: {writeBlocked}</span>
        </div>
      )}

      {!report ? (
        loading ? (
          <div
            className="rr-skeleton"
            role="status"
            aria-label="Загружаем отчёт"
          >
            <span />
            <span />
            <span />
          </div>
        ) : (
          <p className="rr-empty rr-empty--initial">
            Отчёта пока нет. Нажмите «Проверить снова»,
            чтобы проверить сборку.
          </p>
        )
      ) : report.notice ? (
        <div className="rr-alert rr-alert--notice" role="status">
          <Info size={20} aria-hidden="true" />
          <span>{report.notice}</span>
        </div>
      ) : (
        <>
          <section className="rr-summary" aria-label="Итоги проверки">
            <div className="rr-summary__chips">
              <span className="rr-summary-chip rr-summary-chip--none">
                Нет русского {number(report.counts.none)}
              </span>
              <span className="rr-summary-chip rr-summary-chip--partial">
                Частично {number(report.counts.partial)}
              </span>
              <span className="rr-summary-chip rr-summary-chip--ru">
                Есть русский {number(report.counts.ru)}
              </span>
              <span className="rr-summary-chip rr-summary-chip--nothing">
                Нечего переводить {number(report.counts.nothing)}
              </span>
            </div>

            <p className="rr-summary__slots">
              Полных плагинов:{' '}
              <strong>
                {number(report.slots.full)} из {number(report.slots.maxFull)}
              </strong>
            </p>
          </section>

          {hasMcmBanner && (
            <section className="rr-mcm" aria-label="Файлы меню MCM">
              <div className="rr-mcm__heading">
                <Languages size={19} aria-hidden="true" />
                <h2>Меню MCM</h2>
              </div>

              {report.menusDollarKeys > 0 && (
                <div className="rr-mcm__row">
                  <p>
                    MCM: {quantity(report.menusDollarKeys, 'меню', 'меню', 'меню')}{' '}
                    покажут $ключи вместо текста
                  </p>

                  <button
                    className="button small-button rr-mcm__button"
                    type="button"
                    disabled={allCopyable.length === 0}
                    onClick={() => openCopyDialog(allCopyable)}
                  >
                    <Copy size={15} aria-hidden="true" />
                    Сделать русские файлы из английских
                  </button>
                </div>
              )}

              {report.copyMod && (
                <div className="rr-mcm__row">
                  <p>
                    Копии MCM лежат в моде «{report.copyMod}»
                  </p>

                  <button
                    type="button"
                    className="button small-button rr-mcm__button"
                    disabled={allCopied.length === 0}
                    onClick={() => openRemoveDialog(allCopied)}
                  >
                    <Trash2 size={15} aria-hidden="true" />
                    Убрать все копии
                  </button>
                </div>
              )}

              {report.menusEnglish > 0 && (
                <p className="rr-mcm__note">
                  {quantity(
                    report.menusEnglish,
                    'русский файл MCM',
                    'русских файла MCM',
                    'русских файлов MCM',
                  )}{' '}
                  на самом деле на английском
                </p>
              )}
            </section>
          )}

          <RuSearchBar
            report={report}
            eligibleIds={searchEligible}
            disabledReason={null}
            onFind={onFindTranslations}
            onStop={onStopSearch}
            onSettings={onSettings}
          />

          <RuInstalledTranslations
            translations={report.translations}
            busy={null}
            onRemove={onRemoveTranslation}
            onShowMod={onShowMod}
          />

          {rowSearchError && (
            <div className="rr-alert rr-alert--error" role="alert">
              <AlertTriangle size={16} aria-hidden="true" />
              <span>{rowSearchError}</span>
            </div>
          )}

          <section
            className="rr-results"
            aria-label="Результаты русификатора"
          >
            <div
              className="rr-tabs"
              role="tablist"
              aria-label="Разделы отчёта"
            >
              <button
                id={`${id}-tab-mods`}
                type="button"
                role="tab"
                aria-selected={tab === 'mods'}
                aria-controls={`${id}-panel-mods`}
                tabIndex={tab === 'mods' ? 0 : -1}
                className={`rr-tab${
                  tab === 'mods' ? ' rr-tab--active' : ''
                }`}
                onClick={() => setTab('mods')}
                onKeyDown={(event) => {
                  if (
                    event.key === 'ArrowRight' ||
                    event.key === 'End'
                  ) {
                    event.preventDefault();
                    setTab('regressions');
                    (
                      event.currentTarget.parentElement?.querySelector(
                        '[id$="-tab-regressions"]',
                      ) as HTMLButtonElement | null
                    )?.focus();
                  }
                }}
              >
                Моды
              </button>

              <button
                id={`${id}-tab-regressions`}
                type="button"
                role="tab"
                aria-selected={tab === 'regressions'}
                aria-controls={`${id}-panel-regressions`}
                tabIndex={tab === 'regressions' ? 0 : -1}
                className={`rr-tab${
                  tab === 'regressions' ? ' rr-tab--active' : ''
                }`}
                onClick={() => setTab('regressions')}
                onKeyDown={(event) => {
                  if (
                    event.key === 'ArrowLeft' ||
                    event.key === 'Home'
                  ) {
                    event.preventDefault();
                    setTab('mods');
                    (
                      event.currentTarget.parentElement?.querySelector(
                        '[id$="-tab-mods"]',
                      ) as HTMLButtonElement | null
                    )?.focus();
                  }
                }}
              >
                Английские названия поверх русских ({number(report.regressions.length)})
              </button>
            </div>

            {tab === 'mods' && (
              <div
                className="rr-tabpanel"
                role="tabpanel"
                id={`${id}-panel-mods`}
                aria-labelledby={`${id}-tab-mods`}
              >
                <div className="rr-filters">
                  <div
                    className="rr-filter-chips"
                    aria-label="Фильтр по статусу"
                  >
                    {FILTERS.map((option) => (
                      <button
                        type="button"
                        className={`rr-filter${
                          filter === option.value
                            ? ' rr-filter--active'
                            : ''
                        }`}
                        aria-pressed={filter === option.value}
                        key={option.value}
                        onClick={() => setFilter(option.value)}
                      >
                        {option.label}
                      </button>
                    ))}
                  </div>

                  <div className="rr-filter-controls">
                    <label className="rr-checkbox">
                      <input
                        type="checkbox"
                        checked={hideMinor}
                        onChange={(event) =>
                          setHideMinor(event.currentTarget.checked)
                        }
                      />
                      <span>Скрыть мелочи (≤ 3 строки)</span>
                    </label>

                    <label className="rr-checkbox">
                      <input
                        type="checkbox"
                        checked={showHidden}
                        onChange={(event) =>
                          setShowHidden(event.currentTarget.checked)
                        }
                      />
                      <span>Показать скрытые</span>
                    </label>

                    <label className="rr-search">
                      <Search size={16} aria-hidden="true" />
                      <span className="rr-sr-only">
                        Поиск по имени мода или плагина
                      </span>
                      <input
                        type="search"
                        value={query}
                        placeholder="Поиск по моду или плагину"
                        onChange={(event) =>
                          setQuery(event.currentTarget.value)
                        }
                      />
                    </label>
                  </div>
                </div>

                <p className="rr-results__count">
                  Найдено: {number(visibleMods.length)}
                </p>

                {visibleMods.length === 0 ? (
                  <p className="rr-empty">
                    Под фильтр ничего не попало
                  </p>
                ) : (
                  <div className="rr-mod-list">
                    {visibleMods.map((mod) => {
                      const isExpanded = expanded.has(mod.modId);
                      const isHidden =
                        hiddenOverrides[mod.modId] ?? mod.hidden;
                      const isBusy = hiding.has(mod.modId);

                      const pluginEnglish = mod.plugins.some(
                        (plugin) =>
                          plugin.text === 'en' ||
                          plugin.text === 'mostly-en',
                      );

                      const missingMcm = mod.menus.some(
                        (menu) =>
                          menu.state === 'missing' &&
                          menu.kind === 'txt',
                      );

                      const englishCopy = mod.menus.some(
                        (menu) =>
                          menu.state === 'english-copy' &&
                          !menu.dxmodCopy,
                      );

                      const dxmodCopy = mod.menus.some(
                        (menu) => menu.dxmodCopy,
                      );

                      const mcmHelper = mod.menus.some(
                        (menu) => menu.kind === 'mcm-helper',
                      );

                      const hiddenRussian = mod.plugins.some(
                        (plugin) =>
                          plugin.hiddenRussianIn !== null,
                      );

                      const detailId = `${id}-mod-${mod.modId}`;

                      return (
                        <article
                          className={`rr-mod-row${
                            isHidden ? ' rr-mod-row--hidden' : ''
                          }`}
                          key={mod.modId}
                        >
                          <div className="rr-mod-row__heading">
                            <div className="rr-mod-row__identity">
                              <h3 className="rr-mod-row__name">
                                {mod.name}
                              </h3>

                              <div className="rr-mod-row__main-tags">
                                <StatusChip status={mod.status} />
                                <span className="rr-weight">
                                  {quantity(
                                    mod.weight,
                                    'строка',
                                    'строки',
                                    'строк',
                                  )}
                                </span>
                                {isHidden && (
                                  <span className="rr-tag">скрыт</span>
                                )}
                              </div>
                            </div>

                            <button
                              type="button"
                              className="button small-button rr-mod-row__expand"
                              aria-expanded={isExpanded}
                              aria-controls={detailId}
                              onClick={() => toggleExpanded(mod.modId)}
                            >
                              {isExpanded ? 'Свернуть' : 'Подробнее'}
                              <ChevronDown
                                className={
                                  isExpanded
                                    ? 'rr-chevron--open'
                                    : ''
                                }
                                size={16}
                                aria-hidden="true"
                              />
                            </button>
                          </div>

                          <div className="rr-tags rr-mod-row__tags">
                            {pluginEnglish && (
                              <span className="rr-tag rr-tag--warning">
                                Плагин EN
                              </span>
                            )}
                            {missingMcm && (
                              <span className="rr-tag rr-tag--warning">
                                MCM: $ключи
                              </span>
                            )}
                            {englishCopy && (
                              <span className="rr-tag">
                                MCM: копия английского
                              </span>
                            )}
                            {dxmodCopy && (
                              <span className="rr-tag rr-tag--good">
                                MCM: копия DXMod
                              </span>
                            )}
                            {mcmHelper && (
                              <span className="rr-tag">MCM Helper</span>
                            )}
                            {mod.ownPatch && (
                              <span className="rr-tag">
                                Своя правка сборки
                              </span>
                            )}
                            {mod.nexus === null && (
                              <span className="rr-tag">
                                Нет на Nexus
                              </span>
                            )}
                            {mod.translatedBy.map(
                              (translator, index) => (
                                <span
                                  className="rr-tag rr-tag--good rr-break"
                                  key={`${translator}-${index}`}
                                >
                                  Перевод: {translator}
                                </span>
                              ),
                            )}
                            {hiddenRussian && (
                              <span className="rr-tag rr-tag--warning">
                                Перевод скрыт копией
                              </span>
                            )}
                            <RuSearchTag search={mod.search} />
                          </div>

                          {mod.reasons.length > 0 && (
                            <div className="rr-reasons">
                              {mod.reasons.map((reason, index) => (
                                <p key={`${index}-${reason}`}>
                                  {reason}
                                </p>
                              ))}
                            </div>
                          )}

                          <div className="rr-mod-row__actions">
                            <button
                              className="button small-button"
                              type="button"
                              onClick={() => onShowMod(mod.name)}
                            >
                              <Eye size={15} aria-hidden="true" />
                              Показать в списке модов
                            </button>

                            <button
                              type="button"
                              className="button small-button"
                              onClick={() => {
                                void changeHidden(mod);
                              }}
                              disabled={isBusy}
                            >
                              {isBusy ? (
                                <Loader2
                                  className="rr-spin"
                                  size={15}
                                  aria-hidden="true"
                                />
                              ) : isHidden ? (
                                <Eye size={15} aria-hidden="true" />
                              ) : (
                                <EyeOff size={15} aria-hidden="true" />
                              )}

                              {isHidden
                                ? 'Показать снова'
                                : 'Не показывать'}
                            </button>
                          </div>

                          {isExpanded && (
                            <div
                              className="rr-mod-row__details"
                              id={detailId}
                            >
                              {mod.plugins.length > 0 && (
                                <section className="rr-detail-section">
                                  <h3>Плагины</h3>
                                  <div className="rr-detail-grid">
                                    {mod.plugins.map(
                                      (plugin, index) => (
                                        <PluginDetails
                                          plugin={plugin}
                                          key={`${plugin.name}-${index}`}
                                        />
                                      ),
                                    )}
                                  </div>
                                </section>
                              )}

                              {mod.menus.length > 0 && (
                                <section className="rr-detail-section">
                                  <h3>Меню MCM</h3>
                                  <div className="rr-detail-grid">
                                    {mod.menus.map((menu, index) => (
                                      <MenuDetails
                                        menu={menu}
                                        key={`${menu.base}-${index}`}
                                        onCopy={(base) =>
                                          openCopyDialog([base])
                                        }
                                        onRemove={(base) =>
                                          openRemoveDialog([base])
                                        }
                                        writeBlocked={writeBlocked}
                                      />
                                    ))}
                                  </div>
                                </section>
                              )}

                              <RuCandidates
                                row={mod}
                                searching={report.search?.running === true}
                                disabledReason={null}
                                onFind={(refresh) => searchOne(mod.modId, refresh)}
                                onOpenPage={onOpenNexusPage}
                                onInstall={(candidate) => onInstallTranslation(mod, candidate)}
                              />
                            </div>
                          )}
                        </article>
                      );
                    })}
                  </div>
                )}
              </div>
            )}

            {tab === 'regressions' && (
              <div
                className="rr-tabpanel"
                role="tabpanel"
                id={`${id}-panel-regressions`}
                aria-labelledby={`${id}-tab-regressions`}
              >
                <p className="rr-regressions__intro">
                  Эти плагины стоят позже и возвращают
                  английские названия вместо русских.
                </p>

                <RuNamesPanel
                  names={report.names}
                  regressions={report.regressions}
                  writeBlocked={writeBlocked}
                  busy={namesBusy}
                  onOpen={onOpenNames}
                  onRemove={onRemoveNames}
                  onOpenDsdPage={onOpenDsdPage}
                />

                {report.regressions.length === 0 ? (
                  <p className="rr-empty">
                    Английские названия поверх русских не найдены.
                  </p>
                ) : (
                  <div className="rr-regression-list">
                    {report.regressions.map(
                      (regression: RuRegression, index) => (
                        <article
                          className="rr-regression"
                          key={`${regression.mod}-${regression.plugin}-${index}`}
                        >
                          <div className="rr-regression__heading">
                            <h3>{regression.plugin}</h3>
                            <span className="rr-weight">
                              {quantity(
                                regression.records,
                                'запись',
                                'записи',
                                'записей',
                              )}
                            </span>
                          </div>

                          <p className="rr-regression__mod">
                            Мод: {regression.mod}
                          </p>

                          <RuNamesTag
                            regression={regression}
                            names={report.names}
                          />

                          <TypeChips entries={regression.byType} />

                          {regression.examples.length > 0 && (
                            <ul className="rr-regression__examples">
                              {regression.examples.map(
                                (example, exampleIndex) => (
                                  <li
                                    key={`${exampleIndex}-${example.english}`}
                                  >
                                    <span>{example.english}</span>
                                    <span aria-hidden="true"> → </span>
                                    <span>{example.russian}</span>
                                    <span className="rr-subtle">
                                      {' '}(из {example.russianFrom})
                                    </span>
                                  </li>
                                ),
                              )}
                            </ul>
                          )}

                          {regression.toolOutput && (
                            <button
                              type="button"
                              className="button small-button rr-regression__rebuild"
                              disabled={writeBlocked !== null}
                              title={writeBlocked ?? undefined}
                              onClick={() =>
                                onRebuild(regression.toolOutput!)
                              }
                            >
                              <Wrench
                                size={15}
                                aria-hidden="true"
                              />
                              {REBUILD_LABEL[regression.toolOutput]}
                            </button>
                          )}
                        </article>
                      ),
                    )}
                  </div>
                )}
              </div>
            )}
          </section>
        </>
      )}

      {dialog && (
        <Modal
          title={
            dialog.kind === 'copy'
              ? 'Русские файлы MCM из английских'
              : 'Удаление копий MCM'
          }
          onClose={closeDialog}
          wide
          className="rr-modal"
        >
          <div className="rr-root rr-dialog-content">
            {dialog.kind === 'copy' ? (
              <>
                {dialog.planning ? (
                  <div className="rr-dialog-status" role="status">
                    <Loader2
                      className="rr-spin"
                      size={18}
                      aria-hidden="true"
                    />
                    Готовим план…
                  </div>
                ) : dialog.result ? (
                  <div className="rr-dialog-success" role="status">
                    <CheckCircle2
                      size={21}
                      aria-hidden="true"
                    />
                    <div>
                      <strong>
                        Готово:{' '}
                        {quantity(
                          dialog.result.files,
                          'файл',
                          'файла',
                          'файлов',
                        )}{' '}
                        в моде «{dialog.result.modName}»
                      </strong>
                      {dialog.result.placement && (
                        <p>
                          Расположение: {dialog.result.placement}
                        </p>
                      )}
                    </div>
                  </div>
                ) : (
                  <>
                    {dialog.plan && (
                      <>
                        <p className="rr-dialog-mod">
                          Мод для копий:{' '}
                          <strong>{dialog.plan.mod}</strong>
                          <span className="rr-tag">
                            {dialog.plan.exists
                              ? 'уже есть'
                              : 'новый'}
                          </span>
                        </p>

                        {dialog.plan.items.length > 0 && (
                          <section className="rr-dialog-section">
                            <h3>Будут созданы</h3>
                            <ul className="rr-dialog-list">
                              {dialog.plan.items.map((item, index) => (
                                <li key={`${item.base}-${index}`}>
                                  <strong>{item.base}</strong>:{' '}
                                  <span className="rr-break">
                                    {item.from} → {item.to}
                                  </span>
                                  <span className="rr-dialog-list__meta">
                                    {quantity(
                                      item.keys,
                                      'ключ',
                                      'ключа',
                                      'ключей',
                                    )}{' '}
                                    · из мода «{item.fromMod}»
                                  </span>
                                </li>
                              ))}
                            </ul>
                          </section>
                        )}

                        {dialog.plan.skipped.length > 0 && (
                          <section className="rr-dialog-section">
                            <h3>Пропущено</h3>
                            <ul className="rr-dialog-list">
                              {dialog.plan.skipped.map(
                                (item, index) => (
                                  <li key={`${item.base}-${index}`}>
                                    <strong>{item.base}</strong>:{' '}
                                    {item.reason}
                                  </li>
                                ),
                              )}
                            </ul>
                          </section>
                        )}

                        {dialog.plan.items.length === 0 && (
                          <p className="rr-dialog-muted">
                            Нет файлов, которые можно создать.
                          </p>
                        )}
                      </>
                    )}

                    <p className="rr-dialog-explanation">
                      Меню станет читаемым — пока по-английски.
                      Файлы ваших модов не меняются: копии лежат
                      в отдельном моде с низшим приоритетом.
                      Перевод, который вы потом поставите отдельными
                      файлами, окажется важнее копии. Если перевод
                      лежит внутри архива BSA, радар покажет, что его
                      скрывает копия, — тогда копию нужно убрать.
                    </p>
                  </>
                )}

                {writeBlocked && !dialog.result && (
                  <div
                    className="rr-alert rr-alert--error"
                    role="alert"
                  >
                    {writeBlocked}
                  </div>
                )}

                {dialog.plan?.blocked && !dialog.result && (
                  <div
                    className="rr-alert rr-alert--error"
                    role="alert"
                  >
                    {dialog.plan.blocked}
                  </div>
                )}

                {dialog.error && (
                  <div
                    className="rr-alert rr-alert--error"
                    role="alert"
                  >
                    {dialog.error}
                  </div>
                )}

                <div className="rr-dialog-actions">
                  {dialog.result ? (
                    <button
                      type="button"
                      className="button primary"
                      onClick={closeDialog}
                    >
                      Закрыть
                    </button>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="button primary"
                        disabled={
                          dialog.planning ||
                          dialog.saving ||
                          !dialog.plan ||
                          dialog.plan.items.length === 0 ||
                          Boolean(dialog.plan.blocked) ||
                          writeBlocked !== null
                        }
                        onClick={() => {
                          void makeMenus();
                        }}
                      >
                        {dialog.saving && (
                          <Loader2
                            className="rr-spin"
                            size={16}
                            aria-hidden="true"
                          />
                        )}
                        Сделать ({dialog.plan?.items.length ?? 0})
                      </button>

                      <button
                        type="button"
                        className="button"
                        onClick={closeDialog}
                      >
                        Отмена
                      </button>
                    </>
                  )}
                </div>
              </>
            ) : (
              <>
                {dialog.finished ? (
                  <div
                    className="rr-dialog-success"
                    role="status"
                  >
                    <CheckCircle2
                      size={21}
                      aria-hidden="true"
                    />
                    Копии удалены из мода DXMod.
                  </div>
                ) : (
                  <>
                    <p className="rr-dialog-explanation">
                      Копии уберутся из мода DXMod, файлы ваших модов
                      не затрагиваются. Выбрано:{' '}
                      {quantity(
                        dialog.bases.length,
                        'меню',
                        'меню',
                        'меню',
                      )}.
                    </p>
                    <ul className="rr-dialog-list">
                      {dialog.bases.map((base) => (
                        <li key={base}><strong>{base}</strong></li>
                      ))}
                    </ul>
                    <p className="rr-dialog-muted">
                      Файлы не удаляются, а переезжают в dxmod\replaced —
                      их можно вернуть. Если копий не останется, мод
                      уйдёт из списка и тоже переедет туда.
                    </p>
                  </>
                )}

                {writeBlocked && !dialog.finished && (
                  <div
                    className="rr-alert rr-alert--error"
                    role="alert"
                  >
                    {writeBlocked}
                  </div>
                )}

                {dialog.error && (
                  <div
                    className="rr-alert rr-alert--error"
                    role="alert"
                  >
                    {dialog.error}
                  </div>
                )}

                <div className="rr-dialog-actions">
                  {dialog.finished ? (
                    <button
                      type="button"
                      className="button primary"
                      onClick={closeDialog}
                    >
                      Закрыть
                    </button>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="button primary"
                        disabled={
                          dialog.saving ||
                          writeBlocked !== null
                        }
                        onClick={() => {
                          void removeMenus();
                        }}
                      >
                        {dialog.saving && (
                          <Loader2
                            className="rr-spin"
                            size={16}
                            aria-hidden="true"
                          />
                        )}
                        Убрать копии
                      </button>

                      <button
                        type="button"
                        className="button"
                        onClick={closeDialog}
                      >
                        Отмена
                      </button>
                    </>
                  )}
                </div>
              </>
            )}
          </div>
        </Modal>
      )}
    </section>
  );
}
