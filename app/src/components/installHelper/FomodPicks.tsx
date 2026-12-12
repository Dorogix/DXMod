// app/src/components/installHelper/FomodPicks.tsx

import { type JSX } from 'react';
import {
  Sparkles,
  CheckCircle2,
  Lightbulb,
  ChevronDown,
} from 'lucide-react';
import type {
  FomodStep,
  FomodOption,
} from '../../api/contract';

type Selections = Record<string, string[]>;

/** What DXMod does not judge (design §3 p. 4), said where it recommends. */
const LIMITS = 'DXMod судит по плагинам варианта: патчи BodySlide, мешей и DLL он сам не отмечает.';

type PickInfo = {
  groupId: string;
  option: FomodOption;
};

function hasPick(option: FomodOption): boolean {
  return Boolean(option.pick?.trim());
}

function getRecommended(
  step: FomodStep,
): Map<string, Set<string>> {
  const result = new Map<string, Set<string>>();

  for (const entry of step.recommended ?? []) {
    const group = step.groups.find(
      (item) => item.id === entry.groupId,
    );

    if (!group) continue;

    const allowed = new Set(
      group.options
        .filter((option) => option.type !== 'notUsable')
        .map((option) => option.id),
    );

    result.set(
      group.id,
      new Set(
        entry.optionIds.filter((id) => allowed.has(id)),
      ),
    );
  }

  return result;
}

/**
 * Выбор шага с рекомендацией DXMod поверх selections.
 * Меняются только группы из step.recommended.
 */
export function applyRecommended(
  step: FomodStep,
  selections: Record<string, string[]>,
): Record<string, string[]> {
  const next: Selections = Object.fromEntries(
    Object.entries(selections).map(([groupId, ids]) => [
      groupId,
      [...ids],
    ]),
  );

  const recommended = getRecommended(step);

  // Review fix: on top of the owner's choice — a radio group gets its single pick; any / at-least-one groups keep
  // what is ticked now and add the picks (the core's list is built from the installer's defaults, not the owner's).
  for (const [groupId, ids] of recommended) {
    const group = step.groups.find((item) => item.id === groupId);
    if (!group) continue;
    const radio = group.type === 'selectExactlyOne' || group.type === 'selectAtMostOne';
    const picks = group.options.filter((option) => hasPick(option) && ids.has(option.id)).map((option) => option.id);
    if (radio) {
      next[groupId] = picks.length === 1 ? picks : [...ids];
    } else {
      next[groupId] = [...new Set([...(next[groupId] ?? []), ...picks])];
    }
  }

  return next;
}

/**
 * Варианты с pick, которые ещё не выбраны,
 * но будут отмечены рекомендацией DXMod.
 */
export function pendingPicks(
  step: FomodStep,
  selections: Record<string, string[]>,
): FomodOption[] {
  const recommended = getRecommended(step);
  const pending: FomodOption[] = [];

  for (const group of step.groups) {
    const targetIds = recommended.get(group.id);

    if (!targetIds) continue;

    const selectedIds = new Set(
      selections[group.id] ?? [],
    );

    for (const option of group.options) {
      if (
        hasPick(option) &&
        targetIds.has(option.id) &&
        !selectedIds.has(option.id)
      ) {
        pending.push(option);
      }
    }
  }

  return pending;
}

/**
 * Пометка рекомендации возле варианта FOMOD.
 */
export function FomodPickBadge(props: {
  option: FomodOption;
  selected: boolean;
  autoTicked: boolean;
}): JSX.Element | null {
  const {
    option,
    selected,
    autoTicked,
  } = props;

  if (!hasPick(option)) return null;

  const reason = option.pick?.trim() ?? '';

  if (selected && autoTicked) {
    return (
      <span
        className="fp-badge fp-badge--auto"
        title={reason}
        aria-label={`Отмечено DXMod. ${reason}`}
      >
        <Sparkles
          size={13}
          aria-hidden="true"
        />

        <CheckCircle2
          size={13}
          aria-hidden="true"
        />

        <span>отмечено DXMod</span>
      </span>
    );
  }

  if (selected) {
    return (
      <span
        className="fp-badge fp-badge--selected"
        title={reason}
        aria-label={`Советует DXMod. ${reason}`}
      >
        <CheckCircle2
          size={13}
          aria-hidden="true"
        />

        <span>советует DXMod</span>
      </span>
    );
  }

  return (
    <span
      className="fp-badge fp-badge--suggested"
      title={reason}
      aria-label={`Советует DXMod. ${reason}`}
    >
      <Lightbulb
        size={13}
        aria-hidden="true"
      />

      <span>советует DXMod</span>
    </span>
  );
}

/**
 * Строка рекомендаций DXMod над группами FOMOD.
 */
