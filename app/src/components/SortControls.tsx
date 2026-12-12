import { useEffect, useState, type ReactNode } from "react";
import {
  AlertTriangle,
  ArrowUpDown,
  Check,
  LoaderCircle,
  LockKeyhole,
  MousePointerClick,
  WandSparkles,
  X,
} from "lucide-react";
import { api } from "../api";
import type { SortStatus } from "../api/contract";
import { plural } from "../format";
import { useApp } from "../state/store";

const modeHints = [
  "Только новые для профиля моды и плагины размещаются автоматически, с резервной копией: новые моды — по правилам высокой уверенности, новые плагины — высокой и средней (мастера, правила LOOT). Существующий порядок сохраняется.",
  "После загрузки и изменений DXMod проверяет порядок в фоне и показывает подсказки. Применяйте выбранные перемещения в предпросмотре.",
  "Порядком управляете вы. Предпросмотр и применение сортировки доступны по запросу.",
];
/** How long the text of the last auto placement stays in the chip. */
const RECENT_AUTO_MS = 5 * 60 * 1000;
type Chip = {
  icon: ReactNode;
  text: string;
  title?: string;
  tone?: "good" | "warn";
};
const spinner = <LoaderCircle className="soft-spinner" size={14} />;
/** The status chip: it never claims an order was checked unless the core says so. */
function statusChip(status: SortStatus | null, now: number): Chip {
  if (!status) return { icon: null, text: "Ожидание статуса" };
  if (status.mode === "manual")
    return {
      icon: <MousePointerClick size={14} />,
      text: "Проверка по запросу",
      title:
        "В ручном режиме DXMod сам ничего не проверяет — откройте «Предпросмотр сортировки»",
    };
  if (status.mode === "auto") {
    if (status.busy)
      return {
        icon: spinner,
        text: "Авто: размещение новых…",
        title: "Новые моды и плагины ставятся на место, перед записью делается резервная копия",
      };
    const last = status.lastAuto;
    const at = last ? Date.parse(last.time) : NaN;
    if (last && now - at < RECENT_AUTO_MS)
      return {
        icon: <WandSparkles size={14} />,
        text: last.text,
        title: `${last.text} в ${new Date(at).toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" })}. Отменить можно в «Предпросмотре сортировки».`,
      };
    return {
      icon: <WandSparkles size={14} />,
      text: "Авто: новые ставятся сами",
      title: `${modeHints[0]} Остальной порядок в этом режиме не проверяется — откройте «Предпросмотр сортировки».`,
    };
  }
  // Suggest.
  if (status.busy)
    return { icon: spinner, text: "Проверка…", title: "Проверка порядка в фоне" };
  if (status.error) {
    const hints = status.hints;
    return {
      icon: <AlertTriangle size={14} />,
      text:
        hints === null
          ? "Проверка не удалась"
          : hints > 0
            ? `${hints} ${plural(hints, "подсказка", "подсказки", "подсказок")}, проверено не всё`
            : "Проверено не всё",
      title: status.error,
      tone: "warn",
    };
  }
  if (status.hints === null)
    return { icon: spinner, text: "Проверка…", title: "Проверка порядка в фоне" };
  if (status.hints === 0)
    return {
      icon: <Check size={14} />,
      text: "Порядок в норме",
      title: "Фоновая проверка не нашла, что переставить",
      tone: "good",
    };
  return {
    icon: <ArrowUpDown size={14} />,
    text: `${status.hints} ${plural(status.hints, "подсказка", "подсказки", "подсказок")}`,
    title: "Откройте «Предпросмотр сортировки», чтобы посмотреть и применить",
  };
}
export function SortControls() {
  const { sortMode, setSortMode, sortStatus, run } = useApp();
  const [setting, setSetting] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  // Re-render when the last auto placement stops being recent (`now` may be older than a
  // placement that just arrived: that still counts as recent).
  const lastAutoTime = sortStatus?.lastAuto?.time;
  useEffect(() => {
    if (!lastAutoTime) return;
    const left = Date.parse(lastAutoTime) + RECENT_AUTO_MS - Date.now();
    if (!(left > 0)) return;
    const timer = setTimeout(() => setNow(Date.now()), left + 50);
    return () => clearTimeout(timer);
  }, [lastAutoTime]);
  const chip = statusChip(sortStatus, now);
  return (
    <div className="sort-controls">
      <div className="segmented" aria-label="Режим сортировки">
        {(["auto", "suggest", "manual"] as const).map((mode, index) => (
          <button
            key={mode}
            className={sortMode === mode ? "active" : ""}
            aria-pressed={sortMode === mode}
            title={modeHints[index]}
            disabled={setting}
            onClick={() => {
              setSetting(true);
              void run(() => setSortMode(mode)).finally(() =>
                setSetting(false),
              );
            }}
          >
            {["Авто", "Подсказки", "Ручной"][index]}
          </button>
        ))}
      </div>
      <span
        className={`sort-status${chip.tone ? ` order-${chip.tone}` : ""}${sortMode === "suggest" && (sortStatus?.hints ?? 0) > 0 ? " has-hints" : ""}`}
        role="status"
        title={chip.title}
      >
        {chip.icon}
        {chip.text}
      </span>
    </div>
  );
}
export function RulePrompt({ kind }: { kind: "mod" | "plugin" }) {
  const { rulePrompt, setRulePrompt, run, setToast } = useApp();
  if (!rulePrompt || rulePrompt.kind !== kind) return null;
  return (
    <div className="rule-prompt" role="status">
      <LockKeyhole size={15} />
      <span>
        Запомнить «{rulePrompt.subject}»{" "}
        {rulePrompt.relation === "below" ? "ниже" : "выше"} «{rulePrompt.target}
        »?
      </span>
      <button
        className="small-button button"
        onClick={() =>
          void run(async () => {
            await api.addSortRule(rulePrompt);
            setRulePrompt(null);
            setToast("Правило сохранено");
          })
        }
      >
        Запомнить
      </button>
      <button
        className="icon-button"
        aria-label="Скрыть подсказку правила"
        onClick={() => setRulePrompt(null)}
      >
        <X size={15} />
      </button>
    </div>
  );
}
