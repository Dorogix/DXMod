import { useEffect, useRef, useState } from 'react';
import { Loader2, Trash2 } from 'lucide-react';
import { api } from '../api';
import type { ModRow } from '../api/contract';
import { plural } from '../format';
import { useApp } from '../state/store';
import '../RemoveMods.css';

/**
 * «Удалить мод» (the owner's request 24.11.2026): the confirm step shared by the mod inspector (inline) and the mod
 * list (in a modal). The mods are not erased: their folders move to dxmod\replaced, their plugins leave the lists, and
 * «Машина времени» can bring them back. The click on «Удалить» is the consent.
 */
export function RemoveModsPanel({ mods, onCancel, onDone, onBusyChange }: {
  mods: ModRow[];
  onCancel: () => void;
  onDone: (message: string) => void;
  /** The parent keeps its dialog open while the removal runs (review: closing it hid the result). */
  onBusyChange?: (busy: boolean) => void;
}) {
  const { setToast } = useApp();
  const [busy, setBusyState] = useState(false);
  const setBusy = (b: boolean) => { setBusyState(b); onBusyChange?.(b); };
  const [error, setError] = useState<string | null>(null);
  const alive = useRef(false);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);

  const real = mods.filter((m) => !m.isSeparator);
  // Only enabled mods have plugins in the list (an upper bound: a file another mod provides stays).
  const plugins = real.filter((m) => m.enabled).reduce((n, m) => n + (m.hasPlugins || 0), 0);
  const shown = real.slice(0, 8);
  const one = real.length === 1;

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      const result = await api.removeMods(real.map((m) => m.id));
      if (alive.current) onDone(result.message);
      else setToast(result.message);
    } catch (cause) {
      const text = cause instanceof Error ? cause.message : String(cause || 'Не удалось удалить мод.');
      if (alive.current) setError(text);
      else setToast(text);
    } finally {
      if (alive.current) setBusy(false);
      else onBusyChange?.(false);
    }
  };

  if (real.length === 0) {
    return (
      <section className="rm-panel" role="alertdialog" aria-labelledby="rm-title">
        <h3 id="rm-title">Разделители не удаляются</h3>
        <p>Выберите моды — разделители остаются в списке.</p>
        <div className="rm-actions">
          <button className="button small-button" type="button" onClick={onCancel}>Понятно</button>
        </div>
      </section>
    );
  }

  return (
    <section className="rm-panel" role="alertdialog" aria-labelledby="rm-title" aria-busy={busy}>
      <h3 id="rm-title">
        {one ? <>Удалить «{real[0].displayName}»?</> : <>Удалить {real.length.toLocaleString('ru-RU')} {plural(real.length, 'мод', 'мода', 'модов')}?</>}
      </h3>
      {!one && (
        <ul className="rm-list">
          {shown.map((m) => <li key={m.id}>{m.displayName}</li>)}
          {real.length > shown.length && <li className="rm-more">и ещё {(real.length - shown.length).toLocaleString('ru-RU')}</li>}
        </ul>
      )}
      <p>
        {one ? 'Папка мода переедет' : 'Папки модов переедут'} в <code>dxmod\replaced</code> — файлы не стираются.
        {plugins > 0 && <> Из списка плагинов уберётся до {plugins.toLocaleString('ru-RU')} {plural(plugins, 'плагина', 'плагинов', 'плагинов')} (если тот же файл не даёт другой мод).</>}
        {' '}Вернуть можно в «Машине времени».
      </p>
      {error && <p className="rm-error" role="alert">{error}</p>}
      <div className="rm-actions">
        <button className="button small-button" type="button" onClick={onCancel} disabled={busy}>Отмена</button>
        <button className="button small-button rm-danger" type="button" onClick={() => void remove()} disabled={busy || real.length === 0}>
          {busy ? <Loader2 size={14} className="rm-spin" aria-hidden="true" /> : <Trash2 size={14} aria-hidden="true" />}
          {one ? 'Удалить мод' : 'Удалить моды'}
        </button>
      </div>
    </section>
  );
}
