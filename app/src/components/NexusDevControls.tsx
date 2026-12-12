import { useState } from 'react';
import { FlaskConical, LoaderCircle } from 'lucide-react';
import { api, apiMode } from '../api';
import { nexusMockControls } from '../api/nexusMock';
import { nexusError, useNexus } from './NexusContext';

/** Only rendered by development builds in browser mock mode. Never calls a real handler. */
export function NexusDevControls({ accountOnly = false }: { accountOnly?: boolean }) {
  const { setAccount, refreshAccount } = useNexus();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [frozen, setFrozen] = useState(false);
  if (!import.meta.env.DEV || apiMode !== 'mock') return null;
  const run = async (action: () => Promise<unknown>) => { setBusy(true); setError(''); try { await action(); } catch (error) { setError(nexusError(error)); } finally { setBusy(false); } };
  return <details className="nexus-dev"><summary><FlaskConical size={14} />Демо Nexus · только разработка{busy && <LoaderCircle size={14} className="soft-spinner" />}</summary><div className="nexus-dev-actions">
    {['Free', 'Premium', 'Supporter', 'Rate limit'].map((label, i) => <button className="button small-button" key={label} disabled={busy} onClick={() => void run(async () => setAccount(await api.setNexusApiKey(['demo-free', 'demo-premium', 'demo-supporter', 'demo-rate-limit'][i])))}>{label}</button>)}
    <button className="button small-button" disabled={busy} onClick={() => void run(async () => { await api.forgetNexusApiKey(); await refreshAccount(); })}>Без аккаунта</button>
    {!accountOnly && <><button className="button small-button" disabled={busy} onClick={() => void run(nexusMockControls.link)}>Тестовая nxm-ссылка</button><button className="button small-button" onClick={() => { nexusMockControls.allStates(); setFrozen(true); }}>Все состояния</button><button className="button small-button" aria-pressed={frozen} onClick={() => { nexusMockControls.freeze(!frozen); setFrozen(!frozen); }}>{frozen ? 'Запустить таймеры' : 'Заморозить таймеры'}</button></>}
  </div>{error && <p className="nexus-error" role="alert">{error}</p>}</details>;
}
