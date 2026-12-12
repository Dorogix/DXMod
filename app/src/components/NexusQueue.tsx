import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Check, ChevronDown, Download, LoaderCircle, Pause, Play, RotateCcw, Trash2, TriangleAlert, X } from 'lucide-react';
import { api } from '../api';
import type { DownloadJob, DownloadJobState } from '../api/contract';
import { formatBytes } from '../format';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import { nexusError, useNexus } from './NexusContext';

const labels: Record<DownloadJobState, string> = { queued: 'В очереди', downloading: 'Скачивается', paused: 'На паузе', done: 'Готово', failed: 'Ошибка', canceled: 'Отменено' };
const order: Record<DownloadJobState, number> = { downloading: 0, queued: 1, paused: 2, failed: 3, done: 4, canceled: 5 };
const percent = (job: DownloadJob) => job.state === 'done' ? 100 : job.sizeBytes ? Math.min(100, Math.max(0, job.doneBytes / job.sizeBytes * 100)) : 0;
function eta(job: DownloadJob) {
  if (job.state !== 'downloading' || !job.sizeBytes || !job.speedBps) return null;
  const seconds = Math.max(1, Math.ceil((job.sizeBytes - job.doneBytes) / job.speedBps));
  return seconds < 60 ? `${seconds} сек` : seconds < 3600 ? `${Math.ceil(seconds / 60)} мин` : `${Math.floor(seconds / 3600)} ч ${Math.ceil(seconds % 3600 / 60)} мин`;
}

export function NexusQueue({ onInstall }: { onInstall: (path: string) => void }) {
  const { jobs, jobsError, jobsLoading, refreshJobs, highlightedId } = useNexus();
  const { effects, reduced } = useApp();
  const [expanded, setExpanded] = useState(true);
  const [removing, setRemoving] = useState<DownloadJob | null>(null);
  const [deleteFile, setDeleteFile] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const list = useRef<HTMLDivElement>(null);
  const positions = useRef(new Map<string, number>());
  const sorted = useMemo(() => [...jobs].sort((a, b) => order[a.state] - order[b.state] || Date.parse(b.startedAt) - Date.parse(a.startedAt) || a.id.localeCompare(b.id)), [jobs]);
  const ids = sorted.map(job => job.id).join(',');
  useLayoutEffect(() => {
    const next = new Map<string, number>();
    const animations: Animation[] = [];
    list.current?.querySelectorAll<HTMLElement>('[data-job-id]').forEach(row => {
      const id = row.dataset.jobId!, top = row.offsetTop;
      next.set(id, top);
      const previous = positions.current.get(id);
      if (previous !== undefined && previous !== top && effects !== 'off' && !reduced && !document.hidden) animations.push(row.animate([{ transform: `translateY(${previous - top}px)` }, { transform: 'translateY(0)' }], { duration: 320, easing: 'cubic-bezier(.2,.7,.2,1)' }));
    });
    positions.current = next;
    return () => animations.forEach(animation => animation.cancel());
  }, [ids, expanded, effects, reduced]);
  useEffect(() => { if (highlightedId) setExpanded(true); }, [highlightedId]);
  const remove = async () => {
    if (!removing) return;
    setBusy(true); setError('');
    try { await api.removeDownloadJob(removing.id, deleteFile); await refreshJobs(); setRemoving(null); }
    catch (error) { setError(nexusError(error)); }
    finally { setBusy(false); }
  };
  const active = jobs.filter(job => ['queued', 'downloading', 'paused'].includes(job.state)).length;
  return <section className="nexus-panel" aria-label="Активные загрузки">
    <header className="nexus-panel-header"><Download size={18} /><h3>Активные загрузки</h3><span className="nexus-muted">{active} активных · {jobs.length} всего</span><button className="icon-button" aria-label={expanded ? 'Свернуть очередь загрузок' : 'Развернуть очередь загрузок'} aria-expanded={expanded} aria-controls="nexus-queue" onClick={() => setExpanded(value => !value)}><ChevronDown size={17} style={{ rotate: expanded ? '0deg' : '-90deg', transition: 'rotate .2s' }} /></button></header>
    {expanded && <div className="nexus-queue" id="nexus-queue" ref={list}>
      {jobsError && <div className="nexus-empty"><p className="nexus-error" role="alert">{jobsError}</p><button className="button small-button" onClick={() => void refreshJobs()}>Повторить</button></div>}
      {jobsLoading ? <p className="nexus-empty" role="status">Загружаем очередь…</p> : !jobs.length && !jobsError ? <div className="nexus-empty"><Download size={26} /><h4>Очередь пока пуста</h4><p>Найдите мод ниже или нажмите «Mod Manager Download» на Nexus.<br />Включите nxm-ссылки в настройках, чтобы DXMod подхватил загрузку.</p></div> : sorted.map(job => <JobRow key={job.id} job={job} highlighted={highlightedId === job.id} onInstall={onInstall} onRemove={() => { setRemoving(job); setDeleteFile(false); setError(''); }} />)}
    </div>}
    {removing && <Modal title="Убрать загрузку из списка?" subtitle="ОЧЕРЕДЬ ЗАГРУЗОК" onClose={() => { if (!busy) setRemoving(null); }} className="nexus-confirm"><p>{removing.fileName || removing.modName || 'Файл Nexus'}</p>{removing.state === 'done' && removing.path ? <label className="nexus-remove-option"><input type="checkbox" checked={deleteFile} onChange={event => setDeleteFile(event.target.checked)} disabled={busy} />Также удалить скачанный файл</label> : <p className="nexus-muted">Запись будет убрана из очереди. Незавершённая загрузка остановится.</p>}{error && <p role="alert" className="nexus-error">{error}</p>}<footer><button className="button" disabled={busy} onClick={() => setRemoving(null)}>Оставить</button><button className="button primary" disabled={busy} onClick={() => void remove()}>{busy && <LoaderCircle size={14} className="soft-spinner" />}{deleteFile ? 'Убрать и удалить файл' : 'Убрать из списка'}</button></footer></Modal>}
  </section>;
}

