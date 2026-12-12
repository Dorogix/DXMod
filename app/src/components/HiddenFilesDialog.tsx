import { useEffect, useState } from 'react';
import { LoaderCircle } from 'lucide-react';
import type { ModRow } from '../api/contract';
import { api } from '../api';
import { plural } from '../format';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import '../MoreDialogs2.css';

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** A mod's hidden files (MO2 `<file>.mohidden`, MO2 parity part 2): the list and «Вернуть». Files are hidden from
 *  «Данные» → «Скрыть в этом моде». Written by the lead. */
export function HiddenFilesDialog({ mod, onClose }: { mod: ModRow; onClose: () => void }) {
  const { setToast } = useApp();
  const [files, setFiles] = useState<string[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [skipped, setSkipped] = useState<string[]>([]);

  useEffect(() => {
    let active = true;
    api.listHiddenFiles(mod.id)
      .then((items) => { if (active) setFiles(items); })
      .catch((reason: unknown) => { if (active) { setError(errorText(reason)); setFiles([]); } });
    return () => { active = false; };
  }, [mod.id]);

  async function unhide(paths: string[]): Promise<void> {
    setBusy(true);
    setError('');
    try {
      const result = await api.setFilesHidden(paths.map((path) => ({ modId: mod.id, path })), false);
      setSkipped(result.skipped);
      if (result.message) setToast(result.message);
      setFiles(await api.listHiddenFiles(mod.id));
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title="Скрытые файлы" subtitle={mod.displayName} onClose={onClose}>
      <div className="hf-root" data-testid="hf-root">
        <p className="hf-intro">
          Скрытый файл остаётся в папке мода с припиской .mohidden — игра и DXMod его не видят, MO2 тоже.
          Скрыть файл можно на вкладке «Данные»: выберите файл и копию из этого мода → «Скрыть в этом моде».
        </p>
        {error && <p className="hf-error" role="alert">{error}</p>}
        {files === null ? (
          <p className="hf-wait" role="status"><LoaderCircle className="hf-spin" size={15} /> Ищу скрытые файлы…</p>
        ) : files.length === 0 ? (
          <p className="hf-muted">В этом моде нет скрытых файлов.</p>
        ) : (
          <>
            <p className="hf-muted">{files.length} {plural(files.length, 'скрытый файл', 'скрытых файла', 'скрытых файлов')}</p>
            <div className="hf-list">
              {files.map((path) => (
                <div className="hf-item" data-testid="hf-item" data-path={path} key={path}>
                  <code title={path}>{path}</code>
                  <button className="small-button" type="button" disabled={busy} onClick={() => void unhide([path])}>Вернуть</button>
                </div>
              ))}
            </div>
          </>
        )}
        {skipped.length > 0 && <p className="hf-error">Не тронуты: {skipped.join(', ')}</p>}
        <div className="hf-actions">
          {files && files.length > 1 && (
            <button className="button" type="button" disabled={busy} onClick={() => void unhide(files)}>Вернуть все ({files.length})</button>
          )}
          <button className="button" type="button" disabled={busy} onClick={onClose}>Закрыть</button>
        </div>
      </div>
    </Modal>
  );
}
