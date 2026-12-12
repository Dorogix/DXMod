import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { defaultRangeExtractor, useVirtualizer, type Range } from "@tanstack/react-virtual";
import { Search, SlidersHorizontal, ChevronDown, ArrowUp, ArrowDown, GripVertical, LockKeyhole, LockKeyholeOpen, X, Check, File, ExternalLink, ChevronsDownUp, ChevronsUpDown, Info, PackagePlus, TriangleAlert, Trash2 } from "lucide-react";
import { RequirementsPanel, missingRequired } from "../components/InstallDetails";
import { Dropdown } from "../components/Dropdown";
import { FolderMenu } from "../components/FolderMenu";
import { QuickTools } from "../components/Chrome";
import { SortControls, RulePrompt } from "../components/SortControls";
import { useApp } from "../state/store";
import { useModDrag } from "../state/useModDrag";
import { useNexus } from "../components/NexusContext";
import { api } from "../api";
import { Modal } from "../components/Dialogs";
import { RemoveModsPanel } from "../components/RemoveMods";
import { useModActions, ModListMore, ModRowBadges } from "../components/ModActions";
import type { ModRow, ModConflicts } from "../api/contract";
import { plural, sectionName } from "../format";

import { TryOnModButton, TryOnModChip } from '../components/TryOn';

type Filter = "all" | "enabled" | "disabled" | "conflicts" | "updates";
// Fixed metrics of the inline conflict detail (App.css: .inline-conflicts padding 8+8 and border 1, .conflict-tabs 26+4,
// .conflict-cap 28, file rows 34), so the virtual row gets its exact height: one file needs one line, long lists scroll inside.
const DETAIL_FRAME = 17, DETAIL_TABS = 30, DETAIL_CAP = 28, DETAIL_FILE = 34, DETAIL_MAX_FILES = 8;
/** Foreign mods come from the core as «DLC: X», «Creation Club: X» or «Unmanaged: X» (a folder name cannot contain «:»):
 *  their files live in the game's Data, there is no mod folder to open. */
