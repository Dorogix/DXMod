import { useCallback, useEffect, useRef, useState } from 'react';
import { api, openExternal } from '../api';
import type { LootAdvice } from '../api/contract';
import { SmartPatchesScreen } from '../components/smartPatches/SmartPatchesScreen';
import { useApp } from '../state/store';
import '../SmartPatches.css';

const message = (failure: unknown) => (failure instanceof Error ? failure.message : String(failure));

/** «Умные патчи», stage A «Советы LOOT»: the core's evaluation, hide / apply, links out. */
export function SmartPatchesTab({ onShowMod, onOpenInstaller }: { onShowMod: (name: string) => void; onOpenInstaller: (archive: string) => void }) {
  const { game, toolRunning, instance, refreshMods, refreshPreflight } = useApp();
  const [advice, setAdvice] = useState<LootAdvice | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const alive = useRef(true);
  // Set on every mount: StrictMode mounts twice (mount → cleanup → mount).
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);

  const load = useCallback(async (refresh: boolean) => {
    setError(null);
    if (refresh) setRefreshing(true);
    try {
      const next = await api.getLootAdvice(refresh);
      if (alive.current) setAdvice(next);
    } catch (failure) {
      if (alive.current) setError(message(failure));
    } finally {
      if (alive.current) { setLoading(false); setRefreshing(false); }
    }
  }, []);
  useEffect(() => { void load(false); }, [load]);

  const gameBusy = game.state === 'running' || game.state === 'preparing';
  const writeBlocked = gameBusy ? 'игра запущена — закройте её' : instance?.mo2Running ? 'MO2 запущен — закройте его' : toolRunning ? 'работает инструмент — дождитесь окончания' : null;

  return <SmartPatchesScreen
    advice={advice}
    loading={loading}
    refreshing={refreshing}
    error={error}
    writeBlocked={writeBlocked}
    busyId={busyId}
    onRefresh={() => { void load(true); }}
    onHide={(id, hidden) => { void api.hideLootAdvice(id, hidden).then(next => { if (alive.current) setAdvice(next); }, failure => setError(message(failure))); }}
    onApply={id => {
      setBusyId(id);
      void api.applyLootAdvice(id)
        .then(next => { if (alive.current) setAdvice(next); void refreshMods(); void refreshPreflight(); }, failure => { if (alive.current) setError(message(failure)); })
        .finally(() => { if (alive.current) setBusyId(null); });
    }}
    onOpenNexus={modId => { void api.openNexusPage(modId, true).catch(failure => setError(message(failure))); }}
    onReinstall={onOpenInstaller}
    onOpenUrl={url => { if (/^https?:\/\//.test(url)) void openExternal(url).catch(failure => setError(message(failure))); }}
    onShowMod={onShowMod}
  />;
}
