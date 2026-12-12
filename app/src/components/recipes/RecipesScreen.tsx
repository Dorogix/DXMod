import {
  useCallback,
  useDeferredValue,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { ReactNode } from 'react';
import {
  ArrowLeftRight,
  ArrowRight,
  ArrowUpDown,
  Check,
  ChevronDown,
  ChevronRight,
  Clock3,
  FileCog,
  Library,
  Loader2,
  Package,
  Plug,
  RefreshCw,
  Search,
  Star,
  X,
} from 'lucide-react';
import { api } from '../../api';
import type {
  BuildCompare,
  CompareSide,
  CompareSnapshotOption,
  CompareSources,
  IniKeyChange,
  ModMove,
} from '../../api/contract';
import { plural } from '../../format';
import '../../Recipes.css';
import { RecipeExport } from './RecipeExport';
import { RecipeInstall } from './RecipeInstall';

type RecipesScreenProps = {
  /** The build and the profile: the remembered tab and the export draft belong to it. */
  draftKey: string;
  onShowMod: (modFolder: string) => void;
  /** «Коллекции Nexus» E1: open this recipe in «Установить рецепт» (a new nonce opens it again). */
  openRecipe?: { path: string; nonce: number } | null;
  /** «Коллекция Nexus…»: opens the collection window. */
  onCollection?: () => void;
};

type RecipesTab = 'compare' | 'export' | 'install';

/** The tab last open for a build: coming back from «Моды» lands where the user was. */
const lastTabs = new Map<string, RecipesTab>();

type GroupKey =
  | 'added'
  | 'removed'
  | 'enabled'
  | 'disabled'
  | 'updated'
  | 'moved'
  | 'plugins'
  | 'ini';

type MoveSort = 'shift' | 'name' | 'place';

type PluginChangeRow =
  | { kind: 'added'; plugin: string }
  | { kind: 'removed'; plugin: string }
  | { kind: 'enabled'; plugin: string }
  | { kind: 'disabled'; plugin: string }
  | { kind: 'moved'; plugin: string; from: number; to: number };

type IniFlatRow = {
  file: string;
  change: IniKeyChange;
};

const collator = new Intl.Collator('ru', {
  sensitivity: 'base',
  numeric: true,
});

function formatNumber(value: number): string {
  return value.toLocaleString('ru-RU');
}

function formatDuration(ms: number): string {
  return (ms / 1000).toLocaleString('ru-RU', {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });
}

function formatDateTime(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;

  return date.toLocaleString('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

/** The priority as the «Моды» screen shows it: «0042». */
function formatPriority(value: number): string {
  return String(value).padStart(4, '0');
}

function formatVersion(value: string | null): string {
  return value ?? 'без версии';
}

function formatSection(value: string | null): string {
  return value ?? 'Без раздела';
}

function formatIniValue(value: string | null): string {
  if (value === null) return 'нет';
  return value === '' ? '""' : value;
}

function normalize(value: string | null | undefined): string {
  return (value ?? '').toLocaleLowerCase('ru-RU');
}

function matchesQuery(query: string, ...values: (string | null | undefined)[]): boolean {
  if (!query) return true;
  return values.some((value) => normalize(value).includes(query));
}

function getSnapshotProfile(
  side: CompareSide,
  sources: CompareSources,
): string {
  if (side.kind === 'profile') return side.profile;

  return sources.snapshots.find(
    (snapshot) => snapshot.snapshotId === side.snapshotId,
  )?.profile ?? sources.activeProfile;
}

function createDefaultSides(
  sources: CompareSources,
): { left: CompareSide; right: CompareSide } {
  const activeProfile = sources.activeProfile || sources.profiles[0]?.name || '';
  const sameName = (a: string, b: string) => a.toLocaleLowerCase('ru-RU') === b.toLocaleLowerCase('ru-RU');
  // Snapshots come newest first. The newest one is usually the state right now (it is taken
  // after the last change), so the default is «the state before the last change → now».
  const activeSnapshots = sources.snapshots.filter(
    (snapshot) => sameName(snapshot.profile, activeProfile),
  );
  const before = activeSnapshots[1] ?? activeSnapshots[0];

  if (before) {
    return {
      left: { kind: 'snapshot', snapshotId: before.snapshotId },
      right: { kind: 'profile', profile: activeProfile },
    };
  }

  const otherProfile = sources.profiles.find(
    (profile) => !sameName(profile.name, activeProfile),
  );

  return {
    left: { kind: 'profile', profile: activeProfile },
    right: {
      kind: 'profile',
      profile: otherProfile?.name ?? activeProfile,
    },
  };
}

function SidePicker({
  side,
  sources,
  label,
  testId,
  onChange,
}: {
  side: CompareSide;
  sources: CompareSources;
  label: string;
  testId: string;
  onChange: (side: CompareSide) => void;
}) {
  const selectedSnapshot = side.kind === 'snapshot'
    ? sources.snapshots.find(
        (snapshot) => snapshot.snapshotId === side.snapshotId,
      ) ?? null
    : null;

  const currentProfile = getSnapshotProfile(side, sources);

  const [snapshotQuery, setSnapshotQuery] = useState('');
  const [profileFilter, setProfileFilter] = useState(currentProfile);

  const orderedSnapshots = useMemo(() => {
    return [...sources.snapshots].sort((a, b) => {
      if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;

      const aTime = Date.parse(a.at);
      const bTime = Date.parse(b.at);

      return (Number.isNaN(bTime) ? 0 : bTime) -
        (Number.isNaN(aTime) ? 0 : aTime);
    });
  }, [sources.snapshots]);

  const snapshotProfiles = useMemo(() => {
    return [...new Set(sources.snapshots.map((snapshot) => snapshot.profile))]
      .sort(collator.compare);
  }, [sources.snapshots]);

  const filteredSnapshots = useMemo(() => {
    const query = normalize(snapshotQuery);

    return orderedSnapshots.filter((snapshot) => {
      if (profileFilter !== '*' && snapshot.profile !== profileFilter) {
        return false;
      }

      return matchesQuery(
        query,
        snapshot.title,
        snapshot.label,
        snapshot.profile,
        snapshot.at,
        formatDateTime(snapshot.at),
      );
    });
  }, [orderedSnapshots, profileFilter, snapshotQuery]);

  useEffect(() => {
    if (side.kind === 'snapshot' && selectedSnapshot) {
      setProfileFilter(selectedSnapshot.profile);
    }
  }, [side.kind, selectedSnapshot?.snapshotId, selectedSnapshot?.profile]);

  const selectSnapshotMode = () => {
    const snapshot = orderedSnapshots.find(
      (item) => item.profile === currentProfile,
    ) ?? orderedSnapshots[0];

    if (!snapshot) return;

    setProfileFilter(snapshot.profile);
    onChange({
      kind: 'snapshot',
      snapshotId: snapshot.snapshotId,
    });
  };

  const selectProfileMode = () => {
    onChange({
      kind: 'profile',
      profile: currentProfile,
    });
  };

  return (
    <section className="rcp-side-picker" data-testid={testId}>
      <div className="rcp-side-picker-heading">
        <span className="rcp-side-label">{label}</span>
        <span className="rcp-side-type">
          {side.kind === 'profile' ? 'Текущее состояние' : 'Снимок'}
        </span>
      </div>

      <div className="rcp-side-mode" role="group" aria-label="Тип состояния">
        <button
          type="button"
          className={side.kind === 'profile' ? 'rcp-mode-active' : ''}
          aria-pressed={side.kind === 'profile'}
          onClick={selectProfileMode}
        >
          Профиль сейчас
        </button>
        <button
          type="button"
          className={side.kind === 'snapshot' ? 'rcp-mode-active' : ''}
          aria-pressed={side.kind === 'snapshot'}
          disabled={sources.snapshots.length === 0}
          title={sources.snapshots.length === 0 ? 'Снимков пока нет' : undefined}
          onClick={selectSnapshotMode}
        >
          Снимок
        </button>
      </div>

      {side.kind === 'profile' ? (
        <div className="rcp-profile-select-wrap">
          <label className="rcp-field-label" htmlFor={`${testId}-profile`}>
            Профиль
          </label>
          <select
            id={`${testId}-profile`}
            className="rcp-select"
            value={currentProfile}
            onChange={(event) => {
              onChange({
                kind: 'profile',
                profile: event.target.value,
              });
            }}
          >
            {!sources.profiles.some((profile) => profile.name === currentProfile) && (
              <option value={currentProfile}>{currentProfile}</option>
            )}
            {sources.profiles.map((profile) => (
              <option value={profile.name} key={profile.name}>
                {profile.name} — включено {formatNumber(profile.enabled)} из {formatNumber(profile.mods)}
              </option>
            ))}
          </select>

          {sources.profiles.map((profile) => (
            profile.name === currentProfile ? (
              <div className="rcp-profile-meta" key={profile.name}>
                Включено {formatNumber(profile.enabled)} из {formatNumber(profile.mods)} модов
              </div>
            ) : null
          ))}
        </div>
      ) : (
        <div className="rcp-snapshot-picker">
          <div className="rcp-snapshot-search">
            <Search size={15} aria-hidden="true" />
            <input
              type="search"
              value={snapshotQuery}
              onChange={(event) => setSnapshotQuery(event.target.value)}
              placeholder="Поиск по названию, метке или дате"
              aria-label="Поиск снимков"
            />
            {snapshotQuery && (
              <button
                type="button"
                className="rcp-clear-search"
                onClick={() => setSnapshotQuery('')}
                aria-label="Очистить поиск снимков"
              >
                <X size={14} />
              </button>
            )}
          </div>

          <div className="rcp-profile-filters" aria-label="Фильтр снимков по профилю">
            <button
              type="button"
              className={profileFilter === '*' ? 'rcp-filter-active' : ''}
              aria-pressed={profileFilter === '*'}
              onClick={() => setProfileFilter('*')}
            >
              Все
            </button>
            {snapshotProfiles.map((profile) => (
              <button
                type="button"
                key={profile}
                className={profileFilter === profile ? 'rcp-filter-active' : ''}
                aria-pressed={profileFilter === profile}
                onClick={() => setProfileFilter(profile)}
              >
                {profile}
              </button>
            ))}
          </div>

          <div className="rcp-snapshot-list">
            {filteredSnapshots.length === 0 ? (
              <div className="rcp-snapshot-empty">
                {sources.snapshots.length === 0
                  ? 'Снимков пока нет'
                  : 'Снимки не найдены'}
              </div>
            ) : (
              filteredSnapshots.map((snapshot) => (
                <SnapshotRow
                  key={snapshot.snapshotId}
                  snapshot={snapshot}
                  selected={snapshot.snapshotId === selectedSnapshot?.snapshotId}
                  onClick={() => onChange({
                    kind: 'snapshot',
                    snapshotId: snapshot.snapshotId,
                  })}
                />
              ))
            )}
          </div>
        </div>
      )}
    </section>
  );
}

function SnapshotRow({
  snapshot,
  selected,
  onClick,
}: {
  snapshot: CompareSnapshotOption;
  selected: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className={`rcp-snapshot-row${selected ? ' rcp-snapshot-selected' : ''}${snapshot.pinned ? ' rcp-snapshot-pinned' : ''}`}
      onClick={onClick}
      aria-pressed={selected}
    >
      <span className="rcp-snapshot-row-top">
        <span className="rcp-snapshot-date">
          <Clock3 size={13} aria-hidden="true" />
          {formatDateTime(snapshot.at)}
        </span>
        <span className="rcp-snapshot-profile">{snapshot.profile}</span>
      </span>

      <span className="rcp-snapshot-title">
        {snapshot.pinned && (
          <Star
            size={13}
            className="rcp-snapshot-star"
            fill="currentColor"
            aria-label="Закреплённый снимок"
          />
        )}
        <span>{snapshot.title}</span>
      </span>

      {snapshot.pinned && (
        <span className="rcp-snapshot-label">
          {snapshot.label || 'Закреплён'}
        </span>
      )}
    </button>
  );
}

function SideSummaryCard({
  side,
  label,
}: {
  side: BuildCompare['left'];
  label: string;
}) {
  return (
    <article className="rcp-summary-card">
      <span className="rcp-summary-card-label">{label}</span>
      <strong className="rcp-summary-card-title">{side.title}</strong>
      <div className="rcp-summary-card-meta">
        Включено {formatNumber(side.enabled)} из {formatNumber(side.mods)}{' '}
        {plural(side.mods, 'мод', 'мода', 'модов')}
      </div>
      <div className="rcp-summary-card-meta">
        Плагинов: {formatNumber(side.plugins)}
      </div>
    </article>
  );
}

function SummaryChips({
  comparison,
  filteredCounts,
  searching,
  onSelect,
}: {
  comparison: BuildCompare;
  filteredCounts: Record<GroupKey, { total: number; visible: number }>;
  searching: boolean;
  onSelect: (key: GroupKey) => void;
}) {
  const chips: { key: GroupKey; label: string }[] = [
    { key: 'added', label: 'Добавлены' },
    { key: 'removed', label: 'Убраны' },
    { key: 'enabled', label: 'Включены' },
    { key: 'disabled', label: 'Выключены' },
    { key: 'updated', label: 'Обновлены' },
    { key: 'moved', label: 'Переставлены' },
    { key: 'plugins', label: 'Плагины' },
    { key: 'ini', label: 'INI' },
  ];

  return (
    <div className="rcp-summary-chips">
      {chips.map(({ key, label }) => {
        const count = filteredCounts[key];
        if (count.total === 0) return null;

        return (
          <button
            type="button"
            key={key}
            className={`rcp-summary-chip rcp-chip-${key}`}
            onClick={() => onSelect(key)}
            title={`Перейти к группе «${label}»`}
          >
            <span>{label}</span>
            <strong>
              {searching
                ? `${formatNumber(count.visible)} из ${formatNumber(count.total)}`
                : formatNumber(count.total)}
            </strong>
          </button>
        );
      })}
      <span className="rcp-compare-duration">
        Сравнение за {formatDuration(comparison.ms)} с
      </span>
    </div>
  );
}

function CompareGroup({
  groupKey,
  title,
  count,
  total,
  searching,
  resetKey,
  renderRows,
}: {
  groupKey: GroupKey;
  title: string;
  count: number;
  total: number;
  searching: boolean;
  resetKey: string;
  renderRows: (limit: number) => ReactNode;
}) {
  const [open, setOpen] = useState(true);
  const [showAll, setShowAll] = useState(false);

  useEffect(() => {
    setShowAll(false);
  }, [resetKey]);

  return (
    <section
      className="rcp-group"
      data-testid={`rcp-group-${groupKey}`}
    >
      <button
        type="button"
        className="rcp-group-heading"
        onClick={() => setOpen((value) => !value)}
        aria-expanded={open}
      >
        <span className="rcp-group-heading-main">
          {open
            ? <ChevronDown size={17} aria-hidden="true" />
            : <ChevronRight size={17} aria-hidden="true" />}
          <strong>{title}</strong>
        </span>
        <span className="rcp-group-count">
          {searching
            ? `${formatNumber(count)} из ${formatNumber(total)}`
            : formatNumber(total)}
        </span>
      </button>

      {open && (
        <div className="rcp-group-body">
          {count === 0 ? (
            <div className="rcp-group-no-match">
              По запросу совпадений нет
            </div>
          ) : (
            <>
              {renderRows(showAll ? count : Math.min(30, count))}
              {count > 30 && !showAll && (
                <button
                  type="button"
                  className="rcp-show-all"
                  onClick={() => setShowAll(true)}
                >
                  Показать все ({formatNumber(count)})
                </button>
              )}
              {showAll && count > 30 && (
                <button
                  type="button"
                  className="rcp-show-all"
                  onClick={() => setShowAll(false)}
                >
                  Свернуть список
                </button>
              )}
            </>
          )}
        </div>
      )}
    </section>
  );
}

function ModNameList({
  items,
  limit,
  onShowMod,
}: {
  items: string[];
  limit: number;
  onShowMod: (modFolder: string) => void;
}) {
  return (
    <ul className="rcp-mod-list">
      {items.slice(0, limit).map((mod) => (
        <li key={mod}>
          <button
            type="button"
            className="rcp-mod-link"
            onClick={() => onShowMod(mod)}
            title={`Показать мод «${mod}»`}
          >
            <Package size={14} aria-hidden="true" />
            <span>{mod}</span>
          </button>
        </li>
      ))}
    </ul>
  );
}

function UpdatedModsList({
  items,
  limit,
  onShowMod,
}: {
  items: BuildCompare['modsUpdated'];
  limit: number;
  onShowMod: (modFolder: string) => void;
}) {
  return (
    <div className="rcp-updated-list">
      {items.slice(0, limit).map((item) => (
        <div className="rcp-updated-row" key={item.mod}>
          <button
            type="button"
            className="rcp-mod-link"
            onClick={() => onShowMod(item.mod)}
          >
            <Package size={14} aria-hidden="true" />
            <span>{item.mod}</span>
          </button>
          <div className="rcp-version-change">
            <span className="rcp-version-before">{formatVersion(item.from)}</span>
            <ArrowRight size={14} aria-hidden="true" />
            <span className="rcp-version-after">{formatVersion(item.to)}</span>
          </div>
        </div>
      ))}
    </div>
  );
}

function ModMovesTable({
  items,
  limit,
  onShowMod,
}: {
  items: ModMove[];
  limit: number;
  onShowMod: (modFolder: string) => void;
}) {
  return (
    <div className="rcp-table-wrap">
      <table className="rcp-table">
        <thead>
          <tr>
            <th>Мод</th>
            <th>Приоритет (было → стало, сдвиг)</th>
            <th>Раздел (было → стало)</th>
          </tr>
        </thead>
        <tbody>
          {items.slice(0, limit).map((item) => {
            const shift = item.to - item.from;
            const sectionChanged = item.fromSection !== item.toSection;

            return (
              <tr key={item.mod}>
                <td>
                  <button
                    type="button"
                    className="rcp-mod-link"
                    onClick={() => onShowMod(item.mod)}
                  >
                    {item.mod}
                  </button>
                </td>
                <td className="rcp-move-place">
                  {formatPriority(item.from)} → {formatPriority(item.to)}
                  <span className={shift > 0 ? 'rcp-shift-positive' : shift < 0 ? 'rcp-shift-negative' : 'rcp-shift-zero'}>
                    ({shift > 0 ? '+' : ''}{formatNumber(shift)})
                  </span>
                </td>
                {sectionChanged ? (
                  <td className="rcp-section-changed">
                    <span>{formatSection(item.fromSection)}</span>
                    <ArrowRight size={13} aria-label="→" />
                    <span>{formatSection(item.toSection)}</span>
                  </td>
                ) : (
                  <td className="rcp-section-same" title="Раздел тот же">
                    {formatSection(item.toSection)}
                  </td>
                )}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function PluginChangesContent({
  rows,
  limit,
}: {
  rows: PluginChangeRow[];
  limit: number;
}) {
  const visibleRows = rows.slice(0, limit);

  const categories: {
    kind: Exclude<PluginChangeRow['kind'], 'moved'>;
    title: string;
    className: string;
  }[] = [
    { kind: 'added', title: 'Добавлены', className: 'rcp-change-added' },
    { kind: 'removed', title: 'Убраны', className: 'rcp-change-removed' },
    { kind: 'enabled', title: 'Включены', className: 'rcp-change-enabled' },
    { kind: 'disabled', title: 'Выключены', className: 'rcp-change-disabled' },
  ];

  const movedRows = visibleRows.filter(
    (row): row is Extract<PluginChangeRow, { kind: 'moved' }> => row.kind === 'moved',
  );

  return (
    <div className="rcp-plugin-changes">
      {categories.map(({ kind, title, className }) => {
        const items = visibleRows.filter((row) => row.kind === kind);
        if (items.length === 0) return null;

        return (
          <div className="rcp-plugin-category" key={kind}>
            <h4>{title}</h4>
            <ul className="rcp-plugin-name-list">
              {items.map((row) => (
                <li key={`${kind}-${row.plugin}`}>
                  <span className={`rcp-plugin-change-tag ${className}`}>
                    {title.slice(0, -1)}
                  </span>
                  <span>{row.plugin}</span>
                </li>
              ))}
            </ul>
          </div>
        );
      })}

      {movedRows.length > 0 && (
        <div className="rcp-plugin-category">
          <h4>Перестановки</h4>
          <div className="rcp-table-wrap">
            <table className="rcp-table">
              <thead>
                <tr>
                  <th>Плагин</th>
                  <th>Место в порядке загрузки (было → стало)</th>
                </tr>
              </thead>
              <tbody>
                {movedRows.map((row) => (
                  <tr key={row.plugin}>
                    <td>{row.plugin}</td>
                    <td className="rcp-move-place">
                      {formatNumber(row.from)} → {formatNumber(row.to)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  );
}

function IniChangesContent({
  rows,
  limit,
}: {
  rows: IniFlatRow[];
  limit: number;
}) {
  const visibleRows = rows.slice(0, limit);
  const grouped = new Map<string, IniFlatRow[]>();

  for (const row of visibleRows) {
    const fileRows = grouped.get(row.file) ?? [];
    fileRows.push(row);
    grouped.set(row.file, fileRows);
  }

  return (
    <div className="rcp-ini-files">
      {[...grouped.entries()].map(([file, fileRows]) => (
        <div className="rcp-ini-file" key={file}>
          <h4>
            <FileCog size={15} aria-hidden="true" />
            {file}
            <span>{formatNumber(fileRows.length)}</span>
          </h4>
          <div className="rcp-table-wrap">
            <table className="rcp-table rcp-ini-table">
              <thead>
                <tr>
                  <th>Раздел</th>
                  <th>Ключ</th>
                  <th>Слева</th>
                  <th>Справа</th>
                </tr>
              </thead>
              <tbody>
                {fileRows.map(({ change }, index) => (
                  <tr key={`${change.section}-${change.key}-${index}`}>
                    <td>{change.section}</td>
                    <td className="rcp-ini-key">{change.key}</td>
                    <td className={change.left === null ? 'rcp-value-missing' : ''}>
                      {formatIniValue(change.left)}
                    </td>
                    <td className={change.right === null ? 'rcp-value-missing' : ''}>
                      {formatIniValue(change.right)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      ))}
    </div>
  );
}

function CompareSkeleton() {
  return (
    <div className="rcp-skeleton" aria-label="Загрузка сравнения">
      <div className="rcp-skeleton-summary">
        <div className="rcp-skeleton-card" />
        <div className="rcp-skeleton-card" />
      </div>
      <div className="rcp-skeleton-chips">
        <span />
        <span />
        <span />
        <span />
        <span />
      </div>
      <div className="rcp-skeleton-group" />
      <div className="rcp-skeleton-group" />
      <div className="rcp-skeleton-group" />
    </div>
  );
}

function EmptySourcesHint() {
  return (
    <div className="rcp-empty-snapshots">
      <Clock3 size={17} aria-hidden="true" />
      <span>
        Снимки появятся в «Машине времени» после изменений
      </span>
    </div>
  );
}

/** Hand-overs from «Коллекция Nexus» that already switched to «Установить рецепт». */
const shownRecipeNonces = new Set<number>();

export function RecipesScreen({ draftKey, onShowMod, openRecipe, onCollection }: RecipesScreenProps) {
  const [tab, setTabState] = useState<RecipesTab>(() => lastTabs.get(draftKey) ?? 'compare');
  // Once opened, the export stays mounted behind «Сравнить»: its plan and place in the list are kept.
  const [exportOpened, setExportOpened] = useState(tab === 'export');
  const [installOpened, setInstallOpened] = useState(tab === 'install');
  const setTab = (next: RecipesTab) => {
    lastTabs.set(draftKey, next);
    setTabState(next);
    if (next === 'export') setExportOpened(true);
    if (next === 'install') setInstallOpened(true);
  };
  useEffect(() => {
    // Once per hand-over: «Рецепты» is mounted again on every visit, and the user's own tab choice then stays.
    if (!openRecipe || shownRecipeNonces.has(openRecipe.nonce)) return;
    shownRecipeNonces.add(openRecipe.nonce);
    setTab('install');
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openRecipe?.nonce]);
  const [sources, setSources] = useState<CompareSources | null>(null);
  const [sourcesLoading, setSourcesLoading] = useState(true);
  const [sourcesError, setSourcesError] = useState<string | null>(null);

  const [leftSide, setLeftSide] = useState<CompareSide | null>(null);
  const [rightSide, setRightSide] = useState<CompareSide | null>(null);

  const [comparison, setComparison] = useState<BuildCompare | null>(null);
  const [compareLoading, setCompareLoading] = useState(false);
  const [compareError, setCompareError] = useState<string | null>(null);
  const [compareRetry, setCompareRetry] = useState(0);

  const [search, setSearch] = useState('');
  const deferredSearch = useDeferredValue(search);
  const normalizedSearch = normalize(deferredSearch.trim());

  const [moveSort, setMoveSort] = useState<MoveSort>('shift');

  const alive = useRef(false);
  const sourcesPromise = useRef<Promise<CompareSources> | null>(null);
  const sourcesRequest = useRef(0);
  const compareRequest = useRef(0);
  const defaultsInitialized = useRef(false);

  const loadSources = useCallback((retry = false) => {
    if (retry || !sourcesPromise.current) {
      sourcesPromise.current = api.listCompareSources();
    }

    const request = ++sourcesRequest.current;
    const promise = sourcesPromise.current;

    setSourcesLoading(true);
    setSourcesError(null);

    promise.then((response) => {
      if (!alive.current || request !== sourcesRequest.current) return;

      setSources(response);

      if (!defaultsInitialized.current) {
        const defaults = createDefaultSides(response);
        setLeftSide(defaults.left);
        setRightSide(defaults.right);
        defaultsInitialized.current = true;
      }
    }).catch((cause: unknown) => {
      if (!alive.current || request !== sourcesRequest.current) return;

      setSourcesError(
        cause instanceof Error
          ? cause.message
          : 'Не удалось получить источники сравнения.',
      );
    }).finally(() => {
      if (alive.current && request === sourcesRequest.current) {
        setSourcesLoading(false);
      }
    });
  }, []);

  useEffect(() => {
    alive.current = true;
    loadSources();

    return () => {
      alive.current = false;
    };
  }, [loadSources]);

  useEffect(() => {
    if (!sources || !leftSide || !rightSide) return;

    const request = ++compareRequest.current;

    setComparison(null);
    setCompareError(null);
    setCompareLoading(true);

    const timeout = window.setTimeout(() => {
      void api.compareBuilds(leftSide, rightSide)
        .then((response) => {
          if (!alive.current || request !== compareRequest.current) return;
          setComparison(response);
        })
        .catch((cause: unknown) => {
          if (!alive.current || request !== compareRequest.current) return;

          setCompareError(
            cause instanceof Error
              ? cause.message
              : 'Не удалось сравнить состояния сборки.',
          );
        })
        .finally(() => {
          if (alive.current && request === compareRequest.current) {
            setCompareLoading(false);
          }
        });
    }, 250);

    return () => {
      window.clearTimeout(timeout);
      if (compareRequest.current === request) {
        compareRequest.current += 1;
      }
    };
  }, [sources, leftSide, rightSide, compareRetry]);

  const swapSides = () => {
    if (!leftSide || !rightSide) return;

    setLeftSide(rightSide);
    setRightSide(leftSide);
  };

  const scrollToGroup = (key: GroupKey) => {
    const target = document.querySelector(
      `[data-testid="rcp-group-${key}"]`,
    );

    target?.scrollIntoView({
      behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches
        ? 'auto'
        : 'smooth',
      block: 'start',
    });
  };

  const filtered = useMemo(() => {
    if (!comparison) return null;

    const filterNames = (items: string[]) => (
      items.filter((item) => matchesQuery(normalizedSearch, item))
    );

    const updated = comparison.modsUpdated.filter((item) => (
      matchesQuery(normalizedSearch, item.mod, item.from, item.to)
    ));

    const moved = comparison.modsMoved.filter((item) => (
      matchesQuery(
        normalizedSearch,
        item.mod,
        item.fromSection,
        item.toSection,
      )
    ));

    const pluginRows: PluginChangeRow[] = [
      ...comparison.pluginsAdded.map((plugin): PluginChangeRow => ({
        kind: 'added',
        plugin,
      })),
      ...comparison.pluginsRemoved.map((plugin): PluginChangeRow => ({
        kind: 'removed',
        plugin,
      })),
      ...comparison.pluginsEnabled.map((plugin): PluginChangeRow => ({
        kind: 'enabled',
        plugin,
      })),
      ...comparison.pluginsDisabled.map((plugin): PluginChangeRow => ({
        kind: 'disabled',
        plugin,
      })),
      ...comparison.pluginsMoved.map((item): PluginChangeRow => ({
        kind: 'moved',
        plugin: item.plugin,
        from: item.from,
        to: item.to,
      })),
    ].filter((item) => matchesQuery(
      normalizedSearch,
      item.plugin,
      item.kind,
    ));

    const iniRows: IniFlatRow[] = comparison.ini.flatMap((file) => (
      file.changes
        .filter((change) => matchesQuery(
          normalizedSearch,
          file.file,
          change.section,
          change.key,
          change.left,
          change.right,
        ))
        .map((change) => ({ file: file.file, change }))
    ));

    return {
      added: filterNames(comparison.modsAdded),
      removed: filterNames(comparison.modsRemoved),
      enabled: filterNames(comparison.modsEnabled),
      disabled: filterNames(comparison.modsDisabled),
      updated,
      moved,
      pluginRows,
      iniRows,
    };
  }, [comparison, normalizedSearch]);

  const sortedMoves = useMemo(() => {
    if (!filtered) return [];

    const items = [...filtered.moved];

    if (moveSort === 'name') {
      items.sort((a, b) => collator.compare(a.mod, b.mod));
    } else if (moveSort === 'place') {
      items.sort((a, b) => a.to - b.to || collator.compare(a.mod, b.mod));
    } else {
      items.sort((a, b) => (
        Math.abs(b.to - b.from) - Math.abs(a.to - a.from) ||
        collator.compare(a.mod, b.mod)
      ));
    }

    return items;
  }, [filtered, moveSort]);

  const groupCounts = useMemo<Record<GroupKey, { total: number; visible: number }>>(() => {
    if (!comparison || !filtered) {
      return {
        added: { total: 0, visible: 0 },
        removed: { total: 0, visible: 0 },
        enabled: { total: 0, visible: 0 },
        disabled: { total: 0, visible: 0 },
        updated: { total: 0, visible: 0 },
        moved: { total: 0, visible: 0 },
        plugins: { total: 0, visible: 0 },
        ini: { total: 0, visible: 0 },
      };
    }

    return {
      added: {
        total: comparison.modsAdded.length,
        visible: filtered.added.length,
      },
      removed: {
        total: comparison.modsRemoved.length,
        visible: filtered.removed.length,
      },
      enabled: {
        total: comparison.modsEnabled.length,
        visible: filtered.enabled.length,
      },
      disabled: {
        total: comparison.modsDisabled.length,
        visible: filtered.disabled.length,
      },
      updated: {
        total: comparison.modsUpdated.length,
        visible: filtered.updated.length,
      },
      moved: {
        total: comparison.modsMoved.length,
        visible: filtered.moved.length,
      },
      plugins: {
        total:
          comparison.pluginsAdded.length +
          comparison.pluginsRemoved.length +
          comparison.pluginsEnabled.length +
          comparison.pluginsDisabled.length +
          comparison.pluginsMoved.length,
        visible: filtered.pluginRows.length,
      },
      ini: {
        total: comparison.ini.reduce(
          (total, file) => total + file.changes.length,
          0,
        ),
        visible: filtered.iniRows.length,
      },
    };
  }, [comparison, filtered]);

  const hasFilteredChanges = Object.values(groupCounts).some(
    (count) => count.visible > 0,
  );

  const hasAnyChanges = Object.values(groupCounts).some(
    (count) => count.total > 0,
  );

  return (
    <main className="rcp-screen" data-testid="rcp-screen">
      <header className="rcp-header">
        <div className="rcp-header-title">
          <div>
            <p>{tab === 'compare'
              ? 'Сравнение двух состояний сборки · только чтение'
              : tab === 'install'
                ? 'Рецепт другого игрока или свой · ставится в новый профиль, ваши профили не меняются'
                : 'Сборка как файл рецепта · сборка только читается'}</p>
          </div>
          <span className="rcp-stage-label">{tab === 'install' ? 'Новый профиль' : 'Только чтение'}</span>
        </div>

        <nav className="rcp-tabs" aria-label="Разделы рецептов">
          <button
            type="button"
            className={`rcp-tab${tab === 'compare' ? ' rcp-tab-active' : ''}`}
            aria-current={tab === 'compare' ? 'page' : undefined}
            data-testid="rcp-tab-compare"
            onClick={() => setTab('compare')}
          >
            Сравнить
          </button>
          <button
            type="button"
            className={`rcp-tab${tab === 'export' ? ' rcp-tab-active' : ''}`}
            aria-current={tab === 'export' ? 'page' : undefined}
            data-testid="rcp-tab-export"
            onClick={() => setTab('export')}
          >
            Экспорт рецепта
          </button>
          <button
            type="button"
            className={`rcp-tab${tab === 'install' ? ' rcp-tab-active' : ''}`}
            aria-current={tab === 'install' ? 'page' : undefined}
            data-testid="rcp-tab-install"
            onClick={() => setTab('install')}
          >
            Установить рецепт
          </button>
          {onCollection && (
            <button type="button" className="button small-button rcp-collection" data-testid="rcp-collection" onClick={onCollection}>
              <Library size={14} aria-hidden="true" />
              Коллекция Nexus…
            </button>
          )}
        </nav>
      </header>

      {sourcesLoading && tab !== 'install' && (
        <div className="rcp-loading" role="status" aria-live="polite">
          <Loader2 size={19} className="rcp-spin" aria-hidden="true" />
          Загружаю профили и снимки…
        </div>
      )}

      {sourcesError && !sourcesLoading && tab !== 'install' && (
        <div className="rcp-error" role="alert">
          <div className="rcp-error-message">{sourcesError}</div>
          <button
            type="button"
            className="button primary small-button"
            onClick={() => loadSources(true)}
          >
            <RefreshCw size={14} aria-hidden="true" />
            Повторить
          </button>
        </div>
      )}

      {exportOpened && sources && !sourcesLoading && (
        <div hidden={tab !== 'export'}>
          <RecipeExport
            activeProfile={sources.activeProfile}
            profiles={sources.profiles.map((profile) => profile.name)}
            draftKey={draftKey}
            onShowMod={onShowMod}
          />
        </div>
      )}

      {installOpened && (
        <div hidden={tab !== 'install'}>
          <RecipeInstall draftKey={draftKey} onShowMod={onShowMod} openPath={openRecipe} />
        </div>
      )}

      {tab === 'compare' && sources && !sourcesLoading && (
        <>
          <div className="rcp-sides">
            {leftSide && (
              <SidePicker
                label="Слева"
                side={leftSide}
                sources={sources}
                testId="rcp-side-left"
                onChange={setLeftSide}
              />
            )}

            <button
              type="button"
              className="rcp-swap"
              data-testid="rcp-swap"
              disabled={!leftSide || !rightSide}
              onClick={swapSides}
              title="Поменять стороны местами"
            >
              <ArrowLeftRight size={17} aria-hidden="true" />
              <span>Поменять местами</span>
            </button>

            {rightSide && (
              <SidePicker
                label="Справа"
                side={rightSide}
                sources={sources}
                testId="rcp-side-right"
                onChange={setRightSide}
              />
            )}
          </div>

          {sources.snapshots.length === 0 && <EmptySourcesHint />}

          {compareLoading && <CompareSkeleton />}

          {compareError && !compareLoading && (
            <div className="rcp-error" role="alert">
              <div className="rcp-error-message">{compareError}</div>
              <button
                type="button"
                className="button primary small-button"
                onClick={() => setCompareRetry((value) => value + 1)}
              >
                <RefreshCw size={14} aria-hidden="true" />
                Повторить
              </button>
            </div>
          )}

          {comparison && !compareLoading && filtered && (
            <div className="rcp-results">
              <section
                className="rcp-summary"
                data-testid="rcp-summary"
              >
                <div className="rcp-summary-sides">
                  <SideSummaryCard side={comparison.left} label="Левая сторона" />
                  <div className="rcp-summary-arrow" aria-hidden="true">
                    <ArrowRight size={22} />
                  </div>
                  <SideSummaryCard side={comparison.right} label="Правая сторона" />
                </div>

                <SummaryChips
                  comparison={comparison}
                  filteredCounts={groupCounts}
                  searching={normalizedSearch.length > 0}
                  onSelect={scrollToGroup}
                />
              </section>

              {comparison.notes.length > 0 && (
                <div className="rcp-notes" role="note">
                  {comparison.notes.map((note, index) => (
                    <p key={`${index}-${note}`}>{note}</p>
                  ))}
                </div>
              )}

              {comparison.identical ? (
                <div className="rcp-identical">
                  <span className="rcp-identical-icon">
                    <Check size={18} aria-hidden="true" />
                  </span>
                  <div>
                    <strong>Состояния совпадают</strong>
                    <p>Между выбранными состояниями изменений не обнаружено.</p>
                  </div>
                </div>
              ) : (
                <>
                  <div className="rcp-search">
                    <Search size={17} aria-hidden="true" />
                    <input
                      data-testid="rcp-search"
                      type="search"
                      value={search}
                      onChange={(event) => setSearch(event.target.value)}
                      placeholder="Найти мод, плагин или ключ"
                      aria-label="Найти мод, плагин или ключ"
                    />
                    {search && (
                      <button
                        type="button"
                        className="rcp-clear-search"
                        onClick={() => setSearch('')}
                        aria-label="Очистить поиск"
                      >
                        <X size={15} />
                      </button>
                    )}
                  </div>

                  {!hasAnyChanges ? (
                    <div className="rcp-no-changes">
                      Для этих состояний нет различий в модах, плагинах и INI.
                    </div>
                  ) : (
                    <div className="rcp-groups">
                      {(groupCounts.added.total > 0 ||
                        groupCounts.removed.total > 0 ||
                        groupCounts.enabled.total > 0 ||
                        groupCounts.disabled.total > 0 ||
                        groupCounts.updated.total > 0 ||
                        groupCounts.moved.total > 0) && (
                        <div className="rcp-section-title">
                          <Package size={16} aria-hidden="true" />
                          Моды
                        </div>
                      )}

                      {groupCounts.added.total > 0 && (
                        <CompareGroup
                          groupKey="added"
                          title="Добавлены"
                          count={groupCounts.added.visible}
                          total={groupCounts.added.total}
                          searching={normalizedSearch.length > 0}
                          resetKey={normalizedSearch}
                          renderRows={(limit) => (
                            <ModNameList
                              items={filtered.added}
                              limit={limit}
                              onShowMod={onShowMod}
                            />
                          )}
                        />
                      )}

                      {groupCounts.removed.total > 0 && (
                        <CompareGroup
                          groupKey="removed"
                          title="Убраны"
                          count={groupCounts.removed.visible}
                          total={groupCounts.removed.total}
                          searching={normalizedSearch.length > 0}
                          resetKey={normalizedSearch}
                          renderRows={(limit) => (
                            <ModNameList
                              items={filtered.removed}
                              limit={limit}
                              onShowMod={onShowMod}
                            />
                          )}
                        />
                      )}

                      {groupCounts.enabled.total > 0 && (
                        <CompareGroup
                          groupKey="enabled"
                          title="Включены"
                          count={groupCounts.enabled.visible}
                          total={groupCounts.enabled.total}
                          searching={normalizedSearch.length > 0}
                          resetKey={normalizedSearch}
                          renderRows={(limit) => (
                            <ModNameList
                              items={filtered.enabled}
                              limit={limit}
                              onShowMod={onShowMod}
                            />
                          )}
                        />
                      )}

                      {groupCounts.disabled.total > 0 && (
                        <CompareGroup
                          groupKey="disabled"
                          title="Выключены"
                          count={groupCounts.disabled.visible}
                          total={groupCounts.disabled.total}
                          searching={normalizedSearch.length > 0}
                          resetKey={normalizedSearch}
                          renderRows={(limit) => (
                            <ModNameList
                              items={filtered.disabled}
                              limit={limit}
                              onShowMod={onShowMod}
                            />
                          )}
                        />
                      )}

                      {groupCounts.updated.total > 0 && (
                        <CompareGroup
                          groupKey="updated"
                          title="Обновлены"
                          count={groupCounts.updated.visible}
                          total={groupCounts.updated.total}
                          searching={normalizedSearch.length > 0}
                          resetKey={normalizedSearch}
                          renderRows={(limit) => (
                            <UpdatedModsList
                              items={filtered.updated}
                              limit={limit}
                              onShowMod={onShowMod}
                            />
                          )}
                        />
                      )}

                      {groupCounts.moved.total > 0 && (
                        <CompareGroup
                          groupKey="moved"
                          title="Переставлены"
                          count={groupCounts.moved.visible}
                          total={groupCounts.moved.total}
                          searching={normalizedSearch.length > 0}
                          resetKey={normalizedSearch}
                          renderRows={(limit) => (
                            <div className="rcp-moved-content">
                              <div className="rcp-sort-control">
                                <label htmlFor="rcp-move-sort">
                                  Сортировка
                                </label>
                                <select
                                  id="rcp-move-sort"
                                  className="rcp-select rcp-sort-select"
                                  value={moveSort}
                                  onChange={(event) => setMoveSort(event.target.value as MoveSort)}
                                >
                                  <option value="shift">По величине сдвига</option>
                                  <option value="name">По имени</option>
                                  <option value="place">По новому приоритету</option>
                                </select>
                                <ArrowUpDown size={15} aria-hidden="true" />
                              </div>
                              <ModMovesTable
                                items={sortedMoves}
                                limit={limit}
                                onShowMod={onShowMod}
                              />
                            </div>
                          )}
                        />
                      )}

                      {groupCounts.plugins.total > 0 && (
                        <>
                          <div className="rcp-section-title">
                            <Plug size={16} aria-hidden="true" />
                            Плагины
                          </div>
                          <CompareGroup
                            groupKey="plugins"
                            title="Изменения плагинов"
                            count={groupCounts.plugins.visible}
                            total={groupCounts.plugins.total}
                            searching={normalizedSearch.length > 0}
                            resetKey={normalizedSearch}
                            renderRows={(limit) => (
                              <PluginChangesContent
                                rows={filtered.pluginRows}
                                limit={limit}
                              />
                            )}
                          />
                        </>
                      )}

                      {groupCounts.ini.total > 0 && (
                        <>
                          <div className="rcp-section-title">
                            <FileCog size={16} aria-hidden="true" />
                            INI
                          </div>
                          <CompareGroup
                            groupKey="ini"
                            title="Изменения INI"
                            count={groupCounts.ini.visible}
                            total={groupCounts.ini.total}
                            searching={normalizedSearch.length > 0}
                            resetKey={normalizedSearch}
                            renderRows={(limit) => (
                              <IniChangesContent
                                rows={filtered.iniRows}
                                limit={limit}
                              />
                            )}
                          />
                        </>
                      )}

                      {normalizedSearch.length > 0 && !hasFilteredChanges && (
                        <div className="rcp-no-changes">
                          По запросу «{search}» ничего не найдено.
                        </div>
                      )}
                    </div>
                  )}
                </>
              )}
            </div>
          )}
        </>
      )}
    </main>
  );
}
