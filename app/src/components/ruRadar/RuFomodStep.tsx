import { useEffect, useId, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronRight,
  Loader2,
} from 'lucide-react';
import type {
  FomodStep,
  FomodGroup,
  FomodOption,
} from '../../api/contract';

type SelectionMap = Record<string, string[]>;

const GROUP_HINT: Record<FomodGroup['type'], string> = {
  selectExactlyOne: 'выберите один вариант',
  selectAtMostOne: 'не больше одного',
  selectAtLeastOne: 'хотя бы один',
  selectAll: 'все варианты ставятся',
  selectAny: 'любые',
};

const OPTION_LABEL: Partial<
  Record<FomodOption['type'], string>
> = {
  required: 'обязательно',
  recommended: 'рекомендуется',
  couldBeUsable: 'может подойти',
  notUsable: 'не подходит',
};

function forced(
  group: FomodGroup,
  option: FomodOption,
): boolean {
  return (
    group.type === 'selectAll' ||
    option.type === 'required'
  );
}

function initialize(step: FomodStep): SelectionMap {
  const initial: SelectionMap = {};

  for (const group of step.groups) {
    const mandatory = group.options.filter(
      (option) => forced(group, option),
    );

    const defaults = group.options.filter(
      (option) =>
        option.selected &&
        !option.disabled &&
        option.type !== 'notUsable',
    );

    const single =
      group.type === 'selectExactlyOne' ||
      group.type === 'selectAtMostOne';

    const ids = single
      ? (
          mandatory.length > 0
            ? mandatory
            : defaults.slice(0, 1)
        ).map((option) => option.id)
      : [...mandatory, ...defaults].map(
          (option) => option.id,
        );

    initial[group.id] = [...new Set(ids)];
  }

  return initial;
}

function validation(
  group: FomodGroup,
  ids: string[],
): string | null {
  const count = ids.length;

  switch (group.type) {
    case 'selectExactlyOne':
      return count !== 1
        ? 'Нужно выбрать ровно один вариант.'
        : null;

    case 'selectAtMostOne':
      return count > 1
        ? 'Оставьте не больше одного варианта.'
        : null;

    case 'selectAtLeastOne':
      return count < 1
        ? 'Выберите хотя бы один вариант.'
        : null;

    case 'selectAll':
      return count !== group.options.length
        ? 'В этой группе должны быть выбраны все варианты.'
        : null;

    case 'selectAny':
      return null;
  }
}

