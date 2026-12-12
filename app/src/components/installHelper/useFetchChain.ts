import { useCallback, useRef, useState } from 'react';
import { api } from '../../api';
import type { DownloadJob, FetchPlan, FetchPlanItem } from '../../api/contract';
import type { FetchProgress } from './FetchMissingPanel';

/** Items the chain will act on: required ones and the optional ones the owner ticked; «manual» is only reported. */
export function chainItems(plan: FetchPlan, picked: Record<string, boolean>): FetchPlanItem[] {
  return plan.items.filter((i) => (i.optional ? !!picked[i.requirementId] : true));
}

/** The file of a download item: the planned one, or the owner's choice for «choose-file». */
const fileOf = (i: FetchPlanItem, choices: Record<string, number | null>) =>
  i.action === 'choose-file' ? choices[i.requirementId] ?? null : i.file?.fileId ?? null;

/** Russian reason why the chain cannot start yet (a file to choose, nothing to do), or null. */
export function chainProblem(plan: FetchPlan | null, choices: Record<string, number | null>, picked: Record<string, boolean>): string | null {
  if (!plan) return 'План докачки ещё не готов.';
  if (plan.blocked) return plan.blocked;
  const items = chainItems(plan, picked);
  const unchosen = items.find((i) => i.action === 'choose-file' && fileOf(i, choices) === null);
  if (unchosen) return `Выберите файл для «${unchosen.name}».`;
  const needNexus = items.some((i) => i.action === 'download-install' || i.action === 'choose-file');
  if (needNexus && plan.account === 'none') return 'Nexus не подключён: скачать не получится. Подключите аккаунт в Настройках или снимите галочку.';
  return null;
}

type Nested = (archive: string) => Promise<void>;

/**
 * «Докачать недостающее»: enable → download (Premium directly, a free account through «Mod Manager Download»)
 * → install each requirement (a plain archive at once with the helper's suggestions, a FOMOD one in its own
 * installer window), one visible step at a time. Returns true when every acted-on item is done; on the first
 * failure (or «Остановить») it stops so the mod itself is not installed.
 */
export function useFetchChain() {
  const [progress, setProgress] = useState<FetchProgress[]>([]);
  const stopped = useRef(false);

  const patch = (id: string, p: Partial<FetchProgress>) =>
    setProgress((rows) => rows.map((r) => (r.requirementId === id ? { ...r, ...p } : r)));

  /** Resolves with the finished job; rejects on failure, cancel or «Остановить». */
  const waitJob = (match: (j: DownloadJob) => boolean, id: string, waitingLink: boolean) =>
    new Promise<DownloadJob>((resolve, reject) => {
      let stop: () => void = () => {};
      const timer = setInterval(() => {
        if (stopped.current) { clearInterval(timer); stop(); reject(new Error('Докачка остановлена.')); }
      }, 300);
      stop = api.onDownloadJobs((jobs) => {
        const job = jobs.find(match);
        if (!job) { if (waitingLink) patch(id, { stage: 'waiting-link', percent: null }); return; }
        if (job.state === 'done' && job.path) { clearInterval(timer); stop(); resolve(job); return; }
        if (job.state === 'failed' || job.state === 'canceled') {
          clearInterval(timer); stop();
          reject(new Error(job.error || (job.state === 'canceled' ? 'Загрузка отменена.' : 'Загрузка не удалась.')));
          return;
        }
        patch(id, { stage: 'downloading', percent: job.sizeBytes ? Math.min(100, (job.doneBytes / job.sizeBytes) * 100) : null, detail: job.fileName });
      });
    });

  const installArchive = async (path: string, nested: Nested) => {
    const analysis = await api.analyzeArchive(path);
    if (analysis.layout === 'fomod') return 'fomod' as const;
    // A plain archive: the helper's name / section / version; a new folder, never over an existing mod.
    const hints = await api.getInstallHints(path, null).catch(() => null);
    const mods = await api.listMods().catch(() => []);
    let name = hints?.suggestions.name || analysis.suggestedName;
    for (let n = 2; mods.some((m) => m.name === name); n++) name = `${hints?.suggestions.name || analysis.suggestedName} (${n})`;
    await api.installMod({ archive: path, name, mode: 'new', fomodSession: null, enable: true, section: hints?.suggestions.section ?? null, version: hints?.suggestions.version ?? null });
    void nested;
    return 'done' as const;
  };

  const run = useCallback(async (plan: FetchPlan, choices: Record<string, number | null>, picked: Record<string, boolean>, nested: Nested): Promise<boolean> => {
    stopped.current = false;
    const items = chainItems(plan, picked);
    setProgress(items.map((i) => ({
      requirementId: i.requirementId, name: i.name,
      stage: i.action === 'manual' ? 'skipped' : 'waiting', percent: null,
      detail: i.action === 'manual' ? 'найдите вручную' : null,
    })));
    for (const item of items) {
      if (item.action === 'manual') continue;
      if (stopped.current) { patch(item.requirementId, { stage: 'skipped', detail: 'остановлено' }); return false; }
      try {
        if (item.action === 'enable') {
          if (item.enableModId === null) throw new Error('Не найден мод, который нужно включить.');
          patch(item.requirementId, { stage: 'enabling' });
          await api.setModsEnabled([item.enableModId], true);
          patch(item.requirementId, { stage: 'done', detail: 'включён' });
          continue;
        }
        const fileId = fileOf(item, choices);
        if (item.modId === null || fileId === null) throw new Error('Не выбран файл Nexus.');
        const since = Date.now();
        let job: DownloadJob;
        if (plan.account === 'premium') {
          patch(item.requirementId, { stage: 'downloading', percent: 0 });
          const started = await api.downloadNexusFile(item.modId, fileId);
          job = await waitJob((j) => j.id === started.id, item.requirementId, false);
        } else {
          patch(item.requirementId, { stage: 'waiting-link', detail: 'страница Nexus открыта в браузере' });
          await api.openNexusPage(item.modId, true);
          const modId = item.modId;
          job = await waitJob((j) => j.modId === modId && Date.parse(j.startedAt) >= since - 2000, item.requirementId, true);
        }
        patch(item.requirementId, { stage: 'installing', percent: null, detail: job.fileName });
        const outcome = await installArchive(job.path!, nested);
        if (outcome === 'fomod') {
          patch(item.requirementId, { stage: 'fomod', detail: 'отметьте варианты и нажмите «Установить»' });
          await nested(job.path!);
        }
        patch(item.requirementId, { stage: 'done', percent: null, detail: job.fileName });
      } catch (e) {
        patch(item.requirementId, { stage: 'failed', detail: e instanceof Error ? e.message : String(e) });
        return false;
      }
    }
    return true;
  }, []);

  return {
    progress,
    run,
    stop: () => { stopped.current = true; },
    reset: () => { stopped.current = false; setProgress([]); },
  };
}
