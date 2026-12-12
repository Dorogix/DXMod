// app/src/components/smartPatches/SmartPatchesScreen.tsx

import { useState, type JSX, type ReactNode } from 'react';
import {
  Puzzle,
  Wrench,
  AlertTriangle,
  CheckCircle2,
  ExternalLink,
  Loader2,
  RefreshCw,
  EyeOff,
  Eye,
  Power,
  PackageOpen,
  Info,
  ChevronDown,
} from 'lucide-react';
import type {
  LootAdvice,
  LootAdviceAction,
  LootAdviceGroup,
  LootAdviceItem,
  LootPatchStatus,
} from '../../api/contract';

type ScreenProps = {
  advice: LootAdvice | null;
  loading: boolean;
  refreshing: boolean;
  error: string | null;
  writeBlocked: string | null;
  busyId: string | null;
  onRefresh: () => void;
  onHide: (id: string, hidden: boolean) => void;
  onApply: (id: string) => void;
  onOpenNexus: (modId: number) => void;
  onReinstall: (archive: string) => void;
  onOpenUrl: (url: string) => void;
  onShowMod: (mod: string) => void;
};

type CardProps = Pick<
  ScreenProps,
  | 'writeBlocked'
  | 'busyId'
  | 'onHide'
  | 'onApply'
  | 'onOpenNexus'
  | 'onReinstall'
  | 'onOpenUrl'
  | 'onShowMod'
> & {
  item: LootAdviceItem;
  variant: 'patch' | 'redundant' | 'hub' | 'covered' | 'other' | 'error';
};

const PATCH_STATUSES: Partial<Record<LootPatchStatus, string>> = {
  absent: 'Нет в сборке',
  disabled: 'Выключен',
  covered: 'Похоже, уже есть',
  'in-installer': 'Есть в установщике',
  'hub-installed': 'Уже стоит',
};

const OTHER_GROUPS: {
  group: LootAdviceGroup;
  title: string;
}[] = [
  { group: 'missing', title: 'Не хватает' },
  { group: 'conflict', title: 'Совместимость' },
  { group: 'outdated', title: 'Устаревшая версия' },
  { group: 'dirty', title: 'Грязный плагин' },
  { group: 'note', title: 'Заметки' },
];

function number(value: number): string {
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

  const tail = n % 10;

  if (tail === 1) return one;

  return tail >= 2 && tail <= 4 ? few : many;
}

function amount(
  value: number,
  one: string,
  few: string,
  many: string,
): string {
  return `${number(value)} ${plural(value, one, few, many)}`;
}

function date(
  value: string | null,
  withTime = false,
): string | null {
  if (!value) return null;

  const parsed = new Date(value);

  if (Number.isNaN(parsed.getTime())) return null;

  return new Intl.DateTimeFormat('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    year: 'numeric',
    ...(withTime
      ? { hour: '2-digit', minute: '2-digit' }
      : {}),
  }).format(parsed);
}

function nexusId(urlText: string): number | null {
  try {
    const url = new URL(urlText);

    if (
      url.protocol !== 'https:' &&
      url.protocol !== 'http:'
    ) {
      return null;
    }

    const host = url.hostname.toLowerCase();

    if (
      host !== 'nexusmods.com' &&
      !host.endsWith('.nexusmods.com')
    ) {
      return null;
    }

    const match = url.pathname.match(
      /^\/skyrimspecialedition\/mods\/(\d+)(?:\/|$)/i,
    );

    if (!match) return null;

    const id = Number(match[1]);

    return Number.isSafeInteger(id) && id > 0
      ? id
      : null;
  } catch {
    return null;
  }
}

function isWebUrl(value: string): boolean {
  try {
    const url = new URL(value);

    return (
      url.protocol === 'https:' ||
      url.protocol === 'http:'
    );
  } catch {
    return false;
  }
}

/**
 * Простой разбор текста LOOT.
 * Поддерживаются **жирный** и [текст](ссылка).
 * HTML не используется.
 */
