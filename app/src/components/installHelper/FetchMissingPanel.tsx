import { useId } from 'react';
import {
  AlertOctagon,
  AlertTriangle,
  CheckCircle2,
  Circle,
  Download,
  ExternalLink,
  FileArchive,
  Info,
  Loader2,
  MinusCircle,
  Power,
  Puzzle,
} from 'lucide-react';
import type { FetchPlan, FetchPlanItem, NexusFile } from '../../api/contract';
import { countText } from '../../format';

export type FetchStage =
  | 'waiting'
  | 'enabling'
  | 'downloading'
  | 'waiting-link'
  | 'installing'
  | 'fomod'
  | 'done'
  | 'failed'
  | 'skipped';

export interface FetchProgress {
  requirementId: string;
  name: string;
  stage: FetchStage;
  percent: number | null;
  detail: string | null;
}

const STAGE_LABEL: Record<FetchStage, string> = {
  waiting: 'ждёт',
  enabling: 'включаем',
  downloading: 'скачиваем',
  'waiting-link': 'ждём «Mod Manager Download» на странице Nexus',
  installing: 'ставим',
  fomod: 'выберите варианты в установщике FOMOD',
  done: 'готово',
  failed: 'ошибка',
  skipped: 'пропущено',
};

const ACCOUNT_LABEL: Record<FetchPlan['account'], string> = {
  premium: 'Скачаем напрямую с Nexus (Premium)',
  free: 'Для каждого файла откроется страница Nexus — нажмите там «Mod Manager Download», дальше DXMod всё сделает сам',
  none: 'Nexus не подключён: можно только включить выключенные моды. Подключите аккаунт в Настройках',
};

const FINISHED_STAGES: FetchStage[] = ['done', 'skipped', 'failed'];

function formatBytes(bytes: number): string {
  const amount = Math.max(0, bytes);
  const gb = 1024 ** 3;
  const mb = 1024 ** 2;
  const kb = 1024;

  if (amount >= gb) {
    return `${(amount / gb).toLocaleString('ru-RU', { maximumFractionDigits: 1 })} ГБ`;
  }
  if (amount >= mb) {
    const value = amount / mb;
    return `${value.toLocaleString('ru-RU', { maximumFractionDigits: value >= 10 ? 0 : 1 })} МБ`;
  }
  if (amount >= kb) {
    const value = amount / kb;
    return `${value.toLocaleString('ru-RU', { maximumFractionDigits: value >= 10 ? 0 : 1 })} КБ`;
  }
  return `${Math.round(amount).toLocaleString('ru-RU')} Б`;
}

function fileDescription(file: NexusFile): string {
  const parts: string[] = [];
  if (file.version) parts.push(`версия ${file.version}`);
  parts.push(file.sizeBytes === null ? 'размер неизвестен' : formatBytes(file.sizeBytes));
  return parts.join(' · ');
}

function isPicked(item: FetchPlanItem, picked: Record<string, boolean>): boolean {
  return !item.optional || picked[item.requirementId] === true;
}

function getChosenFile(
  item: FetchPlanItem,
  choices: Record<string, number | null>,
): NexusFile | null {
  const chosenId = choices[item.requirementId];
  return item.files.find((file) => file.fileId === chosenId) ?? null;
}

function summarize(
  plan: FetchPlan,
  choices: Record<string, number | null>,
  picked: Record<string, boolean>,
): string {
  let modCount = 0;
  let enableCount = 0;
  let knownBytes = 0;
  let unknownSize = false;

  for (const item of plan.items) {
    if (!isPicked(item, picked)) continue;

    if (item.action === 'enable') {
      enableCount += 1;
      continue;
    }

    const file =
      item.action === 'download-install'
        ? item.file
        : item.action === 'choose-file'
          ? getChosenFile(item, choices)
          : null;

    // Unchosen choose-file options are not yet counted as downloads.
    if (item.action === 'choose-file' && !file) continue;
    if (item.action !== 'download-install' && item.action !== 'choose-file') continue;

    modCount += 1;
    if (file?.sizeBytes == null) {
      unknownSize = true;
    } else {
      knownBytes += Math.max(0, file.sizeBytes);
    }
  }

  const size = unknownSize
    ? knownBytes > 0
      ? `от ${formatBytes(knownBytes)}`
      : 'размер неизвестен'
    : knownBytes === 0
      ? '0 МБ'
      : formatBytes(knownBytes);

  return `${countText(modCount, 'мод', 'мода', 'модов')} · ${size}${enableCount > 0 ? ` · + ${enableCount} включить` : ''}`;
}

