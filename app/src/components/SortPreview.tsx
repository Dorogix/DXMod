import { useCallback, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  Download,
  LoaderCircle,
  RefreshCw,
  ShieldCheck,
  Trash2,
  Undo2,
} from "lucide-react";
import { api } from "../api";
import type {
  MasterlistInfo,
  PluginSortStyle,
  SortMove,
  SortPreview as Preview,
  SortRule,
  SortScope,
} from "../api/contract";
import { useApp } from "../state/store";
import { countText } from "../format";
import { emitEffect } from "../effects/events";
import { Modal } from "./Dialogs";

const moveKey = (move: SortMove) => `${move.kind}:${move.name}`;
const confidenceLabels = { high: "высокая", medium: "средняя", low: "низкая" };
const errorText = (reason: unknown) =>
  reason instanceof Error ? reason.message : String(reason);

export function SortPreview({
  kind,
  onClose,
}: {
  kind: "mod" | "plugin";
  onClose: () => void;
}) {
  const { refreshMods, refreshPlugins, tasks, setToast, setToastAction, run } =
    useApp();
  const [scope, setScope] = useState<SortScope>(
    kind === "plugin" ? "plugins" : "all",
  );
  const [style, setStyle] = useState<PluginSortStyle>("fix");
  const [tab, setTab] = useState<"preview" | "rules">("preview");
  const [preview, setPreview] = useState<Preview | null>(null);
  const [masterlist, setMasterlist] = useState<MasterlistInfo | null>(null);
  const [rules, setRules] = useState<SortRule[]>([]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [pending, setPending] = useState(false);
  const [canUndo, setCanUndo] = useState(false);
  const [stale, setStale] = useState(false);
  const [error, setError] = useState("");
  const [reload, setReload] = useState(0);
  const generation = useRef(0);
  const refresh = useCallback(async () => {
    await Promise.all([refreshMods(), refreshPlugins()]);
  }, [refreshMods, refreshPlugins]);
  useEffect(() => {
    const current = ++generation.current;
    let changed = false;
    const unsubscribe = api.onModsChanged(() => {
      changed = true;
      setStale(true);
    });
    setBusy(true);
    setError("");
    setPreview(null);
    setSelected(new Set());
    setStale(false);
    api
      .previewSort(scope, style)
      .then((result) => {
        if (generation.current !== current) return;
        setPreview(result);
        setMasterlist(result.masterlist);
        setSelected(
          new Set(result.moves.filter((move) => move.selected).map(moveKey)),
        );
        setStale(changed);
      })
      .catch((reason) => {
        if (generation.current === current) setError(errorText(reason));
      })
      .finally(() => {
        if (generation.current === current) setBusy(false);
      });
    return () => {
      generation.current++;
      unsubscribe();
    };
  }, [scope, style, reload]);
  useEffect(() => {
    let active = true;
    const load = async () => {
      const results = await Promise.allSettled([
        api.listSortRules(),
        api.canUndoSort(),
        api.getMasterlistInfo(),
      ]);
      if (!active) return;
      const [ruleResult, undoResult, masterResult] = results;
      if (ruleResult.status === "fulfilled") setRules(ruleResult.value);
      if (undoResult.status === "fulfilled") setCanUndo(undoResult.value);
      if (masterResult.status === "fulfilled")
        setMasterlist(masterResult.value);
      const failed = results.find((result) => result.status === "rejected");
      if (failed?.status === "rejected") setError(errorText(failed.reason));
    };
    void load();
    return () => {
      active = false;
    };
  }, [reload]);
  const undo = async () => {
    await api.undoSort();
    await refresh();
    setCanUndo(false);
    setReload((value) => value + 1);
    setToast("Последняя сортировка отменена");
  };
  const mutate = async (action: () => Promise<void>) => {
    if (pending) return;
    setPending(true);
    setError("");
    try {
      await action();
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setPending(false);
    }
  };
  const apply = async () => {
    if (!preview || stale) return;
    await mutate(async () => {
      const result = await api.applySort(
        preview.moves.filter((move) => selected.has(moveKey(move))),
      );
      await refresh();
      emitEffect("sort");
      window.dispatchEvent(new Event("dx-sort-applied"));
      setToast(
        `Перемещено ${result.applied}${result.backup ? " · резервная копия сохранена" : ""}${result.skipped ? ` · пропущено ${result.skipped}` : ""}`,
      );
      if (result.backup)
        setToastAction({
          label: "Отменить",
          action: () =>
            void run(async () => {
              await api.undoSort();
              await refresh();
              setToast("Последняя сортировка отменена");
            }),
        });
      onClose();
    });
  };
  const task = tasks.find(
    (task) =>
      task.finishedAt === null &&
      /сорт|loot|sort|поряд|правил|предпросмотр|зависим/i.test(
        `${task.id} ${task.title}`,
      ),
  );
  const selection = (moves: SortMove[], checked: boolean) =>
    setSelected((previous) => {
      const next = new Set(previous);
      moves.forEach((move) =>
        checked ? next.add(moveKey(move)) : next.delete(moveKey(move)),
      );
      return next;
    });
  return (
    <Modal
      title="Предпросмотр сортировки"
      subtitle="УМНЫЙ ПОРЯДОК"
      onClose={onClose}
      wide
    >
      <div className="sort-dialog-tabs" role="tablist" aria-label="Сортировка">
        <button
          role="tab"
          aria-selected={tab === "preview"}
          onClick={() => setTab("preview")}
        >
          Перемещения
        </button>
        <button
          role="tab"
          aria-selected={tab === "rules"}
          onClick={() => setTab("rules")}
        >
          Правила <span>{rules.length}</span>
        </button>
      </div>
      {error && (
        <div className="sort-error" role="alert">
          <AlertTriangle size={18} />
          <span>{error}</span>
          <button
            className="button small-button"
            disabled={busy || pending}
            onClick={() => setReload((value) => value + 1)}
          >
            Повторить
          </button>
        </div>
      )}
      {tab === "preview" ? (
        <>
          <div className="sort-scope segmented" aria-label="Область сортировки">
            {(["all", "mods", "plugins"] as const).map((value, index) => (
              <button
                key={value}
                disabled={busy || pending}
                aria-pressed={scope === value}
                className={scope === value ? "active" : ""}
                onClick={() => setScope(value)}
              >
                {["Всё", "Моды", "Плагины"][index]}
              </button>
            ))}
          </div>
          {scope !== "mods" && (
            <div className="plugin-sort-style">
              <div className="segmented" aria-label="Стиль сортировки плагинов">
                {(["fix", "loot"] as const).map((value, index) => (
                  <button
                    key={value}
                    disabled={busy || pending}
                    aria-pressed={style === value}
                    className={style === value ? "active" : ""}
                    title={
                      value === "loot"
                        ? "Может переставить сотни плагинов — для готовых сборок обычно не нужно"
                        : "Минимальные перемещения для исправления зависимостей и правил"
                    }
                    onClick={() => setStyle(value)}
                  >
                    {["Исправить проблемы", "Полная сортировка LOOT"][index]}
                  </button>
                ))}
              </div>
              {style === "loot" && (
                <p className="loot-warning">
                  <AlertTriangle size={15} />
                  Может переставить сотни плагинов — для готовых сборок обычно
                  не нужно
                </p>
              )}
            </div>
          )}
          <div className="sort-dialog-body" aria-busy={busy || pending}>
            {masterlist && (
              <div
                className={`masterlist-line ${!masterlist.present ? "masterlist-missing" : ""}`}
              >
                <ShieldCheck size={18} />
                <span>
                  {masterlist.present
                    ? `Список LOOT${masterlist.updated ? ` от ${new Date(masterlist.updated).toLocaleDateString("ru-RU")}` : " · дата неизвестна"}`
                    : "Для правил плагинов нужен список LOOT"}
                </span>
                <button
                  className="button small-button"
                  disabled={busy || pending}
                  onClick={() =>
                    void mutate(async () => {
                      setMasterlist(await api.updateMasterlist());
                      setReload((value) => value + 1);
                    })
                  }
                >
                  {masterlist.present ? (
                    <RefreshCw size={14} />
                  ) : (
                    <Download size={14} />
                  )}
                  {masterlist.present
                    ? "Обновить"
                    : "Скачать список правил LOOT"}
                </button>
              </div>
            )}
            {busy ? (
              <div className="sort-progress" role="status">
                <div className="progress-orbit">
                  <LoaderCircle
                    size={54}
                    strokeWidth={1}
                    className="soft-spinner"
                  />
                  <span>✦</span>
                </div>
                <h3>Выстраиваем порядок</h3>
                <p>{task?.title || "Проверяем зависимости и правила"}</p>
                <small>
                  {task?.detail ||
                    "На большой сборке анализ может занять несколько десятков секунд"}
                </small>
                <div
                  className={`sort-progress-track ${task?.progress == null ? "indeterminate" : ""}`}
                >
                  <i
                    style={{
                      width:
                        task?.progress == null
                          ? "40%"
                          : `${task.progress * 100}%`,
                    }}
                  />
                </div>
              </div>
            ) : (
              preview && (
                <>
                  {stale && (
                    <div className="sort-error" role="status">
                      <RefreshCw size={17} />
                      <span>
                        Список или правила изменились. Обновите предпросмотр.
                      </span>
                      <button
                        className="button small-button"
                        disabled={pending}
                        onClick={() => setReload((value) => value + 1)}
                      >
                        Обновить предпросмотр
                      </button>
                    </div>
                  )}
                  {preview.warnings.length > 0 && (
                    <div className="sort-warnings" aria-label="Предупреждения">
                      {preview.warnings.map((warning, index) => (
                        <div
                          key={index}
                          className={`sort-warning severity-${warning.severity}`}
                        >
                          <AlertTriangle size={16} />
                          <div>
                            <p>{warning.text}</p>
                            {warning.names.length > 0 && (
                              <small>{warning.names.join(" · ")}</small>
                            )}
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                  {!preview.moves.length ? (
                    <div className="sort-empty" role="status">
                      <div className="empty-orbit">
                        <Check size={40} strokeWidth={1} />
                      </div>
                      <h3>Порядок в норме — перемещать нечего</h3>
                    </div>
                  ) : (
                    <div className="sort-move-groups">
                      {(["mod", "plugin"] as const).map((moveKind) => {
                        const kindMoves = preview.moves.filter(
                          (move) => move.kind === moveKind,
                        );
                        if (!kindMoves.length) return null;
                        return (
                          <section key={moveKind}>
                            <h3 className="sort-kind-title">
                              {moveKind === "mod" ? "Моды" : "Плагины"}
                              <span>{kindMoves.length}</span>
                            </h3>
                            {(["high", "medium", "low"] as const).map(
                              (confidence) => {
                                const group = kindMoves.filter(
                                  (move) => move.confidence === confidence,
                                );
                                if (!group.length) return null;
                                return (
                                  <div
                                    className="sort-confidence-group"
                                    key={confidence}
                                  >
                                    <header>
                                      <span>
                                        Уверенность{" "}
                                        {confidenceLabels[confidence]}
                                      </span>
                                      <div>
                                        <button
                                          disabled={pending}
                                          onClick={() => selection(group, true)}
                                        >
                                          Выбрать все
                                        </button>
                                        <button
                                          disabled={pending}
                                          onClick={() =>
                                            selection(group, false)
                                          }
                                        >
                                          Снять все
                                        </button>
                                      </div>
                                    </header>
                                    {group.map((move) => (
                                      <label
                                        className="sort-move"
                                        key={moveKey(move)}
                                      >
                                        <input
                                          type="checkbox"
                                          disabled={pending}
                                          aria-label={`Переместить ${move.name}`}
                                          checked={selected.has(moveKey(move))}
                                          onChange={(event) =>
                                            selection(
                                              [move],
                                              event.target.checked,
                                            )
                                          }
                                        />
                                        <div className="move-copy">
                                          <div className="move-title">
                                            <b>{move.name}</b>
                                            <span className="move-position">
                                              #{move.fromIndex} → #
                                              {move.toIndex}
                                            </span>
                                          </div>
                                          <p>{move.reason}</p>
                                          <div className="related-chips">
                                            {move.related.map((name) => (
                                              <span key={name}>{name}</span>
                                            ))}
                                            {move.ruleId && (
                                              <span
                                                className="rule-mark"
                                                title={move.ruleId}
                                              >
                                                правило
                                              </span>
                                            )}
                                          </div>
                                        </div>
                                        <span
                                          className={`confidence confidence-${move.confidence}`}
                                        >
                                          {confidenceLabels[move.confidence]}
                                        </span>
                                      </label>
                                    ))}
                                  </div>
                                );
                              },
                            )}
                          </section>
                        );
                      })}
                    </div>
                  )}
                  <p className="sort-stats">
                    Проверено{" "}
                    {[
                      preview.stats.mods > 0 &&
                        countText(preview.stats.mods, "мод", "мода", "модов"),
                      preview.stats.plugins > 0 &&
                        countText(
                          preview.stats.plugins,
                          "плагин",
                          "плагина",
                          "плагинов",
                        ),
                      countText(
                        preview.stats.rules,
                        "правило",
                        "правила",
                        "правил",
                      ),
                    ]
                      .filter(Boolean)
                      .join(" · ")}{" "}
                    · {(preview.stats.durationMs / 1000).toFixed(1)} с
                  </p>
                </>
              )
            )}
          </div>
        </>
      ) : (
        <div className="sort-dialog-body rules-list">
          {!rules.length && (
            <p className="modal-intro">
              Правил пока нет. Переместите элемент в списке и сохраните его
              положение.
            </p>
          )}
          {rules.map((rule) => (
            <article key={rule.id} className="sort-rule">
              <div>
                <h3>{rule.subject}</h3>
                <p>
                  {rule.relation === "below" ? "ниже" : "выше"}{" "}
                  <b>{rule.target}</b>
                </p>
                {rule.note && <small>{rule.note}</small>}
                <div className="related-chips">
                  <span>{rule.kind === "mod" ? "Моды" : "Плагины"}</span>
                  <span>
                    {rule.source === "builtin"
                      ? "Встроенное · только чтение"
                      : "Ваше правило"}
                  </span>
                </div>
              </div>
              {rule.source === "user" && (
                <button
                  disabled={pending || busy}
                  className="icon-button"
                  aria-label={`Удалить правило ${rule.subject}`}
                  onClick={() =>
                    void mutate(async () => {
                      await api.removeSortRule(rule.id);
                      setRules(await api.listSortRules());
                      setStale(true);
                    })
                  }
                >
                  <Trash2 size={17} />
                </button>
              )}
            </article>
          ))}
        </div>
      )}
      <footer className="sort-dialog-footer">
        {canUndo && (
          <button
            className="button"
            disabled={busy || pending}
            onClick={() => void mutate(undo)}
          >
            <Undo2 size={15} />
            Отменить последнюю сортировку
          </button>
        )}
        <button className="button" onClick={onClose}>
          Закрыть
        </button>
        {tab === "preview" && (
          <button
            className="button primary"
            disabled={busy || pending || stale || !selected.size || !preview}
            onClick={() => void apply()}
          >
            {pending ? (
              <LoaderCircle size={16} className="soft-spinner" />
            ) : (
              <Check size={16} />
            )}
            Применить выбранные ({selected.size})
          </button>
        )}
      </footer>
    </Modal>
  );
}