export function FomodPickBar(props: {
  step: FomodStep;
  selections: Record<string, string[]>;
  mode: 'beginner' | 'experienced';
  autoTicked: string[];
  disabled: boolean;
  onApply: () => void;
  /** Radio groups where the auto-tick replaced the installer's choice (lead, review fix): «Вернуть как было». */
  replaced?: { groupId: string; groupName: string; previousNames: string[] }[];
  onRestore?: (groupId: string) => void;
}): JSX.Element | null {
  const {
    step,
    selections,
    mode,
    autoTicked,
    disabled,
    onApply,
    replaced = [],
    onRestore,
  } = props;

  const allPicks: PickInfo[] = [];

  for (const group of step.groups) {
    for (const option of group.options) {
      if (hasPick(option)) {
        allPicks.push({
          groupId: group.id,
          option,
        });
      }
    }
  }

  const hasRecommendations =
    (step.recommended?.length ?? 0) > 0;

  if (!hasRecommendations && allPicks.length === 0) {
    return null;
  }

  const pending = pendingPicks(step, selections);

  const autoTickedIds = new Set(autoTicked);

  const automaticPicks = allPicks.filter(
    ({ groupId, option }) =>
      autoTickedIds.has(option.id) &&
      (selections[groupId] ?? []).includes(option.id),
  );

  if (mode === 'beginner' && automaticPicks.length > 0) {
    const names = automaticPicks.map(
      ({ option }) => option.name,
    );

    return (
      <div
        className="fp-bar fp-bar--beginner"
        aria-live="polite"
      >
        <div className="fp-bar__main">
          <Sparkles
            size={18}
            className="fp-bar__icon"
            aria-hidden="true"
          />

          <p className="fp-bar__message">
            <strong>
              {names.length === 1 ? 'DXMod отметил патч для ваших модов:' : 'DXMod отметил патчи для ваших модов:'}
            </strong>{' '}
            {names.join(', ')}.
            {' '}
            {replaced.length > 0 ? 'Не нужно — снимите галочку или верните прежний вариант.' : 'Не нужно — снимите галочку.'}
          </p>
        </div>

        {replaced.map((item) => (
          <div className="fp-restore" key={item.groupId}>
            <span>
              В группе «{item.groupName}» было: {item.previousNames.length ? item.previousNames.map((name) => `«${name}»`).join(', ') : 'ничего'}
            </span>
            <button
              type="button"
              className="button small-button fp-apply"
              disabled={disabled}
              onClick={() => onRestore?.(item.groupId)}
            >
              Вернуть как было
            </button>
          </div>
        ))}

        <details className="fp-reasons">
          <summary>
            <span>Почему</span>

            <ChevronDown
              size={15}
              aria-hidden="true"
            />
          </summary>

          <ul className="fp-reasons__list">
            {automaticPicks.map(
              ({ groupId, option }) => (
                <li key={`${groupId}-${option.id}`}>
                  <strong>{option.name}</strong>
                  {' — '}
                  {option.pick?.trim()}
                </li>
              ),
            )}
          </ul>
          <p className="fp-limits">{LIMITS}</p>
        </details>
      </div>
    );
  }

  if (mode === 'experienced' && pending.length > 0) {
    return (
      <div className="fp-bar fp-bar--experienced">
        <div className="fp-bar__top">
          <div className="fp-bar__main">
            <Lightbulb
              size={18}
              className="fp-bar__icon"
              aria-hidden="true"
            />

            <p className="fp-bar__message">
              Есть патчи для ваших модов:{' '}
              <strong>
                {pending.length.toLocaleString('ru-RU')}
              </strong>
            </p>
          </div>

          <button
            type="button"
            className="button primary small-button fp-apply"
            disabled={disabled}
            onClick={onApply}
          >
            <Sparkles
              size={15}
              aria-hidden="true"
            />

            Отметить рекомендованное
          </button>
        </div>

        <ul className="fp-pending-list">
          {pending.map((option, index) => (
            <li key={`${option.id}-${index}`}>
              <strong>{option.name}</strong>
              {' — '}
              {option.pick?.trim()}
            </li>
          ))}
        </ul>
        <p className="fp-limits">{LIMITS}</p>
      </div>
    );
  }

  if (allPicks.length === 0) {
    return null;
  }

  const anyPending = pending.length > 0;

  if (anyPending) {
    return (
      <div className="fp-bar fp-bar--quiet">
        <Lightbulb
          size={15}
          aria-hidden="true"
        />

        <span>
          DXMod советует патчи для ваших модов.
        </span>
      </div>
    );
  }

  return (
    <div className="fp-bar fp-bar--complete">
      <CheckCircle2
        size={15}
        aria-hidden="true"
      />

      <span>
        Патчи для ваших модов отмечены
      </span>
    </div>
  );
}
