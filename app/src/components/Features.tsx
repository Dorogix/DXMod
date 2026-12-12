import { History, Search, ShieldCheck, Keyboard, Activity, HeartPulse, Layers3, Map, Shirt, Languages, Workflow, RefreshCw, Boxes, BookOpen, Sparkles, ArrowUpRight, Lightbulb } from "lucide-react";
import { demoMarks } from "../api";
import { useApp } from "../state/store";
import type { PreflightIssue } from "../api/contract";
import { dedupGB, oldDedupCore } from '../api/dedupCompat';
import { countText } from "../format";

import { useTryOn } from './TryOn';
import { openKeyMap } from '../state/keymapNavigation';
const features = [
  [History, "Машина времени", "Снимки сборки и откат к рабочему состоянию."],
  [Search, "Охотник на вылеты", "Связывает сбой с историей и сужает круг подозреваемых."],
  [ShieldCheck, "Предполётная проверка", "Проверка сборки перед каждым запуском."],
  [Keyboard, "Карта клавиш", "Все клавиши, которые DXMod видит: игра, MCM Helper и настройки SKSE-плагинов. Конфликты, переназначение в одном месте, режим без нумпада."],
  [Activity, "Пульс Papyrus", "Нагрузка скриптов, очереди в сейвах и журнал каждой игры."],
  [HeartPulse, "Доктор сейвов", "Здоровье сохранений и очистка скриптов."],
  [Layers3, "Конфликты наглядно / Виртуальный Data", "Сравнение файлов и проводник по итоговой Data."],
  [Map, "Карта мира конфликтов", "Спорные ячейки и ландшафт на карте Скайрима."],
  [Shirt, "Примерочная", "Запустите игру с модом, не меняя профиль. После игры решите: оставить мод или выбросить."],
  [Languages, "Русификатор-радар", "Найдёт моды без русского и меню MCM с $ключами, подберёт переводы на Nexus, поставит их с проверкой версии и вернёт русские названия поверх английских."],
  [Workflow, "Умные патчи", "Подберёт совместимость для установленных модов."],
  [RefreshCw, "Автоперегенерация", "Заметит устаревший вывод Pandora, BodySlide, DynDOLOD и других генераторов и пересоберёт его по кнопке; Pandora — и сама, если включить это в Настройках."],
  [Boxes, "Склад без дублей", "Одинаковые файлы займут место только один раз."],
  [BookOpen, "Рецепты", "Сравнение профилей и снимков, экспорт сборки рецептом, установка чужих рецептов и коллекций Nexus со скачиванием недостающего."],
  [Sparkles, "Разбор вылета", "Объяснит лог вылета простыми словами по базе известных вылетов. Работает без интернета."],
  [Lightbulb, "Помощник установки", "При установке подскажет, чего не хватает, куда поставить мод и что пересобрать. Может сам докачать недостающее с Nexus."],
] as const;
const severityForms: [PreflightIssue["severity"], string, string, string][] = [
  ["error", "ошибка", "ошибки", "ошибок"],
  ["warning", "предупреждение", "предупреждения", "предупреждений"],
  ["info", "заметка", "заметки", "заметок"],
];
/** «1 предупреждение · 2 заметки»: every listed note is counted, by severity. */
function preflightSummary(issues: PreflightIssue[]) {
  const parts = severityForms.flatMap(([severity, one, few, many]) => {
    const count = issues.filter(issue => issue.severity === severity).length;
    return count ? [countText(count, one, few, many)] : [];
  });
  return parts.length ? parts.join(" · ") : "Проверено · замечаний нет";
}
export function Features({ onPreflight, onTimeline, onHunt, onSaves, onPulse, onRegen, onData, onDedup, onKeymap = () => openKeyMap(''), onRuRadar = () => {}, onSmartPatches = () => {}, onWorldMap = () => {}, onRecipes = () => {} }: { onSmartPatches?: () => void; onWorldMap?: () => void; onRecipes?: () => void; onRuRadar?: () => void; onKeymap?: () => void; onDedup: () => void; onData: () => void; onRegen: () => void; onPulse: () => void; onSaves: () => void; onHunt: () => void; onPreflight: () => void; onTimeline: () => void }) {
  const tryOn = useTryOn();
  const { preflightReport: report, dedup } = useApp();
  const summary = report ? preflightSummary(report.issues) : "Получаем отчёт…";
  const dedupSummary = dedup?.availableBytes != null && !oldDedupCore(dedup)
    ? dedup.availableBytes === 0 && dedup.savedBytes > 0
      ? `Освобождено ${dedupGB(dedup.savedBytes)}`
      : `${dedupGB(dedup.availableBytes)} можно освободить`
    : "Поиск одинаковых файлов";
  return <section className="features-area"><div className="features-intro"><span>✦</span><div><h3>Больше, чем менеджер модов</h3><p>Возможности DXMod для спокойной игры. Всё работает на вашей сборке.</p></div></div>
    <div className="feature-grid">{features.map(([Icon, title, description], i) => <article className="feature-card available" key={title}><div className="feature-top"><Icon size={21} />{demoMarks && <span className="soon-mark">v1 · демо</span>}</div><h4>{title}</h4><p>{description}</p>{i === 0 && <button className="feature-check" onClick={onTimeline} title="Открыть Машину времени"><span>История сборки и снимки</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 1 && <button className="feature-check" onClick={onHunt} title="Открыть охотника на вылеты"><span>Логи и проверка подозреваемых</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 2 && <button className="feature-check" onClick={onPreflight} title="Открыть проверку сборки"><span>{report?.scanning ? "Проверка продолжается…" : summary}</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 3 && <button className="feature-check" onClick={onKeymap} title="Открыть карту клавиш" aria-label="Открыть карту клавиш"><span>Клавиши, конфликты и переназначение</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 4 && <button className="feature-check" onClick={onPulse} title="Открыть Пульс Papyrus"><span>Нагрузка, очереди и журнал</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 5 && <button className="feature-check" onClick={onSaves} title="Открыть Доктор сейвов"><span>Здоровье, потоки и очистка</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 6 && <button className="feature-check" onClick={onData} title="Открыть Данные"><span>Файлы, конфликты и сравнение</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 8 && <button className="feature-check" title="Открыть Примерочную" onClick={() => tryOn.navigate("Примерочная")}><span>Попробовать мод в игре</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 12 && <button className="feature-check" title="Открыть Склад" onClick={onDedup}><span>{dedupSummary}</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 9 && <button className="feature-check" title="Открыть Русификатор" onClick={onRuRadar}><span>Моды без русского, переводы и названия</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 14 && <button className="feature-check" title="Открыть разбор вылетов" onClick={onHunt}><span>Кнопка «Объяснить» у вылета</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 13 && <button className="feature-check" title="Открыть Рецепты" onClick={onRecipes}><span>Сравнение, экспорт и установка рецептов</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 7 && <button className="feature-check" title="Открыть Карту мира конфликтов" onClick={onWorldMap}><span>Потерянные правки модов на карте</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 10 && <button className="feature-check" title="Открыть Умные патчи" onClick={onSmartPatches}><span>Недостающие патчи, LOOT и Nexus</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 11 && <button className="feature-check" title="Открыть Автоперегенерацию" onClick={onRegen}><span>Вывод, причины и пересборка</span><span className="feature-check-action">Открыть<ArrowUpRight size={14} /></span></button>}{i === 15 && <div className="feature-check"><span>Включается сам при установке мода</span></div>}</article>)}</div>
  </section>;
}
