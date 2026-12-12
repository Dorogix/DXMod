import { useEffect, useRef, useState } from 'react';
import { ChevronDown, AlertTriangle } from 'lucide-react';
import { api } from '../api';
import type { ModUpdatePlan, UpdatePluginChange, UpdateDllChange, UpdateFileGroup, UpdateRisk, RegenTool, TaskInfo } from '../api/contract';
import { plural } from '../format';
import '../UpdateDiff.css';

/**
 * «Безопасное обновление», part 1 «Что изменится» (docs\notes\safe-update-design.md): the card the installer shows
 * when an archive replaces an installed mod. Read-only; «Установить» waits for `onReady(true)` (a risky update needs the
 * «Понимаю» tick). ChatGPT (brief 55), fixes by the lead.
 */
const RISK_LABEL: Record<UpdateRisk, string> = { safe: 'Безопасно', careful: 'Осторожно', risky: 'Опасно' };
const REGEN_LABEL: Record<RegenTool, string> = {
  pandora: 'Pandora', bodyslide: 'BodySlide', synthesis: 'Synthesis', texgen: 'TexGen', dyndolod: 'DynDOLOD', xlodgen: 'xLODGen',
};
const PLUGIN_CHANGE = { added: 'новый', removed: 'пропадёт', changed: 'изменится', same: 'без изменений' } as const;
const DLL_CHANGE = { added: 'новая', removed: 'пропадёт', changed: 'изменится' } as const;
const BASIS_TEXT = {
  archive: 'Сравнено со старым архивом из Загрузок.',
  time: 'По времени изменения файлов — может быть неточно.',
  unknown: 'Не удалось определить, какие файлы менялись вручную.',
} as const;

function FileGroup({ label, group }: { label: string; group: UpdateFileGroup }) {
  if (!group.count) return null;
  const remaining = Math.max(0, group.count - group.examples.length);
  return (
    <div className="ud-file-group">
      <strong>{label} · {group.count.toLocaleString('ru-RU')}</strong>
      {group.examples.length > 0 && (
        <ul>{group.examples.map((file, index) => <li key={`${index}-${file}`}><code>{file}</code></li>)}</ul>
      )}
      {remaining > 0 && <span className="ud-muted">и ещё {remaining.toLocaleString('ru-RU')}</span>}
    </div>
  );
}

function PluginRow({ plugin }: { plugin: UpdatePluginChange }) {
  return (
    <article className="ud-item">
      <div className="ud-item__head">
        <strong>{plugin.name}</strong>
        <span className={`ud-tag ud-tag--${plugin.change}`}>{PLUGIN_CHANGE[plugin.change]}</span>
      </div>
      <div className="ud-meta">
        {plugin.active && <span>включён</span>}
        {plugin.light?.to && !plugin.light.from && <span className="ud-danger">станет лёгким (ESL)</span>}
        {plugin.light?.from && !plugin.light.to && <span className="ud-danger">перестанет быть лёгким</span>}
        {plugin.recordsAdded > 0 && <span>+{plugin.recordsAdded} {plural(plugin.recordsAdded, 'запись', 'записи', 'записей')}</span>}
        {plugin.recordsRemoved > 0 && <span>−{plugin.recordsRemoved} {plural(plugin.recordsRemoved, 'запись', 'записи', 'записей')}</span>}
      </div>
      {!!plugin.mastersAdded.length && <div className="ud-detail-line">Новые мастера: {plugin.mastersAdded.join(', ')}</div>}
      {!!plugin.mastersMissing.length && <div className="ud-detail-line ud-danger">Нет в сборке: {plugin.mastersMissing.join(', ')}</div>}
      {!!plugin.mastersRemoved.length && <div className="ud-detail-line">Больше не нужны: {plugin.mastersRemoved.join(', ')}</div>}
      {!!plugin.dependents.length && <div className="ud-detail-line">На него опираются: {plugin.dependents.join(', ')}</div>}
    </article>
  );
}

function DllRow({ dll }: { dll: UpdateDllChange }) {
  return (
    <article className="ud-item">
      <div className="ud-item__head">
        <strong>{dll.name}</strong>
        <span className={`ud-tag ud-tag--${dll.change}`}>{DLL_CHANGE[dll.change]}</span>
      </div>
      {dll.problem && <div className="ud-danger">{dll.problem}</div>}
    </article>
  );
}

