import { useEffect, useState } from 'react';
import { LoaderCircle } from 'lucide-react';
import { api } from '../api';
import type { ModPluginFile } from '../api/contract';
import { useApp } from '../state/store';
import { Modal } from './Dialogs';
import '../MoreDialogs3.css';

type Props = {
  modId: number;
  modName: string;
  onClose: () => void;
};

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** MO2 parity part 3 stage 2: «Плагины мода» (MO2 «Optional ESPs»). Written by ChatGPT (brief 59), fixes by the lead. */
export function ModPluginsDialog({ modId, modName, onClose }: Props) {
  const { setToast, refreshMods, refreshPlugins } = useApp();
  const [plugins, setPlugins] = useState<ModPluginFile[]>([]);
  const [loading, setLoading] = useState(true);
  const [movingPath, setMovingPath] = useState<string | null>(null);
  const [error, setError] = useState('');

  useEffect(() => {
    let alive = true;
    setLoading(true);
    setError('');
    api.listModPlugins(modId)
      .then((items) => { if (alive) setPlugins(items); })
      .catch((reason: unknown) => { if (alive) setError(errorText(reason)); })
      .finally(() => { if (alive) setLoading(false); });
    return () => { alive = false; };
  }, [modId]);

  const movePlugin = async (plugin: ModPluginFile, optional: boolean) => {
    if (movingPath) return;
    setMovingPath(plugin.path);
    setError('');
    try {
      const result = await api.setPluginOptional(modId, plugin.path, optional);
      setToast(result.message);
      const updated = await api.listModPlugins(modId);
      setPlugins(updated);
      await Promise.all([refreshMods(), refreshPlugins()]);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setMovingPath(null);
    }
  };

  const inGame = plugins.filter((plugin) => !plugin.optional);
  const optional = plugins.filter((plugin) => plugin.optional);
  const busy = loading || movingPath !== null;

  return (
    <Modal title="Плагины мода" subtitle={modName} onClose={onClose} wide>
      <div className="mp-root" data-testid="mp-root">
        <p className="mp-note">
          Плагины в корне мода попадают в игру. «Необязательные» лежат в папке optional
          внутри мода — игра их не видит. Так делает MO2.
        </p>

        {error && <p className="mp-error" role="alert">{error}</p>}

        {loading && (
          <div className="mp-state" role="status">
            <LoaderCircle className="mp-spin" size={16} /> Загрузка плагинов…
          </div>
        )}

        {!loading && plugins.length === 0 && !error && (
          <p className="mp-empty">В этом моде нет плагинов</p>
        )}

        {!loading && inGame.length > 0 && (
          <section className="mp-group">
            <h3>В игре <span>{inGame.length}</span></h3>
            <div className="mp-list">
              {inGame.map((plugin) => (
                <div className="mp-item" key={plugin.path} data-testid="mp-item" data-path={plugin.path}>
                  <div className="mp-info">
                    <strong className="mp-name">{plugin.name}</strong>
                    <span className={`mp-status ${plugin.active === null ? 'mp-status--unknown' : plugin.active ? 'mp-status--on' : 'mp-status--off'}`}>
                      {plugin.active === null ? 'статус неизвестен' : plugin.active ? 'включён' : 'выключен'}
                    </span>
                  </div>
                  <button className="small-button" type="button" data-testid="mp-move"
                    disabled={busy} aria-label={`Сделать ${plugin.name} необязательным`}
                    onClick={() => void movePlugin(plugin, true)}>
                    Сделать необязательным
                  </button>
                </div>
              ))}
            </div>
          </section>
        )}

        {!loading && optional.length > 0 && (
          <section className="mp-group">
            <h3>Необязательные <span>{optional.length}</span></h3>
            <div className="mp-list">
              {optional.map((plugin) => (
                <div className="mp-item" key={plugin.path} data-testid="mp-item" data-path={plugin.path}>
                  <div className="mp-info">
                    <strong className="mp-name">{plugin.name}</strong>
                    <span className="mp-path">{plugin.path}</span>
                  </div>
                  <button className="small-button" type="button" data-testid="mp-move"
                    disabled={busy} aria-label={`Вернуть ${plugin.name} в игру`}
                    onClick={() => void movePlugin(plugin, false)}>
                    Вернуть в игру
                  </button>
                </div>
              ))}
            </div>
          </section>
        )}

        {movingPath && (
          <div className="mp-state" role="status">
            <LoaderCircle className="mp-spin" size={16} /> Перемещение плагина…
          </div>
        )}
      </div>
    </Modal>
  );
}
