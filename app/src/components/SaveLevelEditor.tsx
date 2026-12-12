import { useEffect, useRef, useState } from 'react';
import { ArrowUp, LoaderCircle, Minus, Plus, ShieldCheck, TriangleAlert } from 'lucide-react';
import { api } from '../api';
import type { LevelUpPlan, SaveInfo } from '../api/contract';
import { isMissingCommand } from '../api/preflightCompat';
import { plural } from '../format';

const unavailable = 'Редактор уровня недоступен: окно и ядро DXMod разных версий. Переустановите DXMod.';
const message = (error: unknown) => error instanceof Error ? error.message : String(error);
const number = (value: number) => value.toLocaleString('ru-RU', { maximumFractionDigits: 2 });

export function SaveLevelEditor({ save, writeBlock, onCreated, onBusy }: {
  save: SaveInfo; writeBlock: string | null; onCreated: (save: SaveInfo, plan: LevelUpPlan) => void; onBusy: (busy: boolean) => void;
}) {
  const [target, setTarget] = useState(String((save.level ?? 1) + 1));
  const [plan, setPlan] = useState<LevelUpPlan | null>(null), [planning, setPlanning] = useState(true);
  const [error, setError] = useState(''), [unsupported, setUnsupported] = useState(false), [busy, setBusy] = useState(false), [retry, setRetry] = useState(0);
  const alive = useRef(true), lock = useRef(false), block = useRef(writeBlock);
  block.current = writeBlock;
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  const currentLevel = plan?.currentLevel ?? save.level ?? 1, min = currentLevel + 1, max = 81;
  const atLevelCap = currentLevel >= max;
  const targetLevel = Number(target), valid = Number.isInteger(targetLevel) && targetLevel >= min && targetLevel <= max;
  const ready = plan?.file === save.file && plan.targetLevel === targetLevel ? plan : null;
  useEffect(() => {
    if ((!valid && !atLevelCap) || unsupported) { setPlanning(false); return; }
    let active = true;
    setPlanning(true); setError('');
    const timer = setTimeout(() => {
      void api.planLevelUp(save.file, atLevelCap ? max : targetLevel).then(result => { if (active) setPlan(result); }).catch(failure => {
        if (!active) return;
        if (isMissingCommand(failure)) setUnsupported(true);
        else setError(message(failure));
      }).finally(() => { if (active) setPlanning(false); });
    }, 180);
    return () => { active = false; clearTimeout(timer); };
  }, [save.file, targetLevel, valid, atLevelCap, unsupported, retry, writeBlock]);

  const apply = async () => {
    if (lock.current || planning || !ready || ready.blocked || block.current || unsupported || !valid || error) return;
    lock.current = true; setBusy(true); onBusy(true); setError('');
    try {
      const fresh = await api.planLevelUp(save.file, targetLevel);
      if (!alive.current) return;
      setPlan(fresh);
      if (fresh.blocked || block.current) return;
      if (JSON.stringify(fresh) !== JSON.stringify(ready)) { setError('План изменился. Проверьте новые данные перед созданием сейва.'); return; }
      const created = await api.applyLevelUp(save.file, targetLevel);
      if (alive.current) onCreated(created, fresh);
    } catch (failure) {
      if (alive.current) { if (isMissingCommand(failure)) setUnsupported(true); else setError(message(failure)); }
    } finally {
      lock.current = false;
      if (alive.current) { onBusy(false); setBusy(false); }
    }
  };

  return <section className="sv-level-editor" aria-labelledby="sv-level-title" data-testid="save-level-editor" aria-busy={planning || busy}>
    <header className="sv-level-heading"><div className="sv-level-icon"><ArrowUp size={22} /></div><div><span className="sv-eyebrow">Редактор</span><h3 id="sv-level-title">Поднять уровень</h3></div><p data-testid="save-level-current">ур. {plan?.currentLevel ?? save.level ?? '—'} · {plan ? `опыт ${number(plan.currentXp)} из ${number(plan.threshold)}` : unsupported || error ? 'опыт недоступен' : 'читаем опыт…'}</p></header>
    <div className="sv-level-explanation"><ShieldCheck size={19} /><div><p><b>DXMod не меняет ваш сейв. Он создаёт рядом новый сейв с добавленным опытом.</b></p><p>Загрузите его в игре и откройте меню навыков (Tab → Навыки). Игра предложит повысить уровень нужное число раз — выберите характеристику, очко перка придёт само, как при обычной игре.</p><p>Потом сохранитесь в новую ячейку.</p><p>В меню загрузки игры новый сейв выглядит точно как исходный (тот же номер, уровень, место и время). Узнать его просто: после загрузки игра сразу предложит повысить уровень в меню навыков.</p></div></div>
    {atLevelCap ? <div className="sv-note sv-level-unavailable" role="status" data-testid="save-level-blocked"><ShieldCheck size={19} />{plan?.blocked || `Персонаж уже на уровне ${currentLevel}. DXMod поднимает уровень только до 81 — это все навыки на 100.`}</div> : unsupported ? <div className="sv-note sv-level-unavailable" role="status" data-testid="save-level-unavailable"><TriangleAlert size={19} />{unavailable}</div> : ready?.blocked ? <div className="sv-note sv-level-unavailable" role="status" data-testid="save-level-blocked"><TriangleAlert size={19} />{ready.blocked}</div> : <>
      <div className="sv-level-controls"><div><label htmlFor="sv-target-level">Желаемый уровень</label><span className="sv-muted">От {min} до {max}</span></div><div className="sv-level-stepper"><button className="button" aria-label="Уменьшить уровень" disabled={busy || targetLevel <= min} onClick={() => setTarget(String(Math.max(min, targetLevel - 1)))}><Minus size={16} /></button><input id="sv-target-level" type="number" inputMode="numeric" min={min} max={max} step={1} value={target} disabled={busy} onChange={event => setTarget(event.target.value)} /><button className="button" aria-label="Увеличить уровень" disabled={busy || targetLevel >= max} onClick={() => setTarget(String(Math.min(max, targetLevel + 1)))}><Plus size={16} /></button></div></div>
      {!valid ? <p className="sv-warning" role="alert">Выберите целый уровень от {min} до {max}.</p> : planning ? <p className="sv-level-loading" role="status"><LoaderCircle className="sv-spin" size={16} />Рассчитываем добавленный опыт…</p> : ready && <div className="sv-level-plan" data-testid="save-level-plan" aria-live="polite">
        <div className="sv-level-xp"><strong>+{number(ready.xpToAdd)} опыта</strong><span>В новом сейве: {number(ready.newXp)} опыта</span></div>
        <p>Игра предложит {ready.levelUps} {plural(ready.levelUps, 'повышение', 'повышения', 'повышений')}: {ready.levelUps} {plural(ready.levelUps, 'выбор', 'выбора', 'выборов')} характеристики (+10 к здоровью, магии или запасу сил) и {ready.levelUps} {plural(ready.levelUps, 'очко', 'очка', 'очков')} перков.</p>
        <div className="sv-level-filename"><span>Новый файл рядом с оригиналом</span><code>{ready.newFile}</code></div>
        {ready.warnings.map((warning, i) => <p className="sv-warning" key={`${i}:${warning}`}><TriangleAlert size={15} />{warning}</p>)}
      </div>}
      {error && <div className="sv-error" role="alert">{error}<button className="button" disabled={busy} onClick={() => setRetry(n => n + 1)}>Пересчитать план</button></div>}
      {writeBlock && <p className="sv-warning" role="status">{writeBlock}</p>}
    </>}
    {!atLevelCap && <button className="button primary sv-level-apply" disabled={busy || planning || unsupported || !valid || !ready || !!ready.blocked || !!writeBlock || !!error} onClick={() => void apply()}>{busy ? <LoaderCircle className="sv-spin" size={16} /> : <Plus size={16} />}{busy ? 'Создаём новый сейв…' : 'Создать сейв с повышением'}</button>}
  </section>;
}
