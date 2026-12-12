import { useEffect, useState, type FormEvent } from 'react';
import { LoaderCircle } from 'lucide-react';
import type { ProfileInfo } from '../api/contract';
import { api } from '../api';
import { plural } from '../format';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import '../MoreDialogs.css';

type ProfileForm =
  | {
      mode: 'create';
      name: string;
      from: string | null;
      localSaves: boolean;
      localSettings: boolean;
      copySaves: boolean;
    }
  | { mode: 'rename'; original: string; name: string }
  | { mode: 'delete'; profile: ProfileInfo }
  | null;

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function modifiedLabel(value: string | null): string {
  if (!value) return 'Дата изменения неизвестна';
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? value
    : `Изменён ${date.toLocaleString('ru-RU', { dateStyle: 'short', timeStyle: 'short' })}`;
}

function validName(value: string): boolean {
  return value.trim().length > 0 && !/[<>:"/\\|?*]/.test(value);
}

const NAME_HINT = 'Укажите имя без символов < > : " / \\ | ? *';

export function ProfilesDialog({ onClose }: { onClose: () => void }) {
  const { setToast, refreshInstance, instance } = useApp();
  const [profiles, setProfiles] = useState<ProfileInfo[]>([]);
  const [form, setForm] = useState<ProfileForm>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    let active = true;
    api.listProfiles()
      .then((items) => {
        if (active) setProfiles(items.filter((profile) => !profile.test));
      })
      .catch((reason: unknown) => {
        if (active) setError(errorText(reason));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => { active = false; };
  }, []);

  async function mutate(operation: () => Promise<unknown>, success?: string): Promise<void> {
    setBusy(true);
    setError('');
    try {
      await operation();
      const updated = await api.listProfiles();
      setProfiles(updated.filter((profile) => !profile.test));
      await refreshInstance();
      setForm(null);
      if (success) setToast(success);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  function startCreate(source: ProfileInfo | null = null): void {
    setError('');
    setForm({
      mode: 'create',
      name: source ? `${source.name} — копия` : '',
      from: source?.name ?? null,
      localSaves: source?.localSaves ?? false,
      localSettings: source?.localSettings ?? false,
      copySaves: false,
    });
  }

  function submitForm(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    if (!form || busy) return;

    if (form.mode === 'create') {
      if (!validName(form.name)) {
        setError(NAME_HINT);
        return;
      }
      void mutate(
        () => api.createProfile({
          name: form.name.trim(),
          from: form.from,
          localSaves: form.localSaves,
          localSettings: form.localSettings,
          copySaves: form.copySaves && form.from !== null && form.localSaves,
        }),
        `Профиль «${form.name.trim()}» создан`,
      );
    } else if (form.mode === 'rename') {
      if (!validName(form.name)) {
        setError(NAME_HINT);
        return;
      }
      void mutate(
        () => api.renameProfile(form.original, form.name.trim()),
        `Профиль переименован в «${form.name.trim()}»`,
      );
    }
  }

  return (
    <Modal title="Профили" subtitle="СБОРКА" onClose={onClose} wide>
      <div className="pf-root" data-testid="pf-root">
        <div className="pf-toolbar">
          <button
            className="button primary"
            type="button"
            data-testid="pf-new"
            disabled={busy}
            onClick={() => startCreate()}
          >
            Новый профиль…
          </button>
          {busy && <span className="pf-wait" role="status"><LoaderCircle className="pf-spin" size={15} /> Выполняю…</span>}
        </div>

        {error && <p className="pf-error" role="alert">{error}</p>}

        {form?.mode === 'create' && (
          <form className="pf-form" data-testid="pf-form" onSubmit={submitForm}>
            <h3>{form.from ? 'Копия профиля' : 'Новый профиль'}</h3>
            <label className="pf-field">
              <span>Имя</span>
              <input
                autoFocus
                value={form.name}
                disabled={busy}
                aria-label="Имя профиля"
                onChange={(event) => setForm((current) => current?.mode === 'create' ? { ...current, name: event.target.value } : current)}
              />
            </label>
            <label className="pf-field">
              <span>Начать с</span>
              <select
                value={form.from ?? ''}
                disabled={busy}
                aria-label="С чего начать профиль"
                onChange={(event) => setForm((current) => current?.mode === 'create' ? { ...current, from: event.target.value || null, copySaves: false } : current)}
              >
                <option value="">пустого (все моды выключены)</option>
                {profiles.map((profile) => <option key={profile.name} value={profile.name}>копии профиля «{profile.name}»</option>)}
              </select>
            </label>
            <div className="pf-checks">
              <label className="pf-check">
                <input
                  type="checkbox"
                  checked={form.localSaves}
                  disabled={busy}
                  onChange={(event) => setForm((current) => current?.mode === 'create' ? { ...current, localSaves: event.target.checked, copySaves: event.target.checked ? current.copySaves : false } : current)}
                />
                <span>Свои сейвы</span>
              </label>
              <label className="pf-check">
                <input
                  type="checkbox"
                  checked={form.localSettings}
                  disabled={busy}
                  onChange={(event) => setForm((current) => current?.mode === 'create' ? { ...current, localSettings: event.target.checked } : current)}
                />
                <span>Свои INI</span>
              </label>
              {form.from && form.localSaves && (
                <label className="pf-check">
                  <input
                    type="checkbox"
                    checked={form.copySaves}
                    disabled={busy}
                    onChange={(event) => setForm((current) => current?.mode === 'create' ? { ...current, copySaves: event.target.checked } : current)}
                  />
                  <span>Скопировать сейвы</span>
                </label>
              )}
            </div>
            {!validName(form.name) && form.name.length > 0 && <p className="pf-hint">{NAME_HINT}</p>}
            <div className="pf-dialog-actions">
              <button className="button primary" type="submit" disabled={busy || !validName(form.name)}>Создать</button>
              <button className="button" type="button" disabled={busy} onClick={() => setForm(null)}>Отмена</button>
            </div>
          </form>
        )}

        {form?.mode === 'rename' && (
          <form className="pf-form" data-testid="pf-form" onSubmit={submitForm}>
            <h3>Переименовать «{form.original}»</h3>
            <label className="pf-field">
              <span>Новое имя</span>
              <input
                autoFocus
                onFocus={(event) => event.currentTarget.select()}
                value={form.name}
                disabled={busy}
                aria-label="Новое имя профиля"
                onChange={(event) => setForm((current) => current?.mode === 'rename' ? { ...current, name: event.target.value } : current)}
              />
            </label>
            {!validName(form.name) && form.name.length > 0 && <p className="pf-hint">{NAME_HINT}</p>}
            <div className="pf-dialog-actions">
              <button className="button primary" type="submit" disabled={busy || !validName(form.name) || form.name.trim() === form.original}>Сохранить</button>
              <button className="button" type="button" disabled={busy} onClick={() => setForm(null)}>Отмена</button>
            </div>
          </form>
        )}

        {form?.mode === 'delete' && (
          <div className="pf-form" data-testid="pf-form">
            <h3>Удалить «{form.profile.name}»?</h3>
            <p>Папка профиля (и его сейвы, если свои) переедет в dxmod\replaced — вернуть можно вручную.</p>
            <div className="pf-dialog-actions">
              <button
                className="button pf-danger"
                type="button"
                disabled={busy}
                onClick={() => void mutate(async () => {
                  const path = await api.removeProfile(form.profile.name);
                  setToast(`Профиль «${form.profile.name}» перемещён в ${path}`);
                })}
              >
                Удалить
              </button>
              <button className="button" type="button" disabled={busy} onClick={() => setForm(null)}>Отмена</button>
            </div>
          </div>
        )}

        {loading ? (
          <p className="pf-wait" role="status"><LoaderCircle className="pf-spin" size={15} /> Загружаю профили…</p>
        ) : profiles.length === 0 ? (
          <p className="pf-empty">Профилей пока нет.</p>
        ) : (
          <div className="pf-list">
            {profiles.map((profile) => {
              const active = profile.active || instance?.activeProfile === profile.name;
              const cannotDelete = active || profile.mo2Selected;
              return (
                <article className="pf-row" data-testid="pf-row" data-name={profile.name} key={profile.name}>
                  <div className="pf-row-head">
                    <strong>{profile.name}</strong>
                    <div className="pf-badges">
                      {active && <span className="pf-badge pf-badge-active">Активный</span>}
                      {profile.mo2Selected && <span className="pf-badge">Выбран в MO2</span>}
                      {profile.localSaves && (
                        <span className="pf-badge">
                          Свои сейвы{profile.saves === null ? '' : ` · ${profile.saves} ${plural(profile.saves, 'сохранение', 'сохранения', 'сохранений')}`}
                        </span>
                      )}
                      {profile.localSettings && <span className="pf-badge">Свои INI</span>}
                    </div>
                  </div>
                  <p className="pf-meta">
                    Модов включено: {profile.enabledMods} · плагинов: {profile.activePlugins}
                  </p>
                  <p className="pf-meta">{modifiedLabel(profile.modified)}</p>
                  <div className="pf-actions">
                    {!active && (
                      <button className="small-button" type="button" disabled={busy} onClick={() => void mutate(() => api.setActiveProfile(profile.name), `Активен профиль «${profile.name}»`)}>
                        Сделать активным
                      </button>
                    )}
                    <button className="small-button" type="button" disabled={busy} onClick={() => startCreate(profile)}>Копия…</button>
                    <button className="small-button" type="button" disabled={busy} onClick={() => { setError(''); setForm({ mode: 'rename', original: profile.name, name: profile.name }); }}>Переименовать…</button>
                    <button
                      className="small-button"
                      type="button"
                      disabled={busy || cannotDelete}
                      title={active ? 'Нельзя удалить активный профиль' : profile.mo2Selected ? 'Профиль выбран в MO2 — сначала выберите там другой' : undefined}
                      onClick={() => { setError(''); setForm({ mode: 'delete', profile }); }}
                    >
                      Удалить…
                    </button>
                  </div>
                  <div className="pf-options">
                    <label className="pf-option">
                      <input
                        type="checkbox"
                        checked={profile.localSaves}
                        disabled={busy}
                        onChange={(event) => void mutate(() => api.setProfileOptions(profile.name, { localSaves: event.target.checked, localSettings: profile.localSettings }))}
                      />
                      <span>Свои сейвы</span>
                      <small>Включить — появится своя папка сохранений; сейвы из «Мои документы» не переносятся</small>
                    </label>
                    <label className="pf-option">
                      <input
                        type="checkbox"
                        checked={profile.localSettings}
                        disabled={busy}
                        onChange={(event) => void mutate(() => api.setProfileOptions(profile.name, { localSaves: profile.localSaves, localSettings: event.target.checked }))}
                      />
                      <span>Свои INI</span>
                      <small>Включить — профиль получит копию нынешних INI</small>
                    </label>
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </div>
    </Modal>
  );
}
