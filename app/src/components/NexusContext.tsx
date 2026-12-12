import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { api, apiMode } from '../api';
import type { DownloadJob, ModUpdate, NexusAccount, NexusModInfo, NxmHandlerState } from '../api/contract';
import { onDownloadsChanged } from '../api/tauri';
import { useApp } from '../state/store';

export const nexusError = (error: unknown) => error instanceof Error ? error.message : 'Не удалось получить ответ от Nexus. Попробуйте ещё раз.';
function useNexusState() {
  const { setToast, instance } = useApp();
  const [account, setAccount] = useState<NexusAccount | null>(null);
  const [accountError, setAccountError] = useState('');
  const [handler, setHandler] = useState<NxmHandlerState | null>(null);
  const [handlerError, setHandlerError] = useState('');
  const [jobs, setJobs] = useState<DownloadJob[]>([]);
  const [jobsError, setJobsError] = useState('');
  const [jobsLoading, setJobsLoading] = useState(true);
  const [archiveRevision, setArchiveRevision] = useState(0);
  const [receivedLink, setReceivedLink] = useState(0);
  // «Коллекции Nexus» E1: «Add to Vortex» on a collection page — not a download; the window opens «Коллекция Nexus».
  const [receivedCollection, setReceivedCollection] = useState<{ link: string; nonce: number } | null>(null);
  const [highlightedId, setHighlightedId] = useState<string | null>(null);
  const [modInfo, setModInfo] = useState<NexusModInfo | null>(null);
  const [updates, setUpdates] = useState<ModUpdate[] | null>(null);
  const lastJobs = useRef<DownloadJob[] | null>(null);
  const pendingLink = useRef<{ modId: number | null; fileId: number | null } | null>(null);
  const refreshAccount = useCallback(async () => {
    try { setAccount(await api.getNexusAccount()); setAccountError(''); }
    catch (error) { setAccountError(nexusError(error)); }
  }, []);
  const refreshHandler = useCallback(async () => {
    try { setHandler(await api.getNxmHandler()); setHandlerError(''); }
    catch (error) { setHandlerError(nexusError(error)); }
  }, []);
  const refreshJobs = useCallback(async () => {
    try { setJobs(await api.listDownloadJobs()); setJobsError(''); }
    catch (error) { setJobsError(nexusError(error)); }
    finally { setJobsLoading(false); }
  }, []);
  useEffect(() => {
    void refreshAccount(); void refreshHandler();
    let active = true;
    let pushed = false;
    const acceptJobs = (next: DownloadJob[]) => {
      if (!active) return;
      const previous = lastJobs.current;
      if (previous) {
        if (next.some(job => job.state === 'done' && previous.find(old => old.id === job.id)?.state !== 'done') || previous.some(job => job.state === 'done' && !next.some(row => row.id === job.id))) setArchiveRevision(value => value + 1);
      }
      const target = pendingLink.current;
      if (target) {
        const matching = next.filter(job => !['done', 'failed', 'canceled'].includes(job.state) && job.source === 'nxm' && (target.modId === null || job.modId === target.modId) && (target.fileId === null || job.fileId === target.fileId)).sort((a, b) => Date.parse(b.startedAt) - Date.parse(a.startedAt))[0];
        if (matching) { setHighlightedId(matching.id); pendingLink.current = null; }
      }
      lastJobs.current = next; setJobs(next); setJobsError(''); setJobsLoading(false);
    };
    const stopJobs = api.onDownloadJobs(next => { pushed = true; acceptJobs(next); });
    // A live push always wins over an older, slower initial snapshot.
    void api.listDownloadJobs().then(next => { if (!pushed) acceptJobs(next); }).catch(error => { if (active && !pushed) { setJobsError(nexusError(error)); setJobsLoading(false); } });
    const stopLinks = api.onNxmLink(url => {
      // A collection link carries no signed parameters; anything after «?» is dropped anyway. Not queued by the core.
      if (/^nxm:\/\/[^/]+\/collections\//i.test(url)) {
        setReceivedCollection({ link: url.split('?')[0], nonce: Date.now() });
        return;
      }
      // Keep only public IDs; signed nxm query parameters never enter UI state.
      const ids = /^nxm:\/\/[^/]+\/mods\/(\d+)\/files\/(\d+)/i.exec(url);
      pendingLink.current = { modId: ids ? Number(ids[1]) : null, fileId: ids ? Number(ids[2]) : null };
      setReceivedLink(value => value + 1);
      setToast('Ссылка с Nexus получена — скачивание началось');
      // The core already queued this URL. Never start it a second time or expose its token.
      void api.listDownloadJobs().then(acceptJobs).catch(() => {});
    });
    const stopArchives = apiMode === 'core' ? onDownloadsChanged(() => { if (active) setArchiveRevision(value => value + 1); }) : () => {};
    return () => { active = false; stopJobs(); stopLinks(); stopArchives(); };
  }, [refreshAccount, refreshHandler, setToast]);
  useEffect(() => {
    if (!highlightedId) return;
    const timer = setTimeout(() => setHighlightedId(null), 8000);
    return () => clearTimeout(timer);
  }, [highlightedId]);
  useEffect(() => { setUpdates(null); setModInfo(null); setArchiveRevision(value => value + 1); }, [instance?.path, instance?.activeProfile]);
  return { account, setAccount, accountError, refreshAccount, handler, setHandler, handlerError, refreshHandler, jobs, jobsError, jobsLoading, refreshJobs, archiveRevision, receivedLink, receivedCollection, highlightedId, setHighlightedId, modInfo, setModInfo, updates, setUpdates };
}
const NexusContext = createContext<ReturnType<typeof useNexusState> | null>(null);
export function NexusProvider({ children }: { children: ReactNode }) {
  const state = useNexusState();
  return <NexusContext.Provider value={state}>{children}</NexusContext.Provider>;
}
export function useNexus() {
  const state = useContext(NexusContext);
  if (!state) throw new Error('NexusProvider missing');
  return state;
}
