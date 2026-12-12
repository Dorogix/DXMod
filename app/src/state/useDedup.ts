import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from '../api';
import type { DedupStatus } from '../api/contract';
import { oldDedupCore, unavailableDedup } from '../api/dedupCompat';
import { isMissingCommand } from '../api/preflightCompat';

/** One instance-wide subscription: recovery and background operations survive navigation.
 * The core also checks on open/after runs. This explicit read check refreshes the UI. */
export function useDedup(scope: string | null, running: boolean) {
  const [dedup, setDedup] = useState<DedupStatus | null>(null);
  const [dedupError, setError] = useState('');
  const current = useRef(scope); current.current = scope;
  const revision = useRef(0), live = useRef<DedupStatus | null>(null);
  const accept = useCallback((s: DedupStatus) => { revision.current++; live.current = s; setDedup(s); setError(''); }, []);
  const refreshDedup = useCallback(async (check = false) => {
    const start = current.current, version = revision.current;
    try {
      const s = check ? await api.checkLinks() : await api.getDedupStatus();
      if (start === current.current && version === revision.current) accept(s);
    } catch (e) { if (start === current.current) { if (isMissingCommand(e)) accept(unavailableDedup()); else setError(e instanceof Error ? e.message : String(e)); } }
  }, [accept]);
  useEffect(() => {
    setDedup(null); live.current = null; setError('');
    if (!scope) return;
    let active = true, first = true;
    const off = api.onDedup(s => {
      if (!active) return;
      accept(s);
      if (first) { first = false; if (!oldDedupCore(s) && s.state === 'idle') void refreshDedup(true); }
    });
    // A failed initial snapshot must be shown, even if the event subscription succeeds.
    void refreshDedup();
    return () => { active = false; off(); };
  }, [scope, accept, refreshDedup]);
  const wasRunning = useRef(false);
  useEffect(() => {
    if (wasRunning.current && !running && live.current && !oldDedupCore(live.current) && live.current.state === 'idle') void refreshDedup(true);
    wasRunning.current = running;
  }, [running, refreshDedup]);
  return { dedup, dedupError, refreshDedup, dedupLocked: !!dedup && !oldDedupCore(dedup) && (dedup.journalPending || ['recovering', 'applying', 'splitting'].includes(dedup.state)) };
}