function JobRow({ job, highlighted, onInstall, onRemove }: { job: DownloadJob; highlighted: boolean; onInstall: (path: string) => void; onRemove: () => void }) {
  const { refreshJobs } = useNexus();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [completed, setCompleted] = useState(false);
  const previous = useRef(job.state);
  useEffect(() => {
    const justDone = job.state === 'done' && previous.current !== 'done';
    previous.current = job.state;
    if (!justDone) return;
    setCompleted(true);
    const timer = setTimeout(() => setCompleted(false), 1000);
    return () => clearTimeout(timer);
  }, [job.state]);
  const action = async (fn: (id: string) => Promise<void>) => {
    setBusy(true); setError('');
    try { await fn(job.id); await refreshJobs(); }
    catch (error) { setError(nexusError(error)); }
    finally { setBusy(false); }
  };
  const remaining = eta(job);
  const installed = job.state === 'done' && job.installed;
  const label = installed ? 'Установлено ✓' : labels[job.state];
  return <article className={`nexus-job ${highlighted ? 'new-job' : ''} ${completed ? 'just-completed' : ''}`} data-job-id={job.id} data-state={job.state} aria-label={`${job.modName || job.fileName}: ${label}`}>
    <div className="nexus-job-top"><div className={`nexus-job-icon ${job.state}`}>{job.state === 'done' ? <Check size={18} /> : job.state === 'failed' ? <TriangleAlert size={18} /> : job.state === 'paused' ? <Pause size={17} /> : <Download size={17} />}</div><div className="nexus-job-copy"><h4 title={job.fileName}>{job.fileName || `${job.modName || 'Файл Nexus'} ${job.version || ''}`}</h4><p>{job.modName || 'Nexus Mods'}{job.version && ` · v${job.version}`}</p></div><span className={`nexus-badge ${installed ? 'installed' : job.state}`}>{busy && <LoaderCircle size={12} className="soft-spinner" />}{label}</span></div>
    <div className={`nexus-job-progress ${job.state}`} role="progressbar" aria-label={`Скачивание ${job.modName || job.fileName}`} aria-valuenow={job.sizeBytes !== null ? Math.round(percent(job)) : undefined} aria-valuemin={0} aria-valuemax={100} aria-valuetext={`${formatBytes(job.doneBytes)} из ${job.sizeBytes === null ? 'неизвестного размера' : formatBytes(job.sizeBytes)}`}><i style={{ width: job.sizeBytes === null && job.state === 'downloading' ? '30%' : `${percent(job)}%` }} /></div>
    <div className="nexus-job-bottom"><div className="nexus-job-stats"><strong>{formatBytes(job.doneBytes)} / {job.sizeBytes === null ? 'размер уточняется' : formatBytes(job.sizeBytes)}</strong>{job.state === 'downloading' && <><span>{job.speedBps ? `${formatBytes(job.speedBps)}/с` : 'Соединяемся…'}</span>{remaining && <span>ещё {remaining}</span>}</>}{job.state === 'done' && !installed && <span>Готов к установке</span>}</div><div className="nexus-job-actions">
      {job.resumable && ['downloading', 'queued'].includes(job.state) && <button className="icon-button" title="Пауза" aria-label={`Приостановить ${job.modName || job.fileName}`} disabled={busy} onClick={() => void action(api.pauseDownload)}><Pause size={15} /></button>}
      {job.resumable && job.state === 'paused' && <button className="button small-button" disabled={busy} onClick={() => void action(api.resumeDownload)}><Play size={13} />Продолжить</button>}
      {['downloading', 'queued', 'paused'].includes(job.state) && <button className="icon-button" title="Отменить загрузку" aria-label={`Отменить ${job.modName || job.fileName}`} disabled={busy} onClick={() => void action(api.cancelDownload)}><X size={15} /></button>}
      {job.state === 'failed' && <button className="button small-button" disabled={busy} onClick={() => void action(api.retryDownload)}><RotateCcw size={13} />Повторить</button>}
      {job.state === 'done' && job.path && <button className={`button small-button ${installed ? '' : 'primary'}`} onClick={() => onInstall(job.path!)}>{installed ? <RotateCcw size={13} /> : <Download size={13} />}{installed ? 'Установить ещё раз' : 'Установить'}</button>}
      <button className="icon-button" title="Убрать из списка" aria-label={`Убрать ${job.modName || job.fileName} из списка`} disabled={busy} onClick={onRemove}><Trash2 size={14} /></button>
    </div></div>
    {(error || job.error) && <p className="nexus-error" role={error ? 'alert' : undefined}>{error || job.error}</p>}
  </article>;
}
