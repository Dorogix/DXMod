import { useEffect, useMemo, useRef, useState } from "react";
import {
  Archive,
  Check,
  Download,
  FolderOpen,
  PackagePlus,
  RefreshCw,
  Search,
  X,
} from "lucide-react";
import { api } from "../api";
import type { DownloadRow } from "../api/contract";
import { useApp } from "../state/store";
import { countText, formatBytes } from "../format";
import { Dropdown } from "../components/Dropdown";
import { useNexus } from '../components/NexusContext';
import { NexusQueue } from '../components/NexusQueue';
import { NexusBrowser, NexusUpdates } from '../components/NexusBrowser';
import { NexusDevControls } from '../components/NexusDevControls';
import { apiMode } from '../api';

import { useTryOn } from '../components/TryOn';
import { Shirt } from 'lucide-react';

export function DownloadsScreen({
  onInstall,
  onPick,
  picking,
  initialQuery = "",
}: {
  onInstall: (path: string) => void;
  onPick: () => void;
  picking: boolean;
  initialQuery?: string;
}) {
  const { tasks, run } = useApp();
  const tryOn = useTryOn();
  const { archiveRevision } = useNexus();
  const [rows, setRows] = useState<DownloadRow[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [query, setQuery] = useState(initialQuery);
  const archivesHeading = useRef<HTMLHeadingElement>(null);
  useEffect(() => { if (initialQuery && !loading) archivesHeading.current?.scrollIntoView({ block: "start" }); }, [initialQuery, loading]);
  const [sort, setSort] = useState("newest");
  const [filter, setFilter] = useState("all");
  useEffect(() => {
    let active = true;
    const refresh = () => {
      void api
        .listDownloads()
        .then((value) => {
          if (active) {
            setRows(value);
            setError("");
          }
        })
        .catch((e) => {
          if (active) setError(e instanceof Error ? e.message : String(e));
        })
        .finally(() => {
          if (active) setLoading(false);
        });
    };
    refresh();
    const unsubscribe = api.onModsChanged(refresh);
    return () => {
      active = false;
      unsubscribe();
    };
  }, [archiveRevision]);
  const visible = useMemo(
    () =>
      rows
        .filter(
          (row) =>
            (!query.trim() ||
              `${row.name || ""} ${row.modName || ""} ${row.file}`
                .toLocaleLowerCase()
                .includes(query.trim().toLocaleLowerCase())) &&
            (filter === "all" || (filter === "installed") === row.installed),
        )
        .sort((a, b) =>
          sort === "name"
            ? (a.name || a.modName || a.file).localeCompare(b.name || b.modName || b.file, "ru")
            : sort === "size"
              ? b.sizeBytes - a.sizeBytes
              : Date.parse(b.modified) - Date.parse(a.modified),
        ),
    [rows, query, sort, filter],
  );
  return (
    <section className="screen-panel downloads-screen">
      <NexusQueue onInstall={onInstall} />
      <NexusBrowser />
      <NexusUpdates />
      {import.meta.env.DEV && apiMode === 'mock' && <div className="nexus-download-dev"><NexusDevControls /></div>}
      <h3 ref={archivesHeading} className="nexus-archives-heading"><Archive size={18} />Архивы сборки<span>{rows.length} в папке загрузок</span></h3>
      <div className="download-actions">
        <button className="button primary" onClick={onPick} disabled={picking}>
          <PackagePlus size={17} />
          {picking ? "Выбор файла…" : "Установить мод из файла…"}
        </button>
        <button className="button" onClick={() => void run(() => api.openFolder("downloads"))}>
          <FolderOpen size={16} />
          Открыть папку загрузок
        </button>
      </div>
      {tasks.length > 0 && (
        <div className="download-tasks" aria-label="Задачи установки">
          {tasks.map((task) => (
            <article key={task.id} className={task.finishedAt === null ? "" : "task-finished"}>
              <Download size={18} />
              <div>
                <b>{task.title}</b>
                <small>{task.detail}</small>
                <i className={`task-progress ${task.progress === null ? "indeterminate" : ""}`}>
                  <i
                    style={{ width: task.progress === null ? "35%" : `${task.progress * 100}%` }}
                  />
                </i>
              </div>
              <span>{task.progress === null ? "…" : `${Math.round(task.progress * 100)}%`}</span>
            </article>
          ))}
        </div>
      )}
      <div className="downloads-search">
        <label className="search-box">
          <Search size={18} />
          <input
            aria-label="Поиск по загрузкам"
            placeholder="Найти архив…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          {query && (
            <button
              className="icon-button"
              aria-label="Очистить поиск загрузок"
              onClick={() => setQuery("")}
            >
              <X size={14} />
            </button>
          )}
        </label>
        <Dropdown
          label="Сортировка загрузок"
          value={sort}
          onChange={setSort}
          options={[
            { value: "newest", label: "Сначала новые" },
            { value: "name", label: "По имени" },
            { value: "size", label: "По размеру" },
          ]}
        />
      </div>
      <div className="downloads-filterbar">
        <div className="segmented" aria-label="Фильтр загрузок">
          {["all", "new", "installed"].map((value, i) => (
            <button
              key={value}
              className={filter === value ? "active" : ""}
              aria-pressed={filter === value}
              onClick={() => setFilter(value)}
            >
              {["Все", "Не установленные", "Установленные"][i]}
            </button>
          ))}
        </div>
        <small>
          {countText(visible.length, "архив", "архива", "архивов")} ·{" "}
          {formatBytes(visible.reduce((sum, row) => sum + row.sizeBytes, 0))}
        </small>
      </div>
      {error && (
        <p className="install-error" role="alert">
          {error}
        </p>
      )}
      {loading ? (
        <p className="installer-loading" role="status">
          Читаем папку загрузок…
        </p>
      ) : (
        <div className="archive-list">
          {visible.map((row) => (
            <article
              key={row.path}
              className={`download-row ${row.installed ? "is-installed" : ""}`}
              data-archive={row.file}
            >
              <div className="archive-icon">
                <Archive size={22} />
                <small>{row.file.split(".").pop()?.toUpperCase()}</small>
              </div>
              <div className="download-row-copy">
                <h3 title={row.name || row.modName || row.file}>
                  {row.name || row.modName || row.file}
                </h3>
                <p title={row.file}>
                  {row.name || row.modName ? row.file : "Архив без метаданных"}
                </p>
                <div className="download-row-meta">
                  <span>{row.version ? `v${row.version}` : "Версия не указана"}</span>
                  <span>{formatBytes(row.sizeBytes)}</span>
                  <time dateTime={row.modified}>
                    {new Date(row.modified).toLocaleDateString("ru-RU")}
                  </time>
                  {row.nexusModId !== null && (
                    <small>
                      Nexus #{row.nexusModId}
                      {row.nexusFileId !== null && ` · файл ${row.nexusFileId}`}
                    </small>
                  )}
                </div>
                <span className={`download-state ${row.installed ? "installed" : ""}`}>
                  {row.installed && <Check size={12} />}
                  {row.installed
                    ? row.installedAs
                      ? `Установлен как «${row.installedAs}»`
                      : "Установлен"
                    : "Не установлен"}
                </span>
              </div>
              <div className="to-download-actions"><button
                className={`button small-button ${row.installed ? "" : "install-archive-button"}`}
                onClick={() => onInstall(row.path)}
                aria-label={`${row.installed ? "Переустановить" : "Установить"} ${row.name || row.modName || row.file}`}
              >
                {row.installed ? <RefreshCw size={14} /> : <PackagePlus size={14} />}
                {row.installed ? "Переустановить" : "Установить"}
              </button><button className="button small-button" onClick={() => tryOn.setInstaller(row.path)} aria-label={`Примерить ${row.name || row.file}`}><Shirt size={14} />Примерить</button></div>
            </article>
          ))}
        </div>
      )}
      {!loading && !visible.length && (
        <div className="downloads-empty">
          <Archive size={35} />
          <h3>{rows.length ? "Архивы не найдены" : "Добавьте первый архив"}</h3>
          <p>
            {rows.length
              ? "Измените поиск или фильтр."
              : "Перетащите .7z, .zip или .rar в окно DXMod."}
          </p>
        </div>
      )}
      <div className="downloads-drop-hint">
        <span>✦</span>Архив можно перетащить в любую часть окна<small>.7z · .zip · .rar</small>
      </div>
    </section>
  );
}