const hasOwnFolder = (mod: ModRow) => !mod.isSeparator && !/^(DLC|Creation Club|Unmanaged): /.test(mod.name);
function readCollapsed(key: string): Set<number> {
  try { return new Set(JSON.parse(localStorage.getItem(key) || "[]")); } catch { return new Set(); }
}
export function ModsScreen({ onInspect, onSort, onLaunch, onInstall, onData, onCompare, onStarter }: { onData: (target: { path?: string; modId?: number }) => void; onCompare: (path: string) => void; onInspect: (id: number) => void; onSort: () => void; onLaunch: (title: string) => void; onInstall: () => void; onStarter?: () => void }) {
  const { mods, run, reduced, effects, instance, rememberMove, requirements, rememberRequirements, focusModName, setFocusModName, setToast } = useApp();
  const { updates } = useNexus();
  const updatesByName = useMemo(() => new Map(updates?.map(update => [update.modName, update])), [updates]);
  const collapseKey = `dx-sections-v7:${instance?.path}:${instance?.activeProfile}`;
  const [collapsed, setCollapsed] = useState<Set<number>>(() => readCollapsed(collapseKey));
  const loadedKey = useRef(collapseKey);
  useEffect(() => {
    if (loadedKey.current !== collapseKey) { loadedKey.current = collapseKey; setCollapsed(readCollapsed(collapseKey)); }
  }, [collapseKey]);
  useEffect(() => { if (loadedKey.current === collapseKey) localStorage.setItem(collapseKey, JSON.stringify([...collapsed])); }, [collapsed, collapseKey]);
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [category, setCategory] = useState("all");
  const [filtersOpen, setFiltersOpen] = useState(false);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [removeIds, setRemoveIds] = useState<number[] | null>(null);
  const [removing, setRemoving] = useState(false);
  // MO2 parity part 1: the row a list action created or renamed — shown, selected and scrolled to once the list has it.
  const [focusId, setFocusId] = useState<number | null>(null);
  const [scrollToId, setScrollToId] = useState<number | null>(null);
  const actions = useModActions({ mods, selected, onFocus: setFocusId, onRemove: setRemoveIds, onOpenFolder: id => void run(() => api.openModFolder(id)) });
  const anchor = useRef<number | null>(null);
  const [expanded, setExpanded] = useState<number | null>(null);
  const [conflicts, setConflicts] = useState<ModConflicts | null>(null);
  const [conflictTab, setConflictTab] = useState<"overwrites" | "overwrittenBy" | "requirements">("overwrittenBy");
  const [requirementsError, setRequirementsError] = useState("");
  const [requirementsLoading, setRequirementsLoading] = useState(false);
  const [opening, setOpening] = useState<number | null>(null);
  const [closing, setClosing] = useState<number | "all" | null>(null);
  const transitionTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => { if (transitionTimer.current) clearTimeout(transitionTimer.current); }, []);
  const viewport = useRef<HTMLDivElement>(null);
  const { dragged, dropId, ghost, beginDrag, suppressClick } = useModDrag(mods, selected, viewport);
  const lockedSections = useMemo(() => new Set(mods.filter(m => m.isSeparator && m.locked).map(m => m.id)), [mods]);
  const searching = !!search.trim() || filter !== "all" || category !== "all";
  const filtered = useMemo(() => {
    const query = search.trim().toLocaleLowerCase();
    const matches = mods.filter(m => !m.isSeparator && (!query || m.displayName.toLocaleLowerCase().includes(query)) && (category === "all" || m.category === category) &&
      (filter === "all" || filter === "enabled" && m.enabled || filter === "disabled" && !m.enabled || filter === "conflicts" && (m.overwrites > 0 || m.overwritten > 0) || filter === "updates" && !!m.newestVersion && !m.updateIgnored));
    const ids = new Set(matches.map(m => m.id)), sections = new Set(matches.map(m => m.sectionId));
    return mods.filter(m => m.isSeparator ? !searching || sections.has(m.id) : ids.has(m.id));
  }, [mods, search, filter, category, searching]);
  const visible = useMemo(() => filtered.filter(m => m.isSeparator || searching || m.sectionId === null || !collapsed.has(m.sectionId)), [filtered, collapsed, searching]);
  const sections = useMemo(() => visible.flatMap((m, i) => m.isSeparator ? [i] : []), [visible]);
  const stickyIndex = useRef(-1);
  const rangeExtractor = useCallback((range: Range) => {
    stickyIndex.current = [...sections].reverse().find(i => i <= range.startIndex) ?? -1;
    return [...new Set([...(stickyIndex.current >= 0 ? [stickyIndex.current] : []), ...defaultRangeExtractor(range)])].sort((a, b) => a - b);
  }, [sections]);
  const expandedMod = expanded === null ? undefined : mods.find(m => m.id === expanded);
  const detailList = conflictTab === "requirements" ? undefined : conflicts?.[conflictTab];
  const detailTotal = (conflictTab === "overwrites" ? conflicts?.overwritesTotal : conflicts?.overwrittenByTotal) ?? (conflictTab === "overwrites" ? expandedMod?.overwrites : expandedMod?.overwritten) ?? 0;
  const detailCapped = !!detailList && detailTotal > Math.min(2000, detailList.length);
  const detailSize = conflictTab === "requirements" ? 310 : DETAIL_FRAME + DETAIL_TABS + (detailCapped ? DETAIL_CAP : 0) + DETAIL_FILE * Math.min(DETAIL_MAX_FILES, Math.max(1, detailList?.length ?? 1));
  const virtual = useVirtualizer({
    count: visible.length, getScrollElement: () => viewport.current,
    estimateSize: i => visible[i].isSeparator ? 48 : visible[i].id === expanded ? 40 + detailSize : 40,
    overscan: 6, scrollPaddingStart: 48, rangeExtractor,
    getItemKey: useCallback((i: number) => visible[i].id, [visible]),
  });
  const items = virtual.getVirtualItems();
  useEffect(() => {
    if (focusId === null) return;
    const row = mods.find(m => m.id === focusId);
    if (!row) { const timer = setTimeout(() => setFocusId(null), 4000); return () => clearTimeout(timer); }
    setSearch(""); setFilter("all"); setCategory("all");
    const section = row.sectionId;
    if (section !== null) setCollapsed(previous => { if (!previous.has(section)) return previous; const next = new Set(previous); next.delete(section); return next; });
    if (!row.isSeparator) { setSelected(new Set([row.id])); anchor.current = row.id; }
    setFocusId(null); setScrollToId(row.id);
  }, [focusId, mods]);
  useEffect(() => {
    if (scrollToId === null) return;
    const index = visible.findIndex(m => m.id === scrollToId);
    if (index < 0) return;
    // Cleared inside the frame: clearing it here re-ran the effect and its cleanup cancelled the scroll.
    const frame = requestAnimationFrame(() => { virtual.scrollToIndex(index, { align: "center" }); setScrollToId(null); });
    return () => cancelAnimationFrame(frame);
  }, [scrollToId, visible, virtual]);
  useEffect(() => {
    if (!focusModName) return;
    const mod = mods.find(mod => !mod.isSeparator && mod.name === focusModName);
    if (!mod) return;
    setSearch(""); setFilter("all"); setCategory("all");
    setCollapsed(previous => { const next = new Set(previous); if (mod.sectionId !== null) next.delete(mod.sectionId); return next; });
    setSelected(new Set([mod.id])); setExpanded(mod.id); setConflictTab("requirements"); setFocusModName(null);
  }, [focusModName, mods, setFocusModName]);
  const first = items.find(item => item.end > (viewport.current?.scrollTop || 0) + 48);
  const current = visible[first?.index ?? 0];
  const activeId = current?.isSeparator ? current.id : current?.sectionId;
  // Layout effect: re-measure before paint, so an expanded row never shows its old height for a frame.
  useLayoutEffect(() => {
    virtual.measure();
    if (expanded === null) return;
    const frame = requestAnimationFrame(() => {
      const index = visible.findIndex(mod => mod.id === expanded);
      if (index >= 0) virtual.scrollToIndex(index, { align: "auto" });
    });
    return () => cancelAnimationFrame(frame);
  }, [expanded, collapsed, virtual, visible, detailSize]);
  useEffect(() => {
    if (expanded === null) { setConflicts(null); return; }
    let active = true; setConflicts(null);
    void run(async () => { const result = await api.getModConflicts(expanded); if (active) setConflicts(result); });
    return () => { active = false; };
  }, [expanded, run]);
  useEffect(() => {
    if (!expandedMod || conflictTab !== "requirements") return;
    let active = true; setRequirementsLoading(true); setRequirementsError("");
    void api.getModRequirements(expandedMod.id).then(rows => { if (active) rememberRequirements(expandedMod.name, rows); }).catch(e => { if (active) setRequirementsError(e instanceof Error ? e.message : String(e)); }).finally(() => { if (active) setRequirementsLoading(false); });
    return () => { active = false; };
  }, [expandedMod, conflictTab, rememberRequirements]);
  // Reposition only currently mounted rows, never animate scrolling or mount the whole tree.
  const previousPositions = useRef(new Map<string, number>());
  useEffect(() => {
    const elements = viewport.current?.querySelectorAll<HTMLElement>("[data-mod-id]");
    const next = new Map<string, number>();
    elements?.forEach(element => {
      const id = element.dataset.modId!, y = Number(element.dataset.start);
      next.set(id, y); const old = previousPositions.current.get(id);
      if (old !== undefined && old !== y && !reduced && effects !== "off" && !document.hidden) {
        element.querySelector(".row-content")?.animate([{ transform: `translateY(${old - y}px)`, opacity: .4 }, { transform: "translateY(0)", opacity: 1 }], { duration: 240, easing: "cubic-bezier(.2,.8,.2,1)" });
      }
    });
    previousPositions.current = next;
  }, [mods, collapsed, expanded, reduced, effects]);
  const changeSection = (id: number) => {
    if (transitionTimer.current) clearTimeout(transitionTimer.current);
    const close = !collapsed.has(id);
    const apply = () => { setCollapsed(previous => { const next = new Set(previous); if (close) next.add(id); else next.delete(id); return next; }); setClosing(null); if (!close) setOpening(id); };
    if (close && effects !== "off" && !reduced && !document.hidden) { setClosing(id); transitionTimer.current = setTimeout(apply, 140); }
    else apply();
  };
  useEffect(() => { if (opening === null) return; const timer = setTimeout(() => setOpening(null), 350); return () => clearTimeout(timer); }, [opening]);
  const allSections = useMemo(() => mods.filter(m => m.isSeparator).map(m => m.id), [mods]);
  const collapseAll = () => {
    if (transitionTimer.current) clearTimeout(transitionTimer.current);
    if (effects !== "off" && !reduced) { setClosing("all"); transitionTimer.current = setTimeout(() => { setCollapsed(new Set(allSections)); setClosing(null); virtual.scrollToOffset(0); }, 140); }
    else { setCollapsed(new Set(allSections)); virtual.scrollToOffset(0); }
  };
  const select = (event: MouseEvent, mod: ModRow, index: number) => {
    const next = event.ctrlKey || event.metaKey ? new Set(selected) : new Set<number>();
    if (event.shiftKey && anchor.current !== null) {
      const at = visible.findIndex(m => m.id === anchor.current), start = at < 0 ? index : at;
      visible.slice(Math.min(start, index), Math.max(start, index) + 1).filter(m => !m.isSeparator).forEach(m => next.add(m.id));
    } else { if (next.has(mod.id)) next.delete(mod.id); else next.add(mod.id); anchor.current = mod.id; }
    setSelected(next);
    if (!event.ctrlKey && !event.metaKey && !event.shiftKey) setExpanded(next.has(mod.id) ? mod.id : null);
  };
  const toggleConflicts = (id: number) => { setSelected(new Set([id])); setExpanded(previous => previous === id ? null : id); };
  const categories = useMemo(() => [...new Set(mods.flatMap(m => m.category ? [m.category] : []))], [mods]);
  return <div className="mods-layout">
    {dragged.length > 0 && <div className="drag-ghost" ref={ghost}><GripVertical size={18} /><span>{dragged.length === 1 ? mods.find(m => m.id === dragged[0])?.displayName : `Выбрано · ${dragged.length} ${plural(dragged.length, 'мод', 'мода', 'модов')}`}<small>Отпустите над строкой или разделом</small></span></div>}
    <section className="codex-area">
      <div className="list-toolbar"><label className="search-box"><Search size={19} /><input aria-label="Поиск по модам" placeholder="Поиск по модам…" value={search} onChange={e => { setSearch(e.target.value); virtual.scrollToOffset(0); }} />{search && <button className="icon-button" aria-label="Очистить поиск" onClick={() => setSearch("")}><X size={15} /></button>}</label><span className="toolbar-divider" /><button className={`button filter-toggle ${searching ? "highlight" : ""}`} aria-expanded={filtersOpen} onClick={() => setFiltersOpen(!filtersOpen)}><SlidersHorizontal size={16} />Фильтры<ChevronDown size={14} /></button></div>
      {filtersOpen && <div className="filters-panel"><div>{(["all", "enabled", "disabled", "conflicts", "updates"] as Filter[]).map((value, i) => <button key={value} className={filter === value ? "chosen" : ""} onClick={() => { setFilter(value); virtual.scrollToOffset(0); }}>{["Все", "Включены", "Отключены", "С конфликтами", "Обновления"][i]}</button>)}</div><Dropdown label="Категория" value={category} options={[{ value: "all", label: "Все категории" }, ...categories.map(value => ({ value, label: value }))]} onChange={value => { setCategory(value); virtual.scrollToOffset(0); }} /></div>}
      <div className="sort-bar"><div className="smart-sort"><span>Умный порядок</span><SortControls /></div><button className="sort-preview-button" onClick={onSort}>Предпросмотр сортировки<ArrowUp size={13} /></button></div>
      <div className="list-commands"><div className="section-commands"><button className="icon-button" aria-label="Развернуть все разделы" title="Развернуть все разделы" onClick={() => { if (transitionTimer.current) clearTimeout(transitionTimer.current); setClosing(null); setCollapsed(new Set()); }}><ChevronsUpDown size={17} /></button><button className="icon-button" aria-label="Свернуть все разделы" title="Свернуть все разделы" onClick={collapseAll}><ChevronsDownUp size={17} /></button><span>{collapsed.size ? `${collapsed.size} свёрнуто` : "Все разделы"}</span></div><ModListMore onAction={kind => kind === 'overwrite' ? actions.openOverwrite() : kind === 'nexus-sync' ? actions.syncNexus() : actions.start(kind)} /><FolderMenu /><button className="button small-button mods-install-button" onClick={onInstall}><PackagePlus size={15} />Установить мод…</button><QuickTools onLaunch={onLaunch} /></div>
      <RulePrompt kind="mod" />
      <div className={`glass-scroll ${dragged.length ? "is-dragging" : ""}`}>
        <div className="table-header mod-grid"><span /><span /><span title="Приоритет"><span className="wide-label">ПРИОРИТЕТ</span><span className="narrow-label">ПРИОР.</span></span><span>МОД <small>↑</small></span><span>КОНФЛИКТЫ</span><span /></div>
        <div className="list-viewport" ref={viewport} data-testid="mods-viewport"><div className="virtual-space" style={{ height: virtual.getTotalSize() }}>
          {items.map(item => {
            const mod = visible[item.index], sectionLocked = mod.sectionId !== null && lockedSections.has(mod.sectionId), effectiveLocked = mod.locked || sectionLocked;
            const update = updatesByName.get(mod.name) ?? updatesByName.get(mod.displayName) ?? (mod.newestVersion ? updates?.find(update => update.modId === mod.nexusId) : undefined);
            const sticky = mod.isSeparator && item.index === stickyIndex.current;
            return <div key={item.key} data-index={item.index} data-mod-id={mod.id} data-start={item.start} className={`virtual-row ${mod.isSeparator ? "section-row" : ""} ${sticky ? "sticky-section" : ""} ${dropId === mod.id ? "drop-target" : ""} ${opening === mod.sectionId ? "section-opening" : ""} ${closing === "all" || closing !== null && closing === mod.sectionId ? "section-closing" : ""}`} style={{ height: item.size, ...(sticky ? { position: "sticky", top: 0 } : { position: "absolute", top: Math.round(item.start) }), "--row-delay": `${Math.min(7, item.index % 8) * 18}ms` } as React.CSSProperties & { "--row-delay": string }}>
              {mod.isSeparator ? <div className={`chapter-card row-content ${activeId === mod.id ? "in-view" : ""} ${!collapsed.has(mod.id) ? "is-open" : ""} ${mod.color ? "ma-colored" : ""}`} style={mod.color ? { "--section-color": mod.color } as React.CSSProperties : undefined} onContextMenu={e => actions.openMenu(mod, e)} onKeyDown={e => { if (e.key === "F2") { e.preventDefault(); actions.start("section-rename", mod); } }} title={mod.comments ?? undefined}>
                <span className={`timeline-node ${mod.locked ? "node-locked" : ""}`}>{mod.locked && <LockKeyhole size={11} />}</span>
                <button className="section-toggle" aria-label={`${collapsed.has(mod.id) ? "Развернуть" : "Свернуть"} ${sectionName(mod.name)}`} aria-expanded={!collapsed.has(mod.id)} onClick={() => changeSection(mod.id)}><ChevronDown size={17} className={collapsed.has(mod.id) || closing === mod.id ? "collapsed-chevron" : ""} /><span className="section-priority">{String(mod.priority).padStart(4, "0")}</span><h3>{sectionName(mod.name)}</h3></button>
                <button className={`section-lock ${mod.locked ? "locked" : ""}`} aria-label={`${mod.locked ? "Открепить раздел" : "Закрепить раздел"} ${sectionName(mod.name)}`} title={mod.locked ? "Весь раздел закреплён" : "Закрепить весь раздел"} onClick={() => void run(() => api.setModLocked([mod.id], !mod.locked))}>{mod.locked ? <LockKeyhole size={15} /> : <LockKeyholeOpen size={15} />}</button>
              </div> : <>
                <div className={`mod-row row-content mod-grid ${selected.has(mod.id) ? "selected" : ""} ${!mod.enabled ? "disabled-mod" : ""} ${dragged.includes(mod.id) ? "drag-source" : ""}`} draggable={false} onPointerDown={event => { if (!effectiveLocked && !mod.backupOf) beginDrag(event, mod); }} tabIndex={0} role="row" aria-selected={selected.has(mod.id)} onClick={e => { if (!suppressClick()) select(e, mod, item.index); }} onDoubleClick={() => onInspect(mod.id)} onContextMenu={e => { if (!selected.has(mod.id)) { setSelected(new Set([mod.id])); anchor.current = mod.id; } actions.openMenu(mod, e); }} onKeyDown={e => { if (e.target !== e.currentTarget) return; if (e.key === "F2") { e.preventDefault(); if (!mod.backupOf && !/^(DLC|Creation Club|Unmanaged): /.test(mod.name)) actions.start("rename", mod); return; } if (e.key === "Enter") onInspect(mod.id); if (e.key === " " && !e.altKey) { e.preventDefault(); setSelected(new Set([mod.id])); setExpanded(mod.id); } if (!effectiveLocked && e.altKey && ["ArrowUp", "ArrowDown"].includes(e.key)) { e.preventDefault(); void run(async () => { await api.moveMods([mod.id], Math.max(0, mod.priority + (e.key === "ArrowDown" ? 2 : -1))); await rememberMove("mod", mod.name, mod.priority); }); } }}>
                  <GripVertical size={14} className="drag-handle" /><input type="checkbox" aria-label={`Включить ${mod.displayName}`} checked={mod.enabled} disabled={!!mod.backupOf && !mod.enabled} title={mod.backupOf && !mod.enabled ? "Копию мода нельзя включить — так устроено в MO2" : undefined} onClick={e => e.stopPropagation()} onChange={e => void run(() => api.setModsEnabled([mod.id], e.target.checked))} /><span className="priority-number">{String(mod.priority).padStart(4, "0")}</span><span className="mod-name">{mod.displayName}<ModRowBadges mod={mod} /><TryOnModChip mod={mod} /><TryOnModButton mod={mod} />{missingRequired(requirements.get(mod.name) || []).length > 0 && <button className="requirement-row-hint" title={`Нужно для работы · ${missingRequired(requirements.get(mod.name) || []).map(r => r.name).join(", ")}`} aria-label={`Требования ${mod.displayName}`} onClick={e => { e.stopPropagation(); setSelected(new Set([mod.id])); setExpanded(mod.id); setConflictTab("requirements"); }}><i /><span>Нужно для работы</span></button>}{update?.warning ? <span className="mod-update-warning" role="note" title={update.warning} aria-label={update.warning}><TriangleAlert size={13} /><span>{'Проверьте версию игры'}</span></span> : mod.newestVersion && !mod.updateIgnored && <span className="update-dot" title={`Обновление ${mod.newestVersion}`} />}<button className={`row-lock ${effectiveLocked ? "locked" : ""}`} disabled={sectionLocked} title={sectionLocked ? "Закреплён весь раздел" : undefined} aria-label={`${mod.locked ? "Открепить" : "Закрепить"} ${mod.displayName}`} onClick={e => { e.stopPropagation(); void run(() => api.setModLocked([mod.id], !mod.locked)); }}>{effectiveLocked ? <LockKeyhole size={12} /> : <LockKeyholeOpen size={12} />}</button></span>
                  <button className="conflict-counts" title={`↑ Перезаписывает: ${mod.overwrites} · ↓ Перезаписан: ${mod.overwritten}`} aria-label={`Конфликты ${mod.displayName}`} onClick={e => { e.stopPropagation(); toggleConflicts(mod.id); }}><span className="wins"><ArrowUp size={13} />{mod.overwrites || "—"}</span><span className="loses"><ArrowDown size={13} />{mod.overwritten || "—"}</span></button><button className="icon-button row-expand" aria-label={`Раскрыть ${mod.displayName}`} onClick={e => { e.stopPropagation(); toggleConflicts(mod.id); }}><ChevronDown size={14} className={expanded === mod.id ? "expanded-chevron" : ""} /></button>
                </div>
                {expanded === mod.id && <div className="inline-conflicts" style={{ height: detailSize }}><div className="conflict-tabs"><span className="tree-connector">└</span><button className={conflictTab === "overwrittenBy" ? "active" : ""} onClick={() => setConflictTab("overwrittenBy")}>Перезаписан ({conflicts?.overwrittenByTotal ?? mod.overwritten})</button><button className={conflictTab === "overwrites" ? "active" : ""} onClick={() => setConflictTab("overwrites")}>Перезаписывает ({conflicts?.overwritesTotal ?? mod.overwrites})</button><button className={conflictTab === "requirements" ? "active" : ""} onClick={() => setConflictTab("requirements")}>Требования</button><button className="inspect-link" title="Инспектор мода" onClick={() => onInspect(mod.id)}><Info size={14} /></button>{hasOwnFolder(mod) ? <button className="open-mod-files" onClick={() => void run(() => api.openModFolder(mod.id))}><ExternalLink size={13} />Открыть файлы</button> : <span className="open-mod-files unavailable" title="Файлы игры лежат в папке Data: у этой записи нет своей папки">Файлы игры · без папки</span>}</div>
                  {conflictTab !== "requirements" && conflicts && detailCapped && <p className="conflict-cap" role="note">показано {Math.min(2000, conflicts[conflictTab].length)} из {detailTotal.toLocaleString("ru-RU")}<button onClick={() => onData({ modId: mod.id })}>Все в «Данных»</button></p>}
                  <div className="conflict-files">{conflictTab === "requirements" ? <div className="inline-requirements">{requirementsError ? <p className="install-error" role="alert">{requirementsError}</p> : requirements.get(mod.name) ? <RequirementsPanel requirements={requirements.get(mod.name)!} name={mod.displayName} /> : <p role="status">{requirementsLoading ? "Проверяем требования…" : "Откройте требования ещё раз"}</p>}</div> : !conflicts ? <p className="skeleton">Сопоставление файлов…</p> : conflicts[conflictTab].length ? conflicts[conflictTab].slice(0, 2000).map((file, i) => <div key={`${file.path}-${i}`}><File size={13} /><code title={file.path}>{file.path}</code><span>←</span><button title={file.otherModName} onClick={() => onInspect(file.otherModId)}>{file.otherModName}</button>{/\.(dds|nif)$/i.test(file.path) && <button className="vd-conflict-action" onClick={() => onCompare(file.path)}>Сравнить</button>}<button className="vd-conflict-action" onClick={() => onData({ path: file.path })}>Открыть в «Данных»</button></div>) : <p>Пересекающихся файлов нет</p>}</div>
                </div>}
              </>}
            </div>;
          })}
        </div>{!visible.length && !mods.length && <div className="no-results empty-build" data-testid="mods-empty-build"><PackagePlus size={30} /><h3>В сборке пока нет модов</h3><p>Установите первый мод из архива или откройте «Стартовый пакет» — он поставит основу: SKSE, Address Library и исправления.</p><div className="no-results-actions"><button className="button primary" onClick={onInstall}><PackagePlus size={15} />Установить мод…</button>{onStarter && <button className="button" onClick={onStarter}>Стартовый пакет</button>}</div></div>}{!visible.length && mods.length > 0 && <div className="no-results"><Search size={30} /><h3>Ничего не найдено</h3><p>Попробуйте другое название или измените фильтры.</p><button className="button" onClick={() => { setSearch(""); setFilter("all"); setCategory("all"); }}>Сбросить поиск</button></div>}</div>
        <div className="scroll-foot"><span>{selected.size ? <>Выбрано <b>{selected.size}</b><button onClick={() => setSelected(new Set())}>Снять</button><button onClick={() => void run(() => api.setModsEnabled([...selected], true))}><Check size={12} />Включить</button><button onClick={() => void run(() => api.setModsEnabled([...selected], false))}>Отключить</button><button aria-label="Закрепить выбранные" onClick={() => void run(() => api.setModLocked([...selected], true))}><LockKeyhole size={12} /></button><button aria-label="Открепить выбранные" onClick={() => void run(() => api.setModLocked([...selected], false))}><LockKeyholeOpen size={12} /></button><button className="mods-remove-selected" onClick={() => setRemoveIds([...selected])}><Trash2 size={12} />Удалить</button></> : <>{filtered.filter(m => !m.isSeparator).length.toLocaleString("ru-RU")} {plural(filtered.filter(m => !m.isSeparator).length, "мод", "мода", "модов")}<span className="muted">· Ctrl / Shift для выбора</span></>}</span><span>{mods.length > 0 && <>{String(current?.priority || 0).padStart(4, "0")} <span className="muted">/ {mods.length - 1}</span></>}</span></div>
      </div>
    </section>
    {actions.element}
    {removeIds && (
      <Modal title={(n => n === 0 ? 'Удаление недоступно' : n === 1 ? 'Удалить мод' : 'Удалить моды')(mods.filter(m => removeIds.includes(m.id) && !m.isSeparator).length)} subtitle="УДАЛЕНИЕ ИЗ СБОРКИ" onClose={() => { if (!removing) setRemoveIds(null); }}>
        <RemoveModsPanel
          mods={mods.filter(m => removeIds.includes(m.id))}
          onCancel={() => setRemoveIds(null)}
          onDone={message => { setToast(message); setRemoveIds(null); setSelected(new Set()); }}
          onBusyChange={setRemoving}
        />
      </Modal>
    )}
  </div>;
}

