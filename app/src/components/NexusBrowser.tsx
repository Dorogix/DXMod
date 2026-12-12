import { useEffect, useRef, useState } from 'react';
import { ArrowRight, ArrowUpRight, Check, ChevronRight, Download, Heart, LoaderCircle, RefreshCw, Search, Sparkles, TriangleAlert } from 'lucide-react';
import { api } from '../api';
import type { NexusFile, UpdateBatch } from '../api/contract';
import { formatBytes } from '../format';
import { useApp } from '../state/store';
import { nexusError, useNexus } from './NexusContext';
import { UpdateBatchCard } from './AfterUpdate';

const groups: { name: string; categories: NexusFile['category'][] }[] = [
  { name: 'Основные', categories: ['main'] }, { name: 'Обновления', categories: ['update'] }, { name: 'Дополнительные', categories: ['optional'] }, { name: 'Прочие', categories: ['misc', 'other'] }, { name: 'Старые', categories: ['old', 'archived'] },
];
const date = (value: string | null) => value && !Number.isNaN(Date.parse(value)) ? new Date(value).toLocaleDateString('ru-RU') : 'Дата не указана';
export function NexusBrowser() {
  const { account, modInfo, setModInfo, refreshAccount, refreshJobs, setHighlightedId } = useNexus();
  const { setToast } = useApp();
  const [query, setQuery] = useState(() => modInfo ? String(modInfo.modId) : '');
  const [busy, setBusy] = useState(false);
  const [fileBusy, setFileBusy] = useState<number | null>(null);
  const [error, setError] = useState('');
  const [fileError, setFileError] = useState<{ id: number; text: string } | null>(null);
  const request = useRef(0);
  const lookup = async () => {
    if (!query.trim() || busy) return;
    const token = ++request.current;
    setBusy(true); setError(''); setFileError(null);
    try { const result = await api.getNexusMod(query.trim()); if (request.current === token) setModInfo(result); }
    catch (error) { if (request.current === token) setError(nexusError(error)); }
    finally { if (request.current === token) setBusy(false); void refreshAccount(); }
  };
  const download = async (fileId: number) => {
    if (!modInfo || fileBusy !== null) return;
    setFileBusy(fileId); setFileError(null);
    try {
      if (account?.connected && account.isPremium) {
        const job = await api.downloadNexusFile(modInfo.modId, fileId);
        await refreshJobs(); setHighlightedId(job.id); setToast('Файл добавлен в очередь загрузок');
      } else {
        await api.openNexusPage(modInfo.modId, true);
        setToast('На странице файла нажмите «Mod Manager Download»');
      }
    } catch (error) { setFileError({ id: fileId, text: nexusError(error) }); }
    finally { setFileBusy(null); void refreshAccount(); }
  };
  const premium = Boolean(account?.connected && account.isPremium);
  return <section className="nexus-panel nexus-browser" aria-label="Найти на Nexus">
    <header className="nexus-panel-header"><Search size={18} /><h3>Найти на Nexus</h3><span className="nexus-badge">Skyrim SE / AE</span></header>
    <form className="nexus-browser-search" onSubmit={event => { event.preventDefault(); void lookup(); }}><label className="search-box"><Search size={17} /><input aria-label="ID мода или ссылка на nexusmods.com" placeholder="ID мода или ссылка на nexusmods.com" value={query} onChange={event => setQuery(event.target.value)} disabled={busy} /></label><button className="button primary" disabled={!query.trim() || busy}>{busy ? <LoaderCircle size={16} className="soft-spinner" /> : <ArrowRight size={16} />}{busy ? 'Ищем…' : 'Найти'}</button></form>
    {!modInfo && !busy && <p className="nexus-browser-intro">{account?.connected ? 'Вставьте ссылку на мод или его номер. Файлы и версии появятся здесь.' : 'Подключите Nexus Mods в настройках, чтобы искать моды и проверять версии.'}</p>}
    {error && <p className="nexus-error" role="alert">{error}</p>}
    {busy ? <div className="nexus-browser-skeleton" role="status" aria-label="Загружаем информацию о моде"><div className="skeleton" /><div className="skeleton" /><div className="skeleton" /><div className="skeleton" /><span className="nexus-muted">Получаем описание и список файлов…</span></div> : modInfo && <article className="nexus-mod-card">
      <div className="nexus-mod-hero">{modInfo.pictureUrl && <img className="nexus-mod-image" src={modInfo.pictureUrl} alt={`Обложка ${modInfo.name}`} onError={event => { event.currentTarget.style.display = 'none'; }} />}<div><div className="nexus-mod-title"><h3>{modInfo.name}</h3>{modInfo.adult && <span className="nexus-badge failed">18+</span>}</div><div className="nexus-mod-meta"><span>{modInfo.author || 'Автор не указан'}</span><span>v{modInfo.version || '—'}</span>{modInfo.endorsements !== null && <span><Heart size={12} />{modInfo.endorsements.toLocaleString('ru-RU')}</span>}<span>Обновлён {date(modInfo.updatedAt)}</span></div><p className="nexus-mod-summary">{modInfo.summary}</p>{modInfo.installedAs.length > 0 && <p className="nexus-installed"><Check size={13} />Уже установлен как {modInfo.installedAs.map(name => `«${name}»`).join(', ')}</p>}<button className="nexus-mod-page" onClick={() => { void api.openNexusPage(modInfo.modId, false).catch(error => setError(nexusError(error))); }}>Открыть страницу на Nexus<ArrowUpRight size={14} /></button></div></div>
      <p className="nexus-files-hint">{premium ? 'Premium · нажмите «Скачать», и файл появится в очереди DXMod.' : 'Бесплатный аккаунт · нажмите «Скачать через сайт», затем «Mod Manager Download» на странице нужного файла.'}</p>
      {groups.map(group => {
        const files = modInfo.files.filter(file => group.categories.includes(file.category));
        return files.length > 0 && <details className="nexus-file-group" key={`${modInfo.modId}-${group.name}`} open><summary><ChevronRight size={14} />{group.name}<span className="nexus-muted">{files.length}</span></summary>{files.map(file => <article className="nexus-file" key={file.fileId}><div className="nexus-file-heading"><h4>{file.name}{file.isPrimary && <span className="nexus-badge">Рекомендуемый</span>}</h4><button className={`button small-button ${premium ? 'primary' : ''}`} disabled={fileBusy !== null} onClick={() => void download(file.fileId)} aria-label={`${premium ? 'Скачать' : 'Скачать через сайт'} ${file.name}`}>{fileBusy === file.fileId ? <LoaderCircle size={14} className="soft-spinner" /> : premium ? <Download size={14} /> : <ArrowUpRight size={14} />}{premium ? 'Скачать' : 'Скачать через сайт'}</button></div><div className="nexus-file-meta"><span>v{file.version || '—'}</span><span>{file.sizeBytes === null ? 'Размер не указан' : formatBytes(file.sizeBytes)}</span><time dateTime={file.uploadedAt || undefined}>{date(file.uploadedAt)}</time></div><p>{file.description}</p>{fileError?.id === file.fileId && <p className="nexus-error" role="alert">{fileError.text}</p>}</article>)}</details>;
      })}
      {!modInfo.files.length && <p className="nexus-empty">У этого мода нет доступных файлов.</p>}
    </article>}
  </section>;
}

