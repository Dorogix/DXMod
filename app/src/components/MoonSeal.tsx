import { useEffect, useState } from "react";
import { RegenLaunchChip } from "./Regen";
import { Play, Crosshair } from "lucide-react";
import { Dropdown } from "./Dropdown";
import { ExecutableIcon } from "./ExecutableIcon";
import { useApp } from "../state/store";
import { countText } from "../format";

import type { HuntState } from "../api/contract";

import { TryOnStage, useTryOn } from './TryOn';

export function MoonSeal({ hunt, onHunt, target, setTarget, onPlay, checking = false }: { hunt: HuntState; onHunt: () => void; target: string; setTarget: (value: string) => void; onPlay: () => void; checking?: boolean }) {
  const tryOn = useTryOn();
  const { game, executables, instance, preflightReport, toolRunning, dedupLocked } = useApp();
  const [elapsed, setElapsed] = useState(0);
  const errors = preflightReport?.issues.filter(issue => issue.severity === "error").length ?? 0;
  const busy = game.state === "preparing" || game.state === "running";
  const errorsText = countText(errors, "ошибка", "ошибки", "ошибок");
  // The edition follows the found game version (1.5.x = SE, 1.6.x = AE); SKSE is named only when its loader is found.
  const version = instance?.gameVersion?.trim() || null;
  const edition = version?.startsWith("1.5.") ? "SE" : version?.startsWith("1.6.") ? "AE" : "Skyrim";
  const skse = executables.some(exe => !exe.missing && /(^|[\\/])skse64_loader\.exe$/i.test(exe.binary));
  useEffect(() => { if (game.state !== "running") return; const update = () => setElapsed(Math.max(0, Math.floor((Date.now() - game.sinceMs) / 1000))); update(); const timer = setInterval(update, 1000); return () => clearInterval(timer); }, [game]);
  return <div className={`moon-launch ${game.state}`}>
    <button className="ch-stage-chip" style={{ display: hunt.active ? undefined : "none" }} onClick={onHunt} title="Открыть охотника. ИГРАТЬ запускает основной профиль."><Crosshair size={13} />Охота: шаг {hunt.step}</button>
    <TryOnStage />{tryOn.state.active && <p className="to-normal-hint">Обычная игра — без «{tryOn.state.title}»</p>}
    <div className="play-axis" title={toolRunning ? "Игра не запустится, пока инструмент открыт" : undefined}><i /><button className="moon-seal" onClick={onPlay} disabled={['running', 'launching', 'preparing', 'keeping', 'discarding', 'recovering'].includes(tryOn.state.phase) || dedupLocked || toolRunning || busy || checking || !executables.some(exe => exe.title === target && !exe.missing)} aria-label="ИГРАТЬ">{errors > 0 && <span className="pf-stage-badge" role="img" aria-label={`${errorsText} проверки сборки`} title={`В сборке ${errorsText}. Откройте предполётную проверку перед запуском.`}>{errors}</span>}<span className="seal-rim" /><span className="seal-ripple" /><span className="play-sparkle">✦</span><Play className="play-triangle" size={28} fill="currentColor" /><strong>{game.state === "running" ? "В ИГРЕ" : game.state === "preparing" ? "ЗАПУСК" : "ИГРАТЬ"}</strong></button><i /></div>
    {/* The target pill sits under PLAY (brief §2 allows above or below), so the white brush «X» on the coat stays visible. */}
    <RegenLaunchChip />
    <div className="launch-target" title="Цель запуска"><Dropdown label="Цель запуска" className="executables-dropdown stage-dropdown" value={target} disabled={toolRunning || busy} options={executables.map(exe => ({ value: exe.title, label: exe.title, icon: <ExecutableIcon exe={exe} />, hint: exe.binary, badge: exe.missing ? "не найдено" : exe.isPrimary ? "основная" : undefined, disabled: exe.missing }))} onChange={setTarget} /></div>
    <p className="game-version">{version ? <>{skse && <>SKSE <span>✦</span> </>}{edition} {version}</> : "Версия игры не определена"}</p>
    <p className="launch-state" role="status">{game.state === "preparing" ? game.step : game.state === "running" ? `Игра запущена · ${String(Math.floor(elapsed / 60)).padStart(2, "0")}:${String(elapsed % 60).padStart(2, "0")}` : game.state === "exited" ? `${game.crashed ? "Сбой при завершении" : "Сеанс завершён"} · код ${game.code}` : toolRunning ? "Игра не запустится, пока инструмент открыт" : "Всё начинается с одного запуска"}</p>
  </div>;
}

