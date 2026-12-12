import { useCallback, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Archive,
  ArrowLeft,
  ArrowRight,
  Check,
  ChevronRight,
  ExternalLink,
  LoaderCircle,
  PackageCheck,
  PackageOpen,
  RotateCcw,
  Sparkles,
  Undo2,
  X,
} from "lucide-react";
import { api, openExternal } from "../api";
import { INSTALL_CANCELLED } from "../api/contract";
import type {
  FomodNext,
  FomodOption,
  FomodStep,
  HintAction,
  InstallAnalysis,
  InstallHints,
  InstallRequest,
  InstallResult,
  ModUpdatePlan,
  RegenToolKind,
  TaskInfo,
} from "../api/contract";
import { useApp } from "../state/store";
import { countText, formatBytes } from "../format";
import { Modal } from "./Dialogs";
import {
  AutoSectionsSettingsCard,
  PreviewTree,
  RequirementsPanel,
  SectionPicker,
} from "./InstallDetails";
import { helperUnavailable } from "../api/installHelperCompat";
import { HelperPanel } from "./installHelper/HelperPanel";
import { ReadmeDrawer } from "./installHelper/ReadmeDrawer";
import { FomodOptionBadges, FomodOptionHintDetails } from "./installHelper/FomodOptionHints";
import { FomodPickBadge, FomodPickBar, applyRecommended } from "./installHelper/FomodPicks";
import "../FomodPicks.css";
import { PairPatchFinder } from "./smartPatches/PairPatchFinder";
import { ModCardView } from "./installHelper/ModCardView";
import { UpdateDiff } from "./UpdateDiff";
import { BainPackages } from "./BainPackages";
import { AfterUpdate } from "./AfterUpdate";
import { SuggestionChip } from "./installHelper/SuggestionChip";
import { FetchMissingPanel } from "./installHelper/FetchMissingPanel";
import { chainItems, chainProblem, useFetchChain } from "./installHelper/useFetchChain";
import type { FetchPlan } from "../api/contract";
import "../InstallHelper.css";

const layouts = {
  data: "Data",
  root: "Root (рядом с игрой)",
  mixed: "Смешанный",
  unknown: "Неизвестная структура",
  fomod: "FOMOD",
  bain: "BAIN (части на выбор)",
};
const groupHints = {
  selectExactlyOne: "Выберите одно",
  selectAtMostOne: "Не больше одного",
  selectAtLeastOne: "Хотя бы одно",
  selectAll: "Все включены",
  selectAny: "Любые",
};
const typeLabels = {
  recommended: "Рекомендуется",
  required: "Обязательно",
  notUsable: "Недоступно",
  couldBeUsable: "Может пригодиться",
  optional: "",
};

function stepDefaults(step: FomodStep) {
  return Object.fromEntries(
    step.groups.map((group) => {
      const usable = group.options.filter((option) => option.type !== "notUsable");
      const forced = usable.filter(
        (option) => option.type === "required" || group.type === "selectAll",
      );
      const radio = group.type === "selectExactlyOne" || group.type === "selectAtMostOne";
      const selected = usable.filter((option) => option.selected);
      return [
        group.id,
        (radio && forced.length ? forced : [...new Set([...forced, ...selected])]).map(
          (option) => option.id,
        ),
      ];
    }),
  );
}

function restoreDraft(step: FomodStep, draft: Record<string, string[]> | undefined) {
  const defaults = stepDefaults(step);
  if (!draft) return defaults;
  return Object.fromEntries(
    step.groups.map((group) => {
      const forced = group.options
        .filter(
          (option) =>
            option.type === "required" ||
            group.type === "selectAll" ||
            (option.disabled && option.selected),
        )
        .filter((option) => option.type !== "notUsable");
      const chosen = (draft[group.id] || defaults[group.id]).filter((id) =>
        group.options.some(
          (option) => option.id === id && option.type !== "notUsable" && !option.disabled,
        ),
      );
      const radio = group.type === "selectExactlyOne" || group.type === "selectAtMostOne";
      return [
        group.id,
        radio && forced.length
          ? forced.map((option) => option.id)
          : [...new Set([...chosen, ...forced.map((option) => option.id)])],
      ];
    }),
  );
}

function OptionPreviewImage({ src, alt }: { src: string | null; alt: string }) {
  const lastImage = useRef(src);
  const [previous, setPrevious] = useState<string | null>(null);
  useEffect(() => {
    if (lastImage.current === src) return;
    setPrevious(lastImage.current);
    lastImage.current = src;
    const timer = setTimeout(() => setPrevious(null), 280);
    return () => clearTimeout(timer);
  }, [src]);
  return (
    <div className="fomod-preview-image">
      {previous && (
        <img className="preview-previous-image" src={previous} alt="" aria-hidden="true" />
      )}
      {src ? <img key={src} src={src} alt={alt} /> : <PackageOpen size={60} />}
    </div>
  );
}
const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));
/** The core stopped the work because of `cancelInstall`. */
const wasCancelled = (e: unknown) => errorText(e).trim() === INSTALL_CANCELLED;

/** Progress of a long step (extraction, install) with the «Отменить» button. */
function CancelableProgress({
  title,
  task,
  fallback,
  note,
  cancelling,
  onCancel,
}: {
  title: string;
  task: TaskInfo | undefined;
  fallback: string;
  note: string;
  cancelling: boolean;
  onCancel: () => void;
}) {
  const percent = task?.progress == null ? null : Math.round(task.progress * 100);
  return (
    <div className="install-progress-state" role="status">
      <div className="install-progress-symbol">
        <PackageOpen size={45} />
        <Sparkles size={20} />
      </div>
      <h3>{title}</h3>
      <p>{cancelling ? "Останавливаем и убираем временные файлы…" : task?.detail || fallback}</p>
      <div
        className={`install-progress-track ${percent == null ? "indeterminate" : ""}`}
        role="progressbar"
        aria-label={title}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent ?? undefined}
      >
        <i style={{ width: percent == null ? "35%" : `${percent}%` }} />
      </div>
      <b>{percent == null ? "…" : `${percent}%`}</b>
      <div className="install-progress-actions">
        <button className="button" onClick={onCancel} disabled={cancelling}>
          {cancelling ? <LoaderCircle size={15} className="soft-spinner" /> : <X size={15} />}
          {cancelling ? "Отменяем…" : "Отменить"}
        </button>
        <small>{note}</small>
      </div>
    </div>
  );
}

