import { useEffect, useRef, useState, type FormEvent } from 'react';
import { LoaderCircle } from 'lucide-react';
import { api } from '../api';
import type { GameInstall, GameStore, NewInstanceCheck, NewInstanceOptions } from '../api/contract';
import { formatBytes } from '../format';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import '../NewInstance.css';

type Props = {
  onClose: () => void;
  onCreated: () => Promise<void> | void;
  onNext: (next: 'starter' | 'install') => void;
};

function storeName(store: GameStore): string {
  switch (store) {
    case 'steam': return 'Steam';
    case 'gog': return 'GOG';
    case 'epic': return 'Epic';
    default: return 'другое';
  }
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** MO2 parity part 3 stage 4: «Новая сборка». Written by ChatGPT (brief 60), fixes by the lead. */
export function NewInstanceDialog({ onClose, onCreated, onNext }: Props) {
  const { setToast } = useApp();
  const gameTouched = useRef(false);

  const [installs, setInstalls] = useState<GameInstall[]>([]);
  const [gameLoading, setGameLoading] = useState(true);
  const [gameError, setGameError] = useState('');
  const [gamePath, setGamePath] = useState('');
  const [manualGame, setManualGame] = useState(false);

  const [name, setName] = useState('Моя сборка');
  const [folder, setFolder] = useState('');
  const [folderTouched, setFolderTouched] = useState(false);
  const [profile, setProfile] = useState('Основной');
  const [localSaves, setLocalSaves] = useState(true);
  const [localSettings, setLocalSettings] = useState(true);
  const [archiveInvalidation, setArchiveInvalidation] = useState(true);
  const [moreOpen, setMoreOpen] = useState(false);

  const [check, setCheck] = useState<NewInstanceCheck | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState('');
  const [recheck, setRecheck] = useState(0);
  const [formError, setFormError] = useState('');
  const [creating, setCreating] = useState(false);
  const [done, setDone] = useState(false);
  const [createdPath, setCreatedPath] = useState('');
  const [createdName, setCreatedName] = useState('');

  useEffect(() => {
    let active = true;
    api.findGameInstalls()
      .then((items) => {
        if (!active) return;
        setInstalls(items);
        if (!gameTouched.current && items.length > 0) setGamePath(items[0].path);
      })
      .catch((reason: unknown) => {
        if (active) setGameError(`${errorText(reason)} Укажите папку игры вручную.`);
      })
      .finally(() => { if (active) setGameLoading(false); });
    return () => { active = false; };
  }, []);

  useEffect(() => {
    if (folderTouched || !name.trim()) return;
    let active = true;
    const timer = window.setTimeout(() => {
      api.suggestInstanceFolder(name.trim())
        .then((suggestion) => {
          if (active && !folderTouched) setFolder(suggestion);
        })
        .catch(() => { /* The owner can type or pick the folder. */ });
    }, 400);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [name, folderTouched]);

  useEffect(() => {
    let active = true;
    setCheck(null);
    setCheckError('');

    if (!name.trim() || !folder.trim() || !gamePath.trim() || !profile.trim()) {
      setChecking(false);
      return () => { active = false; };
    }

    setChecking(true);
    const timer = window.setTimeout(() => {
      const options: NewInstanceOptions = {
        name: name.trim(),
        folder: folder.trim(),
        gamePath: gamePath.trim(),
        profile: profile.trim(),
        localSaves,
        localSettings,
        archiveInvalidation,
      };

      api.checkNewInstance(options)
        .then((result) => { if (active) setCheck(result); })
        .catch((reason: unknown) => {
          if (active) setCheckError(errorText(reason));
        })
        .finally(() => { if (active) setChecking(false); });
    }, 400);

    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [name, folder, gamePath, profile, localSaves, localSettings, archiveInvalidation, recheck]);

  const localProblems = [
    !gamePath.trim() ? 'Выберите папку игры.' : '',
    !name.trim() ? 'Укажите название сборки.' : '',
    !folder.trim() ? 'Укажите папку сборки.' : '',
    !profile.trim() ? 'Укажите профиль.' : '',
  ].filter(Boolean);

  const options: NewInstanceOptions = {
    name: name.trim(),
    folder: folder.trim(),
    gamePath: gamePath.trim(),
    profile: profile.trim(),
    localSaves,
    localSettings,
    archiveInvalidation,
  };

  const canCreate = !creating && !checking && !checkError && check !== null
    && localProblems.length === 0 && check.problems.length === 0;

  const pickGameFolder = async () => {
    try {
      const picked = await api.pickFolder('Папка игры (где SkyrimSE.exe)');
      if (!picked) return;
      gameTouched.current = true;
      setGamePath(picked);
      setManualGame(true);
      setFormError('');
    } catch (reason) {
      setFormError(errorText(reason));
    }
  };

  const pickInstanceFolder = async () => {
    try {
      const picked = await api.pickFolder('Папка новой сборки', folder || null);
      if (!picked) return;
      setFolder(picked);
      setFolderTouched(true);
      setFormError('');
    } catch (reason) {
      setFormError(errorText(reason));
    }
  };

  const create = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!canCreate) return;

    setCreating(true);
    setFormError('');
    try {
      await api.createInstance(options);
    } catch (reason) {
      setFormError(errorText(reason));
      // The folder may now be taken: check again before the next try.
      setRecheck((n) => n + 1);
      setCreating(false);
      return;
    }
    // Created and opened by the core: «Готово» whatever the app's own refresh says.
    setCreatedPath(check?.folder || options.folder);
    setCreatedName(options.name);
    setDone(true);
    setToast(`Сборка «${options.name}» создана и открыта`);
    try {
      await onCreated();
    } catch (reason) {
      setFormError(`Сборка создана и открыта, но список не обновился: ${errorText(reason)}`);
    } finally {
      setCreating(false);
    }
  };

  return (
    <Modal title="Новая сборка" subtitle="С НУЛЯ, БЕЗ MO2" onClose={() => { if (!creating) onClose(); }} wide>
      <div className="ni-root" data-testid="ni-root">
        {done ? (
          <div className="ni-done" data-testid="ni-done">
            <div className="ni-success-mark" aria-hidden="true">✓</div>
            <h3>Сборка «{createdName}» создана и открыта</h3>
            <p className="ni-done-path" title={createdPath}>{createdPath}</p>
            {formError && <p className="ni-error" role="alert">{formError}</p>}
            <div className="ni-done-actions">
              <button className="button primary" type="button" data-testid="ni-starter"
                onClick={() => onNext('starter')}>
                Стартовый пакет (SKSE и исправления)
              </button>
              <button className="button" type="button" data-testid="ni-install"
                onClick={() => onNext('install')}>
                Установить мод…
              </button>
              <button className="small-button" type="button" onClick={onClose}>Закрыть</button>
            </div>
          </div>
        ) : (
          <form className="ni-form" onSubmit={(event) => void create(event)}>
            <section className="ni-section">
              <h3>Игра</h3>
              <p className="ni-hint">Выберите установленную игру или укажите её папку вручную.</p>

              {gameLoading && <div className="ni-state" role="status"><LoaderCircle className="ni-spin" size={15} /> Ищу установленные игры…</div>}
              {gameError && <p className="ni-error" role="alert">{gameError}</p>}

              {installs.map((game) => (
                <button className={`ni-game ${!manualGame && gamePath === game.path ? 'ni-game--active' : ''}`}
                  type="button" key={game.path} data-testid="ni-game" data-path={game.path}
                  aria-pressed={!manualGame && gamePath === game.path} disabled={creating}
                  onClick={() => {
                    gameTouched.current = true;
                    setGamePath(game.path);
                    setManualGame(false);
                    setFormError('');
                  }}>
                  <span className="ni-game-head">
                    <span className="ni-store">{storeName(game.store)}</span>
                    <span className="ni-version">{game.version || 'Версия не определена'}</span>
                  </span>
                  <span className="ni-game-path" title={game.path}>{game.path}</span>
                  <span className="ni-game-source">Найдено: {game.source || 'источник не указан'}</span>
                  <span className={`ni-game-skse${game.skse ? '' : ' ni-game-skse--missing'}`}>
                    {game.skse ? 'SKSE есть' : 'SKSE нет — его поставит «Стартовый пакет»'}
                  </span>
                </button>
              ))}

              {!gameLoading && installs.length === 0 && (
                <p className="ni-hint">Игра не найдена автоматически — укажите папку с SkyrimSE.exe</p>
              )}

              {manualGame && gamePath && (
                <div className="ni-game ni-game--active">
                  <strong>Выбрано вручную</strong>
                  <span className="ni-game-path" title={gamePath}>{gamePath}</span>
                  <span className="ni-game-source">Версию и SKSE покажет проверка ниже</span>
                </div>
              )}

              <button className="small-button" type="button" data-testid="ni-other"
                disabled={creating} onClick={() => void pickGameFolder()}>
                Другая папка…
              </button>
            </section>

            <section className="ni-section">
              <h3>Сборка</h3>
              <label className="ni-field">
                <span>Название</span>
                <input data-testid="ni-name" value={name} maxLength={48} disabled={creating}
                  onChange={(event) => setName(event.currentTarget.value)} />
              </label>

              <div className="ni-field">
                <span id="ni-folder-label">Папка сборки</span>
                <div className="ni-folder-row">
                  <input data-testid="ni-folder" value={folder} disabled={creating} aria-labelledby="ni-folder-label"
                    onChange={(event) => {
                      setFolder(event.currentTarget.value);
                      setFolderTouched(true);
                    }} />
                  <button className="small-button" type="button" data-testid="ni-pick"
                    disabled={creating} onClick={() => void pickInstanceFolder()}>
                    Выбрать…
                  </button>
                </div>
              </div>

              <label className="ni-field">
                <span>Профиль</span>
                <input data-testid="ni-profile" value={profile} disabled={creating}
                  onChange={(event) => setProfile(event.currentTarget.value)} />
              </label>

              <details className="ni-more" data-testid="ni-more" open={moreOpen}
                onToggle={(event) => setMoreOpen(event.currentTarget.open)}>
                <summary>Дополнительно</summary>
                <label className="ni-check-option">
                  <input type="checkbox" checked={localSaves} disabled={creating}
                    onChange={(event) => setLocalSaves(event.currentTarget.checked)} />
                  <span>Свои сейвы <small>Сейвы этой сборки не смешаются с другими</small></span>
                </label>
                <label className="ni-check-option">
                  <input type="checkbox" checked={localSettings} disabled={creating}
                    onChange={(event) => setLocalSettings(event.currentTarget.checked)} />
                  <span>Свои INI</span>
                </label>
                <label className="ni-check-option">
                  <input type="checkbox" checked={archiveInvalidation} disabled={creating}
                    onChange={(event) => setArchiveInvalidation(event.currentTarget.checked)} />
                  <span>Автоматическая проверка архивов</span>
                </label>
              </details>
            </section>

            <section className="ni-section" data-testid="ni-check">
              <h3>Проверка</h3>
              {checking && <div className="ni-state" role="status"><LoaderCircle className="ni-spin" size={15} /> Проверяю…</div>}

              {localProblems.length > 0 && (
                <ul className="ni-problems" role="alert">
                  {localProblems.map((problem) => <li data-testid="ni-problem" key={problem}>{problem}</li>)}
                </ul>
              )}

              {checkError && <p className="ni-error" role="alert">{checkError}</p>}
              {formError && <p className="ni-error" role="alert">{formError}</p>}

              {check && check.problems.length > 0 && (
                <ul className="ni-problems" role="alert">
                  {check.problems.map((problem, index) => (
                    <li data-testid="ni-problem" key={`${index}-${problem}`}>{problem}</li>
                  ))}
                </ul>
              )}

              {check?.warnings.map((warning, index) => (
                <p className="ni-warning" data-testid="ni-warning" key={`${index}-${warning}`}>{warning}</p>
              ))}

              {check && (
                <div className="ni-check-info">
                  {check.version && <p>Игра: {storeName(check.store)}, версия {check.version}</p>}
                  {check.freeBytes !== null && <p>Свободно на диске: {formatBytes(check.freeBytes)}</p>}
                  {check.executables.length > 0 && (
                    <p>В списке программ будут: {check.executables.join(', ')}</p>
                  )}
                  {!manualGame && installs.find((game) => game.path === gamePath)?.skse === false && (
                    <p>SKSE в папке игры пока нет — кнопка «Играть» заработает с ним после «Стартового пакета».</p>
                  )}
                </div>
              )}

              <p className="ni-footnote">
                Кроме выбранной папки сборки, DXMod ничего не пишет на диск C:. Сборка устроена как у MO2 —
                MO2 откроет её, если положить его в эту папку.
              </p>
            </section>

            <div className="ni-submit">
              <button className="button primary" type="submit" data-testid="ni-create" disabled={!canCreate}>
                {creating && <LoaderCircle className="ni-spin" size={15} />}
                {creating ? 'Создаю сборку…' : 'Создать сборку'}
              </button>
            </div>
          </form>
        )}
      </div>
    </Modal>
  );
}
