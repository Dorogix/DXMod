import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import { LoaderCircle } from 'lucide-react';
import { api } from '../api';
import type { CollectionInfo, CollectionImport, TaskInfo } from '../api/contract';
import { formatBytes } from '../format';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import '../Collection.css';

// «Коллекции Nexus» E1 (collections-import-design.md): a collection link → its card → «Открыть план» turns it into a
// recipe; «Открыть план установки» hands the recipe to «Рецепты» → «Установить рецепт». UI by ChatGPT (brief 61), lead
// fixes: progress 0..1 → %, the link field stays above the card (another collection without closing), Modal subtitle.

type Props = {
  initialLink?: string | null;
  onClose: () => void;
  onOpenRecipe: (recipePath: string) => void;
};

function errorMessage(error: unknown, fallback: string): string {
  if (typeof error === 'string' && error.trim()) return error;
  if (error instanceof Error && error.message.trim()) return error.message;
  return fallback;
}

function numberRu(value: number): string {
  return value.toLocaleString('ru-RU');
}

function pluralRu(value: number, one: string, few: string, many: string): string {
  const n = Math.abs(value) % 100;
  const last = n % 10;
  if (n > 10 && n < 20) return many;
  if (last > 1 && last < 5) return few;
  if (last === 1) return one;
  return many;
}

function isCancelled(error: unknown): boolean {
  return errorMessage(error, '').toLocaleLowerCase('ru').includes('импорт коллекции отменён');
}

function formatCycle(cycle: string[]): string {
  if (cycle.length === 0) return '';
  const closed = cycle[cycle.length - 1] === cycle[0] ? cycle : [...cycle, cycle[0]];
  return closed.join(' → ');
}