function validateStep(step: FomodStep, selections: Record<string, string[]>) {
  return Object.fromEntries(
    step.groups.flatMap((group) => {
      const count = (selections[group.id] || []).length;
      const invalid =
        (group.type === "selectExactlyOne" && count !== 1) ||
        (group.type === "selectAtMostOne" && count > 1) ||
        (group.type === "selectAtLeastOne" && !count);
      return invalid
        ? [[group.id, `«${group.name}» — ${groupHints[group.type].toLocaleLowerCase()}.`]]
        : [];
    }),
  );
}

import { useTryOn } from './TryOn';
import { Shirt } from 'lucide-react';

export function InstallDialog({
  path,
  onClose,
  onShowMod,
  onSettings,
  onRegen,
  onPreflight,
  onSaves,
}: {
  path: string;
  onClose: () => void;
  onShowMod: (name: string) => void;
  onSettings: () => void;
  onRegen?: (tool: RegenToolKind) => void;
  onPreflight?: () => void;   // «После обновления»: open the preflight check
  onSaves?: () => void;       // «После обновления»: open the «Сейвы» tab
}) {
  const tryOn = useTryOn();
  const { mods, tasks, run, rememberRequirements } = useApp();
  const [analysis, setAnalysis] = useState<InstallAnalysis | null>(null);
  // MO2 parity part 3 stage 2: the BAIN packages to install (the analysis' defaults first).
  const [bainPick, setBainPick] = useState<string[]>([]);
  // …ticked as last time for this mod (the analysis ticks those of the mod it found itself).
  const bainTarget = useRef<string | null>(null);
  const bainChosen = analysis?.bain ? analysis.bain.packages.filter((p) => bainPick.includes(p.name)) : null;
  const bainPlugins = bainChosen ? bainChosen.flatMap((p) => p.plugins) : null;
  // Live check 08.12: «Файлы установки» follows the ticks — the chosen packages' own paths (BainPackage.preview, newer core),
  // one per path ignoring case, sorted, ≤ 300 (as the core's analysis preview). Old core: no per-package paths → the analysis'.
  const bainPreview = bainChosen && analysis?.bain?.packages.every((p) => Array.isArray(p.preview))
    ? [...new Map(bainChosen.flatMap((p) => p.preview ?? []).map((path) => [path.toLowerCase(), path] as const)).values()]
        .sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase())).slice(0, 300)
    : null;
  const bainTotals = bainChosen ? { files: bainChosen.reduce((n, p) => n + p.files, 0), bytes: bainChosen.reduce((n, p) => n + p.sizeBytes, 0) } : null;
  const [wizard, setWizard] = useState<FomodNext | null>(null);
  const [module, setModule] = useState<FomodStep["module"] | null>(null);
  const [selections, setSelections] = useState<Record<string, string[]>>({});
  const [groupErrors, setGroupErrors] = useState<Record<string, string>>({});
  const [hoveredOption, setHoveredOption] = useState<FomodOption | null>(null);
  const [focusedOption, setFocusedOption] = useState<FomodOption | null>(null);
  const [visited, setVisited] = useState<string[]>([]);
  const [direction, setDirection] = useState(1);
  const [name, setName] = useState("");
  const [mode, setMode] = useState<InstallRequest["mode"]>("new");
  // «Безопасное обновление» part 1: «Установить» waits for the «Что изменится» card when an archive replaces a mod.
  const [updateReady, setUpdateReady] = useState(true);
  const [updatePlan, setUpdatePlan] = useState<ModUpdatePlan | null>(null);
  const [afterUpdate, setAfterUpdate] = useState<{ plan: ModUpdatePlan | null } | null>(null);
  const [enable, setEnable] = useState(true);
  const [section, setSection] = useState<string | null>(null);
  const [busy, setBusy] = useState(true);
  const [installing, setInstalling] = useState(false);
  const [result, setResult] = useState<InstallResult | null>(null);
  const [error, setError] = useState("");
  const [showSettings, setShowSettings] = useState(false);
  // «Помощник установки»: hints for this archive (+ the finished FOMOD choice), the mode, the version field.
  const [hints, setHints] = useState<InstallHints | null>(null);
  const [hintsLoading, setHintsLoading] = useState(false);
  const [helperMode, setHelperMode] = useState<"beginner" | "experienced">("beginner");
  // «Умные патчи» stage C: the options DXMod ticked itself per step; the mode must be loaded before any tick (it
  // arrives from the settings while the first FOMOD step may already be shown); each step is considered once.
  const [autoTicked, setAutoTicked] = useState<Record<string, string[]>>({});
  // «Безопасное обновление» part 3: the mod this archive replaces (its recorded FOMOD choices) and, per step, the options
  // ticked «как в прошлый раз» on the step's first visit.
  const previousOf = useRef<string | null>(null);
  const [previousTicked, setPreviousTicked] = useState<Record<string, string[]>>({});
  // …and the options of last time this version can't take (disabled now): the step says so instead of failing silently.
  const [previousLost, setPreviousLost] = useState<Record<string, string[]>>({});
  // Radio groups where the auto-tick replaced the installer's choice: what was there, for «Вернуть как было».
  const [autoReplaced, setAutoReplaced] = useState<Record<string, { groupId: string; groupName: string; previous: string[]; previousNames: string[] }[]>>({});
  const [modeLoaded, setModeLoaded] = useState(false);
  const autoVisited = useRef(new Set<string>());
  const [helperOff, setHelperOff] = useState(false);
  const [version, setVersion] = useState("");
  const [readme, setReadme] = useState<{ doc: string; line: number } | null>(null);
  const [readmeOpen, setReadmeOpen] = useState(false);
  const prefilled = useRef("");
  // «Докачать недостающее» (owner's request 19.11.2026): the tick, the plan, the owner's choices, the chain.
  const [fetchOn, setFetchOn] = useState(false);
  const [fetchPlan, setFetchPlan] = useState<FetchPlan | null>(null);
  const [fetchLoading, setFetchLoading] = useState(false);
  const [fetchChoices, setFetchChoices] = useState<Record<string, number | null>>({});
  const [fetchPicked, setFetchPicked] = useState<Record<string, boolean>>({});
  const [fetchRunning, setFetchRunning] = useState(false);
  const [nested, setNested] = useState<{ path: string; done: () => void } | null>(null);
  const chain = useFetchChain();
  // «Отменить»: requested (the core stops at its next file), and what was cancelled.
  const [cancelling, setCancelling] = useState(false);
  const [cancelled, setCancelled] = useState<"install" | "prepare" | null>(null);
  const [lateCancel, setLateCancel] = useState(false);
  const cancelAsked = useRef(false);
  const cancelTimer = useRef<ReturnType<typeof setInterval> | null>(null);
  const mounted = useRef(true);
  const session = useRef<string | null>(null);
  const drafts = useRef(new Map<string, Record<string, string[]>>());
  const content = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (error)
      content.current?.querySelector('[role="alert"]')?.scrollIntoView({ block: "nearest" });
  }, [error]);
  const stopCancelling = useCallback(() => {
    if (cancelTimer.current) clearInterval(cancelTimer.current);
    cancelTimer.current = null;
  }, []);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      stopCancelling();
    };
  }, [stopCancelling]);
  const requestCancel = useCallback(() => {
    if (cancelAsked.current) return;
    cancelAsked.current = true;
    setCancelling(true);
    const send = () => void api.cancelInstall().catch(() => {});
    send();
    // The core may not have reached the step yet: ask again until the call settles.
    cancelTimer.current = setInterval(send, 400);
  }, []);
  const acceptWizard = useCallback((next: FomodNext) => {
    setWizard(next);
    setGroupErrors({});
    setHoveredOption(null);
    setFocusedOption(null);
    session.current = next.kind === "step" ? next.step.session : next.summary.session;
    if (next.kind === "step") {
      setModule(next.step.module);
      setSelections(restoreDraft(next.step, drafts.current.get(next.step.name)));
      setVisited((previous) => [...previous.slice(0, next.step.index), next.step.name]);
    }
    content.current?.scrollTo(0, 0);
  }, []);
  /** `fomodStart` (a solid 7z is extracted first: cancelable). */
  const prepareFomod = useCallback(
    async (isActive: () => boolean) => {
      cancelAsked.current = false;
      setCancelling(false);
      try {
        const next = await api.fomodStart(path, previousOf.current);
        if (!isActive() || cancelAsked.current) {
          // Gone, or «Отменить» came after the installer was already read: drop the session.
          await api
            .fomodCancel(next.kind === "step" ? next.step.session : next.summary.session)
            .catch(() => {});
          if (isActive()) setCancelled("prepare");
          return;
        }
        acceptWizard(next);
      } catch (e) {
        if (!isActive()) return;
        if (wasCancelled(e)) setCancelled("prepare");
        else setError(errorText(e));
      } finally {
        stopCancelling();
        if (isActive()) setCancelling(false);
      }
    },
    [path, acceptWizard, stopCancelling],
  );
  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const value = await api.analyzeArchive(path);
        if (!active) return;
        previousOf.current = value.existingMod;
        bainTarget.current = value.existingMod;
        setAnalysis(value);
        setBainPick(value.bain?.packages.filter((p) => p.checked).map((p) => p.name) ?? []);
        setName(value.suggestedName);
        setMode(value.existingMod ? "replace" : "new");
        if (value.layout === "fomod") await prepareFomod(() => active);
      } catch (e) {
        if (active) setError(errorText(e));
      } finally {
        if (active) setBusy(false);
      }
    })();
    return () => {
      active = false;
      if (session.current) void api.fomodCancel(session.current).catch(() => {});
    };
  }, [path, prepareFomod]);
  useEffect(() => {
    let active = true;
    void api
      .getInstallHelperSettings()
      .then((s) => {
        if (!active) return;
        setHelperMode(s.mode);
        // Only a known mode allows the auto-tick (a failed read must not tick for an experienced owner).
        setModeLoaded(true);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);
  // «новичок»: on the first visit of a step DXMod ticks the patches for the owner's mods (unticking is the undo);
  // a step shown again keeps the owner's own choice (its draft).
  useEffect(() => {
    const step = wizard?.kind === "step" ? wizard.step : null;
    if (!step || !modeLoaded || autoVisited.current.has(step.name)) return;
    autoVisited.current.add(step.name);
    if (drafts.current.has(step.name)) return;
    const previous = (step.previous ?? []).filter((item) => item.optionIds.length);
    if (previous.length) {
      const next = { ...selections };
      const lost: string[] = [];
      for (const item of previous) {
        const group = step.groups.find((g) => g.id === item.groupId);
        if (!group) continue;
        const usable = item.optionIds.filter((id) => group.options.some((o) => o.id === id && !o.disabled));
        lost.push(...group.options.filter((o) => item.optionIds.includes(o.id) && o.disabled && !next[group.id]?.includes(o.id)).map((o) => o.name));
        if (!usable.length) continue;
        const single = group.type === "selectExactlyOne" || group.type === "selectAtMostOne";
        // Options the group forces (required / selectAll) stay ticked.
        const forced = group.options.filter((o) => o.disabled && next[group.id]?.includes(o.id)).map((o) => o.id);
        next[group.id] = single ? usable.slice(0, 1) : [...new Set([...forced, ...usable])];
      }
      setSelections(next);
      setPreviousTicked((current) => ({ ...current, [step.name]: previous.flatMap((item) => item.optionIds) }));
      if (lost.length) setPreviousLost((current) => ({ ...current, [step.name]: lost }));
      // The owner's own last choice is the strongest hint: no automatic recommendation on such a step
      // («Отметить рекомендованное» stays available).
      return;
    }
    if (helperMode !== "beginner" || !step.recommended?.length) return;
    const next = applyRecommended(step, selections);
    const ticked = step.groups.flatMap((group) =>
      group.options
        .filter((option) => option.pick && next[group.id]?.includes(option.id) && !selections[group.id]?.includes(option.id))
        .map((option) => option.id),
    );
    if (!ticked.length) return;
    const replaced = step.groups
      .filter((group) => group.type === "selectExactlyOne" || group.type === "selectAtMostOne")
      .filter((group) => group.options.some((option) => ticked.includes(option.id)))
      .map((group) => {
        const previous = selections[group.id] ?? [];
        return {
          groupId: group.id,
          groupName: group.name,
          previous,
          previousNames: group.options.filter((option) => previous.includes(option.id)).map((option) => option.name),
        };
      });
    setSelections(next);
    setAutoTicked((previous) => ({ ...previous, [step.name]: ticked }));
    if (replaced.length) setAutoReplaced((previous) => ({ ...previous, [step.name]: replaced }));
  }, [wizard, modeLoaded, helperMode, selections]);
  // Hints are judged per archive and, for a FOMOD, per finished choice (the summary's session).
  const hintSession = wizard?.kind === "done" ? wizard.summary.session : null;
  const hintsWanted = !!analysis && (analysis.layout !== "fomod" || hintSession !== null);
  const analysisArchive = analysis?.archive ?? null;
  useEffect(() => {
    if (!analysisArchive || !hintsWanted || helperOff) return;
    let active = true;
    const archive = analysisArchive;
    setHintsLoading(true);
    const accept = (h: InstallHints) => {
      if (!active || h.archive !== archive || h.session !== hintSession) return;
      if (helperUnavailable(h)) {
        setHelperOff(true);
        setHints(null);
        return;
      }
      setHints(h);
    };
    const stop = api.onInstallHints(accept);
    void api
      .getInstallHints(archive, hintSession)
      .then(accept)
      .catch(() => {
        // The installer works without hints; nothing to tell the user here.
        if (active) setHints(null);
      })
      .finally(() => {
        if (active) setHintsLoading(false);
      });
    return () => {
      active = false;
      stop();
    };
  }, [analysisArchive, hintsWanted, hintSession, helperOff]);
  // «Я опытный»: suggestions are pre-filled once per archive / choice (owner's decision 19.11.2026).
  useEffect(() => {
    if (!hints || helperMode !== "experienced") return;
    const key = `${hints.archive}\u0000${hints.session ?? ""}`;
    if (prefilled.current === key) return;
    prefilled.current = key;
    const s = hints.suggestions;
    if (s.existingMod && s.mode === "replace") {
      setAnalysis((a) => (a ? { ...a, existingMod: s.existingMod } : a));
      setName(s.existingMod);
      setMode("replace");
    } else if (s.name && !mods.some((m) => m.name === s.name)) setName(s.name);
    if (s.section) setSection(s.section);
    if (s.version) setVersion(s.version);
  }, [hints, helperMode, mods]);
  const changeHelperMode = (next: "beginner" | "experienced") => {
    setHelperMode(next);
    void api
      .getInstallHelperSettings()
      .then((s) => api.setInstallHelperSettings({ ...s, mode: next }))
      .catch(() => {});
  };
  // MO2 parity part 3: the mod this install really goes into (replace / merge: the installed mod named in the field).
  // Another one than the analysis found (a hint, «Заменить», a typed name): its BAIN packages of last time are ticked and
  // marked instead, and a FOMOD wizard started again shows its choices «как было». A wizard already walked stays as it is.
  const intoMod = mode === "new" ? null : (mods.find((m) => !m.isSeparator && m.name.toLowerCase() === name.trim().toLowerCase())?.name ?? null);
  const bainInfo = analysis?.bain ?? null;
  useEffect(() => {
    if (!intoMod) return;
    previousOf.current = intoMod;
    if (!bainInfo || bainTarget.current?.toLowerCase() === intoMod.toLowerCase()) return;
    let active = true;
    void api
      .getBainChoice(intoMod)
      .then((previous) => {
        if (!active) return;
        bainTarget.current = intoMod;
        const was = (n: string) => !!previous?.some((p) => p.toLowerCase() === n.toLowerCase());
        // As the core: last time's packages when one of them is in this archive, else «00…».
        const usePrevious = bainInfo.packages.some((p) => was(p.name));
        const tick = (n: string) => (usePrevious ? was(n) : n.startsWith("00"));
        setAnalysis((a) =>
          a?.bain ? { ...a, bain: { ...a.bain, packages: a.bain.packages.map((p) => ({ ...p, previous: was(p.name), checked: tick(p.name) })) } } : a,
        );
        setBainPick(bainInfo.packages.filter((p) => tick(p.name)).map((p) => p.name));
      })
      .catch(() => {
        // Nothing recorded can be read: the ticks stay as they are.
      });
    return () => {
      active = false;
    };
  }, [bainInfo, intoMod]);
  const acceptName = (value: string) => {
    if (mods.some((m) => m.name === value && !m.isSeparator)) {
      setAnalysis((a) => (a ? { ...a, existingMod: value } : a));
      setMode("replace");
    } else setMode("new");
    setName(value);
  };
  const startTryOn = () => {
    const fomodSession = session.current;
    session.current = null;
    onClose();
    // «Безопасное обновление» part 4: an archive that replaces a mod is tried on as its new version, in its place.
    tryOn.open(replacedMod ? { kind: "update", archive: path, fomodSession, modId: replacedMod.id } : { kind: "archive", archive: path, fomodSession });
  };
  const helperAction = (a: HintAction) => {
    switch (a.kind) {
      case "set-name":
        acceptName(a.name);
        break;
      case "set-section":
        setSection(a.section);
        break;
      case "set-version":
        setVersion(a.version);
        break;
      case "replace":
        setAnalysis((prev) => (prev ? { ...prev, existingMod: a.existing } : prev));
        setName(a.existing);
        setMode("replace");
        break;
      case "try-on":
        startTryOn();
        break;
      case "open-readme":
        setReadme({ doc: a.doc, line: a.line });
        setReadmeOpen(true);
        break;
      case "open-url":
        void run(() => openExternal(a.url));
        break;
      case "regen":
        // Before the install there is nothing to rebuild yet: the after-install card has the button.
        break;
    }
  };
  // The plan is asked for when the owner ticks «Докачать», again for another FOMOD choice.
  useEffect(() => {
    if (!fetchOn || !analysisArchive) return;
    let active = true;
    setFetchLoading(true);
    void api
      .planFetchMissing(analysisArchive, hintSession)
      .then((plan) => {
        if (!active) return;
        setFetchPlan(plan);
        setFetchChoices(Object.fromEntries(plan.items.filter((i) => i.action === "choose-file").map((i) => [i.requirementId, null])));
        setFetchPicked(Object.fromEntries(plan.items.filter((i) => i.optional).map((i) => [i.requirementId, i.selected])));
      })
      .catch((e) => {
        if (active) setError(errorText(e));
      })
      .finally(() => {
        if (active) setFetchLoading(false);
      });
    return () => {
      active = false;
    };
  }, [fetchOn, analysisArchive, hintSession]);
  const needsFetch =
    !!hints?.hints.some((h) => h.kind === "requirement") ||
    !!(wizard?.kind === "done" ? wizard.summary.requirements : analysis?.requirements)?.some(
      (r) => r.severity === "required" && (r.status === "missing" || r.status === "disabled"),
    );
  const openNested = (archive: string) =>
    new Promise<void>((resolve) => setNested({ path: archive, done: resolve }));
  // Regen buttons make sense only after the files land (the after-install card shows them).
  const shownHints: InstallHints | null = hints && {
    ...hints,
    hints: hints.hints.map((h) => (h.action?.kind === "regen" ? { ...h, action: null } : h)),
  };
  const close = useCallback(() => {
    // Esc while the README drawer is open closes only the drawer (it handles the key itself).
    if (readmeOpen) return;
    if (installing || busy) return;
    if (!session.current) {
      onClose();
      return;
    }
    setBusy(true);
    setError("");
    void api
      .fomodCancel(session.current)
      .then(() => {
        session.current = null;
        onClose();
      })
      .catch((e) => {
        setError(e instanceof Error ? e.message : String(e));
        setBusy(false);
      });
  }, [busy, installing, onClose, readmeOpen]);
  const navigate = async (back: boolean) => {
    if (!session.current || busy) return;
    if (wizard?.kind === "step") drafts.current.set(wizard.step.name, selections);
    if (!back && wizard?.kind === "step") {
      const errors = validateStep(wizard.step, selections);
      setGroupErrors(errors);
      if (Object.keys(errors).length) {
        setError("Проверьте выбор в отмеченных группах.");
        return;
      }
    }
    setBusy(true);
    setError("");
    setDirection(back ? -1 : 1);
    try {
      acceptWizard(
        back
          ? { kind: "step", step: await api.fomodBack(session.current) }
          : await api.fomodNext(session.current, selections),
      );
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const install = async () => {
    if (!analysis || busy) return;
    if (!name.trim()) {
      setError("Укажите имя мода.");
      return;
    }
    setError("");
    // «Докачать недостающее»: the requirements first, each as a visible step; the mod only when all went well.
    if (fetchOn && fetchPlan && chainItems(fetchPlan, fetchPicked).some((i) => i.action !== "manual")) {
      const problem = chainProblem(fetchPlan, fetchChoices, fetchPicked);
      if (problem) {
        setError(problem);
        return;
      }
      setBusy(true);
      setFetchRunning(true);
      const ok = await chain.run(fetchPlan, fetchChoices, fetchPicked, openNested);
      setFetchRunning(false);
      if (!mounted.current) return;
      if (!ok) {
        setBusy(false);
        setError("Докачка остановилась — сам мод не установлен. Посмотрите, на каком шаге, и попробуйте снова.");
        return;
      }
    }
    setBusy(true);
    setInstalling(true);
    cancelAsked.current = false;
    setCancelling(false);
    setLateCancel(false);
    try {
      const value = await api.installMod({
        archive: analysis.archive,
        name: name.trim(),
        mode,
        fomodSession: wizard?.kind === "done" ? wizard.summary.session : null,
        enable,
        section,
        version: version.trim() || null,
        bainPackages: analysis.bain ? bainPick : null,
      });
      session.current = null;
      rememberRequirements(value.modName, value.requirements);
      // «Отменить» arrived after the mod folder was already in place: the install is whole.
      setLateCancel(cancelAsked.current);
      // «Безопасное обновление» part 2: a replaced mod gets the «После обновления» checks on the success screen.
      setAfterUpdate(replacedMod ? { plan: updatePlan } : null);
      setResult(value);
    } catch (e) {
      if (wasCancelled(e)) {
        // The core used up the FOMOD session: the wizard has to be passed again.
        if (wizard?.kind === "done") session.current = null;
        setCancelled("install");
      } else setError(errorText(e));
    } finally {
      stopCancelling();
      setCancelling(false);
      setBusy(false);
      setInstalling(false);
    }
  };
  /** From «Установка отменена» back to the installer (a FOMOD wizard starts again, the
   *  choices made before are offered again). */
  const restart = async () => {
    if (busy) return;
    setCancelled(null);
    setLateCancel(false);
    setError("");
    if (analysis?.layout !== "fomod") return;
    setWizard(null);
    setVisited([]);
    session.current = null;
    setBusy(true);
    try {
      await prepareFomod(() => mounted.current);
    } finally {
      if (mounted.current) setBusy(false);
    }
  };
  const setChoice = (next: InstallRequest["mode"]) => {
    setMode(next);
    if (next !== "new") {
      setName(analysis?.existingMod || analysis?.suggestedName || "");
      return;
    }
    const base = analysis?.suggestedName || name;
    let number = 2;
    while (mods.some((mod) => mod.name === `${base} (${number})`)) number++;
    setName(`${base} (${number})`);
  };
  const summary = wizard?.kind === "done" ? wizard.summary : null;
  const replacedMod = analysis?.existingMod && mode === "replace"
    ? mods.find((m) => !m.isSeparator && m.name.toLowerCase() === analysis.existingMod!.toLowerCase())
    : undefined;
  const step = wizard?.kind === "step" ? wizard.step : null;
  const selectedPreview = step?.groups.flatMap((group) =>
    group.options.filter((option) => selections[group.id]?.includes(option.id)),
  )[0];
  const shownPreview = hoveredOption || focusedOption || selectedPreview;
  const task = [...tasks]
    .reverse()
    .find(
      (task) =>
        task.finishedAt === null && (task.title.includes(name) || /установ/i.test(task.title)),
    );
  // `fomodStart` running for a FOMOD archive (a solid 7z is being extracted).
  const preparing =
    busy && !installing && !cancelled && analysis?.layout === "fomod" && wizard === null;
  const title = showSettings
    ? "Авто-разделы"
    : result
      ? "Мод установлен"
      : cancelled
        ? "Установка отменена"
        : installing
          ? "Установка мода"
          : module?.name || analysis?.suggestedName || "Подготовка установки";
  const changeOption = (groupId: string, option: FomodOption, radio: boolean) => {
    setSelections((previous) => {
      const current = previous[groupId] || [];
      const has = current.includes(option.id);
      return {
        ...previous,
        [groupId]: radio
          ? [option.id]
          : has
            ? current.filter((id) => id !== option.id)
            : [...current, option.id],
      };
    });
    setGroupErrors((previous) => {
      const next = { ...previous };
      delete next[groupId];
      return next;
    });
    setError("");
  };
  const settings = async () => {
    // The draft stays mounted while Settings is open, preserving the FOMOD session.
    onSettings();
    setShowSettings(true);
  };
  const returnFromSettings = async () => {
    if (busy) return;
    setShowSettings(false);
    setBusy(true);
    setError("");
    try {
      // The new automatic section; the mod this install goes into and its BAIN ticks stay the owner's.
      const fresh = await api.analyzeArchive(path);
      setAnalysis((a) => (a ? { ...fresh, existingMod: a.existingMod, bain: a.bain } : fresh));
      if (summary && module) {
        const lastStep = await api.fomodBack(summary.session);
        acceptWizard({ kind: "step", step: lastStep });
        acceptWizard(await api.fomodNext(lastStep.session, stepDefaults(lastStep)));
      } else if (summary) {
        const previous = summary.session;
        acceptWizard(await api.fomodStart(path, previousOf.current));
        await api.fomodCancel(previous);
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title={title}
      subtitle={step ? "МАСТЕР FOMOD" : "УСТАНОВЩИК МОДОВ"}
      onClose={close}
      wide
      className="installer-modal"
    >
      <div className="installer-scroll" ref={content} aria-busy={busy}>
        {showSettings ? (
          <AutoSectionsSettingsCard onSaving={setBusy} />
        ) : result ? (
          <div className="install-success">
            <div className="success-emblem">
              <PackageCheck size={36} />
              <i>✦</i>
              {[0, 1, 2, 3, 4, 5].map((n) => (
                <span key={n} style={{ "--petal": n } as React.CSSProperties} />
              ))}
            </div>
            <h3>
              Установлен «{result.modName}» · {countText(result.files, "файл", "файла", "файлов")}
            </h3>
            {result.placement && <p>{result.placement}</p>}
            {result.section && (
              <p className="success-section">
                Помещён в раздел «{result.section}»
                {result.sectionCreated && <span className="install-badge">раздел создан</span>}
              </p>
            )}
            {result.backup && (
              <p className="backup-note">
                Резервная копия <code>{result.backup}</code>
              </p>
            )}
            {lateCancel && (
              <p className="late-cancel-note">
                Отмена не успела: мод уже был перенесён в папку модов и установлен целиком.
              </p>
            )}
            <RequirementsPanel requirements={result.requirements} name={result.modName} />
            {afterUpdate && (
              <AfterUpdate modName={result.modName} plan={afterUpdate.plan} onShowMod={onShowMod} onPreflight={onPreflight} onSaves={onSaves}
                batch={result.updateBatch ?? null} pluginRenames={result.pluginRenames ?? []} />
            )}
            {result.nexusModId ? <PairPatchFinder key={result.nexusModId} nexusModId={result.nexusModId} modName={result.modName} compact /> : null}
            {result.card &&
              (result.card.version ||
                result.card.howToStart.length > 0 ||
                result.card.beforeUninstall.length > 0 ||
                result.card.newGame.length > 0 ||
                result.card.rebuild.length > 0) && (
                <ModCardView
                  card={result.card}
                  onRegen={
                    onRegen
                      ? (tool) => {
                          onClose();
                          onRegen(tool);
                        }
                      : undefined
                  }
                />
              )}
          </div>
        ) : cancelled ? (
          <div className="install-cancelled" role="status">
            <div className="cancel-emblem">
              <Undo2 size={34} />
            </div>
            <h3>{cancelled === "install" ? `«${name}» не установлен` : "Распаковка остановлена"}</h3>
            <p>
              {cancelled === "install"
                ? "Папка модов и списки модов и плагинов не изменены, временные файлы удалены."
                : "Установщик FOMOD не открыт, временные файлы удалены. Ничего не установлено."}
            </p>
            {cancelled === "install" && analysis?.layout === "fomod" && (
              <p className="cancel-hint">
                Мастер FOMOD можно пройти заново — прежний выбор будет предложен снова.
              </p>
            )}
          </div>
        ) : installing ? (
          <CancelableProgress
            title={`Устанавливаем «${name}»`}
            task={task}
            fallback="Подготовка файлов…"
            note="Отменить можно, пока мод не перенесён в папку модов."
            cancelling={cancelling}
            onCancel={requestCancel}
          />
        ) : !analysis ? (
          <div className="installer-loading">
            {busy ? (
              <LoaderCircle size={30} className="soft-spinner" />
            ) : (
              <AlertTriangle size={30} />
            )}
            <p>{busy ? "Читаем архив и проверяем структуру…" : "Не удалось открыть архив"}</p>
          </div>
        ) : (
          <>
            <div className="archive-meta">
              <Archive size={16} />
              <span title={path}>{path.split(/[\\/]/).pop()}</span>
              <small>
                {formatBytes(bainTotals ? bainTotals.bytes : analysis.sizeBytes)} ·{" "}
                {countText(bainTotals ? bainTotals.files : analysis.files, "файл", "файла", "файлов")}
                {bainTotals && " в выбранных частях"}
              </small>
              <span className={`install-badge layout-${analysis.layout}`}>
                {layouts[analysis.layout]}
              </span>
            </div>
            {module && (
              <div className="fomod-module-meta">
                {module.image && <img src={module.image} alt="Обложка модуля" />}
                <span>{module.author || "Автор не указан"}</span>
                {module.version && <span>v{module.version}</span>}
                {module.website && (
                  <button
                    className="text-link"
                    onClick={() => void run(() => openExternal(module.website!))}
                  >
                    Страница мода
                    <ExternalLink size={12} />
                  </button>
                )}
              </div>
            )}
            {step ? (
              <>
                <div className="fomod-step-heading">
                  <div>
                    <span className="eyebrow">ШАГ {step.index + 1}</span>
                    <h3>{step.name}</h3>
                  </div>
                  <div className="step-dots" aria-label="Пройденные шаги">
                    {visited.map((name, i) => (
                      <span
                        key={`${name}-${i}`}
                        title={name}
                        aria-current={i === step.index ? "step" : undefined}
                        className={i === step.index ? "current" : ""}
                      >
                        {i < step.index ? <Check size={12} /> : i + 1}
                      </span>
                    ))}
                  </div>
                </div>
                <div
                  key={`${step.index}-${step.name}`}
                  className={`fomod-body step-${direction > 0 ? "forward" : "back"}`}
                >
                  {(previousLost[step.name] ?? []).length > 0 && (
                    <p className="fp-bar fp-bar--beginner" role="note" data-testid="fomod-previous-lost">
                      {(previousLost[step.name] ?? []).length === 1
                        ? `Прошлый вариант «${previousLost[step.name][0]}» в этой версии недоступен — он не отмечен.`
                        : `Прошлые варианты ${previousLost[step.name].map((n) => `«${n}»`).join(', ')} в этой версии недоступны — они не отмечены.`}
                    </p>
                  )}
                  <FomodPickBar
                    step={step}
                    selections={selections}
                    mode={helperMode}
                    autoTicked={autoTicked[step.name] ?? []}
                    disabled={busy}
                    onApply={() => setSelections((current) => applyRecommended(step, current))}
                    replaced={(autoReplaced[step.name] ?? []).filter((item) =>
                      step.groups.find((group) => group.id === item.groupId)?.options.some(
                        (option) => (autoTicked[step.name] ?? []).includes(option.id) && selections[item.groupId]?.includes(option.id),
                      ),
                    )}
                    onRestore={(groupId) => {
                      const item = (autoReplaced[step.name] ?? []).find((entry) => entry.groupId === groupId);
                      if (!item) return;
                      setSelections((current) => ({ ...current, [groupId]: [...item.previous] }));
                    }}
                  />
                  <div className="fomod-groups">
                    {step.groups.map((group) => (
                      <fieldset
                        key={group.id}
                        className={`fomod-group ${groupErrors[group.id] ? "invalid" : ""}`}
                        aria-describedby={`hint-${group.id}`}
                      >
                        <legend>{group.name}</legend>
                        <p id={`hint-${group.id}`}>
                          {groupHints[group.type]}
                          {group.type === "selectAtMostOne" && (
                            <button
                              className="text-link clear-group-selection"
                              disabled={
                                busy ||
                                !(selections[group.id] || []).length ||
                                group.options.some((option) => option.type === "required")
                              }
                              onClick={() => {
                                setSelections((previous) => ({ ...previous, [group.id]: [] }));
                                setHoveredOption(null);
                                setFocusedOption(null);
                              }}
                            >
                              Снять выбор
                            </button>
                          )}
                        </p>
                        {group.options.map((option) => {
                          const radio =
                            group.type === "selectExactlyOne" || group.type === "selectAtMostOne";
                          const selected = selections[group.id]?.includes(option.id) || false;
                          const locked =
                            option.disabled ||
                            option.type === "required" ||
                            option.type === "notUsable" ||
                            group.type === "selectAll" ||
                            (radio && group.options.some((item) => item.type === "required"));
                          return (
                            <label
                              key={option.id}
                              className={`fomod-option ${selected ? "is-selected" : ""} option-${option.type}`}
                              title={option.type === "notUsable" ? option.description : undefined}
                              onMouseEnter={() => setHoveredOption(option)}
                              onMouseLeave={() => setHoveredOption(null)}
                              onFocus={() => setFocusedOption(option)}
                              onBlur={(event) => {
                                if (!event.currentTarget.contains(event.relatedTarget))
                                  setFocusedOption(null);
                              }}
                              tabIndex={locked ? 0 : undefined}
                            >
                              <input
                                type={radio ? "radio" : "checkbox"}
                                name={group.id}
                                checked={selected}
                                disabled={locked || busy}
                                onChange={() => changeOption(group.id, option, radio)}
                              />
                              <span>
                                <b>{option.name}</b>
                                <small>{option.description}</small>
                                <FomodOptionBadges hints={option.hints} />
                                <FomodPickBadge
                                  option={option}
                                  selected={selected}
                                  autoTicked={(autoTicked[step.name] ?? []).includes(option.id)}
                                />
                                {selected && (previousTicked[step.name] ?? []).includes(option.id) && (
                                  <span className="fp-badge fp-badge--selected" data-testid="fomod-previous" title="Этот вариант был отмечен, когда мод ставили в прошлый раз">как в прошлый раз</span>
                                )}
                              </span>
                              {typeLabels[option.type] && <em>{typeLabels[option.type]}</em>}
                              {selected && <Check size={16} className="option-check" />}
                            </label>
                          );
                        })}
                        {groupErrors[group.id] && (
                          <p className="group-error">{groupErrors[group.id]}</p>
                        )}
                      </fieldset>
                    ))}
                  </div>
                  <aside className="fomod-preview" aria-label="Предпросмотр варианта">
                    <OptionPreviewImage
                      src={shownPreview?.image || module?.image || null}
                      alt={shownPreview?.name || module?.name || "Предпросмотр"}
                    />
                    <div className="fomod-preview-copy">
                      <span className="eyebrow">ПРЕДПРОСМОТР</span>
                      <h4>{shownPreview?.name || module?.name}</h4>
                      <p>
                        {shownPreview?.description ||
                          "Наведите на вариант, чтобы узнать подробности."}
                      </p>
                      <FomodOptionHintDetails hints={shownPreview?.hints} />
                    </div>
                  </aside>
                </div>
              </>
            ) : preparing ? (
              <CancelableProgress
                title="Готовим установщик FOMOD"
                task={task}
                fallback="Читаем ModuleConfig.xml…"
                note="Распаковку архива можно остановить в любой момент."
                cancelling={cancelling}
                onCancel={requestCancel}
              />
            ) : (
              // While «Докачать недостающее» runs, the review stays: its panel shows each step.
              (!busy || summary || fetchRunning) && (
                <div className={`install-review step-${direction > 0 ? "forward" : "back"}`}>
                  {summary && (
                    <section className="fomod-recap">
                      <h3>
                        <Check size={18} />
                        Всё готово к установке
                      </h3>
                      <p>
                        {countText(summary.files, "файл", "файла", "файлов")} в выбранной
                        конфигурации
                      </p>
                      <details open>
                        <summary>Ваш выбор</summary>
                        {summary.choices.map((choice, i) => (
                          <div key={i}>
                            <small>
                              {choice.step} <ChevronRight size={11} /> {choice.group}
                            </small>
                            <b>{choice.options.join(", ") || "Без дополнительных вариантов"}</b>
                          </div>
                        ))}
                      </details>
                    </section>
                  )}
                  {!helperOff && (
                    <HelperPanel
                      hints={shownHints}
                      loading={hintsLoading}
                      mode={helperMode}
                      onModeChange={changeHelperMode}
                      onAction={helperAction}
                      disabled={busy}
                    />
                  )}
                  {!helperOff && needsFetch && (
                    <FetchMissingPanel
                      plan={fetchPlan}
                      loading={fetchLoading}
                      enabled={fetchOn}
                      onToggle={setFetchOn}
                      choices={fetchChoices}
                      onChooseFile={(id, fileId) => setFetchChoices((c) => ({ ...c, [id]: fileId }))}
                      picked={fetchPicked}
                      onPick={(id, value) => setFetchPicked((p) => ({ ...p, [id]: value }))}
                      progress={chain.progress}
                      onOpenUrl={(url) => void run(() => openExternal(url))}
                      disabled={busy}
                    />
                  )}
                  <div className="install-review-grid">
                    <div className="install-configuration">
                      <label className="install-name">
                        Имя мода
                        <input
                          value={name}
                          onChange={(e) => setName(e.target.value)}
                          disabled={busy}
                          autoComplete="off"
                        />
                      </label>
                      {hints?.suggestions.name &&
                        hints.suggestions.name !== name &&
                        !(hints.suggestions.existingMod && mode === "replace") && (
                          <SuggestionChip
                            value={hints.suggestions.name}
                            disabled={busy}
                            onAccept={() => acceptName(hints.suggestions.name!)}
                          />
                        )}
                      {!helperOff && (
                        <label className="install-name install-version">
                          Версия
                          <input
                            value={version}
                            onChange={(e) => setVersion(e.target.value)}
                            disabled={busy}
                            autoComplete="off"
                            placeholder="не указана — запишется дата установки"
                          />
                        </label>
                      )}
                      {hints?.suggestions.version && hints.suggestions.version !== version.trim() && (
                        <SuggestionChip
                          value={hints.suggestions.version}
                          disabled={busy}
                          onAccept={() => setVersion(hints.suggestions.version!)}
                        />
                      )}
                      {analysis.existingMod && (
                        <section className="existing-mod-choice">
                          <p>
                            <AlertTriangle size={15} />«{analysis.existingMod}» уже есть в сборке
                          </p>
                          <div role="group" aria-label="Мод уже существует">
                            {(["replace", "merge", "new"] as const).map((value, i) => (
                              <button
                                key={value}
                                className={mode === value ? "chosen" : ""}
                                aria-pressed={mode === value}
                                onClick={() => setChoice(value)}
                              >
                                {["Заменить", "Объединить", "Другое имя"][i]}
                              </button>
                            ))}
                          </div>
                          <small>
                            {mode === "replace"
                              ? "Старая папка останется в резервной копии."
                              : mode === "merge"
                                ? "Файлы архива будут добавлены в существующий мод."
                                : "Мод будет установлен в отдельную папку."}
                          </small>
                        </section>
                      )}
                      {analysis.bain && (
                        <BainPackages info={analysis.bain} value={bainPick} onChange={setBainPick} disabled={busy} />
                      )}
                      {replacedMod && (
                        <UpdateDiff
                          archive={analysis.archive}
                          modId={replacedMod.id}
                          modName={replacedMod.name}
                          fomodSession={summary?.session ?? null}
                          bainPackages={analysis.bain ? bainPick : null}
                          onReady={setUpdateReady}
                          onPlan={setUpdatePlan}
                        />
                      )}
                      {analysis.existingMod && mode !== "new" ? (
                        // The core keeps a replaced / merged mod where it is (no section applies).
                        <section className="section-picker" title="Раздел не меняется">
                          <div>
                            <Check size={17} />
                            <span>
                              Раздел <b>прежний</b> · мод останется на своём месте в списке
                            </span>
                          </div>
                        </section>
                      ) : (
                        <>
                          <SectionPicker
                            target={summary ? summary.section : analysis.section}
                            value={section}
                            onChange={setSection}
                            onSettings={() => void settings()}
                          />
                          {hints?.suggestions.section && hints.suggestions.section !== section && (
                            <SuggestionChip
                              value={`раздел «${hints.suggestions.section}»`}
                              disabled={busy}
                              onAccept={() => setSection(hints.suggestions.section)}
                            />
                          )}
                        </>
                      )}
                      <label className="install-enable">
                        <input
                          type="checkbox"
                          checked={enable}
                          onChange={(e) => setEnable(e.target.checked)}
                        />
                        Включить после установки
                      </label>
                      <RequirementsPanel
                        requirements={summary?.requirements || analysis.requirements}
                        name={name || analysis.suggestedName}
                      />
                    </div>
                    <div className="install-files-review">
                      <PreviewTree paths={summary?.preview || bainPreview || analysis.preview} empty={analysis.bain ? (bainChosen?.length ? "В выбранных частях нет файлов для мода" : "Отметьте части пакета — здесь появятся их файлы") : undefined} />
                      <section className="install-plugins">
                        <h3>
                          Плагины <span>{(summary?.plugins || bainPlugins || analysis.plugins).length}</span>
                        </h3>
                        {(summary?.plugins || bainPlugins || analysis.plugins).map((plugin) => (
                          <code key={plugin}>{plugin}</code>
                        ))}
                        {!(summary?.plugins || bainPlugins || analysis.plugins).length && (
                          <small>В этой конфигурации плагинов нет</small>
                        )}
                      </section>
                      {analysis.warnings.map((warning) => (
                        <p className="install-warning" key={warning}>
                          <AlertTriangle size={16} />
                          {warning}
                        </p>
                      ))}
                    </div>
                  </div>
                </div>
              )
            )}
          </>
        )}
        {error && (
          <div className="install-error" role="alert">
            <AlertTriangle size={17} />
            <span>{error}</span>
          </div>
        )}
      </div>
      <ReadmeDrawer
        docs={hints?.readme ?? []}
        open={readmeOpen && !!hints?.readme.length}
        target={readme}
        onClose={() => setReadmeOpen(false)}
      />
      {nested && (
        // A FOMOD requirement of «Докачать недостающее»: its own installer window; the chain goes on when it closes.
        <InstallDialog
          key={nested.path}
          path={nested.path}
          onClose={() => {
            nested.done();
            setNested(null);
          }}
          onShowMod={() => {
            nested.done();
            setNested(null);
          }}
          onSettings={onSettings}
        />
      )}
      {/* While a cancelable step runs, its «Отменить» is the only action (in the panel). */}
      {!(installing || preparing) && (
        <footer className="installer-footer">
          {showSettings ? (
            <button
              className="button primary"
              disabled={busy}
              onClick={() => void returnFromSettings()}
            >
              <ArrowLeft size={15} />К установке
            </button>
          ) : result ? (
            <>
              <button className="button" onClick={close}>
                Закрыть
              </button>
              <button className="button primary" onClick={() => onShowMod(result.modName)}>
                Показать в списке
                <ArrowRight size={16} />
              </button>
            </>
          ) : cancelled ? (
            <>
              <button className="button" onClick={close} disabled={busy}>
                Закрыть
              </button>
              <span className="installer-footer-spacer" />
              <button className="button primary" disabled={busy} onClick={() => void restart()}>
                <RotateCcw size={15} />
                {analysis?.layout === "fomod" ? "Пройти установщик заново" : "Вернуться к установке"}
              </button>
            </>
          ) : (
            <>
              {fetchRunning ? (
                <button className="button" onClick={chain.stop}>
                  Остановить докачку
                </button>
              ) : (
                <button className="button" onClick={close} disabled={busy}>
                  Отмена
                </button>
              )}
              <span className="installer-footer-spacer" />
              {(step?.canBack || summary) && (
                <button className="button" disabled={busy} onClick={() => void navigate(true)}>
                  <ArrowLeft size={15} />
                  Назад
                </button>
              )}
              {!step && analysis && (analysis.layout !== "fomod" || summary) && !analysis.bain && <button className="button" disabled={busy} onClick={startTryOn} title={replacedMod ? "Новая версия встанет вместо установленной только в примерочной" : undefined}><Shirt size={16} />{replacedMod ? "Примерить обновление" : "Примерить"}</button>}
              {step ? (
                <button
                  className="button primary"
                  disabled={busy}
                  onClick={() => void navigate(false)}
                >
                  {busy ? "Проверяем…" : step.isLast ? "К итогу" : "Далее"}
                  <ArrowRight size={15} />
                </button>
              ) : (
                <button
                  className="button primary"
                  disabled={busy || !analysis || (analysis.layout === "fomod" && !summary) || (!!analysis.bain && bainPick.length === 0) || (!!replacedMod && !updateReady)}
                  title={replacedMod && !updateReady ? "Сначала посмотрите «Что изменится»" : undefined}
                  onClick={() => void install()}
                >
                  {busy ? "Подготовка…" : "Установить"}
                  {!busy && <PackageOpen size={16} />}
                </button>
              )}
            </>
          )}
        </footer>
      )}
    </Modal>
  );
}
