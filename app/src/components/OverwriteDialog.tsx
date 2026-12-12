import { useEffect, useState } from 'react';
import { LoaderCircle } from 'lucide-react';
import type { OverwriteEntry, OverwriteInfo, OverwriteResult } from '../api/contract';
import { api } from '../api';
import { formatBytes, plural } from '../format';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import '../MoreDialogs.css';

type ConfirmAction = 'sync' | 'clear' | null;

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function kindLabel(kind: OverwriteEntry['kind']): string {
  const labels: Record<OverwriteEntry['kind'], string> = {
    settings: 'настройки',
    cache: 'кэш',
    log: 'журнал',
    generated: 'сгенерировано',
    'save-data': 'данные сейвов',
    other: 'другое',
  };
  return labels[kind];
}

function defaultModName(): string {
  const now = new Date();
  return `Overwrite — ${String(now.getDate()).padStart(2, '0')}.${String(now.getMonth() + 1).padStart(2, '0')}`;
}

export function OverwriteDialog({
  onClose,
  onFocus,
}: {
  onClose: () => void;
  onFocus?: (modId: number) => void;
}) {
  const { setToast, refreshMods } = useApp();
  const [info, setInfo] = useState<OverwriteInfo | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [search, setSearch] = useState('');
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [modName, setModName] = useState(defaultModName);
  const [confirm, setConfirm] = useState<ConfirmAction>(null);
  const [skipped, setSkipped] = useState<string[]>([]);

  useEffect(() => {
    let active = true;
    api.getOverwrite()
      .then((result) => {
        if (active) setInfo(result);
      })
      .catch((reason: unknown) => {
        if (active) setError(errorText(reason));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => { active = false; };
  }, []);

  const query = search.trim().toLowerCase();
  const entries = info
    ? [...info.entries]
        .sort((a, b) => new Date(b.modified).getTime() - new Date(a.modified).getTime())
        .filter((entry) => entry.path.toLowerCase().includes(query))
    : [];

  const picked = selected.size > 0;
  const targets = info
    ? picked
      ? info.entries.filter((entry) => selected.has(entry.path))
      : info.entries
    : [];
  const ownedTargets = targets.filter((entry) => entry.owner !== null);
  const targetCount = picked ? targets.length : info?.files ?? 0;
  const syncCount = ownedTargets.length;
  const paths = picked ? targets.map((entry) => entry.path) : null;
  const syncPaths = picked ? ownedTargets.map((entry) => entry.path) : null;
  const countLabel = (count: number) => (picked ? `${count}` : `все ${count}`);
  // More than 2000 files and nothing picked: owners past the shown list are unknown here, the core takes every owned file.
  const syncUnknown = !picked && Boolean(info?.truncated);
  const syncLabel = syncUnknown ? 'все с модом-хозяином' : `${syncCount}`;
  const allVisibleSelected = entries.length > 0 && entries.every((entry) => selected.has(entry.path));

  function toggleAll(): void {
    setSelected((current) => {
      const next = new Set(current);
      if (allVisibleSelected) entries.forEach((entry) => next.delete(entry.path));
      else entries.forEach((entry) => next.add(entry.path));
      return next;
    });
  }

  async function runResult(
    operation: () => Promise<OverwriteResult>,
    focusMod = false,
  ): Promise<void> {
    setBusy(true);
    setError('');
    try {
      const result = await operation();
      setSkipped(result.skipped);
      if (result.message) setToast(result.message);
      setSelected(new Set());
      setConfirm(null);
      setInfo(await api.getOverwrite());
      await refreshMods();
      if (focusMod && result.modId !== null) onFocus?.(result.modId);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  async function openFolder(): Promise<void> {
    setBusy(true);
    setError('');
    try {
      await api.openOverwriteFolder();
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title="Overwrite" subtitle="ФАЙЛЫ ПРОГРАММ И ИГРЫ" onClose={onClose} wide>
      <div className="ow-root" data-testid="ow-root">
        <p className="ow-intro">
          Сюда программы и игра пишут файлы, которые не принадлежат ни одному моду.
          DXMod может собрать их в отдельный мод, вернуть в свои моды или убрать.
        </p>

        {error && <p className="ow-error" role="alert">{error}</p>}
        {busy && <p className="ow-wait" role="status"><LoaderCircle className="ow-spin" size={15} /> Выполняю…</p>}
        {loading ? (
          <p className="ow-wait" role="status"><LoaderCircle className="ow-spin" size={15} /> Загружаю Overwrite…</p>
        ) : info && info.files === 0 ? (
          <>
            {skipped.length === 0 && <p className="ow-empty">Overwrite пуст — здесь нечего делать</p>}
            {skipped.length > 0 && (
              <div className="ow-skipped">
                <strong>Не тронуты:</strong>
                <ul>{skipped.map((path) => <li key={path}>{path}</li>)}</ul>
              </div>
            )}
            <div className="ow-actions">
              <button className="button" type="button" onClick={onClose}>Закрыть</button>
            </div>
          </>
        ) : info ? (
          <>
            <div className="ow-summary">
              <strong>{info.files} {plural(info.files, 'файл', 'файла', 'файлов')} · {formatBytes(info.bytes)}</strong>
              <button className="small-button" type="button" disabled={busy} onClick={() => void openFolder()}>
                Открыть папку
              </button>
            </div>

            {info.folders.length > 0 && (
              <div className="ow-folders">
                {info.folders.map((folder) => (
                  <article className="ow-folder" key={folder.folder}>
                    <strong title={folder.folder}>{folder.folder}</strong>
                    <span>{folder.files} {plural(folder.files, 'файл', 'файла', 'файлов')} · {formatBytes(folder.bytes)}</span>
                    {folder.tool && <small>Похоже, от «{folder.tool}»</small>}
                  </article>
                ))}
              </div>
            )}

            <div className="ow-list-head">
              <label className="ow-search">
                <span className="ow-visually-hidden">Поиск по пути</span>
                <input
                  type="search"
                  placeholder="Поиск по пути…"
                  value={search}
                  onChange={(event) => setSearch(event.target.value)}
                  disabled={busy}
                />
              </label>
              <button className="small-button" type="button" disabled={busy || entries.length === 0} onClick={toggleAll}>
                {allVisibleSelected ? 'Снять' : 'Выбрать всё'}
              </button>
            </div>

            {info.truncated && <p className="ow-muted">Показаны первые 2000 файлов</p>}

            <div className="ow-entries">
              {entries.map((entry) => (
                <label className="ow-entry" data-testid="ow-entry" data-path={entry.path} key={entry.path}>
                  <input
                    type="checkbox"
                    checked={selected.has(entry.path)}
                    disabled={busy}
                    aria-label={`Выбрать ${entry.path}`}
                    onChange={(event) => setSelected((current) => {
                      const next = new Set(current);
                      if (event.target.checked) next.add(entry.path);
                      else next.delete(entry.path);
                      return next;
                    })}
                  />
                  <span className="ow-entry-main">
                    <strong className="ow-path" title={entry.path}>{entry.path}</strong>
                    <span className="ow-entry-meta">
                      {kindLabel(entry.kind)} · {formatBytes(entry.bytes)}
                      {entry.owner && <> · из мода «{entry.owner}»</>}
                    </span>
                  </span>
                </label>
              ))}
              {entries.length === 0 && <p className="ow-muted">По этому запросу ничего не найдено</p>}
            </div>

            <p className="ow-muted">
              {picked
                ? `Выбрано: ${selected.size}. Действия ниже — только для них.`
                : 'Ничего не выбрано — действия ниже относятся ко всем файлам Overwrite.'}
            </p>

            <div className="ow-create">
              <label className="ow-field">
                <span>Имя нового мода</span>
                <input value={modName} onChange={(event) => setModName(event.target.value)} disabled={busy} aria-label="Имя нового мода" />
              </label>
              <button
                className="button primary"
                type="button"
                data-testid="ow-create"
                disabled={busy || !modName.trim() || targetCount === 0}
                onClick={() => void runResult(() => api.createModFromOverwrite(modName.trim(), paths, null), true)}
              >
                Создать мод из них ({countLabel(targetCount)})
              </button>
            </div>

            <div className="ow-actions">
              <button
                className="button"
                type="button"
                data-testid="ow-sync"
                disabled={busy || (!syncUnknown && syncCount === 0)}
                title={!syncUnknown && syncCount === 0 ? 'Ни у одного из этих файлов нет мода-хозяина' : undefined}
                onClick={() => setConfirm('sync')}
              >
                Вернуть в свои моды ({syncLabel})
              </button>
              <button
                className="button"
                type="button"
                data-testid="ow-clear"
                disabled={busy || targetCount === 0}
                onClick={() => setConfirm('clear')}
              >
                Убрать… ({countLabel(targetCount)})
              </button>
            </div>

            {confirm && (
              <div className="ow-confirm" role="group" aria-label="Подтверждение">
                <p>
                  {confirm === 'sync'
                    ? `${syncUnknown ? 'Вернуть все файлы, у которых есть мод-хозяин,' : `Вернуть ${syncCount} ${plural(syncCount, 'файл', 'файла', 'файлов')}`} в их моды? Копии этих файлов в модах уйдут в dxmod\\replaced.`
                    : `Убрать ${targetCount} ${plural(targetCount, 'файл', 'файла', 'файлов')}? Файлы уедут в dxmod\\replaced — вернуть можно вручную.`}
                </p>
                <div className="ow-actions">
                  <button
                    className={confirm === 'clear' ? 'button ow-danger' : 'button primary'}
                    type="button"
                    disabled={busy}
                    onClick={() => void runResult(
                      () => confirm === 'sync'
                        ? api.moveOverwriteToMods(syncPaths)
                        : api.clearOverwrite(paths),
                    )}
                  >
                    {confirm === 'sync' ? 'Вернуть' : 'Убрать'}
                  </button>
                  <button className="button" type="button" disabled={busy} onClick={() => setConfirm(null)}>Отмена</button>
                </div>
              </div>
            )}

            {skipped.length > 0 && (
              <div className="ow-skipped">
                <strong>Не тронуты:</strong>
                <ul>{skipped.map((path) => <li key={path}>{path}</li>)}</ul>
              </div>
            )}

            <div className="ow-actions">
              <button className="button" type="button" disabled={busy} onClick={onClose}>Закрыть</button>
            </div>
          </>
        ) : (
          <div className="ow-actions">
            <button className="button" type="button" onClick={onClose}>Закрыть</button>
          </div>
        )}
      </div>
    </Modal>
  );
}
