import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Check, FolderOpen, Layers3, Pencil, SlidersHorizontal, X } from "lucide-react";
import { createPortal } from "react-dom";
import { useApp } from "../state/store";
import { api } from "../api";
import type { InstanceSummary } from "../api/contract";
import { BUILD_SUBTITLE_MAX, BUILD_TITLE_MAX } from "../format";
import { TitleBar } from "./Chrome";
import { Dropdown } from "./Dropdown";
import { ProfilesDialog } from "./ProfilesDialog";
import { Petals } from "../effects/Petals";
import portrait from "../assets/brand/mascot-v7.webp";
import branch from "../assets/brand/sakura-branch.webp";

/** The dark stage: title, profile + «Открыть другую сборку…» in the dark heading zone, mascot art, PLAY slot. */
export function Stage({ children, onOpenInstance }: { children?: ReactNode; onOpenInstance: () => void }) {
  const { instance, refreshInstance, run, effects, reduced, glow, game } = useApp();
  const art = useRef<HTMLDivElement>(null);
  const stage = useRef<HTMLElement>(null);
  const pencil = useRef<HTMLButtonElement>(null);
  const [editing, setEditing] = useState(false);
  const [profilesOpen, setProfilesOpen] = useState(false);
  const refocus = useRef(false);
  // The owner's own build name; never the modlist author's name (the primary executable's title).
  const named = Boolean(instance?.buildTitle);
  const title = !instance ? "Добро пожаловать" : instance.buildTitle || "Моя сборка";
  const edition = !instance ? "DORYX MOD MANAGER" : instance.buildSubtitle || instance.activeProfile;
  const length = [...title].length;
  const finishEditing = () => { refocus.current = true; setEditing(false); };
  useEffect(() => {
    if (!editing && refocus.current) { refocus.current = false; pencil.current?.focus(); }
  }, [editing]);
  useEffect(() => { if (!instance) setEditing(false); }, [instance]);
  useEffect(() => {
    const root = stage.current; if (!root || !art.current) return;
    let frame = 0;
    const move = (event: PointerEvent) => {
      if (effects === "off" || reduced || document.hidden) return;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const rect = root.getBoundingClientRect();
        art.current?.style.setProperty("--parallax-x", `${((event.clientX - rect.left) / rect.width - .5) * 12}px`);
        art.current?.style.setProperty("--parallax-y", `${((event.clientY - rect.top) / rect.height - .5) * 8}px`);
      });
    };
    const reset = () => { cancelAnimationFrame(frame); art.current?.style.setProperty("--parallax-x", "0px"); art.current?.style.setProperty("--parallax-y", "0px"); };
    root.addEventListener("pointermove", move); root.addEventListener("pointerleave", reset);
    document.addEventListener("visibilitychange", reset); reset();
    return () => { cancelAnimationFrame(frame); root.removeEventListener("pointermove", move); root.removeEventListener("pointerleave", reset); document.removeEventListener("visibilitychange", reset); };
  }, [effects, reduced]);
  return <aside ref={stage} className={`dark-stage glow-${glow} stage-${game.state}`} aria-label="Сцена запуска">
    <TitleBar />
    <div className="stage-heading"><span className="stage-eyebrow">ВАШ СЛЕДУЮЩИЙ МИР</span>
      {editing && instance ? <BuildNameEditor instance={instance} onDone={finishEditing} /> : <div className="stage-title-block">
        <div className="stage-title-row">
          <h2 key={title} className={length > 30 ? "title-xlong" : length > 18 ? "title-long" : undefined} aria-label={title}><TitleLetters text={title} /></h2>
          {instance && <button ref={pencil} className="build-name-edit" onClick={() => setEditing(true)} aria-label="Переименовать сборку" title="Переименовать сборку"><Pencil size={16} /></button>}
        </div>
        <p className={`stage-edition${instance && !named ? " has-hint" : ""}`}>{edition}</p>
        {instance && !named && <button className="build-name-hint" onClick={() => setEditing(true)}>нажмите ✎, чтобы назвать свою сборку</button>}
      </div>}
      <svg className="title-orbit" viewBox="0 0 450 240" fill="none" aria-hidden="true"><path className="orbit-path" id="stage-orbit" d="M 6 28 C 450 -22 465 126 350 215" pathLength="1" /><circle className="orbit-traveller" r="3" /></svg>
      {instance && <div className="stage-profile"><Dropdown label="Профиль" className="profile-selector stage-dropdown" value={instance.activeProfile} icon={<Layers3 size={17} />} options={instance.profiles.filter(profile => !instance.testProfiles?.includes(profile)).map(profile => ({ value: profile, label: profile }))} onChange={value => void run(async () => { await api.setActiveProfile(value); await refreshInstance(); })} /><button className="open-other-instance stage-profiles-button" onClick={() => setProfilesOpen(true)} aria-label="Профили…" title="Профили: создать, скопировать, переименовать, свои сейвы и INI"><SlidersHorizontal size={16} /></button><button className="open-other-instance" onClick={onOpenInstance} aria-label="Открыть другую сборку…" title="Открыть другую сборку…"><FolderOpen size={16} /><span className="label-long">Открыть другую сборку…</span><span className="label-short">Другая сборка…</span></button></div>}
    </div>
    <div className="stage-art" ref={art} aria-hidden="true"><div className="crescent-layer"><div className="crescent-moon" /></div><div className="mascot-layer"><img className="stage-mascot" src={portrait} alt="" /><div className="hair-shimmer" /></div><img className="stage-branch" src={branch} alt="" /></div>
    <Petals /><div className="stage-bottom-shade" /><div className="stage-launch">{children || <div className="welcome-moon">☾<p>Соберите свой мир.</p></div>}</div>
    <span className="doryx-signature">DoryX</span><span className="stage-corner-star">✦</span>
    {profilesOpen && createPortal(<ProfilesDialog onClose={() => setProfilesOpen(false)} />, document.body)}
  </aside>;
}

