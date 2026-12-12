import { useState } from 'react';
import { ArrowUpRight, Check, Crown, Eye, EyeOff, Link2, LoaderCircle, ShieldCheck, Unplug, UserRound } from 'lucide-react';
import { api, demoMarks } from '../api';
import { Modal } from './Dialogs';
import { nexusError, useNexus } from './NexusContext';
import { NexusDevControls } from './NexusDevControls';

export function NexusSettingsCard() {
  const { account, setAccount, accountError, refreshAccount, handler, setHandler, handlerError, refreshHandler } = useNexus();
  const [key, setKey] = useState('');
  const [visible, setVisible] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [handlerBusy, setHandlerBusy] = useState(false);
  const [handlerActionError, setHandlerActionError] = useState('');
  const [confirm, setConfirm] = useState(false);
  const connect = async () => {
    if (!key.trim() || busy) return;
    setBusy(true); setError('');
    try { setAccount(await api.setNexusApiKey(key.trim())); setKey(''); setVisible(false); }
    catch (error) { setError(nexusError(error).split(key.trim()).join('[скрыто]')); }
    finally { setBusy(false); }
  };
  const disconnect = async () => {
    setBusy(true); setError('');
    try { await api.forgetNexusApiKey(); setKey(''); setVisible(false); await refreshAccount(); }
    catch (error) { setError(nexusError(error)); }
    finally { setBusy(false); }
  };
  const register = async (enabled: boolean) => {
    setHandlerBusy(true); setHandlerActionError('');
    try { setHandler(await api.setNxmHandler(enabled)); setConfirm(false); }
    catch (error) { setHandlerActionError(nexusError(error)); }
    finally { setHandlerBusy(false); }
  };
  return <section className="settings-card glass nexus-settings" aria-label="Nexus Mods">
    <header className="nexus-section-heading"><div className="nexus-symbol"><Link2 size={22} /></div><div><span className="eyebrow">МОДЫ БЕЗ ЛИШНИХ ШАГОВ</span><h3>Nexus Mods</h3></div><span className={`nexus-badge ${account?.connected ? 'connected' : ''}`}>{account?.connected ? <><Check size={12} />Подключён</> : 'Не подключён'}</span></header>
    {!account && !accountError ? <p role="status"><LoaderCircle size={15} className="soft-spinner" /> Проверяем подключение…</p> : account?.connected ? <>
      <div className="nexus-account"><div className="nexus-avatar">{account.avatar ? <img src={account.avatar} alt="" onError={event => { event.currentTarget.style.display = 'none'; }} /> : <UserRound size={24} />}</div><div><div className="nexus-account-name"><b>{account.name || 'Пользователь Nexus'}</b><span className={`nexus-badge ${account.isPremium ? 'premium' : ''}`}>{account.isPremium && <Crown size={13} />}{account.isPremium ? 'Premium' : account.isSupporter ? 'Supporter' : 'Free'}</span></div><p>Осталось запросов: сегодня <strong>{account.dailyRemaining?.toLocaleString('ru-RU') ?? '—'}</strong>, в этот час <strong>{account.hourlyRemaining ?? '—'}</strong></p></div><button className="button small-button" onClick={() => void disconnect()} disabled={busy}>{busy ? <LoaderCircle size={14} className="soft-spinner" /> : <Unplug size={14} />}Отключить</button></div>
      {account.error && <p className="nexus-error" role="alert">{account.error}</p>}
    </> : <>
      <p>Вставьте личный API-ключ Nexus — DXMod хранит его в защищённом хранилище Windows</p>
      <form onSubmit={event => { event.preventDefault(); void connect(); }} className="nexus-key-form" aria-busy={busy}>
        <label className="nexus-key-field"><span className="nexus-field-label">Личный API-ключ</span><span className="nexus-password"><input type={visible ? 'text' : 'password'} aria-label="Личный API-ключ Nexus" placeholder="Вставьте ключ Nexus Mods" autoComplete="off" spellCheck={false} value={key} onChange={event => { setKey(event.target.value); setError(''); }} disabled={busy} /><button type="button" className="icon-button" aria-label={visible ? 'Скрыть ключ' : 'Показать ключ'} aria-pressed={visible} onClick={() => setVisible(value => !value)}>{visible ? <EyeOff size={17} /> : <Eye size={17} />}</button></span></label>
        <button className="button primary" type="submit" disabled={busy || !key.trim()}>{busy ? <LoaderCircle size={15} className="soft-spinner" /> : <ShieldCheck size={15} />}{busy ? 'Подключаем…' : 'Подключить'}</button>
        <button className="button" type="button" onClick={() => { void api.openNexusApiKeyPage().catch(error => setError(nexusError(error))); }}>Где взять ключ<ArrowUpRight size={15} /></button>
      </form>
    </>}
    {(error || accountError) && <p className="nexus-error" role="alert">{error || accountError}{accountError && <button className="nexus-text-button" onClick={() => void refreshAccount()}>Повторить</button>}</p>}
    <div className="nexus-account-hint"><Crown size={17} /><p>{account?.isPremium ? 'Premium активен — скачивайте файлы прямо из DXMod.' : 'С Premium файлы скачиваются прямо из DXMod. На бесплатном аккаунте нажмите «Mod Manager Download» на сайте Nexus.'}</p></div>
    <section className="nexus-nxm"><h4><Link2 size={17} />Ссылки nxm://</h4><p>Кнопка «Mod Manager Download» на сайте открывает nxm-ссылку. DXMod может подхватывать её и добавлять файл в очередь, как MO2.</p>
      {handler ? <><dl className="nexus-commands"><div><dt>Сейчас открывает</dt><dd>{handler.currentCommand || 'Программа не назначена'}</dd></div><div><dt>DXMod зарегистрирует</dt><dd>{handler.dxmodCommand}</dd></div>{handler.registered && <div><dt>Прежняя программа</dt><dd>{handler.previousCommand || 'Не была назначена'}</dd></div>}</dl><label className="motion-setting nexus-handler-toggle"><span><b>Открывать nxm-ссылки в DXMod</b><small>{handler.registered ? 'Включено · прежняя программа сохранена' : 'Включается только с вашего подтверждения'}</small></span><input type="checkbox" role="switch" aria-label="Открывать nxm-ссылки в DXMod" checked={handler.registered} disabled={handlerBusy} onChange={event => event.target.checked ? setConfirm(true) : void register(false)} /></label></> : <button className="button small-button" onClick={() => void refreshHandler()}>Проверить обработчик ссылок</button>}
      {(handlerActionError || handlerError) && !confirm && <p className="nexus-error" role="alert">{handlerActionError || handlerError}</p>}
    </section>
    {import.meta.env.DEV && demoMarks && <NexusDevControls accountOnly />}
    {confirm && <Modal title="Открывать ссылки в DXMod?" subtitle="ССЫЛКИ NEXUS" className="nexus-confirm" onClose={() => { if (!handlerBusy) { setConfirm(false); setHandlerActionError(''); } }}><div className="nexus-confirm-icon"><Link2 size={28} /></div><p>Ссылки Nexus будут открываться в DXMod вместо текущей программы ({handler?.currentCommand || 'не назначена'}). Выключить можно в любой момент — прежняя программа вернётся.</p><div className="nexus-account-hint"><ShieldCheck size={18} /><p>DXMod сохранит текущий обработчик и восстановит его при выключении.</p></div>{handlerActionError && <p role="alert" className="nexus-error">{handlerActionError}</p>}<footer><button className="button" disabled={handlerBusy} onClick={() => setConfirm(false)}>Отмена</button><button className="button primary" disabled={handlerBusy} onClick={() => void register(true)}>{handlerBusy && <LoaderCircle size={15} className="soft-spinner" />}{handlerBusy ? 'Сохраняем…' : 'Включить DXMod'}</button></footer></Modal>}
  </section>;
}
