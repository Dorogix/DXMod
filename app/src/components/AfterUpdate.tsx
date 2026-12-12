import { useEffect, useState } from 'react';
import { AlertTriangle, CheckCircle2, RefreshCw } from 'lucide-react';
import { api } from '../api';
import type { ModUpdatePlan, PreflightReport, PreflightIssue, RestorePlan, SaveInfo, SaveDiagnosis, UpdateBatch } from '../api/contract';
import { useApp } from '../state/store';
import { plural } from '../format';
import { GeneratorRegen } from './Regen';
import '../AfterUpdate.css';

/**
 * «Безопасное обновление», part 2 «Проверки после обновления» (docs\notes\safe-update-design.md): on the installer's success
 * screen after an archive REPLACED a mod — what to rebuild, what the preflight check says now, and whether the newest save
 * still has what it needs. Read-only; reuses «Автоперегенерация», the preflight check and «Доктор сейвов».
 * ChatGPT (brief 56), fixes by the lead.
 */
type SaveState =
  | { status: 'loading' }
  | { status: 'none' }
  | { status: 'error'; message: string }
  | { status: 'result'; info: SaveInfo; diagnosis: SaveDiagnosis };

const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error));
/** «Scripts/OldQuest.pex» → «oldquest» (a save names scripts without folder and extension). */
const scriptName = (value: string) => value.replace(/\\/g, '/').split('/').pop()?.replace(/\.pex$/i, '').toLowerCase() ?? '';
const quoted = (names: string[]) => names.map((name) => (/_separator$/i.test(name) ? `раздел «${name.replace(/_separator$/i, '')}»` : `«${name}»`)).join(', ');
const SEVERITY = { error: 0, warning: 1, info: 2 } as const;

/** part 3 «откат пачки»: the updates since the pinned snapshot and «Откатить все обновления» (planRestore → restoreSnapshot). */
export function UpdateBatchCard({ batch, onDone }: { batch: UpdateBatch; onDone?: () => void }) {
  const { setToast } = useApp();
  const [plan, setPlan] = useState<RestorePlan | null>(null);
  const [stage, setStage] = useState<'idle' | 'planning' | 'confirm' | 'restoring' | 'done'>('idle');
  const [error, setError] = useState('');
  const since = new Date(batch.since).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' });
  const ask = async () => {
    setStage('planning'); setError('');
    try { setPlan(await api.planRestore(batch.snapshotId)); setStage('confirm'); }
    catch (e) { setError(errorText(e)); setStage('idle'); }
  };
  const restore = async () => {
    setStage('restoring'); setError('');
    try { await api.restoreSnapshot(batch.snapshotId); setStage('done'); setToast(`Сборка возвращена к состоянию перед обновлениями (${since})`); onDone?.(); }
    catch (e) { setError(errorText(e)); setStage('confirm'); }
  };
  const back = plan?.modsToBringBack ?? [];
  const missing = back.filter((m) => m.from === 'missing').map((m) => m.mod);
  const returning = back.filter((m) => m.from !== 'missing').map((m) => m.mod);
  const other = plan ? plan.diff.modsEnabled.length + plan.diff.modsDisabled.length + plan.diff.pluginsEnabled.length + plan.diff.pluginsDisabled.length
    + plan.diff.modsMoved + plan.diff.pluginsMoved + plan.diff.iniChanged.length : 0;
  return (
    <section className="au-section" data-testid="au-batch" data-state={stage}>
      <h4>Пачка обновлений</h4>
      <p>
        С {since} {plural(batch.mods.length, 'обновлён', 'обновлено', 'обновлено')} {batch.mods.length} {plural(batch.mods.length, 'мод', 'мода', 'модов')}: {quoted(batch.mods.slice(0, 5))}
        {batch.mods.length > 5 ? ` и ещё ${batch.mods.length - 5}` : ''}. Перед первым DXMod сохранил снимок в «Машине времени».
      </p>
      {stage === 'done' ? (
        <p className="au-good"><CheckCircle2 size={16} aria-hidden="true" />Сборка возвращена к состоянию на {since}.</p>
      ) : stage === 'confirm' || stage === 'restoring' ? (
        <div className="au-confirm" role="group" aria-label="Откат всех обновлений">
          <p>Вернуть сборку к состоянию на {since}?</p>
          <ul>
            {returning.length > 0 && <li>Вернутся прежние версии: {quoted(returning.slice(0, 6))}{returning.length > 6 ? ` и ещё ${returning.length - 6}` : ''}</li>}
            {!!plan?.modsToDisable.length && <li>Выключатся моды, поставленные после: {quoted(plan.modsToDisable.slice(0, 6))} (не удаляются)</li>}
            {other > 0 && <li>Откатятся и другие изменения после {since}: включения, порядок, INI ({other.toLocaleString('ru-RU')})</li>}
            {missing.length > 0 && <li className="au-error">Не вернуть: {quoted(missing)} — прежней папки больше нет</li>}
            <li>Выводы Pandora, BodySlide, DynDOLOD и других, пересобранные после обновлений, останутся новыми — после отката пересоберите их снова</li>
          </ul>
          {plan?.warnings.map((w) => <p key={w} className="au-warning">{w}</p>)}
          {plan?.blocked && <p className="au-error">{plan.blocked}</p>}
          <div className="au-actions">
            <button type="button" className="button small-button" disabled={stage === 'restoring'} onClick={() => { setStage('idle'); setPlan(null); }}>Отмена</button>
            <button type="button" className="button small-button au-danger" data-testid="au-batch-restore" disabled={stage === 'restoring' || !!plan?.blocked} onClick={() => void restore()}>
              {stage === 'restoring' ? 'Возвращаю…' : 'Вернуть'}
            </button>
          </div>
        </div>
      ) : (
        <button type="button" className="button small-button au-batch-button" data-testid="au-batch-undo" disabled={stage === 'planning'} onClick={() => void ask()}>
          {stage === 'planning' ? 'Считаю, что вернётся…' : 'Откатить все обновления…'}
        </button>
      )}
      {error && <p className="au-error" role="alert">{error}</p>}
    </section>
  );
}