function ProgressIcon({ stage }: { stage: FetchStage }) {
  switch (stage) {
    case 'enabling':
    case 'downloading':
    case 'installing':
      return <Loader2 className="ih-fetch__spinner" size={18} aria-hidden="true" />;
    case 'waiting-link':
      return <AlertTriangle size={18} aria-hidden="true" />;
    case 'fomod':
      return <Puzzle size={18} aria-hidden="true" />;
    case 'done':
      return <CheckCircle2 size={18} aria-hidden="true" />;
    case 'failed':
      return <AlertOctagon size={18} aria-hidden="true" />;
    case 'skipped':
      return <MinusCircle size={18} aria-hidden="true" />;
    case 'waiting':
      return <Circle size={18} aria-hidden="true" />;
  }
}

export function FetchMissingPanel(props: {
  plan: FetchPlan | null;
  loading: boolean;
  enabled: boolean;
  onToggle(enabled: boolean): void;
  choices: Record<string, number | null>;
  onChooseFile(requirementId: string, fileId: number): void;
  picked: Record<string, boolean>;
  onPick(requirementId: string, picked: boolean): void;
  progress: FetchProgress[];
  onOpenUrl(url: string): void;
  disabled?: boolean;
}) {
  const {
    plan,
    loading,
    enabled,
    onToggle,
    choices,
    onChooseFile,
    picked,
    onPick,
    progress,
    onOpenUrl,
    disabled = false,
  } = props;
  const fieldId = useId();
  const planBlocked = Boolean(plan?.blocked);
  const controlsDisabled = disabled || planBlocked;
  const hasProgress = progress.length > 0;
  const nextIndex = progress.findIndex((item) => !FINISHED_STAGES.includes(item.stage));
  const allSuccessful =
    hasProgress && progress.every((item) => item.stage === 'done' || item.stage === 'skipped');
  const progressHeading = allSuccessful
    ? 'Всё готово'
    : nextIndex >= 0
      ? `Шаг ${nextIndex + 1} из ${progress.length}`
      : 'Есть ошибки';

  return (
    <section className="ih-root ih-fetch" aria-label="Докачать недостающие моды">
      <div className="ih-fetch__heading">
        <label className="ih-fetch__master">
          <input
            type="checkbox"
            checked={enabled}
            disabled={disabled}
            onChange={(event) => onToggle(event.currentTarget.checked)}
          />
          <span>Докачать и установить недостающее</span>
        </label>
        {plan && <span className="ih-fetch__summary">{summarize(plan, choices, picked)}</span>}
      </div>

      {hasProgress ? (
        <section className="ih-fetch__progress" aria-label="Ход установки" aria-live="polite" aria-atomic="false">
          <h3 className="ih-fetch__progress-title">{progressHeading}</h3>
          <ol className="ih-fetch__progress-list">
            {progress.map((item, index) => {
              const percent =
                item.percent !== null && Number.isFinite(item.percent)
                  ? Math.min(100, Math.max(0, item.percent))
                  : null;
              return (
                <li className={`ih-fetch__progress-item ih-fetch__progress-item--${item.stage}`} key={`${item.requirementId}-${index}`}>
                  <span className="ih-fetch__progress-icon">
                    <ProgressIcon stage={item.stage} />
                  </span>
                  <div className="ih-fetch__progress-content">
                    <div className="ih-fetch__progress-line">
                      <strong>{item.name}</strong>
                      <span className="ih-fetch__stage">{STAGE_LABEL[item.stage]}</span>
                    </div>
                    {percent !== null && (
                      <div className="ih-fetch__meter-wrap">
                        <div
                          className="ih-fetch__meter"
                          role="progressbar"
                          aria-label={`Выполнение: ${item.name}`}
                          aria-valuemin={0}
                          aria-valuemax={100}
                          aria-valuenow={percent}
                        >
                          <span className="ih-fetch__meter-fill" style={{ width: `${percent}%` }} />
                        </div>
                        <span className="ih-fetch__percent">{Math.round(percent)}%</span>
                      </div>
                    )}
                    {item.detail && (
                      <p className={`ih-fetch__progress-detail${item.stage === 'failed' ? ' ih-fetch__progress-detail--error' : ''}`}>
                        {item.detail}
                      </p>
                    )}
                  </div>
                </li>
              );
            })}
          </ol>
        </section>
      ) : !enabled ? (
        <p className="ih-fetch__intro">
          DXMod скачает недостающее с Nexus, поставит его, а потом этот мод.
          Перед началом вы увидите план.
        </p>
      ) : loading ? (
        <div className="ih-fetch__skeleton" role="status" aria-label="Загружаем план">
          <span />
          <span />
          <span />
        </div>
      ) : plan ? (
        <div className="ih-fetch__plan">
          <p className={`ih-fetch__account ih-fetch__account--${plan.account}`}>
            <Info size={16} aria-hidden="true" />
            <span>{ACCOUNT_LABEL[plan.account]}</span>
          </p>
          {plan.blocked && (
            <p className="ih-fetch__blocked" role="alert">
              <AlertOctagon size={17} aria-hidden="true" />
              <span>{plan.blocked}</span>
            </p>
          )}

          <div className="ih-fetch__items">
            {plan.items.map((item, index) => {
              const selected = isPicked(item, picked);
              const chosenFile = item.action === 'choose-file' ? getChosenFile(item, choices) : null;
              const lacksChoice = item.action === 'choose-file' && selected && chosenFile === null;
              const ItemIcon =
                item.action === 'download-install' ? Download
                  : item.action === 'choose-file' ? FileArchive
                    : item.action === 'enable' ? Power
                      : ExternalLink;
              const title =
                item.action === 'enable' ? `Включить «${item.name}»`
                  : item.action === 'manual' ? `Найдите вручную: ${item.name}`
                    : item.modName || item.name;
              const radioName = `${fieldId}-${index}`;
              const pageUrl = item.url;

              return (
                <article
                  className={`ih-fetch__item ih-fetch__item--${item.action}${item.optional && !selected ? ' ih-fetch__item--unpicked' : ''}${planBlocked ? ' ih-fetch__item--blocked' : ''}`}
                  key={item.requirementId}
                  aria-disabled={planBlocked || undefined}
                >
                  <div className="ih-fetch__item-header">
                    <ItemIcon size={17} className="ih-fetch__item-icon" aria-hidden="true" />
                    <strong className="ih-fetch__item-title">{title}</strong>
                    {item.optional && (
                      <label className="ih-fetch__optional">
                        <input
                          type="checkbox"
                          checked={selected}
                          disabled={controlsDisabled}
                          onChange={(event) => onPick(item.requirementId, event.currentTarget.checked)}
                        />
                        <span>Тоже поставить</span>
                      </label>
                    )}
                  </div>

                  {item.reason && <p className="ih-fetch__reason">{item.reason}</p>}

                  {item.action === 'download-install' && item.file && (
                    <div className="ih-fetch__file">
                      <span className="ih-fetch__file-name">{item.file.name}</span>
                      <span className="ih-fetch__file-meta">{fileDescription(item.file)}</span>
                    </div>
                  )}

                  {item.action === 'choose-file' && (
                    <fieldset className="ih-fetch__choices" disabled={controlsDisabled || !selected}>
                      <legend>Выберите файл:</legend>
                      {lacksChoice && (
                        <span className="ih-fetch__needs-choice">нужно выбрать</span>
                      )}
                      <div className="ih-fetch__choice-list">
                        {item.files.map((file) => (
                          <label className="ih-fetch__choice" key={file.fileId}>
                            <input
                              type="radio"
                              name={radioName}
                              checked={chosenFile?.fileId === file.fileId}
                              onChange={() => onChooseFile(item.requirementId, file.fileId)}
                            />
                            <span className="ih-fetch__choice-body">
                              <span className="ih-fetch__file-name">{file.name}</span>
                              <span className="ih-fetch__file-meta">{fileDescription(file)}</span>
                              {file.description && (
                                <span className="ih-fetch__file-description">{file.description}</span>
                              )}
                            </span>
                          </label>
                        ))}
                      </div>
                    </fieldset>
                  )}

                  {item.action === 'manual' && pageUrl && (
                    <button
                      type="button"
                      className="button small-button ih-fetch__link"
                      disabled={controlsDisabled}
                      onClick={() => onOpenUrl(pageUrl)}
                    >
                      <ExternalLink size={14} aria-hidden="true" />
                      Открыть страницу
                    </button>
                  )}
                </article>
              );
            })}
            {plan.items.length === 0 && (
              <p className="ih-fetch__empty">Ничего докачивать или включать не нужно.</p>
            )}
          </div>
        </div>
      ) : (
        <p className="ih-fetch__empty">План ещё не запрошен.</p>
      )}
    </section>
  );
}
