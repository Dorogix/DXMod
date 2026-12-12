import { useEffect, useRef, useState, type FormEvent } from 'react';
import { LoaderCircle } from 'lucide-react';
import type { ExecutableEdit, ProgramEntry } from '../api/contract';
import { api } from '../api';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import { ExecutableIcon } from './ExecutableIcon';
import '../MoreDialogs2.css';

const emptyForm = (): ExecutableEdit => ({
  title: '',
  binary: '',
  arguments: '',
  workingDirectory: '',
  outputMod: null,
  hide: false,
  toolbar: false,
});

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** The core keeps a title on one line with single spaces; titles are unique ignoring case. */
function sameTitle(a: string, b: string): boolean {
  const norm = (value: string) => value.trim().replace(/\s+/g, ' ').toLocaleLowerCase('ru');
  return norm(a) === norm(b);
}

/** «Свои программы» (MO2 parity part 2, MO2 [customExecutables]). Written by ChatGPT (brief 58), fixes by the lead. */
export function ProgramsDialog({ onClose }: { onClose: () => void }) {
  const { setToast, mods, refreshInstance } = useApp();
  // Every entry of MO2's list, hidden ones too: a program hidden here must stay editable (supervisor, 01.12).
  const [executables, setExecutables] = useState<ProgramEntry[]>([]);
  const [selectedTitle, setSelectedTitle] = useState<string | null>(null);
  const [form, setForm] = useState<ExecutableEdit>(emptyForm);
  const [mode, setMode] = useState<'new' | 'edit'>('new');
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [confirmRemove, setConfirmRemove] = useState(false);
  // The launch list of the app (PLAY target, quick tools) is reloaded once, when the window closes after a change.
  const changed = useRef(false);

  const selected = executables.find((item) => item.title === selectedTitle) ?? null;
  const availableMods = mods.filter((mod) => !mod.isSeparator && !mod.backupOf && !/^(DLC|Creation Club|Unmanaged): /.test(mod.name));
  const outputKnown = form.outputMod === null || availableMods.some((mod) => mod.name === form.outputMod);
  const canSave = Boolean(form.title.trim() && form.binary.trim());

  const close = () => {
    if (changed.current) void refreshInstance().catch(() => undefined);
    onClose();
  };

  useEffect(() => {
    let active = true;

    async function load(): Promise<void> {
      try {
        const items = await api.listProgramEntries();
        if (!active) return;
        setExecutables(items);

        if (items.length > 0) {
          const edit = await api.getExecutable(items[0].title);
          if (active) {
            setSelectedTitle(items[0].title);
            setForm(edit);
            setMode('edit');
          }
        }
      } catch (reason) {
        if (active) setError(errorText(reason));
      } finally {
        if (active) setLoading(false);
      }
    }

    void load();
    return () => { active = false; };
  }, []);

  async function selectExecutable(item: ProgramEntry): Promise<void> {
    setBusy(true);
    setError('');
    setConfirmRemove(false);
    try {
      const edit = await api.getExecutable(item.title);
      setSelectedTitle(item.title);
      setForm(edit);
      setMode('edit');
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  function addNew(): void {
    setSelectedTitle(null);
    setForm(emptyForm());
    setMode('new');
    setConfirmRemove(false);
    setError('');
  }

  async function pickProgram(): Promise<void> {
    setBusy(true);
    setError('');
    try {
      const path = await api.pickProgram();
      if (path) {
        setForm((current) => ({
          ...current,
          binary: path,
          // A new entry gets the file's name as its title, like MO2 does.
          title: current.title.trim() ? current.title : (path.split(/[\\/]/).pop() ?? '').replace(/\.(exe|bat|cmd|jar)$/i, ''),
        }));
      }
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  async function saveForm(event: FormEvent<HTMLFormElement>): Promise<void> {
    event.preventDefault();
    if (!canSave || busy) return;

    const payload: ExecutableEdit = {
      ...form,
      title: form.title.trim(),
      binary: form.binary.trim(),
      workingDirectory: form.workingDirectory.trim(),
    };

    setBusy(true);
    setError('');
    try {
      if (mode === 'edit' && selectedTitle) await api.updateExecutable(selectedTitle, payload);
      else await api.addExecutable(payload);

      changed.current = true;
      setConfirmRemove(false);
      setToast('Программа сохранена');
    } catch (reason) {
      setError(errorText(reason));
      setBusy(false);
      return;
    }
    // Written; a failed re-read is said apart, the program is already saved.
    try {
      // What the core wrote (a .jar runs through javaw.exe, spaces in the title are folded), not what was typed.
      const updated = await api.listProgramEntries();
      setExecutables(updated);
      const saved = updated.find((item) => sameTitle(item.title, payload.title));
      if (saved) {
        setSelectedTitle(saved.title);
        setForm(await api.getExecutable(saved.title));
        setMode('edit');
      } else {
        addNew();
      }
    } catch (reason) {
      setError(`Программа сохранена, но список не обновился: ${errorText(reason)}`);
    } finally {
      setBusy(false);
    }
  }

  async function removeProgram(): Promise<void> {
    if (!selectedTitle || selected?.isPrimary || busy) return;

    setBusy(true);
    setError('');
    try {
      const removed = selectedTitle;
      await api.removeExecutable(selectedTitle);
      changed.current = true;
      const updated = await api.listProgramEntries();
      setExecutables(updated);
      setConfirmRemove(false);

      if (updated.length > 0) {
        const next = updated[0];
        const edit = await api.getExecutable(next.title);
        setSelectedTitle(next.title);
        setForm(edit);
        setMode('edit');
      } else {
        setSelectedTitle(null);
        setForm(emptyForm());
        setMode('new');
      }

      setToast(`Программа «${removed}» убрана из списка`);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  async function cancelEdit(): Promise<void> {
    setError('');
    setConfirmRemove(false);
    if (!selectedTitle) {
      addNew();
      return;
    }

    setBusy(true);
    try {
      setForm(await api.getExecutable(selectedTitle));
      setMode('edit');
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title="Свои программы" subtitle="ЗАПУСК ЧЕРЕЗ DXMOD" onClose={close} wide>
      <div className="pg-root" data-testid="pg-root">
        <p className="pg-intro">
          Программы из списка MO2. DXMod запускает их через виртуальную папку, как MO2.
          Список хранится в ModOrganizer.ini — MO2 увидит те же программы.
        </p>

        <div className="pg-list-head">
          <strong>Программы</strong>
          <button className="small-button" type="button" disabled={busy} onClick={addNew}>
            Добавить программу
          </button>
        </div>

        {error && <p className="pg-error" role="alert">{error}</p>}
        {(loading || busy) && (
          <p className="pg-wait" role="status">
            <LoaderCircle className="pg-spin" size={15} /> {loading ? 'Загружаю программы…' : 'Выполняю…'}
          </p>
        )}

        {!loading && (
          <div className="pg-list">
            {executables.length === 0 ? (
              <p className="pg-muted">Список программ пуст. Добавьте первую программу.</p>
            ) : executables.map((item) => (
              <button
                className={`pg-item${selectedTitle === item.title ? ' pg-item-selected' : ''}`}
                data-testid="pg-item"
                data-title={item.title}
                type="button"
                key={item.title}
                disabled={busy}
                aria-pressed={selectedTitle === item.title}
                onClick={() => void selectExecutable(item)}
              >
                <span className="pg-icon pg-icon-fallback" aria-hidden="true"><ExecutableIcon exe={item} /></span>
                <span className="pg-item-content">
                  <span className="pg-item-title">{item.title}</span>
                  <span className="pg-item-path" title={item.binary}>{item.binary}</span>
                  <span className="pg-badges">
                    {item.isPrimary && <span className="pg-badge pg-primary">Главная</span>}
                    {item.hidden && <span className="pg-badge" title="Скрыта в списке программ DXMod и MO2 — снимите галочку «Скрыть в списке», чтобы вернуть">Скрыта</span>}
                    {item.missing && <span className="pg-badge pg-missing">Файл не найден</span>}
                  </span>
                </span>
              </button>
            ))}
          </div>
        )}

        <form className="pg-form" data-testid="pg-form" onSubmit={(event) => void saveForm(event)}>
          <h3>{mode === 'new' ? 'Добавить программу' : `Настройки: ${selectedTitle ?? form.title}`}</h3>

          <label className="pg-field">
            <span>Название</span>
            <input
              value={form.title}
              disabled={busy}
              maxLength={80}
              onChange={(event) => setForm((current) => ({ ...current, title: event.target.value }))}
            />
            {!form.title.trim() && <small>Укажите название программы</small>}
          </label>

          <div className="pg-field">
            <span id="pg-binary-label">Файл программы</span>
            <div className="pg-file-row">
              <input
                value={form.binary}
                disabled={busy}
                placeholder="Путь к .exe"
                aria-labelledby="pg-binary-label"
                onChange={(event) => setForm((current) => ({ ...current, binary: event.target.value }))}
              />
              <button className="button" type="button" disabled={busy} onClick={() => void pickProgram()}>
                Выбрать…
              </button>
            </div>
            {!form.binary.trim() && <small>Выберите исполняемый файл</small>}
          </div>

          <label className="pg-field">
            <span>Аргументы</span>
            <input
              value={form.arguments}
              disabled={busy}
              onChange={(event) => setForm((current) => ({ ...current, arguments: event.target.value }))}
            />
          </label>

          <label className="pg-field">
            <span>Рабочая папка</span>
            <input
              value={form.workingDirectory}
              disabled={busy}
              placeholder="Пусто — папка программы"
              onChange={(event) => setForm((current) => ({ ...current, workingDirectory: event.target.value }))}
            />
          </label>

          <label className="pg-field">
            <span>Новые файлы класть в мод <small>— для активного профиля, как в MO2</small></span>
            <select
              value={form.outputMod ?? ''}
              disabled={busy}
              onChange={(event) => setForm((current) => ({ ...current, outputMod: event.target.value || null }))}
            >
              <option value="">Overwrite (по умолчанию)</option>
              {!outputKnown && form.outputMod && <option value={form.outputMod}>{form.outputMod} (нет в списке модов)</option>}
              {availableMods.map((mod) => (
                <option key={mod.id} value={mod.name}>{mod.displayName}</option>
              ))}
            </select>
          </label>

          <div className="pg-checks">
            <label title="Программа не видна в «Инструментах» и в MO2, но остаётся здесь — галочку можно снять"><input type="checkbox" checked={form.hide} disabled={busy} onChange={(event) => setForm((current) => ({ ...current, hide: event.target.checked }))} /> Скрыть в списке</label>
            <label><input type="checkbox" checked={form.toolbar} disabled={busy} onChange={(event) => setForm((current) => ({ ...current, toolbar: event.target.checked }))} /> На панели MO2</label>
          </div>

          {confirmRemove && (
            <div className="pg-confirm">
              <p>Убрать программу «{selectedTitle}» из списка MO2? Сам файл программы останется на месте.</p>
              <div className="pg-actions">
                <button className="button pg-danger" type="button" disabled={busy} onClick={() => void removeProgram()}>Убрать</button>
                <button className="button" type="button" disabled={busy} onClick={() => setConfirmRemove(false)}>Отмена</button>
              </div>
            </div>
          )}

          <div className="pg-actions">
            <button className="button primary" type="submit" data-testid="pg-save" disabled={busy || !canSave}>
              Сохранить
            </button>
            {mode === 'edit' && (
              <button
                className="button"
                type="button"
                data-testid="pg-remove"
                disabled={busy || Boolean(selected?.isPrimary)}
                title={selected?.isPrimary ? 'Главную программу «Играть» нельзя удалить' : undefined}
                onClick={() => setConfirmRemove(true)}
              >
                Удалить…
              </button>
            )}
            <button className="button" type="button" disabled={busy} onClick={() => void cancelEdit()}>
              Отмена
            </button>
          </div>
        </form>
      </div>
    </Modal>
  );
}