export function CollectionDialog({ initialLink, onClose, onOpenRecipe }: Props) {
  const { tasks, setToast } = useApp();
  const [link, setLink] = useState(initialLink ?? '');
  const [info, setInfo] = useState<CollectionInfo | null>(null);
  const [result, setResult] = useState<CollectionImport | null>(null);
  const [searching, setSearching] = useState(false);
  const [importing, setImporting] = useState(false);
  const [canceling, setCanceling] = useState(false);
  const [optional, setOptional] = useState(false);
  const [error, setError] = useState('');
  const searchId = useRef(0);
  const importId = useRef(0);
  const cancelRequested = useRef(false);
  const closeRequested = useRef(false);
  // A collection link that arrives while an import runs waits for it (review of E1: states must not mix).
  const importingRef = useRef(false);
  const resultRef = useRef<CollectionImport | null>(null);
  const pendingLink = useRef<string | null>(null);
  // …and while «готово» is shown it waits for a click (the summary and «Открыть план установки» stay).
  const [pendingShown, setPendingShown] = useState<string | null>(null);

  const findCollection = useCallback(async (target: string) => {
    const id = ++searchId.current;
    setSearching(true);
    setInfo(null);
    setResult(null);
    setError('');
    setOptional(false);

    try {
      const found = await api.getCollectionInfo(target);
      if (searchId.current === id) setInfo(found);
    } catch (reason) {
      if (searchId.current === id) {
        setError(errorMessage(reason, 'Не удалось найти коллекцию Nexus.'));
      }
    } finally {
      if (searchId.current === id) setSearching(false);
    }
  }, []);

  useEffect(() => {
    const target = initialLink?.trim();
    if (!target) return;
    if (importingRef.current || resultRef.current) {
      pendingLink.current = target;
      if (resultRef.current) setPendingShown(target);
      return;
    }
    setLink(target);
    void findCollection(target);
  }, [initialLink, findCollection]);

  useEffect(() => {
    importingRef.current = importing;
    resultRef.current = result;
    if (importing || !pendingLink.current) return;
    if (result) { setPendingShown(pendingLink.current); return; }
    const target = pendingLink.current;
    pendingLink.current = null;
    setLink(target);
    void findCollection(target);
  }, [importing, result, findCollection]);

  const openPending = () => {
    const target = pendingLink.current;
    pendingLink.current = null;
    setPendingShown(null);
    resultRef.current = null;
    if (!target) return;
    setLink(target);
    void findCollection(target);
  };

  const submitSearch = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!searching && link.trim()) void findCollection(link.trim());
  };

  const openPage = async (url: string) => {
    try {
      await api.openRecipeLink(url);
    } catch (reason) {
      setError(errorMessage(reason, 'Не удалось открыть страницу Nexus.'));
    }
  };

  const importRecipe = async () => {
    if (!info || importing || info.status === 'retracted') return;
    const id = ++importId.current;
    cancelRequested.current = false;
    setError('');
    setResult(null);
    setImporting(true);

    try {
      // The collection SHOWN on the card (its page + revision), never the field's text typed since (the click is the consent).
      const imported = await api.importCollection({
        link: info.url,
        revision: info.revision,
        optional: optional ? 'all' : 'none',
      });
      if (importId.current !== id || cancelRequested.current) return;
      setResult(imported);
      setToast('Коллекция переведена в рецепт');
    } catch (reason) {
      if (importId.current !== id) return;
      if (!cancelRequested.current && !isCancelled(reason)) {
        setError(errorMessage(reason, 'Не удалось импортировать коллекцию.'));
      }
    } finally {
      if (importId.current === id) setImporting(false);
    }
  };

  const cancelImport = async () => {
    if (!importing || canceling) return;
    const id = importId.current;
    cancelRequested.current = true;
    setCanceling(true);

    try {
      await api.cancelCollectionImport();
      if (importId.current === id) {
        importId.current += 1;
        setImporting(false);
        setResult(null);
        setError('');
      }
    } catch (reason) {
      cancelRequested.current = false;
      setError(errorMessage(reason, 'Не удалось отменить импорт.'));
    } finally {
      setCanceling(false);
    }
  };

  const handleClose = () => {
    if (!importing) {
      onClose();
      return;
    }
    if (canceling || closeRequested.current) return;

    closeRequested.current = true;
    cancelRequested.current = true;
    const id = importId.current;
    void api.cancelCollectionImport().then(() => {
      if (importId.current === id) importId.current += 1;
      onClose();
    }).catch((reason: unknown) => {
      closeRequested.current = false;
      cancelRequested.current = false;
      setError(errorMessage(reason, 'Не удалось отменить импорт. Окно осталось открытым.'));
    });
  };

  const task = tasks.find((item: TaskInfo) => item.id === 'collection-import');
  // TaskInfo.progress is 0..1 (null = indeterminate); the bar and the label show percent.
  const progress = task?.progress === null || task?.progress === undefined
    ? null
    : Math.round(Math.max(0, Math.min(1, task.progress)) * 100);

  const openLatest = () => {
    if (!info?.latestRevision) return;
    const url = `https://www.nexusmods.com/games/${info.domain}/collections/${info.slug}/revisions/${info.latestRevision}`;
    setLink(url);
    void findCollection(url);
  };

  return (
    <Modal title="Коллекция Nexus" subtitle="ИМПОРТ В РЕЦЕПТ" onClose={handleClose}>
      <div className="col-root" data-testid="col-root">
        {!importing && !result && (
          <form className="col-search" onSubmit={submitSearch}>
            <label className="col-field">
              <span>Ссылка на коллекцию</span>
              <input
                data-testid="col-link"
                aria-label="Ссылка на коллекцию Nexus"
                placeholder="https://www.nexusmods.com/games/skyrimspecialedition/collections/…"
                value={link}
                disabled={searching}
                onChange={(event) => setLink(event.currentTarget.value)}
              />
            </label>
            <p className="col-hint">
              Можно вставить ссылку со страницы коллекции, nxm-ссылку или короткое имя (6 знаков).
            </p>
            {error && !info && <p className="col-error" data-testid="col-error" role="alert">{error}</p>}
            <button className="button primary" type="submit" data-testid="col-find"
              disabled={searching || !link.trim()}>
              {searching && <LoaderCircle className="col-spin" size={15} aria-hidden="true" />}
              {searching ? 'Ищу коллекцию…' : 'Найти'}
            </button>
          </form>
        )}

        {info && !importing && !result && (
          <div className="col-card" data-testid="col-card">
            {error && <p className="col-error" data-testid="col-error" role="alert">{error}</p>}

            <div className="col-title-row">
              <h2>{info.name}</h2>
              {info.adult && <span className="col-adult" data-testid="col-adult">18+</span>}
            </div>
            <p className="col-byline">
              Автор: {info.author} · Ревизия {numberRu(info.revision)}
            </p>

            {info.latestRevision !== null && info.latestRevision > info.revision && (
              <div className="col-newer" data-testid="col-newer">
                <span>Есть новее: ревизия {numberRu(info.latestRevision)}</span>
                <button className="button small-button" type="button" onClick={openLatest}>
                  Открыть ревизию {numberRu(info.latestRevision)}
                </button>
              </div>
            )}

            {info.status === 'retracted' && (
              <p className="col-retracted" data-testid="col-retracted" role="alert">
                Автор отозвал эту ревизию — Nexus её больше не отдаёт
              </p>
            )}

            <div className="col-facts">
              <p><strong>Игра:</strong> {info.gameVersions.length ? info.gameVersions.join(', ') : 'версия не указана'}</p>
              {info.game.note && (
                <p className="col-game-note" data-testid="col-game-note">{info.game.note}</p>
              )}
              <p>
                <strong>Состав:</strong> {numberRu(info.mods)} {pluralRu(info.mods, 'мод', 'мода', 'модов')}
                {info.optionalMods > 0 && ` + ${numberRu(info.optionalMods)} необязательных`}
              </p>
              <p><strong>Размер:</strong> {info.totalBytes === null ? 'размер не указан' : formatBytes(info.totalBytes)}</p>
            </div>

            {info.summary && <p className="col-summary">{info.summary}</p>}

            {info.installNotes && (
              <details className="col-notes">
                <summary>Указания автора</summary>
                <p>{info.installNotes}</p>
              </details>
            )}

            <button className="col-link-button" type="button" onClick={() => void openPage(info.url)}>
              Страница коллекции
            </button>

            <p className="col-account">
              {info.premium === true
                ? 'Nexus Premium: недостающие файлы модов DXMod скачает сам при установке'
                : info.premium === false
                  ? 'Бесплатный аккаунт: при установке каждый файл — одна кнопка «Slow download» на сайте Nexus, страницы DXMod откроет сам'
                  : 'Nexus не подключён: для архива коллекции нужен ключ — Настройки → Nexus'}
            </p>

            {info.optionalMods > 0 && (
              <label className="col-optional">
                <input type="checkbox" data-testid="col-optional" checked={optional} onChange={(event) => setOptional(event.currentTarget.checked)} />
                <span>Взять необязательные моды ({numberRu(info.optionalMods)}) — они будут выключены</span>
              </label>
            )}

            <p className="col-footnote">
              Сейчас DXMod скачает только саму коллекцию (небольшой архив) и переведёт её в рецепт.
              Моды не скачиваются, ваши моды и профили не меняются — план покажет, что уже есть в «Загрузках».
            </p>

            <button className="button primary" type="button" data-testid="col-import"
              disabled={info.status === 'retracted'} onClick={() => void importRecipe()}>
              Открыть план
            </button>
          </div>
        )}

        {importing && (
          <div className="col-progress" data-testid="col-progress">
            <h3>Импорт коллекции</h3>
            <p>{task?.title || 'Подготовка архива коллекции…'}</p>
            <div className={`col-progress-track ${progress === null ? 'col-progress-track--indeterminate' : ''}`}
              role="progressbar" aria-label="Прогресс импорта коллекции"
              aria-valuemin={0} aria-valuemax={100}
              aria-valuenow={progress === null ? undefined : progress}>
              <span style={progress === null ? undefined : { width: `${progress}%` }} />
            </div>
            {progress !== null && <span className="col-percent">{numberRu(progress)}%</span>}
            {task?.detail && <p className="col-task-detail">{task.detail}</p>}
            <button className="button" type="button" data-testid="col-cancel"
              disabled={canceling} onClick={() => void cancelImport()}>
              {canceling ? 'Отменяю…' : 'Отменить'}
            </button>
          </div>
        )}

        {result && (
          <div className="col-done" data-testid="col-done">
            <div className="col-success-mark" aria-hidden="true">✓</div>
            <h2>Коллекция «{result.info.name}» переведена в рецепт</h2>

            {pendingShown && (
              <div className="col-newer" data-testid="col-pending">
                <span>Пришла ссылка на другую коллекцию</span>
                <button className="button small-button" type="button" onClick={openPending}>Открыть её</button>
              </div>
            )}

            <div className="col-converted" data-testid="col-converted">
              <p>С Nexus: <strong>{numberRu(result.converted.nexus)}</strong></p>
              <p>Свои файлы коллекции: <strong>{numberRu(result.converted.bundled)}</strong></p>
              <p>Вручную (ссылки автора): <strong>{numberRu(result.converted.manual)}</strong></p>
              <p>Выбор FOMOD: <strong>у {numberRu(result.converted.fomodChoices)} {pluralRu(result.converted.fomodChoices, 'мода', 'модов', 'модов')}</strong></p>
              {result.converted.optionalLeftOut > 0 && (
                <p>Необязательных не взято: <strong>{numberRu(result.converted.optionalLeftOut)}</strong></p>
              )}
              <p>Плагинов в порядке автора: <strong>{numberRu(result.converted.plugins)}</strong></p>
              <p>
                Правил порядка: <strong>{numberRu(result.converted.rules)}</strong>
                {result.converted.rulesSkipped > 0 && ` · ещё ${numberRu(result.converted.rulesSkipped)} — про моды, которых нет в коллекции`}
              </p>
            </div>

            {result.converted.cycles.length > 0 && (
              <div className="col-cycles" data-testid="col-cycles">
                <strong>
                  Правила автора противоречат друг другу — DXMod разорвал{' '}
                  {numberRu(result.converted.cycles.length)}{' '}
                  {pluralRu(result.converted.cycles.length, 'круг', 'круга', 'кругов')}
                </strong>
                <ul>
                  {result.converted.cycles.map((cycle, index) => (
                    <li key={`${index}-${cycle.join('|')}`}>{formatCycle(cycle)}</li>
                  ))}
                </ul>
              </div>
            )}

            {result.converted.iniTweaks.length > 0 && (
              <div className="col-list-block">
                <strong>Правки INI коллекции:</strong>
                <ul>{result.converted.iniTweaks.map((item, index) => <li key={`${index}-${item}`}>{item}</li>)}</ul>
              </div>
            )}

            {result.converted.later.length > 0 && (
              <div className="col-later" data-testid="col-later">
                <strong>Не перенесено из коллекции:</strong>
                <ul>{result.converted.later.map((item, index) => <li key={`${index}-${item}`}>{item}</li>)}</ul>
              </div>
            )}

            {result.warnings.length > 0 && (
              <div className="col-warnings">
                {result.warnings.map((warning, index) => <p key={`${index}-${warning}`}>{warning}</p>)}
              </div>
            )}

            <div className="col-done-actions">
              <button className="button primary" type="button" data-testid="col-open-plan"
                onClick={() => onOpenRecipe(result.recipe)}>
                Открыть план установки
              </button>
              <button className="button small-button" type="button" onClick={onClose}>Закрыть</button>
            </div>
          </div>
        )}
      </div>
    </Modal>
  );
}
