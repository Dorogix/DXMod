import { useState } from 'react';
import { api } from '../../api';
import type { RecipeFetch } from '../../api/contract';
import { countText, formatBytes } from '../../format';
import '../../RecipeFetch.css';

// E3 «Скачивание» (collections-import-design.md §8c): the download part of a recipe / collection install. UI by ChatGPT
// (brief 62); lead: data-testid on the waiting block, an unused helper removed.

type Props = {
  fetch: RecipeFetch;
  running: boolean;
};

function numberRu(value: number): string {
  return value.toLocaleString('ru-RU');
}

const stateLabels: Record<RecipeFetch['state'], string> = {
  downloading: 'Скачивается',
  'waiting-click': 'Ждём нажатия на сайте',
  done: 'Готово',
  stopped: 'Остановлено',
  failed: 'Ошибка',
};

export function RecipeFetchPanel({ fetch, running }: Props) {
  const [action, setAction] = useState<'open' | 'skip' | null>(null);
  const [error, setError] = useState('');

  const percent = fetch.total > 0
    ? Math.min(100, Math.max(0, (fetch.installed / fetch.total) * 100))
    : 0;
  const exceptions = fetch.failed.length + fetch.skipped.length;

  const progressText = fetch.totalBytes === null
    ? `Поставлено ${numberRu(fetch.installed)} из ${numberRu(fetch.total)} · скачано ${formatBytes(fetch.bytes)}`
    : `Поставлено ${numberRu(fetch.installed)} из ${numberRu(fetch.total)} · скачано ${formatBytes(fetch.bytes)} из ${formatBytes(fetch.totalBytes)}`;

  const speedText = fetch.speedBps === null
    ? null
    : `${(fetch.speedBps / (1024 * 1024)).toLocaleString('ru-RU', {
      minimumFractionDigits: 1,
      maximumFractionDigits: 2,
    })} МБ/с`;

  const etaText = fetch.etaSeconds === null
    ? null
    : `≈ ${numberRu(Math.max(1, Math.ceil(fetch.etaSeconds / 60)))} мин`;

  const runAction = async (kind: 'open' | 'skip') => {
    if (action) return;
    setAction(kind);
    setError('');

    try {
      if (kind === 'open') await api.openRecipeFetchPage();
      else await api.skipRecipeFetchFile();
    } catch (reason) {
      const message = reason instanceof Error ? reason.message : '';
      setError(message || 'Не удалось выполнить действие. Попробуйте ещё раз.');
    } finally {
      setAction(null);
    }
  };

  return (
    <section
      className="rex-card rfp-root"
      data-testid="rfp-root"
      data-state={fetch.state}
    >
      <div className="rfp-header">
        <span className="rex-eyebrow">СКАЧИВАНИЕ НЕДОСТАЮЩЕГО</span>
        <span className={`rfp-status rfp-status--${fetch.state}`}>
          {stateLabels[fetch.state]}
        </span>
      </div>

      <div className="rfp-progress" data-testid="rfp-progress">
        <div
          className="rfp-progress-track"
          role="progressbar"
          aria-label="Установка недостающих модов"
          aria-valuemin={0}
          aria-valuemax={Math.max(1, fetch.total)}
          aria-valuenow={Math.min(fetch.installed, Math.max(1, fetch.total))}
        >
          <span
            className={`rfp-progress-fill ${running ? 'rfp-progress-fill--running' : ''}`}
            style={{ width: `${percent}%` }}
          />
        </div>

        <p className="rfp-progress-text">{progressText}</p>

        {running && (speedText || (fetch.premium && etaText)) && (
          <p className="rfp-speed">
            {speedText && `Скорость: ${speedText}`}
            {speedText && fetch.premium && etaText && ' · '}
            {fetch.premium && etaText && `Осталось ${etaText}`}
          </p>
        )}

        {fetch.fromDownloads > 0 && (
          <p className="rfp-from-downloads">
            Уже были в «Загрузках»: {numberRu(fetch.fromDownloads)} — не качались заново
          </p>
        )}
      </div>

      {fetch.state === 'waiting-click' && fetch.waiting && (
        <div className="rfp-waiting" data-testid="rfp-waiting" aria-live="polite">
          <strong>
            Файл {numberRu(fetch.waiting.index)} из {numberRu(fetch.total)}: {fetch.waiting.name}
          </strong>
          <p>
            В браузере открыта страница файла на Nexus. Нажмите там «Slow download» —
            DXMod сам поймает загрузку и сразу откроет следующий файл.
          </p>
          <div className="rfp-actions">
            <button
              className="rex-button rex-button--secondary"
              type="button"
              data-testid="rfp-open-page"
              disabled={action !== null}
              onClick={() => void runAction('open')}
            >
              {action === 'open' ? 'Открываем…' : 'Открыть страницу снова'}
            </button>
            <button
              className="rex-button rex-button--secondary"
              type="button"
              data-testid="rfp-skip"
              disabled={action !== null}
              onClick={() => void runAction('skip')}
            >
              {action === 'skip' ? 'Пропускаем…' : 'Пропустить файл'}
            </button>
          </div>
          {error && <p className="rfp-error" role="alert" data-testid="rfp-error">{error}</p>}
          <p className="rfp-hint">DXMod никогда не нажимает за вас — так требуют правила Nexus</p>
        </div>
      )}

      {fetch.failed.length > 0 && (
        <details className="rfp-failed" data-testid="rfp-failed">
          <summary>
            Не удалось: {numberRu(fetch.failed.length)}
          </summary>
          <ul>
            {fetch.failed.map((item, index) => (
              <li key={`${item.name}-${index}`}>
                <strong>{item.name}</strong> — {item.reason}
              </li>
            ))}
          </ul>
        </details>
      )}

      {fetch.skipped.length > 0 && (
        <details className="rfp-skipped" data-testid="rfp-skipped">
          <summary>Пропущено: {numberRu(fetch.skipped.length)}</summary>
          <ul>
            {fetch.skipped.map((name, index) => <li key={`${name}-${index}`}>{name}</li>)}
          </ul>
        </details>
      )}

      <p className="rfp-archives" data-testid="rfp-archives">
        {fetch.deleteArchives
          ? 'Скачанные архивы удаляются после установки'
          : 'Скачанные архивы остаются в «Загрузках» — их можно поставить снова без скачивания'}
      </p>

      {fetch.rate.daily !== null && (
        <p className="rfp-rate" data-testid="rfp-rate">
          Запросов к Nexus осталось: {numberRu(fetch.rate.daily)} за сутки
        </p>
      )}

      {fetch.state === 'done' && (
        <p className="rfp-done">
          {exceptions === 0
            ? 'Всё, что можно было скачать, скачано и поставлено'
            : `Всё, что можно было скачать, скачано и поставлено, кроме ${countText(exceptions, 'файла', 'файлов', 'файлов')}: скачайте ${exceptions === 1 ? 'его' : 'их'} со страницы Nexus сами и поставьте через «Установить мод…»`}
        </p>
      )}
    </section>
  );
}
