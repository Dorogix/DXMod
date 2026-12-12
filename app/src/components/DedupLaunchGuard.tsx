import { useEffect, useState } from 'react';
import { api } from '../api';
import { dedupGB as gb } from '../api/dedupCompat';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';

/** Registry executables can also be launched from quick tools / PLAY. Generator
 * outputs are excluded; this guard concerns editors that rewrite installed assets. */
export const isInPlaceWriter = (title: string, binary = '') => /outfit\s*studio|outfitstudio|cathedral.*(?:assets|optimizer)|(?:^|[\\/\s])cao(?:\.exe|$)|texconv|creation\s*kit|creationkit|nif\s*(?:optimizer|optimiser)|sse\s*nif/i.test(`${title} ${binary}`);

export function DedupLaunchGuard({ title, onClose, onRun }: { title: string; onClose: () => void; onRun: () => void }) {
  const { dedup: s, refreshDedup, refreshMods, game, toolRunning } = useApp();
  const [free, setFree] = useState<number | null>(null), [error, setError] = useState(''), [busy, setBusy] = useState(false);
  const blocked = busy || !s || s.state !== 'idle' || s.journalPending || game.state === 'running' || game.state === 'preparing' || toolRunning;
  useEffect(() => { let active = true; void api.getDedupPlan().then(p => { if (active) setFree(p.freeSpaceBytes); }).catch(e => { if (active) setError(e instanceof Error ? e.message : String(e)); }); return () => { active = false; }; }, []);
  const splitAndRun = async () => {
    if (blocked) return;
    setBusy(true); setError('');
    try {
      const result = await api.splitLinks('all');
      await refreshDedup(); await refreshMods();
      const status = await api.getDedupStatus();
      if (result.interrupted || result.skipped.length || status.linkedFiles > 0) { setError('Часть связей осталась. Инструмент не запущен. Проверьте склад и повторите разделение.'); return; }
      onRun();
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  };
  return <Modal title="Перед запуском инструмента" subtitle="ОБЩИЕ ФАЙЛЫ СКЛАДА" className="ds-dialog" onClose={() => { if (!busy) onClose(); }}>
    <p><strong>{title}</strong> может менять файлы прямо в модах. В складе есть {s?.linkedFiles.toLocaleString('ru-RU')} связанных файлов: запись «на месте» изменит содержимое у всех участников группы.</p>
    <p>Рабочая папка инструмента неизвестна, поэтому DXMod предлагает разделить <strong>все связи</strong> перед запуском. Понадобится {gb(s?.savedBytes ?? 0)} свободного места{free !== null ? `; доступно ${gb(free)}` : ''}.</p>
    <p>«Запустить как есть» сохраняет связи. При включённой защите «только чтение» программа может получить отказ в записи; при снятой защите прежнее содержимое останется только в архиве загрузки.</p>
    <p>Разделение откажет, если открыты игра, MO2 или другой инструмент. Пока оно идёт, не запускайте их отдельно.</p>
    {error && <p className="ds-error" role="alert">{error}</p>}{busy && <div className="ds-progress" role="status">Разделяем связи перед запуском…<progress /></div>}
    <footer><button className="button" disabled={busy} onClick={onClose}>Отмена</button><button className="button" disabled={blocked} onClick={onRun}>Запустить как есть</button><button className="button primary" disabled={blocked || free === null || (s?.savedBytes ?? 0) > free} onClick={() => void splitAndRun()}>Разделить и запустить</button></footer>
  </Modal>;
}
