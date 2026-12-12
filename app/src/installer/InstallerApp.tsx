import "./installer.css";
import { useCallback, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import {
  ArrowLeft, ArrowRight, Check, Files, FolderOpen, HardDrive, LayoutGrid, Link2, ListChecks, LoaderCircle, Lock, Minus,
  Monitor, PackageOpen, Play, RotateCcw, Rocket, ShieldCheck, Trash2, TriangleAlert, Undo2, X,
} from "lucide-react";
import mark from "../assets/logo/dxmod-icon-1024.png";
import { setup } from "./api";
import type { DirCheck, SetupInfo, SetupProgress, SetupStage, UninstallResult } from "./contract";
import { files, num, percent, plural, size } from "./format";
import type { AirEngine } from "./particles";
import { Btn, Extruded, Option, Rail, Seal, type RailStep, type TitlePart } from "./parts";
import { Scene } from "./Scene";

// DXMod-Setup.exe — the window (docs\notes\installer-design.md). A dark DoryX stage (heroine, moon, sakura, living
// air) with one glass card in front that walks through the steps:
//   install / update: «Привет» → «Куда» → «Что ещё» → «Устанавливаем» → «Готово» | «Ошибка» | «Отменено»;
//   uninstall:        «Удалить DXMod?» → «Удаляем» → «DXMod удалён» | «Ошибка».
// Keyboard: Enter — the step's main action, Esc — back / close (during copying it asks first).

type Screen =
  | { kind: "loading" }
  | { kind: "boot-failed"; error: string }
  | { kind: "welcome" }
  | { kind: "where" }
  | { kind: "extras" }
  | { kind: "progress" }
  | { kind: "done" }
  | { kind: "failed"; error: string }
  | { kind: "cancelled" }
  | { kind: "un-confirm" }
  | { kind: "un-progress" }
  | { kind: "un-done"; result: UninstallResult }
  | { kind: "un-failed"; error: string };

type Kind = Screen["kind"];
type Var = CSSProperties & Record<`--${string}`, string | number>;

/** A folder path that wraps after «\» (never in the middle of a folder name). */
function PathText({ path }: { path: string }) {
  const parts = path.split("\\");
  return <>{parts.map((part, i) => <span key={i}>{part}{i < parts.length - 1 && <>\<wbr /></>}</span>)}</>;
}

const errText = (e: unknown): string =>
  e instanceof Error ? e.message : typeof e === "string" && e.trim() ? e : "Что-то пошло не так.";

const STAGE_ORDER: SetupStage[] = ["preparing", "copying", "shortcuts", "registering", "done"];
const STAGES: { stage: SetupStage; label: string; icon: ReactNode }[] = [
  { stage: "preparing", label: "Подготовка", icon: <PackageOpen size={15} /> },
  { stage: "copying", label: "Файлы", icon: <Files size={15} /> },
  { stage: "shortcuts", label: "Ярлыки", icon: <Link2 size={15} /> },
  { stage: "registering", label: "Регистрация", icon: <ListChecks size={15} /> },
];

function railFor(mode: SetupInfo["mode"]): RailStep[] {
  if (mode === "uninstall") return [{ key: "a", label: "Удаление" }, { key: "b", label: "Удаляем" }, { key: "c", label: "Готово" }];
  return [
    { key: "a", label: "Привет" }, { key: "b", label: "Куда" }, { key: "c", label: "Что ещё" },
    { key: "d", label: mode === "update" ? "Обновление" : "Установка" }, { key: "e", label: "Готово" },
  ];
}

function railIndex(kind: Kind): number {
  switch (kind) {
    case "welcome": case "un-confirm": case "loading": case "boot-failed": return 0;
    case "where": case "un-progress": return 1;
    case "extras": case "un-done": case "un-failed": return 2;
    case "progress": case "failed": case "cancelled": return 3;
    case "done": return 4;
  }
}

function useReducedMotion(): boolean {
  const query = "(prefers-reduced-motion: reduce)";
  const [reduced, setReduced] = useState(() => typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia(query).matches);
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const mq = window.matchMedia(query);
    const on = () => setReduced(mq.matches);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);
  return reduced;
}