function LootText({
  text,
  disabled,
  onOpenNexus,
  onOpenUrl,
}: {
  text: string;
  disabled: boolean;
  onOpenNexus: (id: number) => void;
  onOpenUrl: (url: string) => void;
}): JSX.Element {
  const parts: ReactNode[] = [];

  const tokens =
    /\*\*([\s\S]+?)\*\*|\[([^\]]+)\]\(([^)\s]+)\)/g;

  let start = 0;
  let match: RegExpExecArray | null;
  let key = 0;

  while ((match = tokens.exec(text)) !== null) {
    if (match.index > start) {
      parts.push(text.slice(start, match.index));
    }

    if (match[1] !== undefined) {
      parts.push(
        <strong key={key++}>
          {match[1]}
        </strong>,
      );
    } else {
      const label = match[2];
      const url = match[3];

      if (!isWebUrl(url)) {
        parts.push(label);
      } else {
        const id = nexusId(url);

        parts.push(
          <button
            key={key++}
            type="button"
            className="sp-inline-link"
            disabled={disabled}
            title={url}
            onClick={() =>
              id !== null
                ? onOpenNexus(id)
                : onOpenUrl(url)
            }
          >
            {label}

            <ExternalLink
              size={12}
              aria-hidden="true"
            />
          </button>,
        );
      }
    }

    start = tokens.lastIndex;
  }

  if (start < text.length) {
    parts.push(text.slice(start));
  }

  return (
    <span className="sp-markdown">
      {parts}
    </span>
  );
}

function StatusTag({
  status,
}: {
  status: LootPatchStatus | null;
}): JSX.Element | null {
  if (!status) return null;

  return (
    <span className={`sp-status sp-status--${status}`}>
      {PATCH_STATUSES[status]}
    </span>
  );
}

function ActionButton({
  item,
  kind,
  busy,
  writeBlocked,
  onApply,
  onOpenNexus,
  onReinstall,
}: Pick<
  CardProps,
  | 'item'
  | 'writeBlocked'
  | 'onApply'
  | 'onOpenNexus'
  | 'onReinstall'
> & {
  kind: 'patch' | 'hub' | 'other';
  busy: boolean;
}): JSX.Element | null {
  const action: LootAdviceAction | null = item.action;
  const fallbackId = item.nexusModId;

  const disabledByWrite =
    action?.kind === 'enable-plugin' ||
    action?.kind === 'disable-plugin';

  const disabled =
    busy ||
    (disabledByWrite && writeBlocked !== null);

  const title = disabledByWrite
    ? writeBlocked ?? undefined
    : undefined;

  const icon = busy ? (
    <Loader2
      size={14}
      className="sp-spin"
      aria-hidden="true"
    />
  ) : action?.kind === 'enable-plugin' ? (
    <Power size={14} aria-hidden="true" />
  ) : action?.kind === 'reinstall' ? (
    <Wrench size={14} aria-hidden="true" />
  ) : (
    <ExternalLink size={14} aria-hidden="true" />
  );

  if (
    action?.kind === 'enable-plugin' ||
    action?.kind === 'disable-plugin'
  ) {
    return (
      <button
        type="button"
        className="button primary small-button sp-button"
        disabled={disabled}
        title={title}
        onClick={() => onApply(item.id)}
      >
        {icon}

        {action.kind === 'enable-plugin'
          ? kind === 'patch'
            ? 'Включить патч'
            : 'Включить плагин'
          : 'Выключить плагин'}
      </button>
    );
  }

  if (action?.kind === 'reinstall') {
    return (
      <button
        type="button"
        className="button primary small-button sp-button"
        disabled={busy}
        onClick={() => onReinstall(action.archive)}
      >
        {icon}
        Открыть установщик
      </button>
    );
  }

  const id =
    action?.kind === 'open-nexus'
      ? action.modId
      : fallbackId;

  if (id === null) return null;

  return (
    <button
      type="button"
      className="button small-button sp-button"
      disabled={busy}
      onClick={() => onOpenNexus(id)}
    >
      {icon}

      {kind === 'hub'
        ? 'Открыть сборник'
        : kind === 'patch'
          ? 'Открыть страницу патча'
          : 'Открыть на Nexus'}
    </button>
  );
}

