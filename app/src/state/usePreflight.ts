import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from '../api';
import type { PreflightIssue, PreflightMode, PreflightReport } from '../api/contract';

export function usePreflight(instanceKey: string | null, toast: (message: string) => void) {
  const [preflightReport, setReport] = useState<PreflightReport | null>(null);
  const [preflightMode, setMode] = useState<PreflightMode | null>(null);
  const [preflightError, setError] = useState('');
  const [preflightBusy, setBusy] = useState<string | null>(null);
  const [preflightChecking, setChecking] = useState(false);
  const [preflightResolved, setResolved] = useState<PreflightIssue[]>([]);
  const generation = useRef(0);
  const reportVersion = useRef(0);
  const lock = useRef(false);
  const reportRef = useRef(preflightReport);
  reportRef.current = preflightReport;
  const accept = useCallback((report: PreflightReport) => { reportVersion.current++; setReport(report); setError(''); }, []);
  const refreshPreflight = useCallback(async () => {
    const current = generation.current;
    const version = reportVersion.current;
    setChecking(true);
    try {
      const report = await api.preflightReport();
      if (generation.current === current && reportVersion.current === version) accept(report);
      return report;
    } catch (error) {
      if (generation.current === current) setError(error instanceof Error ? error.message : String(error));
      throw error;
    } finally { if (generation.current === current) setChecking(false); }
  }, [accept]);
  useEffect(() => {
    generation.current++;
    setReport(null); setMode(null); setError(''); setResolved([]); setBusy(null); lock.current = false;
    if (!instanceKey) return;
    let active = true;
    const unsub = api.onPreflight(report => { if (active) accept(report); });
    void refreshPreflight().catch(() => {});
    void api.getPreflightMode().then(mode => { if (active) setMode(mode); })
      .catch(error => { if (active) setError(String(error)); });
    const unsubMods = api.onModsChanged(() => { void refreshPreflight().catch(() => {}); });
    return () => { active = false; generation.current++; unsub(); unsubMods(); };
  }, [instanceKey, accept, refreshPreflight]);
  useEffect(() => {
    if (!preflightResolved.length) return;
    const timer = setTimeout(() => setResolved([]), 700);
    return () => clearTimeout(timer);
  }, [preflightResolved]);
  const fixPreflight = async (id: string | null) => {
    if (lock.current) return;
    lock.current = true; setBusy(id ?? 'all');
    const current = generation.current;
    const before = reportRef.current?.issues ?? [];
    try {
      const result = id ? await api.fixPreflight(id) : await api.fixAllSafePreflight();
      if (generation.current !== current) return;
      setResolved(before.filter(row => (id ? row.id === id : row.fixRisk === 'safe') && !result.report.issues.some(next => next.id === row.id)));
      accept(result.report); toast(result.message);
    } finally { if (generation.current === current) { lock.current = false; setBusy(null); } }
  };
  const ignorePreflight = async (id: string, ignore: boolean) => {
    if (lock.current) return;
    lock.current = true; setBusy(id);
    const current = generation.current;
    try {
      const report = await api.ignorePreflight(id, ignore);
      if (generation.current === current) { accept(report); toast(ignore ? 'Замечание больше не показывается.' : 'Замечание снова показывается.'); }
    } finally { if (generation.current === current) { lock.current = false; setBusy(null); } }
  };
  const setPreflightMode = async (mode: PreflightMode) => {
    if (lock.current) return;
    lock.current = true; setBusy('mode');
    const current = generation.current;
    try {
      await api.setPreflightMode(mode);
      if (generation.current === current) {
        setMode(mode);
        setReport(previous => previous ? { ...previous, blocking: mode === 'block' && previous.issues.some(row => row.severity === 'error') } : null);
      }
    } finally { if (generation.current === current) { lock.current = false; setBusy(null); } }
  };
  return { preflightReport, preflightMode, preflightError, preflightBusy, preflightChecking, preflightResolved,
    refreshPreflight, fixPreflight, ignorePreflight, setPreflightMode };
}