export function AfterUpdate({ modName, plan, onShowMod, onPreflight, onSaves, batch, pluginRenames }: {
  modName: string;
  plan: ModUpdatePlan | null;
  onShowMod: (name: string) => void;
  onPreflight?: () => void;
  onSaves?: () => void;
  batch?: UpdateBatch | null;                         // part 3: the open update batch after this replace
  pluginRenames?: { from: string; to: string }[];     // part 3: renamed plugins that kept their place
}) {
  const [report, setReport] = useState<PreflightReport | null>(null);
  const [preflightError, setPreflightError] = useState('');
  const [save, setSave] = useState<SaveState>({ status: 'loading' });
  const [saveName, setSaveName] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    const unsubscribe = api.onPreflight((next) => { if (active) { setReport(next); setPreflightError(''); } });
    api.preflightReport()
      .then((result) => { if (active) { setReport(result); setPreflightError(''); } })
      .catch((error: unknown) => { if (active) setPreflightError(errorText(error)); });
    return () => { active = false; unsubscribe(); };
  }, []);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const latest = (await api.listSaveInfos())[0];
        if (!active) return;
        if (!latest) { setSave({ status: 'none' }); return; }
        setSaveName(latest.name);
        const diagnosis = await api.diagnoseSave(latest.file);
        if (active) setSave({ status: 'result', info: latest, diagnosis });
      } catch (error) {
        if (active) setSave({ status: 'error', message: errorText(error) });
      }
    })();
    return () => { active = false; };
  }, []);

  const lowerMod = modName.toLowerCase();
  const affects = (issue: PreflightIssue) => issue.items.some((item) => item.mod?.toLowerCase() === lowerMod);
  const issues = (report?.issues ?? []).filter((issue) => issue.severity !== 'info');
  const errors = issues.filter((issue) => issue.severity === 'error').length;
  const warnings = issues.length - errors;
  const visibleIssues = [...issues]
    .sort((a, b) => (affects(b) ? 1 : 0) - (affects(a) ? 1 : 0) || SEVERITY[a.severity] - SEVERITY[b.severity])
    .slice(0, 4);
  const preflightState = preflightError ? 'error' : !report ? 'loading' : issues.length ? 'issues' : report.scanning ? 'loading' : 'ok';

  const removedPlugins = new Set((plan?.plugins ?? []).filter((p) => p.change === 'removed').map((p) => p.name.toLowerCase()));
  const removedScripts = new Set((plan?.scriptsRemoved.examples ?? []).map(scriptName));
  let saveState: 'loading' | 'none' | 'ok' | 'warn' | 'bad' | 'error' = save.status === 'none' ? 'none' : save.status === 'error' ? 'error' : 'loading';
  let removedMissing: string[] = [];
  let otherMissing: string[] = [];
  let staleScripts: string[] = [];
  // The plan names at most 8 example scripts: when it removed more, any script the save lacks may be one of them.
  const scriptsPartial = !!plan && plan.scriptsRemoved.count > plan.scriptsRemoved.examples.length;
  if (save.status === 'result') {
    const missing = save.diagnosis.missingPlugins;
    // Without the «Что изменится» plan nobody knows which plugins the update took away: no «было и раньше».
    removedMissing = plan ? missing.filter((name) => removedPlugins.has(name.toLowerCase())) : [];
    otherMissing = plan ? missing.filter((name) => !removedPlugins.has(name.toLowerCase())) : missing;
    staleScripts = save.diagnosis.undefinedScripts
      .filter((item) => !plan || scriptsPartial || removedScripts.has(scriptName(item.script)))
      .map((item) => item.script);
    saveState = removedMissing.length ? 'bad' : staleScripts.length || missing.length ? 'warn' : 'ok';
  }
  const who = save.status === 'result'
    ? [save.info.character, save.info.level != null ? `ур. ${save.info.level}` : null].filter(Boolean).join(', ')
    : '';

  return (
    <section className="au-root" data-testid="au-root" aria-labelledby="au-title">
      <h3 className="au-title" id="au-title">После обновления «{modName}»</h3>

      {plan?.midPlaythrough && (
        <div className="au-mid" data-testid="au-mid" role="alert">
          <AlertTriangle size={18} aria-hidden="true" />
          <span>Это обновление может сломать текущее прохождение — надёжнее начать новую игру</span>
        </div>
      )}

      {!!pluginRenames?.length && (
        <section className="au-section" data-testid="au-renames">
          <h4>Плагины на прежнем месте</h4>
          {pluginRenames.map((r) => (
            <p key={`${r.from}>${r.to}`}>«{r.from}» стал «{r.to}» — он встал на прежнее место в порядке загрузки и сохранил «включён/выключен».</p>
          ))}
        </section>
      )}

      {!!plan?.regen.length && (
        <section className="au-section" data-testid="au-regen">
          <h4>Пересобрать</h4>
          <p className="au-muted">Без пересборки изменения мода могут не попасть в игру</p>
          <div className="au-tools">
            {[...new Set(plan.regen)].map((tool) => <GeneratorRegen key={tool} tool={tool} onShowMod={onShowMod} />)}
          </div>
        </section>
      )}

      <section className="au-section" data-testid="au-preflight" data-state={preflightState} aria-labelledby="au-preflight-title">
        <div className="au-heading">
          <h4 id="au-preflight-title">Предполётная проверка</h4>
          {onPreflight && <button className="button small-button" type="button" data-testid="au-open-preflight" onClick={onPreflight}>Открыть проверку</button>}
        </div>
        {preflightError ? (
          <p className="au-error">Не удалось получить отчёт: {preflightError}</p>
        ) : !report ? (
          <p className="au-muted" role="status"><RefreshCw className="au-spin" size={14} aria-hidden="true" />Проверяю…</p>
        ) : (
          <>
            {issues.length === 0
              ? !report.scanning && <p className="au-good"><CheckCircle2 size={16} aria-hidden="true" />Всё в порядке</p>
              : <p className="au-summary">Ошибок: {errors} · предупреждений: {warnings}</p>}
            {report.scanning && <p className="au-muted" role="status"><RefreshCw className="au-spin" size={14} aria-hidden="true" />Проверка ещё идёт…</p>}
            {visibleIssues.length > 0 && (
              <ul className="au-issues">
                {visibleIssues.map((issue) => (
                  <li className={`au-issue au-issue--${issue.severity}`} key={issue.id}>
                    <strong>{issue.title}</strong>
                    {affects(issue) && <span className="au-tag">касается этого мода</span>}
                    {issue.itemCount > 0 && (
                      <span className="au-muted">{issue.itemCount.toLocaleString('ru-RU')} {plural(issue.itemCount, 'пункт', 'пункта', 'пунктов')}</span>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </>
        )}
      </section>

      <section className="au-section" data-testid="au-save" data-state={saveState} aria-labelledby="au-save-title">
        <div className="au-heading">
          <h4 id="au-save-title">Последнее сохранение</h4>
          {onSaves && <button className="button small-button" type="button" data-testid="au-open-saves" onClick={onSaves}>Открыть «Сейвы»</button>}
        </div>
        {save.status === 'loading' && (
          <p className="au-muted" role="status"><RefreshCw className="au-spin" size={14} aria-hidden="true" />
            {saveName ? `Проверяю сохранение «${saveName}»… Окно можно закрыть — эта проверка не обязательна.` : 'Ищу последнее сохранение…'}
          </p>
        )}
        {save.status === 'none' && <p className="au-muted">Сохранений нет — проверять нечего</p>}
        {save.status === 'error' && <p className="au-error">Не удалось проверить сохранение: {save.message}</p>}
        {save.status === 'result' && (
          <>
            {removedMissing.length > 0 && (
              <p className="au-error">
                Сохранение «{save.info.name}» использует плагины, которых больше нет: {quoted(removedMissing)} — оно может не загрузиться или потерять предметы и задания
              </p>
            )}
            {staleScripts.length > 0 && (
              <p className="au-warning">
                {!plan
                  ? <>В сохранении есть данные скриптов, которых нет в игре: {quoted(staleScripts.slice(0, 5))}{staleScripts.length > 5 ? ` и ещё ${staleScripts.length - 5}` : ''} (не видно, связано ли это с обновлением) — их можно вычистить в «Сейвах»</>
                  : scriptsPartial
                  ? <>В сохранении есть данные скриптов, которых больше нет: {quoted(staleScripts.slice(0, 5))}{staleScripts.length > 5 ? ` и ещё ${staleScripts.length - 5}` : ''} — часть из них, возможно, убрало это обновление; их можно вычистить в «Сейвах»</>
                  : <>В сохранении остались данные убранных скриптов: {quoted(staleScripts)} — их можно вычистить в «Сейвах»</>}
              </p>
            )}
            {otherMissing.length > 0 && (
              <p className="au-warning">
                {plan
                  ? <>Сохранению не хватает плагинов, не связанных с этим обновлением: </>
                  : <>Сохранению «{save.info.name}» не хватает плагинов (отчёт «Что изменится» не посчитан — не видно, связано ли это с обновлением): </>}
                {quoted(otherMissing.slice(0, 5))}{otherMissing.length > 5 ? ` и ещё ${otherMissing.length - 5}` : ''}
              </p>
            )}
            {saveState === 'ok' && (
              <p className="au-good"><CheckCircle2 size={16} aria-hidden="true" />
                Сохранение «{save.info.name}»{who ? ` (${who})` : ''} — нужные ему плагины на месте
              </p>
            )}
          </>
        )}
      </section>

      {batch && batch.mods.length > 0 && <UpdateBatchCard batch={batch} />}
    </section>
  );
}
