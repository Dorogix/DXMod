import { useRef, useState } from 'react';
import { api } from '../api';
import type { IniDocument, TimelineEvent } from '../api/contract';
import { Modal } from './Dialogs';
import { openIniKey } from '../state/iniNavigation';
import '../Ini.css';

/** The contract has no force-undo command: later writes are always preserved. */
export function IniUndoButton({ eventId, file, event, before, onRestored, onError, label = 'Вернуть', disabled = false }: {
  eventId: string; file?: string; event?: TimelineEvent; before?: IniDocument; onRestored: (doc: IniDocument) => void; onError: (text: string) => void; label?: string; disabled?: boolean;
}) {
  const [busy, setBusy] = useState(false), [conflict, setConflict] = useState<IniDocument | null>(null);
  const lock = useRef(false);
  const undo = async () => {
    if (lock.current) return; lock.current = true; setBusy(true);
    try { onRestored(await api.undoIniEdit(eventId, file)); }
    catch (error) {
      const text = error instanceof Error ? error.message : String(error);
      if (/менялся после|измен[иё]лся после/i.test(text)) {
        try { const groups = await api.listIniFiles(); const row = groups.groups.flatMap(g => g.files).find(f => f.path === file || f.name === file || f.id === before?.file.id || event?.title.includes(f.name)); if (row) setConflict(await api.getIniFile(row.id)); else onError(text); }
        catch { onError(text); }
      } else onError(text);
    } finally { lock.current = false; setBusy(false); }
  };
  const original = (section: string, key: string) => before?.entries.find(e => e.section === section && e.key === key)?.value;
  const recorded = event?.detail?.split('; ').map(part => { const match = part.match(/^([^:]+): (.*?) → (.*)$/); return match ? { key: match[1], from: match[2], to: match[3] } : null; }).filter(row => row !== null) ?? [];
  return <><button className="button small-button" disabled={disabled || busy} onClick={() => void undo()}>{busy ? 'Возвращаем…' : label}</button>
    {conflict && <Modal title="Файл менялся после этой правки" onClose={() => setConflict(null)} className="ini-dialog" wide><p>Файл менялся после этой правки — показываю разницу, решите сами. Автоматический возврат остановлен.</p><p>{conflict.file.path}</p>{event?.detail && <p>Записано в событии: {event.detail}</p>}<table><thead><tr><th>Ключ</th><th>До правки</th><th>Сейчас на диске</th></tr></thead><tbody>{conflict.entries.filter(e => before ? original(e.section, e.key) !== e.value : recorded.some(r => r.key === e.key)).map(e => <tr key={`${e.section}:${e.key}`}><td>[{e.section}] {e.key}</td><td>{original(e.section, e.key) ?? recorded.find(r => r.key === e.key)?.from ?? '—'}</td><td>{e.value}</td></tr>)}</tbody></table><p>Сравните значения в редакторе INI и сохраните нужные через новый план.</p><footer><button className="button" onClick={() => setConflict(null)}>Закрыть</button><button className="button primary" onClick={() => { setConflict(null); openIniKey({ file: conflict.file.id }); }}>Открыть в INI</button></footer></Modal>}
  </>;
}