export function UpdateDiff({ archive, modId, modName, fomodSession, bainPackages = null, onReady, onPlan }: {
  archive: string;
  modId: number;
  modName: string;
  fomodSession: string | null;
  bainPackages?: string[] | null;   // MO2 parity part 3 stage 2: a BAIN archive is planned with the chosen packages
  onReady: (ok: boolean) => void;
  onPlan?: (plan: ModUpdatePlan | null) => void;   // part 2: the success screen's «После обновления» reuses the plan
}) {
  const requestKey = JSON.stringify([archive, modId, fomodSession, bainPackages]);
  const requestRef = useRef(0);
  const onReadyRef = useRef(onReady);
  onReadyRef.current = onReady;
  const onPlanRef = useRef(onPlan);
  onPlanRef.current = onPlan;
  const [plan, setPlan] = useState<ModUpdatePlan | null>(null);
  const [loadedKey, setLoadedKey] = useState('');
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [task, setTask] = useState<TaskInfo | null>(null);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [consent, setConsent] = useState(false);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    const requestId = ++requestRef.current;
    setPlan(null); setError(''); setLoading(true); setTask(null); setConsent(false); setDetailsOpen(false); setLoadedKey('');
    api.planModUpdate(archive, modId, fomodSession, bainPackages)
      .then((result) => {
        if (requestId !== requestRef.current) return;
        setPlan(result); setLoadedKey(requestKey); setDetailsOpen(result.risk === 'risky');
      })
      .catch((reason: unknown) => {
        if (requestId !== requestRef.current) return;
        setError(reason instanceof Error ? reason.message : String(reason)); setLoadedKey(requestKey);
      })
      .finally(() => { if (requestId === requestRef.current) setLoading(false); });
    return () => { requestRef.current += 1; };
  // eslint-disable-next-line react-hooks/exhaustive-deps -- bainPackages is in requestKey
  }, [archive, modId, fomodSession, requestKey, attempt]);

  useEffect(() => api.onTasks((tasks) => setTask(tasks.find((item) => item.id === 'update-plan' && item.outcome === null) ?? null)), []);

  const current = loadedKey === requestKey && !loading;
  const limitedFomod = !!(plan?.fomod && !fomodSession);
  const ready = current && (!!error || !!(plan && (limitedFomod || plan.risk !== 'risky' || consent)));
  useEffect(() => { onReadyRef.current(ready); }, [ready, requestKey]);
  useEffect(() => { onPlanRef.current?.(current ? plan : null); }, [plan, current]);
  const progress = task?.progress == null ? null : Math.max(0, Math.min(1, task.progress));

  if (loading || !current) {
    return (
      <section className="ud-root" data-testid="ud-root" data-risk="pending">
        <div className="ud-loading" role="status">
          <strong>Сравниваю с установленной версией…</strong>
          {task?.detail && <span>{task.detail}</span>}
          <div className={`ud-progress${progress === null ? ' ud-progress--indeterminate' : ''}`}>
            <div className="ud-progress__value" style={{ width: progress === null ? undefined : `${progress * 100}%` }} />
          </div>
        </div>
      </section>
    );
  }

  if (error || !plan) {
    return (
      <section className="ud-root" data-testid="ud-root" data-risk="error">
        <div className="ud-error" role="alert">
          <strong>Не удалось сравнить с установленной версией</strong>
          <span>{error || 'Ответ не получен.'}</span>
          <button type="button" className="button small-button" data-testid="ud-retry" onClick={() => setAttempt((value) => value + 1)}>Повторить</button>
          <small>Установить можно и так — как раньше, без сравнения.</small>
        </div>
      </section>
    );
  }

  const n = (count: number) => count.toLocaleString('ru-RU');
  const fileCounters = [
    plan.files.added.count ? `+${n(plan.files.added.count)} ${plural(plan.files.added.count, 'новый', 'новых', 'новых')}` : '',
    plan.files.removed.count ? `−${n(plan.files.removed.count)} ${plural(plan.files.removed.count, 'пропадёт', 'пропадут', 'пропадут')}` : '',
    plan.files.changed.count ? `${n(plan.files.changed.count)} ${plural(plan.files.changed.count, 'изменится', 'изменятся', 'изменятся')}` : '',
    plan.files.same ? `${n(plan.files.same)} без изменений` : '',
  ].filter(Boolean);
  const changedPlugins = plan.plugins.filter((plugin) => plugin.change !== 'same');
  const samePlugins = plan.plugins.length - changedPlugins.length;
  const fileGroups = plan.files.added.count > 0 || plan.files.removed.count > 0 || plan.files.changed.count > 0;
  const hasDetails = !limitedFomod && (plan.plugins.length > 0 || plan.scriptsRemoved.count > 0 || plan.dlls.length > 0 || plan.yourChanges.count > 0
    || plan.conflicts.wins > 0 || plan.conflicts.loses > 0 || plan.regen.length > 0 || fileGroups);
  const { wins, loses, mods } = plan.conflicts;

  return (
    <section className="ud-root" data-testid="ud-root" data-risk={plan.risk}>
      <header className="ud-header">
        <div>
          <div className="ud-eyebrow">Обновление «{modName || plan.modName}»</div>
          <h3>Что изменится</h3>
          {(plan.versionFrom || plan.versionTo) && (
            <div className="ud-version">{plan.versionFrom || 'версия не указана'} <span>→</span> {plan.versionTo || 'версия не указана'}</div>
          )}
        </div>
        <span className={`ud-risk ud-risk--${plan.risk}`}>{RISK_LABEL[plan.risk]}</span>
      </header>
      <p className="ud-verdict" data-testid="ud-verdict">{plan.verdict}</p>
      {plan.midPlaythrough && !limitedFomod && (
        <div className="ud-mid-alert" role="alert">
          <AlertTriangle size={17} aria-hidden="true" />
          <span>Не обновляйте посреди прохождения: сохранения могут сломаться. Начните новую игру или оставьте старую версию.</span>
        </div>
      )}
      {!!plan.reasons.length && (
        <ul className="ud-reasons" data-testid="ud-reasons">
          {plan.reasons.map((reason, index) => <li key={`${index}-${reason}`}>{reason}</li>)}
        </ul>
      )}
      {!limitedFomod && (
        <>
          {!!fileCounters.length && <div className="ud-files" data-testid="ud-files">Файлы: {fileCounters.join(' · ')}</div>}
          {hasDetails && (
            <>
              <button type="button" className="ud-details-toggle" data-testid="ud-details-toggle" aria-expanded={detailsOpen}
                onClick={() => setDetailsOpen((value) => !value)}>
                {detailsOpen ? 'Скрыть подробности' : 'Подробнее'}
                <ChevronDown size={15} className={detailsOpen ? 'ud-chevron-open' : ''} aria-hidden="true" />
              </button>
              {detailsOpen && (
                <div className="ud-details">
                  {plan.plugins.length > 0 && (
                    <section className="ud-section" data-testid="ud-plugins">
                      <h4>Плагины</h4>
                      {changedPlugins.map((plugin) => <PluginRow key={plugin.name} plugin={plugin} />)}
                      {samePlugins > 0 && <div className="ud-muted">{changedPlugins.length ? 'и ' : ''}{samePlugins} без изменений</div>}
                    </section>
                  )}
                  {plan.scriptsRemoved.count > 0 && (
                    <section className="ud-section">
                      <h4>Скрипты — пропадут</h4>
                      <FileGroup label="Файлов" group={plan.scriptsRemoved} />
                      <p className="ud-note">Данные этих скриптов останутся в сохранениях.</p>
                    </section>
                  )}
                  {!!plan.dlls.length && (
                    <section className="ud-section">
                      <h4>DLL SKSE</h4>
                      {plan.dlls.map((dll) => <DllRow key={dll.name} dll={dll} />)}
                    </section>
                  )}
                  {plan.yourChanges.count > 0 && (
                    <section className="ud-section">
                      <h4>Ваши изменения</h4>
                      <FileGroup label="Файлов" group={plan.yourChanges} />
                      <p className="ud-note">{BASIS_TEXT[plan.yourChangesBasis]} Прежняя папка останется в <code>dxmod\replaced</code> — свои файлы можно будет забрать оттуда.</p>
                    </section>
                  )}
                  {(wins > 0 || loses > 0) && (
                    <section className="ud-section">
                      <h4>Конфликты</h4>
                      <p>
                        {wins > 0 && <>Новые файлы перекроют {n(wins)} {plural(wins, 'файл', 'файла', 'файлов')} других модов. </>}
                        {loses > 0 && <>{n(loses)} {plural(loses, 'новый файл', 'новых файла', 'новых файлов')} {plural(loses, 'перекроется', 'перекроются', 'перекроются')} другими модами (они выше в списке) — в игре останется их версия. </>}
                        {!!mods.length && <>С кем: {mods.join(', ')}.</>}
                      </p>
                    </section>
                  )}
                  {!!plan.regen.length && (
                    <section className="ud-section">
                      <h4>Пересобрать после</h4>
                      <div className="ud-tags">{plan.regen.map((tool) => <span className="ud-tool" key={tool}>{REGEN_LABEL[tool]}</span>)}</div>
                    </section>
                  )}
                  {fileGroups && (
                    <section className="ud-section">
                      <h4>Файлы</h4>
                      <FileGroup label="Новые" group={plan.files.added} />
                      <FileGroup label="Пропадут" group={plan.files.removed} />
                      <FileGroup label="Изменятся" group={plan.files.changed} />
                    </section>
                  )}
                </div>
              )}
            </>
          )}
          {plan.risk === 'risky' && (
            <label className="ud-consent" data-testid="ud-consent">
              <input type="checkbox" checked={consent} onChange={(event) => setConsent(event.currentTarget.checked)} />
              <span>Понимаю, что может сломаться — заменить всё равно</span>
            </label>
          )}
        </>
      )}
    </section>
  );
}
