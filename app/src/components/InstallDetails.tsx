import { useEffect, useState } from "react";
import { AlertTriangle, Check, ExternalLink, File, Folder, FolderPlus, Info } from "lucide-react";
import { api, openExternal } from "../api";
import type { AutoSectionsSettings, Requirement, SectionTarget } from "../api/contract";
import { useApp } from "../state/store";
import { Dropdown } from "./Dropdown";
import { countText, sectionName } from "../format";

export const missingRequired = (requirements: Requirement[]) =>
  requirements.filter(
    (r) => r.severity === "required" && (r.status === "missing" || r.status === "disabled"),
  );

export function RequirementsPanel({
  requirements,
  name,
}: {
  requirements: Requirement[];
  name: string;
}) {
  const { run } = useApp();
  const missing = missingRequired(requirements);
  const uncertain = requirements.some((r) => r.severity === "required" && r.status === "unknown");
  return (
    <section
      className={`requirements-panel ${missing.length ? "requirements-warning" : ""}`}
      aria-label="Нужно для работы"
    >
      <h3>{missing.length ? <AlertTriangle size={17} /> : <Check size={17} />}Нужно для работы</h3>
      <p className="requirements-headline">
        {missing.length
          ? `Не хватает ${countText(missing.length, "мода", "модов", "модов")} — без ${missing.length === 1 ? "него" : "них"} «${name}» не заработает`
          : uncertain
            ? "Некоторые требования нужно проверить"
            : requirements.length
              ? "Всё необходимое есть ✓"
              : "Дополнительные требования не указаны"}
      </p>
      <div className="requirement-list">
        {requirements.map((r) => (
          <article key={r.id} className={`requirement-row status-${r.status}`}>
            <span className="requirement-status-icon">
              {r.status === "ok" ? (
                <Check size={15} />
              ) : r.status === "unknown" ? (
                <Info size={15} />
              ) : (
                <AlertTriangle size={15} />
              )}
            </span>
            <div>
              <b>{r.name}</b>
              <small>{r.reason}</small>
              {r.provider && <small className="requirement-provider">{r.provider}</small>}
            </div>
            <div className="requirement-status">
              <span>
                {
                  {
                    ok: "есть ✓",
                    disabled: "выключен",
                    missing: "не найден",
                    unknown: "неизвестно",
                  }[r.status]
                }
              </span>
              <small>{r.severity === "required" ? "Обязательно" : "По желанию"}</small>
              {r.status === "disabled" && <small>Включите в списке модов</small>}
              {r.status === "missing" && r.url && (
                <button className="text-link" onClick={() => void run(() => openExternal(r.url!))}>
                  Где взять
                  <ExternalLink size={12} />
                </button>
              )}
            </div>
          </article>
        ))}
      </div>
    </section>
  );
}

interface TreeNode {
  name: string;
  children: Map<string, TreeNode>;
}
export function PreviewTree({ paths, empty }: { paths: string[]; empty?: string }) {
  const root: TreeNode = { name: "", children: new Map() };
  for (const path of paths) {
    let node = root;
    for (const name of path.replace(/\\/g, "/").split("/").filter(Boolean)) {
      if (!node.children.has(name)) node.children.set(name, { name, children: new Map() });
      node = node.children.get(name)!;
    }
  }
  const render = (node: TreeNode, depth: number) => (
    <li key={node.name} className={node.name === "Root" && depth === 0 ? "root-files" : ""}>
      {node.children.size ? (
        <details open={depth < 2}>
          <summary>
            <Folder size={14} />
            <span>{node.name}</span>
            {node.name === "Root" && depth === 0 && (
              <span className="install-badge">Рядом с игрой</span>
            )}
          </summary>
          <ul>{[...node.children.values()].map((child) => render(child, depth + 1))}</ul>
        </details>
      ) : (
        <span className="tree-file">
          <File size={13} />
          {node.name}
        </span>
      )}
    </li>
  );
  return (
    <details className="preview-tree" open>
      <summary>
        <Folder size={16} />
        Файлы установки{" "}
        <small>{countText(paths.length, "путь", "пути", "путей")} в предпросмотре</small>
      </summary>
      {paths.some((path) => /^Root[\\/]/i.test(path)) && (
        <p className="root-note">
          <Info size={14} />
          Root — эти файлы лягут рядом с SkyrimSE.exe на время игры
        </p>
      )}
      <ul>{[...root.children.values()].map((node) => render(node, 0))}</ul>
      {!paths.length && <p className="muted">{empty ?? "Предпросмотр файлов пуст"}</p>}
    </details>
  );
}

