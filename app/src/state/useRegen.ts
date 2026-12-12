import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from '../api';
import type { RegenReport, RegenSettings, RegenTool } from '../api/contract';
import { isMissingCommand } from '../api/preflightCompat';
import { emptyRegen, oldRegenCore, regenDefaults } from '../api/regenCompat';

export type RebuildRequest = { tool: RegenTool; windowMode?: boolean; after?: () => Promise<void> };

export function useRegen(scope: string | null, gameBusy: boolean, toast: (text: string) => void) {
  const [regen, setRegen] = useState<RegenReport | null>(null);
  const [regenSettings, setSettings] = useState<RegenSettings | null>(null);
  const [regenError, setError] = useState('');
  const [regenDialog, setRegenDialog] = useState<RebuildRequest | null>(null);
  const [regenPending, setPending] = useState(false);
  const seen = useRef(new Set<string>());
  const current = useRef(scope); current.current = scope;
  const settingsPending = useRef(false);
  const refreshRegen = useCallback(async () => {
    const start = current.current;
    try { const report = await api.getRegenStatus(); if (current.current === start) { setRegen(report); setError(''); } }
    catch (error) { if (current.current === start) { if (isMissingCommand(error)) setRegen(emptyRegen()); else setError(String(error instanceof Error ? error.message : error)); } }
  }, []);
  useEffect(() => {
    setRegen(null); setSettings(null); setError(''); setRegenDialog(null);
    if (!scope) return;
    let active = true;
    const settings = () => void api.getRegenSettings().then(s => { if (active) setSettings(s); }).catch(error => { if (active) { if (isMissingCommand(error)) setSettings({ ...regenDefaults }); else setError(String(error)); } });
    settings();
    const off = api.onRegen(report => { if (active && (!report.profile || report.profile === scope.slice(scope.lastIndexOf(':') + 1))) { setRegen(report); setError(''); } });
    void refreshRegen();
    const offMods = api.onModsChanged(() => void refreshRegen());
    return () => { active = false; off(); offMods(); };
  }, [scope, refreshRegen]);
  useEffect(() => {
    const notice = regen?.notice;
    if (!notice || !regenSettings || gameBusy) return;
    const key = `${scope}:${notice.tool}:${notice.at}:${notice.text}`;
    if (seen.current.has(key)) return;
    seen.current.add(key);
    if (regenSettings.toast && ['pandora', 'bodyslide'].includes(notice.tool)) toast(notice.text);
  }, [regen?.notice, regenSettings, scope, gameBusy, toast]);
  const saveRegenSettings = async (s: RegenSettings) => {
    if (settingsPending.current) return;
    settingsPending.current = true; setPending(true); const start = current.current;
    try { const saved = await api.setRegenSettings(s); if (start === current.current) setSettings(saved); }
    catch (error) { if (start === current.current) setError(isMissingCommand(error) ? oldRegenCore : String(error)); }
    finally { settingsPending.current = false; if (start === current.current) setPending(false); }
  };
  return { regen, regenSettings, regenError, regenDialog, setRegenDialog, refreshRegen, saveRegenSettings, regenPending,
    regenUnavailable: !!regen && !regen.profile && !regen.scanning,
    regenBusy: !!(regen?.running || regen?.queued || regen?.recovery) };
}
