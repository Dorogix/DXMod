import { useEffect, useState } from 'react';
import { Link2 } from 'lucide-react';
import { api } from '../api';
import type { ModRow } from '../api/contract';
import { dedupGB as gb, oldDedupCore } from '../api/dedupCompat';
import { useApp } from '../state/store';

export function ModStorageDetails({ mod }: { mod: ModRow }) {
  return <section className="ds-inspector" data-testid="dedup-inspector">
    <p><Link2 size={14} /> Общих файлов: {mod.sharedBytes == null ? 'ещё не подсчитано' : gb(mod.sharedBytes)}</p>
    {(mod.sharedBytes ?? 0) > 0 && <p className="ds-muted">Лежат на диске один раз вместе с другими модами.</p>}
    <details><summary>При удалении мода</summary><p>{mod.sizeBytes != null && mod.sharedBytes != null ? <>После очистки <code>dxmod\replaced</code> освободится {gb(Math.max(0, mod.sizeBytes - mod.sharedBytes))}: общие файлы останутся у других модов.</> : 'Точный объём освобождаемого места ещё считается. Общие файлы останутся у других модов.'}</p><p className="ds-muted">«Удалить мод» переносит папку в <code>dxmod\replaced</code> — место освободится, когда вы очистите эту папку.</p></details>
  </section>;
}

const norm = (p: string) => p.replace(/\//g, '\\').toLowerCase();
/** Equality of content alone never proves a hard link. Show this only for members
 * explicitly recorded as linked by the dedup core, matching this source and path. */
export function DedupFileHint({ path, modId }: { path: string; modId: number | null }) {
  const { dedup: s, instance } = useApp();
  const [peers, setPeers] = useState<string[]>([]);
  useEffect(() => {
    let active = true; setPeers([]);
    if (!s?.linkedFiles || oldDedupCore(s) || modId === null) return;
    void api.getDedupPlan({ mods: [modId] }).then(async plan => {
      const listed = plan.top.find(g => g.members.some(m => m.linked && m.modId === modId && norm(m.path) === norm(path)));
      if (!listed) return;
      const g = await api.getDedupGroup(listed.id);
      const own = g.members.find(m => m.linked && m.modId === modId && norm(m.path) === norm(path));
      if (active && own) setPeers(Array.from(new Set(g.members.filter(m => m.linked && m !== own).map(m => `«${m.mod}» (${m.path})`))));
    }).catch(() => { /* Optional annotation: a missing/failed plan proves nothing. */ });
    return () => { active = false; };
  }, [path, modId, instance?.path, instance?.activeProfile, s?.savedBytes, s?.lastCheckAt]);
  return peers.length ? <p className="vd-note" data-testid="dedup-file-hint"><Link2 size={14} /> Один и тот же файл на диске, что и в {peers.join(', ')}.</p> : null;
}