export function SectionPicker({
  target,
  value,
  onChange,
  onSettings,
}: {
  target: SectionTarget | null;
  value: string | null;
  onChange: (value: string | null) => void;
  onSettings: () => void;
}) {
  const { mods } = useApp();
  const [editing, setEditing] = useState(false);
  // The core names sections like the mod list does (`---- АНИМАЦИИ ----_separator` = «АНИМАЦИИ»),
  // not by `ModRow.displayName`: the auto-section settings and the install request compare with it.
  const sections = [
    ...new Set(mods.filter((mod) => mod.isSeparator).map((mod) => sectionName(mod.name))),
  ];
  return (
    <section className="section-picker">
      <div title={target?.reason}>
        <FolderPlus size={17} />
        <span>
          Раздел{" "}
          <b>{value === "" ? "Не раскладывать" : value || target?.section || "Автоматически"}</b>
        </span>
        {value === null && target && !target.exists && <span className="install-badge">новый</span>}
        <button className="text-link" aria-expanded={editing} onClick={() => setEditing(!editing)}>
          Изменить
        </button>
      </div>
      {editing && (
        <Dropdown
          label="Раздел установки"
          value={value === null ? "__auto" : value}
          onChange={(next) => onChange(next === "__auto" ? null : next)}
          options={[
            { value: "__auto", label: "Автоматически" },
            ...sections.map((section) => ({ value: section, label: section })),
            { value: "", label: "Не раскладывать" },
          ]}
        />
      )}
      <button className="text-link section-settings-link" onClick={onSettings}>
        Настроить авто-разделы
        <ExternalLink size={12} />
      </button>
    </section>
  );
}

export function AutoSectionsSettingsCard({ onSaving }: { onSaving?: (saving: boolean) => void } = {}) {
  const { mods } = useApp();
  const [settings, setSettings] = useState<AutoSectionsSettings | null>(null);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  useEffect(() => {
    let active = true;
    void api
      .getAutoSections()
      .then((value) => {
        if (active) setSettings(value);
      })
      .catch((e) => {
        if (active) setError(String(e));
      });
    return () => {
      active = false;
    };
  }, []);
  const sections = [
    ...new Set(mods.filter((mod) => mod.isSeparator).map((mod) => sectionName(mod.name))),
  ];
  const save = async () => {
    if (!settings) return;
    setSaving(true);
    onSaving?.(true);
    setError("");
    setSaved(false);
    try {
      await api.setAutoSections(settings);
      setSaved(true);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
      onSaving?.(false);
    }
  };
  return (
    <div className="settings-card glass auto-sections-settings" id="auto-sections">
      <h3>Авто-разделы</h3>
      <p>Новые моды попадают в раздел своей категории.</p>
      {settings ? (
        <fieldset disabled={saving}>
          <label className="motion-setting">
            <span>
              <b>Авто-разделы</b>
              <small>Раскладывать моды после установки</small>
            </span>
            <input
              type="checkbox"
              role="switch"
              checked={settings.enabled}
              onChange={(e) => {
                setSaved(false);
                setSettings({ ...settings, enabled: e.target.checked });
              }}
            />
          </label>
          <label className="motion-setting">
            <span>
              <b>Создавать новые разделы</b>
              <small>Когда подходящего раздела ещё нет</small>
            </span>
            <input
              type="checkbox"
              role="switch"
              checked={settings.createMissing}
              onChange={(e) => {
                setSaved(false);
                setSettings({ ...settings, createMissing: e.target.checked });
              }}
            />
          </label>
          <table>
            <thead>
              <tr>
                <th>Категория</th>
                <th>Раздел</th>
              </tr>
            </thead>
            <tbody>
              {settings.map.map((row) => (
                <tr key={row.category}>
                  <td>{row.title}</td>
                  <td>
                    <Dropdown
                      label={`Раздел для категории ${row.title}`}
                      value={row.section || "__auto"}
                      options={[
                        { value: "__auto", label: "Автоматически" },
                        ...[...new Set([...sections, ...(row.section ? [row.section] : [])])].map(
                          (section) => ({ value: section, label: section }),
                        ),
                      ]}
                      onChange={(value) => {
                        setSaved(false);
                        setSettings({
                          ...settings,
                          map: settings.map.map((item) =>
                            item.category === row.category
                              ? { ...item, section: value === "__auto" ? null : value }
                              : item,
                          ),
                        });
                      }}
                    />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <button className="button primary" disabled={saving} onClick={() => void save()}>
            {saving ? "Сохранение…" : "Сохранить авто-разделы"}
          </button>
          {saved && (
            <span className="settings-saved" role="status">
              <Check size={14} />
              Сохранено
            </span>
          )}
        </fieldset>
      ) : (
        !error && <p role="status">Загрузка настроек…</p>
      )}
      {error && (
        <p className="install-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
