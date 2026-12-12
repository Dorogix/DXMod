import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  X,
  LockKeyhole,
  Package,
  Files,
  TriangleAlert,
  Trash2,
} from "lucide-react";
import { api } from "../api";
import type { ModRow, ModConflicts } from "../api/contract";
import { useApp } from "../state/store";
import { useNexus } from "./NexusContext";
import { PreflightContent } from "./Preflight";
import { formatBytes, plural } from "../format";
import { ModStorageDetails } from './DedupHooks';

import { TryOnModButton, TryOnModChip } from './TryOn';
import { PairPatchFinder } from './smartPatches/PairPatchFinder';
import { RemoveModsPanel } from './RemoveMods';

export function Modal({
  title,
  subtitle,
  children,
  onClose,
  wide = false,
  className = "",
}: {
  title: string;
  subtitle?: string;
  children: ReactNode;
  onClose: () => void;
  wide?: boolean;
  className?: string;
}) {
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") close.current();
      if (e.key !== "Tab") return;
      const elements = Array.from(
        document.querySelectorAll<HTMLElement>(
          '[role="dialog"] button, [role="dialog"] input, [role="dialog"] select, [role="dialog"] a, [role="dialog"] [tabindex]',
        ),
      ).filter((el) => !(el as HTMLButtonElement).disabled && el.tabIndex >= 0 && el.getClientRects().length > 0);
      const first = elements[0],
        last = elements[elements.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last?.focus();
      }
      if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first?.focus();
      }
    };
    document.addEventListener("keydown", key);
    requestAnimationFrame(() =>
      document.querySelector<HTMLElement>('[role="dialog"] button')?.focus(),
    );
    return () => {
      document.removeEventListener("keydown", key);
      previous?.focus();
    };
  }, []);
  return (
    <div
      className="modal-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <section
        className={`modal glass ${wide ? "wide" : ""} ${className}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
      >
        <header>
          <div>
            <span className="eyebrow">
              DXMOD <span>✦</span> {subtitle || "ИНСТРУМЕНТЫ СБОРКИ"}
            </span>
            <h2>{title}</h2>
          </div>
          <button
            className="icon-button"
            aria-label="Закрыть окно"
            onClick={onClose}
          >
            <X size={20} />
          </button>
        </header>
        {children}
      </section>
    </div>
  );
}
export function Preflight({ onClose, onLaunch, onDetails, launching }: {
  onClose: () => void; onLaunch: () => void; onDetails: () => void; launching: boolean;
}) {
  return <Modal title="Перед запуском" subtitle="ПРОВЕРКА СБОРКИ" onClose={onClose} className="pf-dialog">
    <PreflightContent onLaunch={onLaunch} onDetails={onDetails} launching={launching} />
  </Modal>;
}
export function Inspector({
  mod,
  onClose,
  onData,
}: {
  onData: () => void;
  mod: ModRow;
  onClose: () => void;
}) {
  const { run, setToast } = useApp();
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [fileCounts, setFileCounts] = useState<ModConflicts | null>(null);
  const [filesError, setFilesError] = useState('');
  useEffect(() => { let active = true; setFileCounts(null); setFilesError(''); void api.getModConflicts(mod.id).then(result => { if (active) setFileCounts(result); }).catch(e => { if (active) setFilesError(e instanceof Error ? e.message : String(e)); }); return () => { active = false; }; }, [mod.id]);
  const { updates } = useNexus();
  const update = updates?.find(update => update.modName === mod.name || update.modName === mod.displayName)
    ?? (mod.newestVersion ? updates?.find(update => update.modId === mod.nexusId) : undefined);
  return (
    <Modal title={mod.displayName} subtitle="ИНСПЕКТОР МОДА" onClose={() => { if (!removing) onClose(); }}>
      <div className="inspector-hero">
        <Package size={42} />
        <div>
          <span className="eyebrow">{mod.category}</span>
          {mod.version && <h3>Версия {mod.version}</h3>}
          <p>{mod.author}</p><TryOnModChip mod={mod} />
        </div>
      </div>
      <dl className="details-grid">
        <div>
          <dt>Приоритет</dt>
          <dd>{mod.priority}</dd>
        </div>
        <div>
          <dt>Размер</dt>
          <dd>{mod.sizeBytes == null ? 'Считается…' : formatBytes(mod.sizeBytes)}</dd>
        </div>
        <div>
          <dt>Перекрывает</dt>
          <dd>
            {mod.overwrites} {plural(mod.overwrites, "файл", "файла", "файлов")}
          </dd>
        </div>
        <div>
          <dt>Уступает</dt>
          <dd>
            {mod.overwritten}{" "}
            {plural(mod.overwritten, "файл", "файла", "файлов")}
          </dd>
        </div>
        <div>
          <dt>Плагины</dt>
          <dd>{mod.hasPlugins}</dd>
        </div>
        <div>
          <dt>Состояние</dt>
          <dd>{mod.enabled ? "Включён" : "Отключён"}</dd>
        </div>
      </dl>
      <section className="vd-inspector-files"><h3>Файлы</h3>{fileCounts ? <p>{(fileCounts.nonConflicting + (fileCounts.overwritesTotal ?? fileCounts.overwrites.length) + (fileCounts.overwrittenByTotal ?? fileCounts.overwrittenBy.length)).toLocaleString('ru-RU')} {plural(fileCounts.nonConflicting + (fileCounts.overwritesTotal ?? fileCounts.overwrites.length) + (fileCounts.overwrittenByTotal ?? fileCounts.overwrittenBy.length), 'файл', 'файла', 'файлов')} · побеждает в {(fileCounts.nonConflicting + (fileCounts.overwritesTotal ?? fileCounts.overwrites.length)).toLocaleString('ru-RU')} · проигрывает в {(fileCounts.overwrittenByTotal ?? fileCounts.overwrittenBy.length).toLocaleString('ru-RU')}</p> : <p>{filesError || 'Считаем файлы…'}</p>}<button className="button small-button" onClick={onData}>Открыть в «Данных»</button></section>
      {mod.nexusId ? <PairPatchFinder key={mod.nexusId} nexusModId={mod.nexusId} modName={mod.displayName} /> : null}
      <ModStorageDetails mod={mod} /><TryOnModButton mod={mod} before={onClose} />
      <div className="inspector-path">
        <Files size={16} />
        <code>mods/{mod.name}</code>
      </div>
      {update?.warning ? <p className="inspector-update-warning" role="note"><TriangleAlert size={15} /><span>{update.warning}</span></p> : mod.newestVersion && (
        <p className="update-message">Доступна версия {mod.newestVersion}</p>
      )}
      {confirmRemove && (
        <RemoveModsPanel
          mods={[mod]}
          onCancel={() => setConfirmRemove(false)}
          onDone={(message) => { setToast(message); onClose(); }}
          onBusyChange={setRemoving}
        />
      )}
      <footer>
        {!confirmRemove && (
          <button className="button inspector-remove" type="button" onClick={() => setConfirmRemove(true)}>
            <Trash2 size={15} />
            Удалить мод
          </button>
        )}
        <button
          className="button"
          disabled={removing}
          onClick={() =>
            void run(() => api.setModLocked([mod.id], !mod.locked))
          }
        >
          <LockKeyhole size={15} />
          {mod.locked ? "Открепить" : "Закрепить"}
        </button>
        <button
          className="button primary"
          disabled={removing}
          onClick={() =>
            void run(() => api.setModsEnabled([mod.id], !mod.enabled))
          }
        >
          {mod.enabled ? "Отключить мод" : "Включить мод"}
        </button>
      </footer>
    </Modal>
  );
}
