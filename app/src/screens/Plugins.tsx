import { SortControls, RulePrompt } from "../components/SortControls";
import { useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  Search,
  ArrowDownUp,
  ShieldAlert,
  LockKeyhole,
  LockKeyholeOpen,
  GripVertical,
} from "lucide-react";
import { api } from "../api";
import { useApp } from "../state/store";
import { groupDigits, plural } from "../format";

export function PluginsScreen({ onSort }: { onSort: () => void }) {
  const { plugins, limits, run, refreshPlugins, rememberMove } = useApp();
  const [search, setSearch] = useState("");
  const [problemOnly, setProblemOnly] = useState(false);
  const [dragName, setDragName] = useState<string | null>(null);
  const [dropName, setDropName] = useState<string | null>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const problemCount = plugins.filter(
    (plugin) => plugin.problems.length,
  ).length;
  const visible = useMemo(
    () =>
      plugins.filter(
        (p) =>
          p.name.toLowerCase().includes(search.toLowerCase()) &&
          (!problemOnly || p.problems.length),
      ),
    [plugins, search, problemOnly],
  );
  const virtual = useVirtualizer({
    count: visible.length,
    getScrollElement: () => viewport.current,
    estimateSize: () => 40,
    overscan: 12,
  });
  return (
    <section className="screen-panel plugins-screen">
      <div className="screen-heading">
        <div>
          <span className="eyebrow">ПОРЯДОК ЗАГРУЗКИ</span>
          <h2>Плагины</h2>
        </div>
        <div className="plugin-gauges">
          {limits &&
            [
              { name: "Полные", value: limits.full, max: limits.fullMax },
              { name: "Лёгкие", value: limits.light, max: limits.lightMax },
            ].map((g) => (
              <div key={g.name}>
                <label>
                  {g.name}
                  <b>
                    {groupDigits(g.value)} <span>/ {groupDigits(g.max)}</span>
                  </b>
                </label>
                <i>
                  <i
                    style={{
                      width: `${Math.min(100, (g.value / g.max) * 100)}%`,
                    }}
                  />
                </i>
              </div>
            ))}
        </div>
        <button className="button primary" onClick={onSort}>
          <ArrowDownUp size={16} />
          Сортировать LOOT
        </button>
      </div>
      <div className="plugin-sort-controls">
        <SortControls />
      </div>
      <RulePrompt kind="plugin" />
      <div className="plugins-toolbar">
        <label className="search-box glass">
          <Search size={18} />
          <input
            aria-label="Поиск плагинов"
            value={search}
            onChange={(e) => {
              setSearch(e.target.value);
              virtual.scrollToOffset(0);
            }}
            placeholder="Поиск по плагинам…"
          />
        </label>
        <button
          className={`button ${problemOnly ? "highlight" : ""}`}
          onClick={() => {
            setProblemOnly(!problemOnly);
            virtual.scrollToOffset(0);
          }}
        >
          <ShieldAlert size={16} />
          {problemCount}{" "}
          {plural(problemCount, "проблема", "проблемы", "проблем")}
        </button>
      </div>
      <div className="plugin-table glass">
        <div className="plugin-grid table-header">
          <span />
          <span />
          <span>ИНДЕКС</span>
          <span>ПЛАГИН</span>
          <span>ТИП</span>
          <span>ИСТОЧНИК / ПРОБЛЕМЫ</span>
          <span />
        </div>
        <div
          className="plugin-viewport"
          data-testid="plugins-viewport"
          ref={viewport}
        >
          <div
            className="virtual-space"
            style={{ height: virtual.getTotalSize() }}
          >
            {virtual.getVirtualItems().map((row) => {
              const plugin = visible[row.index];
              return (
                <div
                  className={`plugin-grid plugin-row ${dropName === plugin.name ? "drop-target" : ""}`}
                  key={plugin.name}
                  style={{
                    height: row.size,
                    top: Math.round(row.start),
                  }}
                  draggable={!plugin.locked}
                  onDragStart={(e) => {
                    setDragName(plugin.name);
                    e.dataTransfer.setData("text/plain", plugin.name);
                  }}
                  onDragEnd={() => {
                    setDragName(null);
                    setDropName(null);
                  }}
                  onDragOver={(e) => {
                    e.preventDefault();
                    setDropName(plugin.name);
                  }}
                  onDrop={(e) => {
                    e.preventDefault();
                    const name = dragName;
                    setDragName(null);
                    setDropName(null);
                    if (name && name !== plugin.name)
                      void run(async () => {
                        const previousIndex = plugins.findIndex(
                          (row) => row.name === name,
                        );
                        await api.movePlugins([name], plugins.indexOf(plugin));
                        await rememberMove("plugin", name, previousIndex);
                        await refreshPlugins();
                      });
                  }}
                >
                  <GripVertical size={14} />
                  <input
                    aria-label={`Включить ${plugin.name}`}
                    type="checkbox"
                    disabled={plugin.isPrimary}
                    checked={plugin.enabled}
                    onChange={(e) =>
                      void run(async () => {
                        await api.setPluginsEnabled(
                          [plugin.name],
                          e.target.checked,
                        );
                        await refreshPlugins();
                      })
                    }
                  />
                  <code className={plugin.isLight ? "light-index" : ""}>
                    {plugin.loadIndex || "—"}
                  </code>
                  <span className="plugin-name">{plugin.name}</span>
                  <span
                    className="plugin-badges"
                    title={
                      plugin.isMaster && plugin.isLight
                        ? "Лёгкий мастер (ESM + ESL)"
                        : undefined
                    }
                  >
                    {plugin.isMaster && <i className="chip-master">MASTER</i>}
                    {plugin.isLight && <i className="chip-light">LIGHT</i>}
                  </span>
                  <span
                    className={`plugin-provider ${plugin.problems.length ? "problem" : ""}`}
                    title={plugin.problems.map((p) => p.text).join("\n")}
                  >
                    {plugin.problems.length ? (
                      <>
                        <ShieldAlert size={13} />
                        {plugin.problems[0].text}
                      </>
                    ) : (
                      plugin.providerModName || "Файлы игры"
                    )}
                  </span>
                  <button
                    className={`plugin-lock ${plugin.locked ? "locked" : ""}`}
                    title={
                      plugin.locked
                        ? "Закреплён на текущем индексе"
                        : "Закрепить на текущем индексе"
                    }
                    aria-label={`${plugin.locked ? "Открепить" : "Закрепить"} ${plugin.name}`}
                    onClick={() =>
                      void run(async () => {
                        await api.setPluginLocked(
                          [plugin.name],
                          !plugin.locked,
                        );
                        await refreshPlugins();
                      })
                    }
                  >
                    {plugin.locked ? (
                      <LockKeyhole size={15} />
                    ) : (
                      <LockKeyholeOpen size={15} />
                    )}
                  </button>
                </div>
              );
            })}
          </div>
          {!visible.length && (
            <div className="no-results">
              <h3>Плагины не найдены</h3>
              <p>Измените поисковый запрос.</p>
            </div>
          )}
        </div>
        <footer className="scroll-foot">
          <span>
            ✦ {visible.length.toLocaleString("ru-RU")}{" "}
            {plural(visible.length, "плагин", "плагина", "плагинов")}
          </span>
          <span>
            00–FD <span className="muted">·</span> FE:000–FE:FFF
          </span>
        </footer>
      </div>
    </section>
  );
}