export function InstallerApp() {
  const reduced = useReducedMotion();
  const root = useRef<HTMLDivElement>(null);
  const engine = useRef<AirEngine | null>(null);
  const heading = useRef<HTMLElement>(null);
  const seal = useRef<HTMLDivElement>(null);
  const barHead = useRef<HTMLSpanElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const keepGoing = useRef<HTMLButtonElement>(null);

  const [info, setInfo] = useState<SetupInfo | null>(null);
  const [screen, setScreen] = useState<Screen>({ kind: "loading" });
  const screenKind = useRef<Kind>("loading");
  screenKind.current = screen.kind;

  // «Куда»
  const [dir, setDir] = useState("");
  const [check, setCheck] = useState<DirCheck | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [picking, setPicking] = useState(false);
  const checkSeq = useRef(0);

  // «Что ещё»
  const [desktopShortcut, setDesktopShortcut] = useState(true);
  const [startMenuShortcut, setStartMenuShortcut] = useState(true);
  const [launchAfter, setLaunchAfter] = useState(true);

  // «Устанавливаем» / «Готово»
  const [progress, setProgress] = useState<SetupProgress | null>(null);
  const [recent, setRecent] = useState<string[]>([]);
  const [target, setTarget] = useState("");
  const [cancelling, setCancelling] = useState(false);
  const [confirmClose, setConfirmClose] = useState(false);
  const closing = useRef(false);
  const [countdown, setCountdown] = useState<number | null>(null);
  const [launching, setLaunching] = useState(false);
  const [launchError, setLaunchError] = useState<string | null>(null);

  // uninstall
  const [keepData, setKeepData] = useState(true);

  const mode = info?.mode ?? "install";
  const update = mode === "update";
  const installedDir = info?.installed?.dir ?? info?.defaultDir ?? "";

  // ── start ───────────────────────────────────────────────────────────────────────────────────────────────────────
  useEffect(() => {
    let alive = true;
    setup.getInfo().then(i => {
      if (!alive) return;
      setInfo(i);
      setDir(i.mode === "install" ? i.defaultDir : i.installed?.dir ?? i.defaultDir);
      setScreen(i.mode === "uninstall" ? { kind: "un-confirm" } : { kind: "welcome" });
    }, e => { if (alive) setScreen({ kind: "boot-failed", error: errText(e) }); });
    return () => { alive = false; };
  }, []);

  // ── progress from the core ──────────────────────────────────────────────────────────────────────────────────────
  useEffect(() => setup.onProgress(p => {
    if (screenKind.current !== "progress") return;
    setProgress(p);
    const file = p.current;
    if (p.stage === "copying" && file) setRecent(list => (list[list.length - 1] === file ? list : [...list, file].slice(-4)));
    if (p.stage === "done") setScreen({ kind: "done" });
    else if (p.stage === "failed") setScreen({ kind: "failed", error: p.error || "Установка не удалась, папка возвращена как была." });
    else if (p.stage === "cancelled") {
      if (closing.current) void setup.window.close();
      else setScreen({ kind: "cancelled" });
    }
  }), []);

  // ── «Куда»: check the folder as it is typed (with a pause) ─────────────────────────────────────────────────────
  const runCheck = useCallback(async (value: string): Promise<DirCheck | null> => {
    const id = ++checkSeq.current;
    if (!value.trim()) { setCheck(null); setChecking(false); setCheckError(null); return null; }
    setChecking(true); setCheckError(null);
    try {
      const result = await setup.checkDir(value);
      if (id !== checkSeq.current) return null;
      setCheck(result); setChecking(false);
      return result;
    } catch (e) {
      if (id === checkSeq.current) { setCheck(null); setCheckError(errText(e)); setChecking(false); }
      return null;
    }
  }, []);
  useEffect(() => {
    if (screen.kind !== "where") return;
    const timer = setTimeout(() => { void runCheck(dir); }, 380);
    return () => clearTimeout(timer);
  }, [dir, screen.kind, runCheck]);

  const typeDir = (value: string) => { setDir(value); setChecking(Boolean(value.trim())); };
  const pick = async () => {
    if (picking) return;
    setPicking(true);
    try {
      const chosen = await setup.pickDir(dir.trim() || info?.defaultDir || "");
      if (chosen) typeDir(chosen);
    } catch (e) { setCheckError(errText(e)); }
    finally { setPicking(false); }
  };

  const dirReady = Boolean(check && check.ok && !check.running && !checking && !checkError && dir.trim());
  const goExtras = async () => {
    const result = checking || !check ? await runCheck(dir) : check;
    if (result && result.ok && !result.running) setScreen({ kind: "extras" });
  };

  // ── install ─────────────────────────────────────────────────────────────────────────────────────────────────────
  const startInstall = async () => {
    if (!info || !check) return;
    const where = check.dir || dir.trim();
    setTarget(where);
    setRecent([]);
    setCancelling(false); setLaunchError(null); setLaunching(false);
    setProgress({ stage: "preparing", filesDone: 0, filesTotal: info.files, bytesDone: 0, bytesTotal: info.payloadBytes, current: null, error: null });
    screenKind.current = "progress";
    setScreen({ kind: "progress" });
    try {
      await setup.install({ dir: where, desktopShortcut, startMenuShortcut, launchAfter });
    } catch (e) {
      if (screenKind.current === "progress") setScreen({ kind: "failed", error: errText(e) });
    }
  };
  const cancelInstall = async () => {
    if (cancelling) return;
    setCancelling(true);
    try { await setup.cancel(); } catch { setCancelling(false); }
  };
  const retry = () => { setProgress(null); setCheck(null); setScreen({ kind: "where" }); };

  // ── «Готово»: launch now or after the countdown ─────────────────────────────────────────────────────────────────
  const launchAndClose = useCallback(async () => {
    setLaunching(true); setLaunchError(null); setCountdown(null);
    try {
      await setup.launch();
      await setup.window.close();
    } catch (e) {
      setLaunchError(`Не удалось запустить DXMod: ${errText(e)}`);
    } finally { setLaunching(false); }
  }, []);
  useEffect(() => {
    if (screen.kind === "done" && launchAfter) setCountdown(3); else setCountdown(null);
    // armed once, when «Готово» appears; later ticks of «Запустить после» do not matter any more
  }, [screen.kind]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (countdown === null) return;
    if (countdown <= 0) { void launchAndClose(); return; }
    const timer = setTimeout(() => setCountdown(c => (c === null ? null : c - 1)), 1000);
    return () => clearTimeout(timer);
  }, [countdown, launchAndClose]);

  // ── uninstall ───────────────────────────────────────────────────────────────────────────────────────────────────
  const startUninstall = async () => {
    setScreen({ kind: "un-progress" });
    try {
      const result = await setup.uninstall({ keepData });
      setScreen({ kind: "un-done", result });
    } catch (e) { setScreen({ kind: "un-failed", error: errText(e) }); }
  };

  // ── window buttons ──────────────────────────────────────────────────────────────────────────────────────────────
  const copying = screen.kind === "progress" && progress?.stage === "copying";
  const closeLocked = (screen.kind === "progress" && !copying) || screen.kind === "un-progress" || launching;
  const requestClose = () => {
    if (copying) { setConfirmClose(true); return; }
    if (closeLocked) return;
    void setup.window.close();
  };
  const closeAndCancel = async () => {
    closing.current = true;
    setConfirmClose(false);
    try { await setup.cancel(); } catch { /* the outcome comes through progress */ }
    window.setTimeout(() => { void setup.window.close(); }, 8000);
  };
  useEffect(() => { if (confirmClose && !copying && !closing.current) setConfirmClose(false); }, [confirmClose, copying]);
  useEffect(() => { if (confirmClose) keepGoing.current?.focus(); }, [confirmClose]);

  // ── focus, effects, keyboard ────────────────────────────────────────────────────────────────────────────────────
  useEffect(() => {
    if (screen.kind === "loading") return;
    const frame = requestAnimationFrame(() => heading.current?.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(frame);
  }, [screen.kind]);

  const spark = useCallback((x: number, y: number) => engine.current?.burst(x, y, "spark"), []);
  useEffect(() => {
    if (screen.kind !== "done" && screen.kind !== "un-done") return;
    const timer = setTimeout(() => {
      const r = seal.current?.getBoundingClientRect();
      if (r) engine.current?.burst(r.left + r.width / 2, r.top + r.height / 2, screen.kind === "done" ? "celebrate" : "dust");
    }, 280);
    return () => clearTimeout(timer);
  }, [screen.kind]);
  useEffect(() => {
    if (!copying || !progress?.filesDone) return;
    const r = barHead.current?.getBoundingClientRect();
    if (r) engine.current?.burst(r.left + r.width / 2, r.top + r.height / 2, "spark");
  }, [copying, progress?.filesDone]);

  const pct = !progress ? 0 : progress.stage === "preparing" ? 0 : progress.stage === "copying" ? percent(progress.bytesDone, progress.bytesTotal) : 100;
  const heat = screen.kind === "progress" ? 0.25 + (pct / 100) * 0.75 : screen.kind === "done" ? 0.5 : 0.15;
  useEffect(() => {
    if (engine.current) engine.current.mood = { heat, dust: screen.kind === "done" ? 1 : 0.6 };
  }, [heat, screen.kind]);

  useEffect(() => {
    const el = root.current; if (!el) return;
    const reset = () => { el.style.setProperty("--px", "0"); el.style.setProperty("--py", "0"); if (engine.current) engine.current.pointer = { x: 0, y: 0 }; };
    reset();
    if (reduced) return;
    let frame = 0;
    const move = (event: PointerEvent) => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const r = el.getBoundingClientRect();
        const x = Math.max(-1, Math.min(1, ((event.clientX - r.left) / r.width) * 2 - 1));
        const y = Math.max(-1, Math.min(1, ((event.clientY - r.top) / r.height) * 2 - 1));
        el.style.setProperty("--px", x.toFixed(3)); el.style.setProperty("--py", y.toFixed(3));
        if (engine.current) engine.current.pointer = { x, y };
      });
    };
    el.addEventListener("pointermove", move); el.addEventListener("pointerleave", reset);
    return () => { cancelAnimationFrame(frame); el.removeEventListener("pointermove", move); el.removeEventListener("pointerleave", reset); };
  }, [reduced]);

  /** The step's main action (Enter) and its way out (Esc); refreshed every render so it sees the current state. */
  const keys = useRef<{ enter: () => void; escape: () => void }>({ enter: () => {}, escape: () => {} });
  keys.current = {
    enter: () => {
      switch (screen.kind) {
        case "welcome": setScreen({ kind: "where" }); break;
        case "where": void goExtras(); break;
        case "extras": if (dirReady) void startInstall(); break;
        case "done": if (!launching) void launchAndClose(); break;
        case "failed": case "cancelled": retry(); break;
        case "un-confirm": void startUninstall(); break;
        case "un-failed": setScreen({ kind: "un-confirm" }); break;
        case "un-done": case "boot-failed": void setup.window.close(); break;
        default: break;
      }
    },
    escape: () => {
      if (confirmClose) { setConfirmClose(false); closeButton.current?.focus(); return; }
      switch (screen.kind) {
        case "where": setScreen({ kind: "welcome" }); break;
        case "extras": setScreen({ kind: "where" }); break;
        case "progress": if (copying) setConfirmClose(true); break;
        case "done": if (countdown !== null) setCountdown(null); else requestClose(); break;
        case "un-progress": case "loading": break;
        default: requestClose();
      }
    },
  };
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.repeat) return;
      const modal = document.querySelector(".ix-modal");
      const t = event.target as HTMLElement | null;
      const tag = t?.tagName ?? "";
      if (event.key === "Enter") {
        if (modal || tag === "BUTTON" || tag === "A" || tag === "TEXTAREA" || tag === "SELECT") return;
        event.preventDefault();
        keys.current.enter();
      } else if (event.key === "Escape") {
        event.preventDefault();
        keys.current.escape();
      } else if (event.key === "Tab" && modal) {
        const buttons = Array.from(modal.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
        if (!buttons.length) return;
        const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
        event.preventDefault();
        buttons[(at + (event.shiftKey ? -1 : 1) + buttons.length) % buttons.length].focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // ── view ────────────────────────────────────────────────────────────────────────────────────────────────────────
  const rail = railFor(mode);
  const title = mode === "uninstall" ? "Удаление DXMod" : update ? "Обновление DXMod" : "Установка DXMod";
  const version = info?.version ?? "";

  const stageIndex = progress ? STAGE_ORDER.indexOf(progress.stage) : 0;
  const stageText = !progress ? "" :
    progress.stage === "preparing" ? "Готовим папку…" :
    progress.stage === "copying" ? `Файл ${num(progress.filesDone)} из ${num(progress.filesTotal)}` :
    progress.stage === "shortcuts" ? (desktopShortcut || startMenuShortcut ? "Создаём ярлыки…" : "Ярлыки не нужны — идём дальше…") :
    progress.stage === "registering" ? "Добавляем DXMod в список программ Windows…" : "";

  const footer = (children: ReactNode) => <footer className="ix-foot">{children}</footer>;
  const bigHeading = (parts: TitlePart[]) => <Extruded ref={heading} tag="h2" parts={parts} />;

  let body: ReactNode = null;
  switch (screen.kind) {
    case "loading":
      body = <div className="ix-loading" role="status"><LoaderCircle className="ix-spin" size={26} /><span>Готовим установщик…</span></div>;
      break;

    case "boot-failed":
      body = <>
        <div className="ix-result"><Seal ref={seal} kind="error"><TriangleAlert size={34} /></Seal></div>
        {bigHeading([{ text: "Ошибка" }])}
        <p className="ix-alert ix-selectable" role="alert">{screen.error}</p>
        {footer(<Btn kind="glass" onClick={() => void setup.window.close()} icon={<X size={17} />}>Закрыть</Btn>)}
      </>;
      break;

    case "welcome":
      body = <>
        <p className="ix-eyebrow">DoryX<b>✦</b>Mod Manager</p>
        <div className="ix-hero-title">
          <Extruded ref={heading} tag="h1" parts={[{ text: "D" }, { text: "X", accent: true }, { text: "Mod" }]} />
          <span className="ix-chip" data-testid="ix-version">{update && info?.installed ? <>{info.installed.version}<ArrowRight size={12} aria-hidden="true" /><span className="ix-sr"> до </span>{version}</> : <>версия {version}</>}</span>
        </div>
        <p className="ix-lead">Менеджер модов Skyrim нового поколения — ваш мир, ваш порядок.</p>
        {update && info?.installed && <p className="ix-plate" data-testid="ix-found"><Rocket size={17} aria-hidden="true" /><span>Найден DXMod {info.installed.version} в <b className="ix-path ix-selectable"><PathText path={info.installed.dir} /></b><small>Настройки (dxmod-data) останутся как есть.</small></span></p>}
        <dl className="ix-facts">
          <div><dt>Размер</dt><dd data-testid="ix-size">{size(info?.payloadBytes ?? 0)}</dd></div>
          <div><dt>Файлов</dt><dd>{num(info?.files ?? 0)}</dd></div>
          <div><dt>Админ-права</dt><dd>не нужны</dd></div>
        </dl>
        {footer(<Btn kind="primary" data-testid="ix-next" onSpark={spark} onClick={() => setScreen({ kind: "where" })} icon={update ? <Rocket size={17} /> : <ArrowRight size={17} />}>{update ? `Обновить до ${version}` : "Установить"}</Btn>)}
      </>;
      break;

    case "where": {
      const problem = checkError ?? (check && !checking ? check.problem : null);
      const running = Boolean(check && !checking && check.running);
      const warning = check && !checking && !problem && !running ? check.warning : null;
      const lack = check ? check.needBytes > check.freeBytes : false;
      const share = check && check.freeBytes > 0 ? Math.max(0.025, Math.min(1, check.needBytes / check.freeBytes)) : 1;
      body = <>
        {bigHeading([{ text: update ? "Папка DXMod" : "Куда установить" }])}
        {update
          ? <p className="ix-plate ix-plate-lock" data-testid="ix-dir-fixed"><Lock size={17} aria-hidden="true" /><span>DXMod обновится там же, где стоит сейчас:<b className="ix-path ix-selectable"><PathText path={installedDir} /></b></span></p>
          : <div className="ix-field-row">
            <label className="ix-label" htmlFor="ix-dir">Папка установки</label>
            <div className="ix-field">
              <FolderOpen size={17} aria-hidden="true" />
              <input id="ix-dir" data-testid="ix-dir" value={dir} spellCheck={false} autoComplete="off" onChange={e => typeDir(e.target.value)} aria-describedby="ix-dir-status" aria-invalid={Boolean(problem || running) || undefined} />
              <Btn kind="glass" className="ix-pick" data-testid="ix-pick" onClick={() => void pick()} disabled={picking} icon={picking ? <LoaderCircle className="ix-spin" size={16} /> : undefined}>Выбрать…</Btn>
            </div>
          </div>}
        <div className="ix-status" id="ix-dir-status" aria-live="polite">
          {!dir.trim() && !update ? <p className="ix-note ix-note-problem" role="alert" data-testid="ix-problem"><TriangleAlert size={17} aria-hidden="true" />Укажите папку для установки.</p>
            : checking ? <p className="ix-note ix-note-wait"><LoaderCircle className="ix-spin" size={16} aria-hidden="true" />Проверяем папку…</p>
            : problem ? <p className="ix-note ix-note-problem ix-selectable" role="alert" data-testid="ix-problem"><TriangleAlert size={17} aria-hidden="true" />{problem}</p>
            : running ? <div className="ix-note ix-note-problem" role="alert" data-testid="ix-running"><TriangleAlert size={17} aria-hidden="true" /><span>Закройте DXMod — он сейчас запущен из этой папки. <button type="button" className="ix-link" onClick={() => void runCheck(dir)}>Проверить снова</button></span></div>
            : warning ? <p className="ix-note ix-note-warn" data-testid="ix-warning"><TriangleAlert size={17} aria-hidden="true" />{warning}</p>
            : check ? <p className="ix-note ix-note-ok" data-testid="ix-ok"><Check size={17} aria-hidden="true" />Папка подходит.</p>
            : null}
        </div>
        {check && !checking && (update || dir.trim()) && <div className={`ix-disk${lack ? " lack" : ""}`} data-testid="ix-disk" style={{ "--share": share } as Var}>
          <HardDrive size={18} aria-hidden="true" />
          <dl>
            <div><dt>Диск</dt><dd>{check.drive}</dd></div>
            <div><dt>Свободно</dt><dd>{size(check.freeBytes)}</dd></div>
            <div title="Файлы программы и запас для настроек и кэша окна"><dt>Нужно с запасом</dt><dd>{size(check.needBytes)}</dd></div>
          </dl>
          <span className="ix-disk-bar" aria-hidden="true"><i /></span>
        </div>}
        {footer(<>
          <Btn kind="ghost" onClick={() => setScreen({ kind: "welcome" })} icon={<ArrowLeft size={16} />}>Назад</Btn>
          <Btn kind="primary" data-testid="ix-next" onSpark={spark} disabled={!dirReady} onClick={() => void goExtras()} icon={<ArrowRight size={17} />}>Далее</Btn>
        </>)}
      </>;
      break;
    }

    case "extras":
      body = <>
        {bigHeading([{ text: "Что ещё" }])}
        <p className="ix-sub">Пара мелочей — всё можно поменять и потом.</p>
        <div className="ix-opts" role="group" aria-label="Дополнительно">
          <Option testId="ix-opt-desktop" icon={<Monitor size={18} />} title="Ярлык на рабочем столе" note="DXMod всегда под рукой" checked={desktopShortcut} onChange={setDesktopShortcut} />
          <Option testId="ix-opt-start" icon={<LayoutGrid size={18} />} title="Ярлык в меню «Пуск»" note="Найдётся поиском Windows" checked={startMenuShortcut} onChange={setStartMenuShortcut} />
          <Option testId="ix-opt-launch" icon={<Play size={18} />} title="Запустить DXMod после установки" note="Откроется сам, когда всё будет готово" checked={launchAfter} onChange={setLaunchAfter} />
        </div>
        <p className="ix-summary"><FolderOpen size={15} aria-hidden="true" /><span className="ix-path ix-selectable" title={check?.dir ?? dir}>{check?.dir ?? dir}</span><b>{size(info?.payloadBytes ?? 0)}</b></p>
        {footer(<>
          <Btn kind="ghost" onClick={() => setScreen({ kind: "where" })} icon={<ArrowLeft size={16} />}>Назад</Btn>
          <Btn kind="primary" data-testid="ix-install" onSpark={spark} disabled={!dirReady} onClick={() => void startInstall()} icon={update ? <Rocket size={17} /> : <Check size={17} />}>{update ? "Обновить" : "Установить"}</Btn>
        </>)}
      </>;
      break;

    case "progress":
      body = <>
        {bigHeading([{ text: update ? "Обновляем" : "Устанавливаем" }])}
        <ol className="ix-stages" aria-label="Стадии">
          {STAGES.map((s, i) => <li key={s.stage} className={i < stageIndex ? "done" : i === stageIndex ? "now" : "ahead"} aria-current={i === stageIndex ? "step" : undefined}>
            <span className="ix-stage-icon" aria-hidden="true">{i < stageIndex ? <Check size={14} strokeWidth={3} /> : s.icon}</span>
            <span className="ix-stage-label">{s.label}</span>
          </li>)}
        </ol>
        <div className="ix-meter">
          <div className="ix-pct-box" aria-hidden="true"><Extruded tag="div" fly={false} className="ix-pct" parts={[{ text: String(pct) }]} /><span className="ix-pct-sign">%</span></div>
          <div className="ix-meter-text">
            <span data-testid="ix-stage-text">{stageText}</span>
            <small>{progress ? `${size(progress.bytesDone)} из ${size(progress.bytesTotal)}` : ""}</small>
          </div>
        </div>
        <div className="ix-bar" role="progressbar" data-testid="ix-bar" aria-label={update ? "Ход обновления" : "Ход установки"} aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct} aria-valuetext={`${pct} %. ${stageText}`} style={{ "--v": pct / 100 } as Var}>
          <span className="ix-bar-fill" />
          <span className="ix-bar-head" ref={barHead}><i /><i /><i /><i /><i /></span>
        </div>
        <ul className="ix-log" aria-label="Файлы">
          {recent.map((file, i) => {
            const now = copying && i === recent.length - 1;
            return <li key={`${i}-${file}`} className={now ? "now" : "done"} style={{ "--age": recent.length - 1 - i } as Var} data-testid={now ? "ix-current" : undefined}>
              {now ? <LoaderCircle className="ix-spin" size={13} aria-hidden="true" /> : <Check size={13} strokeWidth={3} aria-hidden="true" />}
              <span className="ix-selectable" title={file}>{file}</span>
            </li>;
          })}
        </ul>
        {footer(copying
          ? <Btn kind="glass" data-testid="ix-cancel" onClick={() => void cancelInstall()} disabled={cancelling} icon={cancelling ? <LoaderCircle className="ix-spin" size={16} /> : <X size={16} />}>{cancelling ? "Отменяем…" : "Отменить"}</Btn>
          : <span className="ix-foot-note">{progress?.stage === "preparing" ? "Сейчас начнём копировать файлы" : "Осталось несколько секунд"}</span>)}
      </>;
      break;

    case "done":
      body = <>
        <div className="ix-result">
          <Seal ref={seal} kind="done"><Check size={40} strokeWidth={3} /></Seal>
          {countdown !== null && <svg className="ix-countdown" viewBox="0 0 120 120" aria-hidden="true"><circle cx="60" cy="60" r="56" /></svg>}
          <span className="ix-flare" aria-hidden="true" />
        </div>
        {bigHeading([{ text: "Готово" }])}
        <p className="ix-lead" data-testid="ix-done-text">{update ? `DXMod обновлён до ${version} в ` : "DXMod установлен в "}<b className="ix-path ix-selectable"><PathText path={target} /></b></p>
        {launchError && <p className="ix-alert ix-selectable" role="alert">{launchError}</p>}
        {countdown !== null && <p className="ix-countdown-text" role="status" data-testid="ix-countdown">
          {countdown > 0 ? `DXMod откроется через ${countdown} ${plural(countdown, ["секунду", "секунды", "секунд"])}` : "Запускаем DXMod…"}
          <button type="button" className="ix-link" onClick={() => setCountdown(null)} data-testid="ix-stop-countdown">Не запускать</button>
        </p>}
        {footer(<>
          <Btn kind="ghost" onClick={() => void setup.window.close()} disabled={launching}>Закрыть</Btn>
          <Btn kind="glass" data-testid="ix-open-folder" onClick={() => void setup.openFolder(target)} icon={<FolderOpen size={16} />}>Открыть папку</Btn>
          <Btn kind="primary" data-testid="ix-launch" onSpark={spark} onClick={() => void launchAndClose()} disabled={launching} icon={launching ? <LoaderCircle className="ix-spin" size={17} /> : <Play size={17} />}>Запустить DXMod</Btn>
        </>)}
      </>;
      break;

    case "failed":
    case "cancelled": {
      const failed = screen.kind === "failed";
      body = <>
        <div className="ix-result"><Seal ref={seal} kind={failed ? "error" : "cancel"}>{failed ? <TriangleAlert size={34} /> : <Undo2 size={34} />}</Seal></div>
        {bigHeading([{ text: failed ? "Ошибка" : "Отменено" }])}
        {failed
          ? <p className="ix-alert ix-selectable" role="alert" data-testid="ix-error">{screen.error}</p>
          : <p className="ix-lead" role="status" data-testid="ix-cancelled">{update
            ? `Обновление остановлено — DXMod ${info?.installed?.version ?? ""} остался как был.`
            : "Установка остановлена, скопированные файлы убраны — папка такая же, как была."}</p>}
        {footer(<>
          <Btn kind="glass" onClick={() => void setup.window.close()} icon={<X size={16} />}>Закрыть</Btn>
          <Btn kind="primary" data-testid="ix-retry" onSpark={spark} onClick={retry} icon={<RotateCcw size={17} />}>Попробовать снова</Btn>
        </>)}
      </>;
      break;
    }

    case "un-confirm":
      body = <>
        <p className="ix-eyebrow">DoryX<b>✦</b>DXMod {version}</p>
        {bigHeading([{ text: "Удаление" }])}
        <p className="ix-lead" data-testid="ix-un-question">Удалить DXMod из <b className="ix-path ix-inline ix-selectable"><PathText path={installedDir} /></b>?</p>
        <p className="ix-promise"><ShieldCheck size={18} aria-hidden="true" /><span>Ваши сборки игры и моды не трогаются.<small>Удаляются только файлы самой программы, её ярлыки и запись в Windows.</small></span></p>
        <div className="ix-opts">
          <Option testId="ix-keep-data" icon={<HardDrive size={18} />} title="Оставить настройки DXMod (dxmod-data)" note="Пригодятся, если вы поставите DXMod снова" checked={keepData} onChange={setKeepData} />
        </div>
        {footer(<>
          <Btn kind="glass" onClick={() => void setup.window.close()}>Отмена</Btn>
          <Btn kind="danger" data-testid="ix-uninstall" onSpark={spark} onClick={() => void startUninstall()} icon={<Trash2 size={17} />}>Удалить</Btn>
        </>)}
      </>;
      break;

    case "un-progress":
      body = <>
        <div className="ix-result"><Seal ref={seal} kind="remove">{null}</Seal></div>
        {bigHeading([{ text: "Удаляем" }])}
        <p className="ix-sub">Убираем файлы DXMod, ярлыки и запись в Windows…</p>
        <div className="ix-bar ix-bar-busy" role="progressbar" aria-label="Ход удаления" aria-valuetext="Удаляем файлы DXMod" data-testid="ix-bar">
          <span className="ix-bar-fill" />
        </div>
        <p className="ix-file">{keepData ? "Папка dxmod-data остаётся на месте" : "Настройки dxmod-data тоже удаляются"}</p>
        {footer(<span className="ix-foot-note">Это займёт несколько секунд</span>)}
      </>;
      break;

    case "un-done": {
      const r = screen.result;
      body = <>
        <div className={`ix-result${r.leftovers.length ? " small" : ""}`}><Seal ref={seal} kind="removed"><Check size={40} strokeWidth={3} /></Seal></div>
        {bigHeading([{ text: "DXMod удалён" }])}
        <p className="ix-lead" data-testid="ix-un-result">Удалено {files(r.removedFiles)}. {r.keptData ? "Настройки остались в папке dxmod-data." : "Настройки тоже удалены."}{r.nxm && <span data-testid="ix-un-nxm">{r.nxm === "restored" ? " Ссылки Nexus снова открывает прежняя программа." : " Ссылки Nexus больше не ведут в DXMod."}</span>}</p>
        {r.leftovers.length > 0 && <p className="ix-sub ix-sub-tight">Сборки игры и моды остались на месте.</p>}
        {r.leftovers.length > 0 && <div className="ix-note ix-note-warn ix-leftovers" data-testid="ix-leftovers"><TriangleAlert size={17} aria-hidden="true" /><span>
          Не удалось удалить сейчас (заняты другой программой): {files(r.leftovers.length)} — {r.leftovers.length === 1 ? "его" : "их"} можно удалить вручную, например после перезагрузки.
          <ul className="ix-selectable">{r.leftovers.map(f => <li key={f}>{f}</li>)}</ul>
        </span></div>}
        {r.leftovers.length === 0 && <p className="ix-sub">Сборки игры и моды остались на месте. Спасибо, что были с DXMod.</p>}
        {footer(<Btn kind="primary" data-testid="ix-close" onSpark={spark} onClick={() => void setup.window.close()} icon={<Check size={17} />}>Закрыть</Btn>)}
      </>;
      break;
    }

    case "un-failed":
      body = <>
        <div className="ix-result"><Seal ref={seal} kind="error"><TriangleAlert size={34} /></Seal></div>
        {bigHeading([{ text: "Ошибка" }])}
        <p className="ix-alert ix-selectable" role="alert" data-testid="ix-error">{screen.error}</p>
        {footer(<>
          <Btn kind="glass" onClick={() => void setup.window.close()} icon={<X size={16} />}>Закрыть</Btn>
          <Btn kind="primary" data-testid="ix-retry" onSpark={spark} onClick={() => setScreen({ kind: "un-confirm" })} icon={<RotateCcw size={17} />}>Попробовать снова</Btn>
        </>)}
      </>;
      break;
  }

  const tone = screen.kind === "failed" || screen.kind === "un-failed" || screen.kind === "boot-failed" ? "bad" : screen.kind === "done" || screen.kind === "un-done" ? "good" : "calm";

  return <div ref={root} className={`ix-root${reduced ? " ix-reduced" : ""}`} data-screen={screen.kind} data-mode={mode} data-tone={tone} style={{ "--p": pct / 100 } as Var}>
    <Scene engineRef={engine} reduced={reduced} />

    <div className="ix-sigil" aria-hidden="true">
      <svg viewBox="0 0 600 600">
        <g className="ix-sigil-spin">
          <circle cx="300" cy="300" r="286" className="s1" />
          <circle cx="300" cy="300" r="268" className="s2" />
          <circle cx="300" cy="300" r="214" className="s3" />
          <circle cx="300" cy="300" r="150" className="s1" />
          {Array.from({ length: 8 }, (_, i) => <g key={i} transform={`rotate(${i * 45} 300 300)`}>
            <path className="s4" d="M300 14 L307 30 L300 46 L293 30 Z" />
            <path className="s5" d="M300 86 C 330 120 330 170 300 200" />
          </g>)}
          {Array.from({ length: 4 }, (_, i) => <path key={`m${i}`} transform={`rotate(${i * 90 + 22.5} 300 300)`} className="s6" d="M300 50 a 14 14 0 1 0 12 22 a 11 11 0 1 1 -12 -22 Z" />)}
          <polygon className="s3" points="300,96 476,402 124,402" />
          <polygon className="s3" points="300,504 476,198 124,198" />
        </g>
      </svg>
    </div>

    <div className="ix-card-wrap">
      <div className={`ix-card ix-card-${tone}`}>
        <span className="ix-card-shadow" aria-hidden="true" />
        {[1, 2, 3, 4, 5, 6, 7, 8].map(k => <span key={k} className="ix-edge" style={{ "--k": k } as Var} aria-hidden="true" />)}
        <section className="ix-face">
          <span className="ix-energy" key={`e-${screen.kind}`} aria-hidden="true" />
          <span className="ix-sweep" key={`s-${screen.kind}`} aria-hidden="true" />
          {screen.kind !== "loading" && <Rail steps={rail} current={railIndex(screen.kind)} />}
          <div className={`ix-step ix-step-${screen.kind}`} key={screen.kind} data-testid={`ix-screen-${screen.kind}`}>{body}</div>
        </section>
      </div>
    </div>

    <header className="ix-titlebar" data-tauri-drag-region>
      <img className="ix-mark" src={mark} alt="" data-tauri-drag-region decoding="async" />
      <span className="ix-title" data-tauri-drag-region>{title}{version && <small data-tauri-drag-region>{version}</small>}</span>
      {info?.sandbox && <span className="ix-sandbox" data-testid="ix-sandbox" title={info.sandbox}>Тестовый режим: реестр и ярлыки — в песочнице</span>}
      <div className="ix-winbtns">
        <button type="button" className="ix-win" data-testid="ix-win-min" onClick={() => void setup.window.minimize()} aria-label="Свернуть" title="Свернуть"><Minus size={16} /></button>
        <button type="button" ref={closeButton} className="ix-win ix-win-close" data-testid="ix-win-close" onClick={requestClose} disabled={closeLocked} aria-label="Закрыть" title={closeLocked ? "Подождите несколько секунд — сейчас прервать нельзя" : "Закрыть"}><X size={16} /></button>
      </div>
    </header>

    {confirmClose && <div className="ix-modal-back" onPointerDown={e => { if (e.target === e.currentTarget) setConfirmClose(false); }}>
      <div className="ix-modal" role="alertdialog" aria-modal="true" aria-labelledby="ix-modal-title" aria-describedby="ix-modal-text" data-testid="ix-confirm-close">
        <h2 id="ix-modal-title">Отменить {update ? "обновление" : "установку"}?</h2>
        <p id="ix-modal-text">{update ? "Копирование остановится, прежний DXMod останется как был, и окно закроется." : "Копирование остановится, уже скопированные файлы будут убраны, и окно закроется."}</p>
        <div className="ix-modal-btns">
          <Btn ref={keepGoing} kind="glass" data-testid="ix-keep-going" onClick={() => { setConfirmClose(false); closeButton.current?.focus(); }}>Продолжить {update ? "обновление" : "установку"}</Btn>
          <Btn kind="danger" data-testid="ix-abort" onClick={() => void closeAndCancel()} icon={<X size={16} />}>Отменить и закрыть</Btn>
        </div>
      </div>
    </div>}
  </div>;
}
