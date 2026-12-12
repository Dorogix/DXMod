import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { api } from "../api";
import type {
  ModRow,
  PluginRow,
  PluginLimits,
  InstanceSummary,
  Executable,
  GameState,
  SortMode,
  SortStatus,
  SortRule,
  Requirement,
} from "../api/contract";
import { usePreflight } from "./usePreflight";
import { useTasks } from "./useTasks";
import { useRegen } from "./useRegen";
import { useTools } from "./useTools";
import { useDedup } from './useDedup';

export type EffectsLevel = "max" | "medium" | "low" | "off";
export type UiScale = "auto" | "100" | "115" | "130" | "150";
export type GlowLevel = "soft" | "bright";
function useAppState() {
  const [mods, setMods] = useState<ModRow[]>([]);
  const [plugins, setPlugins] = useState<PluginRow[]>([]);
  const [limits, setLimits] = useState<PluginLimits | null>(null);
  const [instance, setInstance] = useState<InstanceSummary | null>(null);
  const [instanceLoading, setInstanceLoading] = useState(true);
  const [executables, setExecutables] = useState<Executable[]>([]);
  const [requirements, setRequirements] = useState(new Map<string, Requirement[]>());
  const [focusModName, setFocusModName] = useState<string | null>(null);
  const rememberRequirements = useCallback((name: string, rows: Requirement[]) => {
    setRequirements(previous => new Map(previous).set(name, rows));
  }, []);
  const [game, setGame] = useState<GameState>({ state: "idle" });
  const { tasks, dismissTask } = useTasks();
  // null = not known yet: no mode button is highlighted until the core answers.
  const [sortMode, updateSortMode] = useState<SortMode | null>(null);
  const [sortStatus, setSortStatus] = useState<SortStatus | null>(null);
  // `time` of the last auto placement already shown as a toast (status events repeat it).
  const toastedAuto = useRef<string | null>(null);
  const [uiScale, setUiScale] = useState<UiScale>(() => {
    const saved = localStorage.getItem("dx-ui-scale");
    return ["auto", "100", "115", "130", "150"].includes(saved || "")
      ? (saved as UiScale)
      : "auto";
  });
  const [rulePrompt, setRulePrompt] = useState<Pick<
    SortRule,
    "kind" | "subject" | "relation" | "target"
  > | null>(null);
  const [toastAction, setToastAction] = useState<{
    label: string;
    action: () => void;
  } | null>(null);
  const [effects, setEffects] = useState<EffectsLevel>(
    () => (localStorage.getItem("dx-effects") as EffectsLevel) || "max",
  );
  const [theme, setTheme] = useState<"light" | "dark">(() => localStorage.getItem("dx-theme") === "dark" ? "dark" : "light");
  const [systemReduced, setSystemReduced] = useState(() => matchMedia("(prefers-reduced-motion: reduce)").matches);
  const [glow, setGlow] = useState<GlowLevel>(() =>
    localStorage.getItem("dx-glow") === "bright" ? "bright" : "soft",
  );
  const [reduced, setReduced] = useState(
    () =>
      localStorage.getItem("dx-reduced") === "true",
  );
  const [error, setError] = useState("");
  const [toast, setToast] = useState("");
  const [toastKind, setToastKind] = useState<"info" | "crash">("info");
  const showToast = useCallback(
    (message: string, kind: "info" | "crash" = "info") => {
      setToastKind(kind);
      setToastAction(null);
      setToast(message);
    },
    [],
  );
  const preflight = usePreflight(instance ? `${instance.path}:${instance.activeProfile}` : null, showToast);
  const refreshMods = useCallback(async () => {
    setMods(await api.listMods());
  }, []);
  const refreshPlugins = useCallback(async () => {
    const [rows, counts] = await Promise.all([
      api.listPlugins(),
      api.getPluginLimits(),
    ]);
    setPlugins(rows);
    setLimits(counts);
  }, []);
  const regeneration = useRegen(instance ? `${instance.path}:${instance.activeProfile}` : null, game.state === 'running' || game.state === 'preparing', showToast);
  const workshop = useTools(instance ? `${instance.path}:${instance.activeProfile}` : null, refreshMods, showToast);
  const storage = useDedup(instance?.path ?? null, game.state === 'running' || game.state === 'preparing' || workshop.toolRunning || regeneration.regenBusy);
  const loadInstance = useCallback(
    async (summary: InstanceSummary | null) => {
      setInstance(summary);
      setMods([]);
      setPlugins([]);
      setLimits(null);
      setExecutables([]);
      if (!summary) return;
      await Promise.all([
        refreshMods(),
        refreshPlugins(),
        api.listExecutables().then(setExecutables),
        api.getSortMode().then(updateSortMode),
      ]);
    },
    [refreshMods, refreshPlugins],
  );
  const refreshInstance = useCallback(async () => {
    await loadInstance(await api.getInstance());
  }, [loadInstance]);
  const openInstance = async (path: string) => {
    await loadInstance(await api.openInstance(path));
  };
  /** Names the open build (DXMod settings only) and updates the summary without reloading the lists. */
  const saveBuildName = useCallback(async (title: string | null, subtitle: string | null) => {
    const summary = await api.setBuildName(title, subtitle);
    setInstance(summary);
    return summary;
  }, []);
  const run = useCallback(async (action: () => Promise<unknown>) => {
    try {
      await action();
    } catch (e) {
      setError(
        e instanceof Error ? e.message : "Не удалось выполнить действие",
      );
    }
  }, []);
  useEffect(() => {
    void run(refreshInstance).finally(() => setInstanceLoading(false));
    const unsub = [
      api.onGameState(setGame),
      api.onSortStatus((status) => {
        setSortStatus(status);
        updateSortMode(status.mode);
        const last = status.lastAuto;
        if (last && last.time !== toastedAuto.current) {
          toastedAuto.current = last.time;
          // Not again for an old placement (e.g. the snapshot after a window reload).
          if (Date.now() - Date.parse(last.time) < 2 * 60 * 1000)
            showToast(last.text);
        }
      }),
      api.onCloseDeferred(() =>
        showToast(
          "Игра запущена — DXMod закроется сам после выхода из игры и уберёт временные файлы",
        ),
      ),
    ];
    return () => unsub.forEach((fn) => fn());
  }, [refreshInstance, run, showToast]);
  useEffect(() => {
    if (!instance) return;
    return api.onModsChanged(
      () =>
        void run(async () => {
          await Promise.all([refreshMods(), refreshPlugins()]);
        }),
    );
  }, [instance, refreshMods, refreshPlugins, run]);
  useEffect(() => {
    localStorage.setItem("dx-ui-scale", uiScale);
    const resize = () => {
      const scale =
        uiScale === "auto"
          ? Math.min(
              1.5,
              Math.max(1, Math.min(innerWidth / 1600, innerHeight / 900)),
            )
          : Number(uiScale) / 100;
      document.documentElement.style.setProperty(
        "--ui-scale",
        String(Math.round(scale * 100) / 100),
      );
    };
    resize();
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, [uiScale]);
  useEffect(() => {
    if (!rulePrompt) return;
    const timer = setTimeout(() => setRulePrompt(null), 8000);
    return () => clearTimeout(timer);
  }, [rulePrompt]);
  useEffect(() => {
    localStorage.setItem("dx-effects", effects);
  }, [effects]);
  useEffect(() => {
    localStorage.setItem("dx-theme", theme);
  }, [theme]);
  useEffect(() => {
    localStorage.setItem("dx-glow", glow);
    document.documentElement.style.setProperty(
      "--glow-intensity",
      glow === "bright" ? "1" : "0.5",
    );
  }, [glow]);
  useEffect(() => {
    localStorage.setItem("dx-reduced", String(reduced));
  }, [reduced]);
  useEffect(() => {
    if (!toast) return;
    const timer = setTimeout(() => setToast(""), toastAction ? 10000 : 4500);
    return () => clearTimeout(timer);
  }, [toast, toastAction]);
  useEffect(() => {
    setRulePrompt(null);
    setRequirements(new Map());
    setFocusModName(null);
  }, [instance?.path, instance?.activeProfile]);
  const rememberMove = useCallback(
    async (kind: "mod" | "plugin", name: string, oldIndex: number) => {
      const rows =
        kind === "mod" ? await api.listMods() : await api.listPlugins();
      const index = rows.findIndex((row) => row.name === name);
      if (index < 0 || index === oldIndex) return;
      const relation =
        index < oldIndex && index + 1 < rows.length ? "above" : "below";
      const target = rows[index + (relation === "above" ? 1 : -1)];
      if (target)
        setRulePrompt({ kind, subject: name, relation, target: target.name });
    },
    [],
  );
  const setSortMode = async (mode: SortMode) => {
    await api.setSortMode(mode);
    updateSortMode(mode);
  };
  return {
    ...storage,
    ...workshop,
    ...regeneration,
    toolRunning: workshop.toolRunning || regeneration.regenBusy,
    ...preflight,
    mods,
    plugins,
    limits,
    instance,
    instanceLoading,
    openInstance,
    refreshInstance,
    saveBuildName,
    executables,
    requirements,
    rememberRequirements,
    focusModName,
    setFocusModName,
    game,
    tasks,
    dismissTask,
    sortMode,
    sortStatus,
    setSortMode,
    uiScale,
    setUiScale,
    rulePrompt,
    setRulePrompt,
    rememberMove,
    toastAction,
    setToastAction,
    effects,
    setEffects,
    theme,
    setTheme,
    setSystemReduced,
    glow,
    setGlow,
    reduced: reduced || systemReduced,
    setReduced,
    error,
    setError,
    toast,
    toastKind,
    setToast: showToast,
    refreshMods,
    refreshPlugins,
    run,
  };
}
const AppContext = createContext<ReturnType<typeof useAppState> | null>(null);
export function AppProvider({ children }: { children: ReactNode }) {
  const state = useAppState();
  return <AppContext.Provider value={state}>{children}</AppContext.Provider>;
}
export function useApp() {
  const state = useContext(AppContext);
  if (!state) throw new Error("AppProvider missing");
  return state;
}
