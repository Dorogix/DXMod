import { useEffect, useState } from "react";
import {
  SlidersHorizontal,
  Sparkles,
} from "lucide-react";
import type { Tab } from "../components/Chrome";
import { useApp, type UiScale, type EffectsLevel } from "../state/store";
import { PreflightModeSelector } from "../components/Preflight";
import { apiMode } from "../api";
import { BUILD_SUBTITLE_MAX, BUILD_TITLE_MAX } from "../format";
import { AutoSectionsSettingsCard } from "../components/InstallDetails";
import { RegenSettingsCard } from '../components/Regen';
import { NexusSettingsCard } from '../components/NexusSettings';
import { IniScreen } from './Ini';
import type { IniTarget } from '../state/iniNavigation';
import { ArchivesScreen } from './Archives';
import type { ArchiveTarget } from '../state/archiveNavigation';

export { ToolsScreen } from "./Tools";

export function SettingsScreen() {
  const {
    effects,
    setEffects,
    reduced,
    setReduced,
    uiScale,
    setUiScale,
    theme,
    setTheme,
    glow,
    setGlow,
  } = useApp();
  return (
    <section className="screen-panel settings-screen">
      <div className="screen-heading">
        <div>
          <span className="eyebrow">ВАШ DXMOD</span>
          <h2>Настройки</h2>
        </div>
        <SlidersHorizontal size={30} strokeWidth={1} />
      </div>
      <BuildNameSettingsCard />
      <div className="settings-card glass pf-mode-settings"><PreflightModeSelector /></div>
      <RegenSettingsCard />
      <NexusSettingsCard />
      <div className="settings-card glass">
        <h3>Масштаб интерфейса</h3>
        <p>Авто увеличивает интерфейс вместе с окном от 100% до 150%.</p>
        <div className="effects-options" aria-label="Масштаб интерфейса">
          {(["auto", "100", "115", "130", "150"] as UiScale[]).map((value) => (
            <button
              key={value}
              aria-pressed={uiScale === value}
              className={uiScale === value ? "chosen" : ""}
              onClick={() => setUiScale(value)}
            >
              {value === "auto" ? "Авто" : `${value}%`}
            </button>
          ))}
        </div>
      </div>
      <div className="settings-card glass">
        <h3>Тема</h3>
        <div className="effects-options" aria-label="Тема">
          <button
            aria-pressed={theme === "light"}
            className={theme === "light" ? "chosen" : ""}
            onClick={() => setTheme("light")}
          >
            Светлая
          </button>
          <button
            aria-pressed={theme === "dark"}
            className={theme === "dark" ? "chosen" : ""}
            onClick={() => setTheme("dark")}
          >
            Тёмная
          </button>
        </div>
      </div>
      <div className="settings-card glass">
        <h3>Свечение</h3>
        <p>Мягкий лунный свет на тёмной сцене.</p>
        <div className="effects-options" aria-label="Свечение">
          {(["soft", "bright"] as const).map((value, i) => (
            <button
              key={value}
              aria-pressed={glow === value}
              className={glow === value ? "chosen" : ""}
              onClick={() => setGlow(value)}
            >
              {["Мягкое", "Яркое"][i]}
            </button>
          ))}
        </div>
      </div>
      <div className="settings-card glass">
        <div>
          <Sparkles size={23} />
          <h3>Эффекты</h3>
        </div>
        <p>Сакура, параллакс, орбита и анимации рабочей области.</p>
        <div className="effects-options">
          {(["max", "off"] as EffectsLevel[]).map(
            (value, i) => (
              <button
                key={value}
                className={effects === value ? "chosen" : ""}
                aria-pressed={effects === value}
                onClick={() => setEffects(value)}
              >
                {["Включены", "Выключены"][i]}
              </button>
            ),
          )}
        </div>
        <label className="motion-setting">
          <span>
            <b>Уменьшить движение</b>
            <small>Отключить анимации окружения и интерфейса</small>
          </span>
          <input
            type="checkbox"
            role="switch"
            aria-label="Уменьшить движение"
            checked={reduced}
            onChange={(e) => setReduced(e.target.checked)}
          />
        </label>
        <div className="settings-foot">
          ✦ Эффекты приостанавливаются при скрытом окне и учитывают настройки движения системы.
        </div>
      </div>
      <div className="settings-card glass">
        <h3>Подключение к ядру</h3>
        <p>
          {apiMode === "core" ? "Ядро DXMod · изменения пишутся в подключённую сборку." : "Демонстрационный API · данные модов и порядок плагинов из сборки владельца."}
        </p>
        {apiMode === "mock" && <span className="api-badge">DxApi / {apiMode}</span>}
      </div>
      <AutoSectionsSettingsCard />
    </section>
  );
}
/** «Название сборки»: the owner's own build name for the stage (DXMod settings, per instance). */
function BuildNameSettingsCard() {
  const { instance, saveBuildName } = useApp();
  const [title, setTitle] = useState(instance?.buildTitle ?? "");
  const [subtitle, setSubtitle] = useState(instance?.buildSubtitle ?? "");
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<{ error: boolean; text: string } | null>(null);
  // Follow the stage (inline rename) and instance switches.
  useEffect(() => {
    setTitle(instance?.buildTitle ?? "");
    setSubtitle(instance?.buildSubtitle ?? "");
  }, [instance?.path, instance?.buildTitle, instance?.buildSubtitle]);
  const unchanged =
    title.trim() === (instance?.buildTitle ?? "") &&
    (title.trim() ? subtitle.trim() === (instance?.buildSubtitle ?? "") : true);
  const apply = async (nextTitle: string | null, nextSubtitle: string | null, done: string) => {
    setBusy(true);
    setStatus(null);
    try {
      await saveBuildName(nextTitle, nextSubtitle);
      setStatus({ error: false, text: done });
    } catch (e) {
      setStatus({ error: true, text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="settings-card glass build-name-settings">
      <h3>Название сборки</h3>
      <p>
        Имя вашей сборки на тёмной сцене. Хранится в настройках DXMod, файлы
        сборки MO2 не меняются.
      </p>
      {instance ? (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void apply(title.trim() || null, subtitle.trim() || null, title.trim() ? "Название сохранено" : "Название сброшено");
          }}
        >
          <fieldset disabled={busy}>
            <label className="build-name-field">
              <span>Название</span>
              <input
                value={title}
                maxLength={BUILD_TITLE_MAX}
                placeholder="Моя сборка"
                spellCheck={false}
                onChange={(e) => { setStatus(null); setTitle(e.target.value); }}
              />
            </label>
            <label className="build-name-field">
              <span>Подзаголовок</span>
              <input
                value={subtitle}
                maxLength={BUILD_SUBTITLE_MAX}
                placeholder={instance.activeProfile}
                spellCheck={false}
                onChange={(e) => { setStatus(null); setSubtitle(e.target.value); }}
              />
              <small>Пусто — показывается имя профиля.</small>
            </label>
            <div className="build-name-buttons">
              <button type="submit" className="button primary" disabled={unchanged}>
                Сохранить
              </button>
              <button
                type="button"
                className="button"
                disabled={!instance.buildTitle}
                title="Вернуть «Моя сборка» и имя профиля"
                onClick={() => void apply(null, null, "Название сброшено")}
              >
                Сбросить
              </button>
            </div>
          </fieldset>
          {status && (
            <p className={`build-name-status${status.error ? " error" : ""}`} role={status.error ? "alert" : "status"}>
              {status.text}
            </p>
          )}
        </form>
      ) : (
        <p>Откройте сборку, чтобы дать ей своё имя.</p>
      )}
    </div>
  );
}
export function SecondaryScreen({ tab, iniTarget, archiveTarget, onArchiveData, onArchiveMod }: { tab: Tab; iniTarget?: IniTarget | null; archiveTarget?: ArchiveTarget | null; onArchiveData?: (path: string) => void; onArchiveMod?: (id: number) => void }) {
  if (tab === "INI") return <IniScreen target={iniTarget} />;
  if (tab === 'BSA/BA2') return <ArchivesScreen target={archiveTarget} onData={onArchiveData} onShowMod={onArchiveMod} />;
  // Every other tab has its own screen in App.tsx.
  return null;
}
