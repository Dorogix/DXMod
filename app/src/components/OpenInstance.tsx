import { useState, type FormEvent } from "react";
import { AlertTriangle, ArrowRight, FolderOpen, FolderPlus } from "lucide-react";
import { useApp } from "../state/store";


export function OpenInstance({ onOpened }: { onOpened?: () => void }) {
  const { openInstance } = useApp();
  const [path, setPath] = useState("");
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState("");
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!path.trim() || opening) return;
    setError("");
    setOpening(true);
    try {
      await openInstance(path.trim());
      onOpened?.();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setOpening(false);
    }
  };
  return (
    <form
      className="open-instance-form"
      onSubmit={(event) => void submit(event)}
    >
      <label htmlFor="instance-path">Папка сборки</label>
      <div className="instance-path-row">
        <div className="instance-path-field glass">
          <FolderOpen size={20} />
          <input
            id="instance-path"
            value={path}
            onChange={(event) => setPath(event.target.value)}
            placeholder="D:\Сборка\Mod Organizer 2"
            aria-describedby="instance-path-hint instance-path-error"
            aria-invalid={Boolean(error)}
            disabled={opening}
            autoFocus
            autoComplete="off"
            spellCheck={false}
          />
        </div>
        <button className="button primary" disabled={!path.trim() || opening}>
          {opening ? "Открытие…" : "Открыть"}
          <ArrowRight size={17} />
        </button>
      </div>
      <p id="instance-path-hint">
        Укажите папку сборки Mod Organizer 2 (где лежит ModOrganizer.ini)
      </p>
      <div
        id="instance-path-error"
        className="instance-path-error"
        role="alert"
      >
        {error && (
          <>
            <AlertTriangle size={16} />
            <span>{error}</span>
          </>
        )}
      </div>
    </form>
  );
}

/** MO2 parity part 3 stage 4: «Новая сборка» — the way in when there is no MO2 build yet. */
export function NewInstanceLink({ onNew }: { onNew: () => void }) {
  return (
    <div className="new-instance-link">
      <span>Нет сборки MO2?</span>
      <button type="button" className="button" data-testid="ni-open" onClick={onNew}>
        <FolderPlus size={17} />Создать новую сборку…
      </button>
    </div>
  );
}

export function FirstRun({ onNew }: { onNew?: () => void }) {
  const { instanceLoading } = useApp();
  return (
    <section className="first-run">
      <div className="first-run-card glass">
        <span className="eyebrow">MOD ORGANIZER 2</span>
        <h1>{instanceLoading ? "Подключение сборки…" : "Открыть сборку"}</h1>
        {instanceLoading ? (
          <p role="status">Проверяем подключение к ядру DXMod…</p>
        ) : (
          <>
            <OpenInstance />
            {onNew && <NewInstanceLink onNew={onNew} />}
          </>
        )}
      </div>
    </section>
  );
}