export function NexusUpdates() {
  const { updates, setUpdates, refreshAccount } = useNexus();
  const { refreshMods, mods } = useApp();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  // «Безопасное обновление» part 3: the open batch of updates stays one click away here, not only on the installer's success screen.
  const [batch, setBatch] = useState<UpdateBatch | null>(null);
  useEffect(() => {
    let active = true;
    api.getUpdateBatch().then((value) => { if (active) setBatch(value); }).catch(() => { if (active) setBatch(null); });
    return () => { active = false; };
  }, [mods]);
  const check = async () => {
    if (busy) return;
    setBusy(true); setError('');
    try { setUpdates(await api.checkModUpdates()); await refreshMods(); }
    catch (error) { setError(nexusError(error)); }
    finally { setBusy(false); void refreshAccount(); }
  };
  return <section className="nexus-panel nexus-updates" aria-label="Обновления модов"><header className="nexus-panel-header"><Sparkles size={18} /><h3>Обновления модов</h3><button className="button small-button nexus-update-check" disabled={busy} onClick={() => void check()}>{busy ? <LoaderCircle size={14} className="soft-spinner" /> : <RefreshCw size={14} />}{busy ? 'Проверяем…' : 'Проверить обновления'}</button></header>{batch && batch.mods.length > 0 && <UpdateBatchCard key={batch.snapshotId} batch={batch} onDone={() => setBatch(null)} />}{error && <p className="nexus-error" role="alert">{error}</p>}{busy && <p className="nexus-browser-intro" role="status">Сравниваем версии установленных модов с Nexus…</p>}{updates !== null && !busy && <div className="nexus-updates-list">{updates.length ? updates.map(update => <article key={`${update.modId}-${update.modName}`} className="nexus-update-row"><div><h4>{update.modName}</h4><p>{update.installed || 'Не указана'}<ArrowRight size={13} /><b className={update.warning ? 'version-warning' : ''}>{update.latest || 'Новая версия'}</b></p>{update.warning && <p className="nexus-update-warning" role="note"><TriangleAlert size={14} /><span>{update.warning}</span></p>}</div><button className="button small-button" onClick={() => { void api.openNexusPage(update.modId, false).catch(error => setError(nexusError(error))); }}>{update.warning ? 'Проверить совместимость' : 'Открыть на Nexus'}<ArrowUpRight size={14} /></button></article>) : <p className="nexus-empty"><Check size={18} /> Установлены актуальные версии модов.</p>}</div>}</section>;
}
