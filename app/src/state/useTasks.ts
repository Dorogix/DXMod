import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { TaskInfo } from "../api/contract";

type TaskOutcome = NonNullable<TaskInfo["outcome"]>;
export interface DisplayTask extends TaskInfo {
  finishedAt: number | null;
  outcome: TaskOutcome | null;
  fading: boolean;
}

function outcomeOf(task: TaskInfo): TaskOutcome | null {
  if (task.outcome !== undefined) return task.outcome;
  // Compatibility only: an older running core may omit outcome until it is restarted.
  const text = [task.title, task.detail].filter(Boolean).join(" · ");
  const complete = task.progress !== null && task.progress >= 1;
  const failureTitle = /^(?:ошибка|не удалось|сбой|failed|error)|(?:·|—|:)\s*(?:ошибка|сбой)|установлен[аоы]? с ошибками/i.test(task.title);
  if ((complete || failureTitle) && /не удалось|ошибк|сбой|failed|error/i.test(text.replace(/ошиб(?:ок|ки|ка)\s*:\s*0\b|(?:0|без) ошибок/gi, ""))) return "failed";
  if (/остановлен|отмен[еёа]|cancell?ed/i.test(text)) return "cancelled";
  return complete ? "done" : null;
}
const signature = (task: TaskInfo) => JSON.stringify([task.title, task.detail, outcomeOf(task)]);
const lifetime = (task: DisplayTask) => task.outcome === "failed" ? 12000 : 4000;
const fadeDuration = 450;

export function useTasks() {
  const [tasks, setTasks] = useState<DisplayTask[]>([]);
  const dismiss = useRef<(id: string) => void>(() => {});
  const dismissTask = useCallback((id: string) => dismiss.current(id), []);
  useEffect(() => {
    const entries = new Map<string, DisplayTask>();
    // A repeated terminal snapshot must not resurrect a notice after it expires or is clicked.
    const retired = new Map<string, string>();
    let timer: ReturnType<typeof setTimeout>;
    const publish = () => {
      clearTimeout(timer);
      const now = Date.now();
      let nextExpiry = Infinity;
      for (const [id, task] of entries) {
        if (task.finishedAt === null) continue;
        const fadeAt = task.finishedAt + lifetime(task);
        const expiry = fadeAt + fadeDuration;
        if (expiry <= now) { retired.set(id, signature(task)); entries.delete(id); }
        else {
          task.fading = now >= fadeAt;
          nextExpiry = Math.min(nextExpiry, task.fading ? expiry : fadeAt);
        }
      }
      setTasks([...entries.values()].map(task => ({ ...task })));
      if (Number.isFinite(nextExpiry)) timer = setTimeout(publish, Math.max(1, nextExpiry - now));
    };
    dismiss.current = id => {
      const task = entries.get(id);
      if (!task || task.finishedAt === null) return;
      retired.set(id, signature(task)); entries.delete(id); publish();
    };
    const unsubscribe = api.onTasks(incoming => {
      const ids = new Set(incoming.map(task => task.id));
      const now = Date.now();
      for (const [id, task] of entries) {
        if (!ids.has(id) && task.finishedAt === null) {
          // Without a final snapshot the outcome is unknown; quietly drop the task.
          entries.delete(id);
        }
      }
      for (const task of incoming) {
        const outcome = outcomeOf(task);
        if (outcome === null) retired.delete(task.id);
        if (outcome !== null && retired.get(task.id) === signature(task)) continue;
        const previous = entries.get(task.id);
        const sameNotice = previous?.outcome === outcome && signature(previous) === signature(task);
        entries.set(task.id, {
          ...task, outcome, fading: false,
          finishedAt: outcome === null ? null : sameNotice ? previous.finishedAt ?? now : now,
        });
      }
      // Retain tombstones only while the backend still repeats those tasks.
      for (const id of retired.keys()) if (!ids.has(id)) retired.delete(id);
      publish();
    });
    return () => { unsubscribe(); clearTimeout(timer); dismiss.current = () => {}; };
  }, []);
  return { tasks, dismissTask };
}