function AdviceCard(props: CardProps): JSX.Element {
  const {
    item,
    variant,
    busyId,
    writeBlocked,
    onHide,
    onApply,
    onOpenNexus,
    onReinstall,
    onOpenUrl,
    onShowMod,
  } = props;

  const [confirmDisable, setConfirmDisable] =
    useState(false);

  const busy = busyId === item.id;

  const isDanger =
    variant === 'redundant' ||
    item.severity === 'error';

  const isWarning =
    !isDanger && item.severity === 'warn';

  const actionable =
    item.action?.kind === 'disable-plugin';

  const canDisable =
    actionable &&
    writeBlocked === null &&
    !busy;

  return (
    <article
      className={[
        'sp-card',
        variant === 'other' || variant === 'covered'
          ? 'sp-card--compact'
          : '',
        isDanger
          ? 'sp-card--error'
          : isWarning
            ? 'sp-card--warn'
            : '',
      ]
        .filter(Boolean)
        .join(' ')}
    >
      <div className="sp-card__heading">
        <h3>{item.title}</h3>

        {(variant === 'patch' || variant === 'hub') && (
          <StatusTag status={item.status} />
        )}

        {variant === 'hub' &&
          item.status === 'hub-installed' && (
            <CheckCircle2
              size={16}
              className="sp-good-icon"
              aria-label="Уже стоит"
            />
          )}
      </div>

      {(item.mod || item.plugin) &&
        variant !== 'covered' && (
          <div className="sp-card__meta">
            {item.mod && (
              <span>
                Мод:{' '}

                <button
                  type="button"
                  className="sp-text-link"
                  disabled={busy}
                  onClick={() => onShowMod(item.mod!)}
                >
                  {item.mod}
                </button>
              </span>
            )}

            {item.plugin && (
              <span>Плагин: {item.plugin}</span>
            )}
          </div>
        )}

      {variant !== 'covered' && item.text && (
        <p className="sp-card__text">
          <LootText
            text={item.text}
            disabled={busy}
            onOpenNexus={onOpenNexus}
            onOpenUrl={onOpenUrl}
          />
        </p>
      )}

      {variant === 'covered' ? (
        <div className="sp-card__evidence">
          {item.evidence.length > 0 ? (
            <ul>
              {item.evidence.map((line, index) => (
                <li key={index}>{line}</li>
              ))}
            </ul>
          ) : (
            <p>
              Совет отмечен LOOT как уже учтённый.
            </p>
          )}
        </div>
      ) : (item.evidence.length > 0 || item.english) &&
        variant !== 'other' ? (
        <details className="sp-evidence">
          <summary>
            Почему так

            <ChevronDown
              size={14}
              aria-hidden="true"
            />
          </summary>

          <div className="sp-evidence__content">
            {item.evidence.length > 0 && (
              <ul>
                {item.evidence.map((line, index) => (
                  <li key={index}>{line}</li>
                ))}
              </ul>
            )}

            {item.english && (
              <div>
                <strong>Оригинал LOOT:</strong>

                <p>
                  <LootText
                    text={item.english}
                    disabled={busy}
                    onOpenNexus={onOpenNexus}
                    onOpenUrl={onOpenUrl}
                  />
                </p>
              </div>
            )}
          </div>
        </details>
      ) : null}

      {variant === 'redundant' && confirmDisable && (
        <div
          className="sp-confirm"
          role="group"
          aria-label="Подтверждение выключения плагина"
        >
          <p>
            Выключить{' '}
            {item.action?.kind === 'disable-plugin'
              ? item.action.plugin
              : item.plugin ?? 'плагин'}
            ? DXMod сначала сохранит копию списков —
            вернуть можно в «Машине времени».
          </p>

          <div className="sp-confirm__actions">
            <button
              type="button"
              className="button primary small-button sp-button"
              disabled={!canDisable}
              title={writeBlocked ?? undefined}
              onClick={() => onApply(item.id)}
            >
              {busy && (
                <Loader2
                  size={14}
                  className="sp-spin"
                  aria-hidden="true"
                />
              )}

              Да, выключить
            </button>

            <button
              type="button"
              className="button small-button sp-button"
              disabled={busy}
              onClick={() => setConfirmDisable(false)}
            >
              Отмена
            </button>
          </div>
        </div>
      )}

      <div className="sp-card__actions">
        {variant === 'redundant' ? (
          !confirmDisable &&
          actionable && (
            <button
              type="button"
              className="button primary small-button sp-button"
              disabled={!canDisable}
              title={writeBlocked ?? undefined}
              onClick={() => setConfirmDisable(true)}
            >
              {busy ? (
                <Loader2
                  size={14}
                  className="sp-spin"
                  aria-hidden="true"
                />
              ) : (
                <Power
                  size={14}
                  aria-hidden="true"
                />
              )}

              Выключить лишний плагин
            </button>
          )
        ) : variant !== 'covered' &&
          !(
            variant === 'hub' &&
            item.status === 'hub-installed'
          ) ? (
          <ActionButton
            item={item}
            kind={
              variant === 'hub'
                ? 'hub'
                : variant === 'patch'
                  ? 'patch'
                  : 'other'
            }
            busy={busy}
            writeBlocked={writeBlocked}
            onApply={onApply}
            onOpenNexus={onOpenNexus}
            onReinstall={onReinstall}
          />
        ) : null}

        <button
          type="button"
          className="button small-button sp-button sp-button--quiet"
          disabled={busy}
          onClick={() => onHide(item.id, true)}
        >
          <EyeOff
            size={14}
            aria-hidden="true"
          />

          Скрыть
        </button>
      </div>
    </article>
  );
}