export function RuFomodStep(props: {
  step: FomodStep;
  busy: boolean;
  error: string | null;
  onNext(selections: Record<string, string[]>): void;
  onBack(): void;
  onCancel(): void;
}) {
  const {
    step,
    busy,
    error,
    onNext,
    onBack,
    onCancel,
  } = props;

  const key = `${step.session}\u0000${step.index}`;
  const idPrefix = useId();

  const [stored, setStored] = useState<{
    key: string;
    selected: SelectionMap;
  }>(() => ({
    key,
    selected: initialize(step),
  }));

  // Показываем выбор нового шага сразу,
  // даже до выполнения эффекта сброса.
  const selected =
    stored.key === key
      ? stored.selected
      : initialize(step);

  useEffect(() => {
    setStored({
      key,
      selected: initialize(step),
    });
  }, [key]);

  function update(
    group: FomodGroup,
    optionId: string | null,
    checked: boolean,
  ): void {
    if (busy) return;

    const single =
      group.type === 'selectExactlyOne' ||
      group.type === 'selectAtMostOne';

    const mandatory = group.options
      .filter((option) => forced(group, option))
      .map((option) => option.id);

    const current = new Set(
      selected[group.id] ?? [],
    );

    if (single) {
      current.clear();

      if (optionId !== null && checked) {
        current.add(optionId);
      }
    } else if (optionId !== null) {
      if (checked) {
        current.add(optionId);
      } else {
        current.delete(optionId);
      }
    }

    for (const id of mandatory) {
      current.add(id);
    }

    setStored({
      key,
      selected: {
        ...selected,
        [group.id]: group.options
          .filter((option) => current.has(option.id))
          .map((option) => option.id),
      },
    });
  }

  const errors = step.groups.map((group) =>
    validation(group, selected[group.id] ?? []),
  );

  const valid = errors.every(
    (message) => message === null,
  );

  function next(): void {
    if (busy || !valid) return;

    const result: SelectionMap = {};

    for (const group of step.groups) {
      const ids = new Set(
        selected[group.id] ?? [],
      );

      result[group.id] = group.options
        .filter(
          (option) =>
            ids.has(option.id) ||
            forced(group, option),
        )
        .map((option) => option.id);
    }

    onNext(result);
  }

  return (
    <section
      className="rr-tf-root"
      aria-label="Выбор вариантов установки перевода"
    >
      <header className="rr-tf-header">
        <div className="rr-tf-eyebrow">
          Установщик перевода
        </div>

        <h2>
          Установщик перевода: {step.module.name}
        </h2>

        {(step.module.version || step.module.author) && (
          <p className="rr-tf-module-meta">
            {[
              step.module.version
                ? `Версия ${step.module.version}`
                : null,
              step.module.author
                ? `Автор: ${step.module.author}`
                : null,
            ]
              .filter(Boolean)
              .join(' · ')}
          </p>
        )}

        <h3>
          Шаг {step.index + 1}: {step.name}
        </h3>
      </header>

      <div className="rr-tf-groups">
        {step.groups.map((group, groupIndex) => {
          const current =
            selected[group.id] ?? [];

          const hasForced = group.options.some(
            (option) => forced(group, option),
          );

          const single =
            group.type === 'selectExactlyOne' ||
            group.type === 'selectAtMostOne';

          const hintId =
            `${idPrefix}-hint-${groupIndex}`;

          const errorId =
            `${idPrefix}-error-${groupIndex}`;

          const issue = errors[groupIndex];

          return (
            <fieldset
              className="rr-tf-group"
              key={group.id}
              disabled={busy}
              aria-invalid={
                issue !== null
                  ? true
                  : undefined
              }
              aria-describedby={
                `${hintId}${
                  issue ? ` ${errorId}` : ''
                }`
              }
            >
              <legend>{group.name}</legend>

              <p
                className="rr-tf-group-hint"
                id={hintId}
              >
                {GROUP_HINT[group.type]}
              </p>

              <div className="rr-tf-options">
                {group.type === 'selectAtMostOne' &&
                  !hasForced && (
                    <label
                      className={[
                        'rr-tf-option',
                        'rr-tf-option--none',
                        current.length === 0
                          ? 'rr-tf-option--selected'
                          : '',
                      ]
                        .filter(Boolean)
                        .join(' ')}
                    >
                      <input
                        type="radio"
                        name={
                          `${idPrefix}-group-${groupIndex}`
                        }
                        checked={
                          current.length === 0
                        }
                        onChange={() =>
                          update(
                            group,
                            null,
                            true,
                          )
                        }
                      />

                      <span className="rr-tf-option-content">
                        <strong>Ничего</strong>
                      </span>
                    </label>
                  )}

                {group.options.map(
                  (option, optionIndex) => {
                    const isForced = forced(
                      group,
                      option,
                    );

                    const checked =
                      isForced ||
                      current.includes(option.id);

                    const disabledOption =
                      busy ||
                      isForced ||
                      option.disabled ||
                      option.type === 'notUsable' ||
                      (single && hasForced);

                    const descriptionId =
                      `${idPrefix}-desc-${groupIndex}-${optionIndex}`;

                    const badge =
                      OPTION_LABEL[option.type];

                    const controlType = single
                      ? 'radio'
                      : 'checkbox';

                    return (
                      <label
                        className={[
                          'rr-tf-option',
                          checked
                            ? 'rr-tf-option--selected'
                            : '',
                          disabledOption
                            ? 'rr-tf-option--disabled'
                            : '',
                        ]
                          .filter(Boolean)
                          .join(' ')}
                        key={option.id}
                      >
                        <input
                          type={controlType}
                          name={
                            `${idPrefix}-group-${groupIndex}`
                          }
                          checked={checked}
                          disabled={disabledOption}
                          aria-describedby={
                            option.description
                              ? descriptionId
                              : undefined
                          }
                          onChange={() =>
                            update(
                              group,
                              option.id,
                              single
                                ? true
                                : !checked,
                            )
                          }
                        />

                        <span className="rr-tf-option-content">
                          <span className="rr-tf-option-head">
                            <strong>
                              {option.name}
                            </strong>

                            {badge && (
                              <span
                                className={
                                  `rr-tf-badge rr-tf-badge--${option.type}`
                                }
                              >
                                {badge}
                              </span>
                            )}
                          </span>

                          {option.description && (
                            <span
                              id={descriptionId}
                              className="rr-tf-description"
                            >
                              {option.description}
                            </span>
                          )}
                        </span>

                        {option.image && (
                          <img
                            className="rr-tf-image"
                            src={option.image}
                            alt={option.name}
                            loading="lazy"
                          />
                        )}
                      </label>
                    );
                  },
                )}
              </div>

              {issue && (
                <p
                  className="rr-tf-validation"
                  id={errorId}
                >
                  <AlertTriangle
                    size={15}
                    aria-hidden="true"
                  />

                  {issue}
                </p>
              )}
            </fieldset>
          );
        })}
      </div>

      {error && (
        <div
          className="rr-alert rr-alert--error rr-tf-error"
          role="alert"
        >
          {error}
        </div>
      )}

      <footer className="rr-tf-actions">
        <div className="rr-tf-actions-left">
          {step.canBack && (
            <button
              type="button"
              className="button small-button"
              onClick={onBack}
              disabled={busy}
            >
              Назад
            </button>
          )}

          <button
            type="button"
            className="button small-button"
            onClick={onCancel}
            disabled={busy}
          >
            Отмена
          </button>
        </div>

        <button
          type="button"
          className="button primary small-button rr-tf-next"
          onClick={next}
          disabled={busy || !valid}
        >
          {busy ? (
            <Loader2
              size={16}
              className="rr-spin"
              aria-hidden="true"
            />
          ) : step.isLast ? (
            <CheckCircle2
              size={16}
              aria-hidden="true"
            />
          ) : (
            <ChevronRight
              size={16}
              aria-hidden="true"
            />
          )}

          {step.isLast
            ? 'Готово — проверить перевод'
            : 'Далее'}
        </button>
      </footer>

      {busy && (
        <p
          className="rr-tf-busy"
          role="status"
        >
          Применяем выбранные варианты…
        </p>
      )}
    </section>
  );
}