/** The title letter by letter (the reveal animation); words stay whole so a long name wraps only at spaces. */
function TitleLetters({ text }: { text: string }) {
  let index = 0;
  const letter = (char: string) => {
    const i = index++;
    return <span className="title-letter" key={i} style={{ "--letter-delay": `${i * 26}ms` } as React.CSSProperties & { "--letter-delay": string }}>{char}</span>;
  };
  return <>{text.split(/(\s+)/).filter(Boolean).map((part, w) => /^\s+$/.test(part)
    ? <span className="title-space" key={`s${w}`}>{" "}</span>
    : <span className={[...part].length > 14 ? "title-word title-word-long" : "title-word"} key={`w${w}`}>{[...part].map(letter)}</span>)}</>;
}

/** Inline rename on the stage: big title + small letter-spaced subtitle, ✓ / ✕; Enter saves, Esc cancels. */
function BuildNameEditor({ instance, onDone }: { instance: InstanceSummary; onDone: () => void }) {
  const { saveBuildName } = useApp();
  const [title, setTitle] = useState(instance.buildTitle ?? "");
  const [subtitle, setSubtitle] = useState(instance.buildSubtitle ?? "");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const titleInput = useRef<HTMLInputElement>(null);
  useEffect(() => { titleInput.current?.focus(); titleInput.current?.select(); }, []);
  const save = async () => {
    if (saving) return;
    setSaving(true);
    setError("");
    try {
      await saveBuildName(title.trim() || null, subtitle.trim() || null);
      onDone();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setSaving(false);
    }
  };
  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); onDone(); }
    else if (event.key === "Enter" && (event.target as HTMLElement).tagName === "INPUT") { event.preventDefault(); void save(); }
  };
  return <div className="build-name-editor" role="group" aria-label="Название сборки" onKeyDown={keys}>
    <input ref={titleInput} className="build-name-title-input" value={title} maxLength={BUILD_TITLE_MAX} disabled={saving} placeholder="Моя сборка" aria-label="Название сборки" spellCheck={false} onChange={e => setTitle(e.target.value)} />
    <div className="build-name-actions">
      <button className="build-name-save" onClick={() => void save()} disabled={saving} aria-label="Сохранить название" title="Сохранить · Enter"><Check size={18} /></button>
      <button className="build-name-cancel" onClick={onDone} disabled={saving} aria-label="Отменить" title="Отменить · Esc"><X size={18} /></button>
    </div>
    <input className="build-name-subtitle-input" value={subtitle} maxLength={BUILD_SUBTITLE_MAX} disabled={saving} placeholder={instance.activeProfile} aria-label="Подзаголовок сборки (пусто — имя профиля)" title="Пусто — показывается имя профиля" spellCheck={false} onChange={e => setSubtitle(e.target.value)} />
    {error && <p className="build-name-error" role="alert">{error}</p>}
  </div>;
}