function AdviceSection({
  title,
  icon,
  items,
  variant,
  handlers,
}: {
  title: string;
  icon: ReactNode;
  items: LootAdviceItem[];
  variant: CardProps['variant'];
  handlers: Omit<CardProps, 'item' | 'variant'>;
}): JSX.Element | null {
  if (!items.length) return null;

  return (
    <section className="sp-section">
      <h2>
        {icon}
        {title}

        <span className="sp-section__count">
          {number(items.length)}
        </span>
      </h2>

      <div className="sp-card-list">
        {items.map((item) => (
          <AdviceCard
            key={item.id}
            item={item}
            variant={variant}
            {...handlers}
          />
        ))}
      </div>
    </section>
  );
}

export function SmartPatchesScreen(
  props: {
    advice: LootAdvice | null;
    loading: boolean;
    refreshing: boolean;
    error: string | null;
    writeBlocked: string | null;
    busyId: string | null;
    onRefresh: () => void;
    onHide: (id: string, hidden: boolean) => void;
    onApply: (id: string) => void;
    onOpenNexus: (modId: number) => void;
    onReinstall: (archive: string) => void;
    onOpenUrl: (url: string) => void;
    onShowMod: (mod: string) => void;
  },
): JSX.Element {
  const {
    advice,
    loading,
    refreshing,
    error,
    writeBlocked,
    busyId,
    onRefresh,
    onHide,
    onApply,
    onOpenNexus,
    onReinstall,
    onOpenUrl,
    onShowMod,
  } = props;

  const checking =
    loading ||
    refreshing ||
    advice?.running === true;

  const items = advice?.items ?? [];

  const visible = items.filter(
    (item) => !item.hidden,
  );

  const hidden = items.filter(
    (item) => item.hidden,
  );

  const covered = visible.filter(
    (item) => item.status === 'covered',
  );

  const rest = visible.filter(
    (item) => item.status !== 'covered',
  );

  // LOOT: «no patch exists yet» — not a patch to get (the core does not count it either).
  const unavailable = rest.filter(
    (item) =>
      item.group === 'patch' &&
      item.id.includes('|patchUnavailable|'),
  );

  const patches = rest.filter(
    (item) =>
      item.group === 'patch' &&
      !unavailable.includes(item) &&
      (item.status === 'absent' ||
        item.status === 'disabled' ||
        item.status === 'in-installer'),
  );

  const redundant = rest.filter(
    (item) => item.group === 'redundant',
  );

  const hubs = rest.filter(
    (item) => item.group === 'patch-hub',
  );

  // LOOT errors outside patches / redundant plugins / hubs (a missing requirement, an incompatibility): in view.
  const errors = rest.filter(
    (item) =>
      item.severity === 'error' &&
      item.group !== 'patch' &&
      item.group !== 'redundant' &&
      item.group !== 'patch-hub',
  );

  const others = [
    ...unavailable,
    ...rest.filter(
      (item) =>
        !errors.includes(item) &&
        OTHER_GROUPS.some(
          (group) => group.group === item.group,
        ),
    ),
  ];

  const hasImportant =
    patches.length > 0 ||
    redundant.length > 0 ||
    hubs.length > 0 ||
    visible.some(
      (item) => item.severity === 'error',
    );

  const handlers = {
    writeBlocked,
    busyId,
    onHide,
    onApply,
    onOpenNexus,
    onReinstall,
    onOpenUrl,
    onShowMod,
  };

  const masterDate = date(
    advice?.masterlist.updated ?? null,
  );

  const checkedDate = date(
    advice?.checkedAt ?? null,
    true,
  );

  const counts = advice?.counts;

  return (
    <section
      className="sp-root"
      aria-label="Умные патчи"
    >
      <header className="sp-header">
        <div className="sp-header__title">
          <div className="sp-header__name">
            <Puzzle
              size={23}
              aria-hidden="true"
            />

            <h2>Советы LOOT</h2>
          </div>

          <p>
            Советы LOOT для вашей сборки: каких патчей
            не хватает и какие плагины лишние.
          </p>
        </div>

        <div className="sp-header__side">
          <button
            type="button"
            className="button primary small-button sp-button"
            disabled={checking}
            onClick={onRefresh}
          >
            {checking ? (
              <Loader2
                size={15}
                className="sp-spin"
                aria-hidden="true"
              />
            ) : (
              <RefreshCw
                size={15}
                aria-hidden="true"
              />
            )}

            Проверить снова
          </button>

          <div className="sp-header__dates">
            <span>
              {advice?.masterlist.present
                ? masterDate
                  ? `Список LOOT от ${masterDate}`
                  : 'Список LOOT загружен, дата неизвестна'
                : 'Список LOOT не загружен'}
            </span>

            {advice && (
              <span>
                Проверено:{' '}
                {checkedDate ?? 'ещё не проверяли'} ·{' '}
                {number(advice.ms)} мс
              </span>
            )}
          </div>
        </div>
      </header>

      {counts && (
        <div
          className="sp-stats"
          aria-label="Сводка LOOT"
        >
          <span
            className={[
              'sp-stat',
              'sp-stat--warn',
              !counts.patches ? 'sp-stat--zero' : '',
            ].join(' ')}
          >
            Не хватает патчей: {number(counts.patches)}
          </span>

          <span
            className={[
              'sp-stat',
              'sp-stat--error',
              !counts.errors ? 'sp-stat--zero' : '',
            ].join(' ')}
          >
            Ошибки: {number(counts.errors)}
          </span>

          <span
            className={[
              'sp-stat',
              !counts.notes ? 'sp-stat--zero' : '',
            ].join(' ')}
          >
            Заметки: {number(counts.notes)}
          </span>

          <span
            className={[
              'sp-stat',
              !counts.hidden ? 'sp-stat--zero' : '',
            ].join(' ')}
          >
            Скрыто: {number(counts.hidden)}
          </span>
        </div>
      )}

      {error && (
        <div
          className="sp-alert sp-alert--error"
          role="alert"
          aria-live="assertive"
        >
          <AlertTriangle
            size={18}
            aria-hidden="true"
          />

          <span>{error}</span>

          <button
            type="button"
            className="button small-button sp-button"
            disabled={checking}
            onClick={onRefresh}
          >
            Повторить
          </button>
        </div>
      )}

      {advice?.notes.map((note, index) => (
        <div
          className="sp-alert"
          key={`${index}-${note}`}
          role="status"
        >
          <Info
            size={17}
            aria-hidden="true"
          />

          <span>{note}</span>
        </div>
      ))}

      {checking && (
        <div
          className="sp-checking"
          role="status"
          aria-live="polite"
        >
          <Loader2
            size={19}
            className="sp-spin"
            aria-hidden="true"
          />

          Проверяю сборку по LOOT…
        </div>
      )}

      {!loading && advice && (
        <>
          {!hasImportant && hidden.length === 0 && (
            <div className="sp-empty">
              <CheckCircle2
                size={20}
                aria-hidden="true"
              />

              <span>
                LOOT не нашёл недостающих патчей
                и ошибок в вашей сборке.
              </span>
            </div>
          )}

          <AdviceSection
            title="Ошибки"
            icon={
              <AlertTriangle
                size={18}
                aria-hidden="true"
              />
            }
            items={errors}
            variant="error"
            handlers={handlers}
          />

          <AdviceSection
            title="Не хватает патча"
            icon={
              <Puzzle
                size={18}
                aria-hidden="true"
              />
            }
            items={patches}
            variant="patch"
            handlers={handlers}
          />

          <AdviceSection
            title="Лишние плагины"
            icon={
              <AlertTriangle
                size={18}
                aria-hidden="true"
              />
            }
            items={redundant}
            variant="redundant"
            handlers={handlers}
          />

          <AdviceSection
            title="Сборники патчей"
            icon={
              <PackageOpen
                size={18}
                aria-hidden="true"
              />
            }
            items={hubs}
            variant="hub"
            handlers={handlers}
          />

          {covered.length > 0 && (
            <details className="sp-fold">
              <summary>
                <span>
                  <CheckCircle2
                    size={17}
                    aria-hidden="true"
                  />

                  Похоже, уже есть (
                  {amount(
                    covered.length,
                    'патч',
                    'патча',
                    'патчей',
                  )}
                  )
                </span>

                <ChevronDown
                  size={16}
                  aria-hidden="true"
                />
              </summary>

              <div className="sp-fold__content sp-card-list">
                {covered.map((item) => (
                  <AdviceCard
                    key={item.id}
                    item={item}
                    variant="covered"
                    {...handlers}
                  />
                ))}
              </div>
            </details>
          )}

          {others.length > 0 && (
            <details className="sp-fold">
              <summary>
                <span>
                  <Wrench
                    size={17}
                    aria-hidden="true"
                  />

                  Другие советы LOOT (
                  {amount(
                    others.length,
                    'совет',
                    'совета',
                    'советов',
                  )}
                  )
                </span>

                <ChevronDown
                  size={16}
                  aria-hidden="true"
                />
              </summary>

              <div className="sp-fold__content">
                {unavailable.length > 0 && (
                  <section className="sp-fold__group">
                    <h3>
                      Патча пока нет ({number(unavailable.length)})
                    </h3>

                    <div className="sp-card-list">
                      {unavailable.map((item) => (
                        <AdviceCard
                          key={item.id}
                          item={item}
                          variant="other"
                          {...handlers}
                        />
                      ))}
                    </div>
                  </section>
                )}

                {OTHER_GROUPS.map(({ group, title }) => {
                  const groupItems = others.filter(
                    (item) => item.group === group,
                  );

                  if (!groupItems.length) return null;

                  return (
                    <section
                      className="sp-fold__group"
                      key={group}
                    >
                      <h3>
                        {title} ({number(groupItems.length)})
                      </h3>

                      <div className="sp-card-list">
                        {groupItems.map((item) => (
                          <AdviceCard
                            key={item.id}
                            item={item}
                            variant="other"
                            {...handlers}
                          />
                        ))}
                      </div>
                    </section>
                  );
                })}
              </div>
            </details>
          )}

          {hidden.length > 0 && (
            <details className="sp-fold">
              <summary>
                <span>
                  <EyeOff
                    size={17}
                    aria-hidden="true"
                  />

                  Скрытые советы ({number(hidden.length)})
                </span>

                <ChevronDown
                  size={16}
                  aria-hidden="true"
                />
              </summary>

              <div className="sp-fold__content sp-hidden-list">
                {hidden.map((item) => (
                  <div
                    className="sp-hidden-item"
                    key={item.id}
                  >
                    <span>{item.title}</span>

                    <button
                      type="button"
                      className="button small-button sp-button"
                      disabled={busyId === item.id}
                      onClick={() =>
                        onHide(item.id, false)
                      }
                    >
                      {busyId === item.id ? (
                        <Loader2
                          size={14}
                          className="sp-spin"
                          aria-hidden="true"
                        />
                      ) : (
                        <Eye
                          size={14}
                          aria-hidden="true"
                        />
                      )}

                      Показать снова
                    </button>
                  </div>
                ))}
              </div>
            </details>
          )}
        </>
      )}

      {!loading && !advice && !error && (
        <div className="sp-empty">
          <Info
            size={20}
            aria-hidden="true"
          />

          Пока нет результатов проверки LOOT.
        </div>
      )}
    </section>
  );
}
