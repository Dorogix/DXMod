import {
  useEffect,
  useRef,
  useState,
  type PointerEvent,
  type RefObject,
} from "react";
import type { ModRow } from "../api/contract";
import { api } from "../api";
import { emitEffect } from "../effects/events";
import { useApp } from "./store";
import { plural } from "../format";

interface DragSession {
  ids: number[];
  pointerId: number;
  startX: number;
  startY: number;
  x: number;
  y: number;
  active: boolean;
}

// Capture on the persistent viewport so dragging survives source-row recycling.
export function useModDrag(
  mods: ModRow[],
  selected: Set<number>,
  viewport: RefObject<HTMLDivElement | null>,
) {
  const { run, setToast, rememberMove, setRulePrompt } = useApp();
  const [dragged, setDragged] = useState<number[]>([]);
  const [dropId, setDropId] = useState<number | null>(null);
  const ghost = useRef<HTMLDivElement>(null);
  const session = useRef<DragSession | null>(null);
  const latestMods = useRef(mods);
  latestMods.current = mods;
  const suppressUntil = useRef(0);

  useEffect(() => {
    let frame = 0;
    let lastFrame = 0;
    let lastTrail = 0;
    const findTarget = () => {
      const drag = session.current;
      if (!drag) return null;
      const element = document
        .elementFromPoint(drag.x, drag.y)
        ?.closest<HTMLElement>("[data-mod-id]");
      if (!element || !viewport.current?.contains(element)) return null;
      return (
        latestMods.current.find(
          (mod) => mod.id === Number(element.dataset.modId),
        ) || null
      );
    };
    const tick = (now: number) => {
      const drag = session.current;
      const root = viewport.current;
      if (!drag?.active || !root) return;
      const bounds = root.getBoundingClientRect();
      const step = 13 * Math.min(2, (now - (lastFrame || now - 16.67)) / 16.67);
      if (drag.y > bounds.bottom - 65) root.scrollTop += step;
      else if (drag.y < bounds.top + 65) root.scrollTop -= step;
      lastFrame = now;
      setDropId(findTarget()?.id ?? null);
      if (ghost.current) {
        const scale =
          Number(
            getComputedStyle(document.documentElement).getPropertyValue(
              "--ui-scale",
            ),
          ) || 1;
        ghost.current.style.left = `${Math.round((drag.x + 18) / scale)}px`;
        ghost.current.style.top = `${Math.round((drag.y + 16) / scale)}px`;
      }
      if (now - lastTrail > 90) {
        emitEffect("drag", drag.x, drag.y);
        lastTrail = now;
      }
      frame = requestAnimationFrame(tick);
    };
    const clear = () => {
      const drag = session.current;
      if (!drag) return;
      session.current = null;
      cancelAnimationFrame(frame);
      lastFrame = 0;
      if (drag?.active) suppressUntil.current = performance.now() + 220;
      if (drag && viewport.current?.hasPointerCapture(drag.pointerId))
        viewport.current.releasePointerCapture(drag.pointerId);
      setDragged([]);
      setDropId(null);
    };
    const move = (event: globalThis.PointerEvent) => {
      const drag = session.current;
      if (!drag || event.pointerId !== drag.pointerId) return;
      drag.x = event.clientX;
      drag.y = event.clientY;
      if (
        !drag.active &&
        Math.hypot(drag.x - drag.startX, drag.y - drag.startY) > 5
      ) {
        drag.active = true;
        viewport.current?.setPointerCapture(drag.pointerId);
        setDragged(drag.ids);
        frame = requestAnimationFrame(tick);
      }
      if (drag.active) event.preventDefault();
    };
    const up = (event: globalThis.PointerEvent) => {
      const drag = session.current;
      if (!drag || drag.pointerId !== event.pointerId) return;
      const target = findTarget();
      clear();
      if (!drag?.active || !target || drag.ids.includes(target.id)) return;
      const source = latestMods.current.find((mod) => mod.id === drag.ids[0]);
      const previousPriority = source?.priority;
      void run(async () => {
        await api.moveMods(
          drag.ids,
          target.priority + (target.isSeparator ? 1 : 0),
        );
        if (drag.ids.length === 1) {
          if (source && previousPriority !== undefined)
            await rememberMove("mod", source.name, previousPriority);
        }
        emitEffect("sort", drag.x, drag.y);
        setToast(
          `Перемещение · ${drag.ids.length} ${plural(drag.ids.length, "мод", "мода", "модов")}`,
        );
      });
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") clear();
    };
    window.addEventListener("pointermove", move, { passive: false });
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", clear);
    window.addEventListener("blur", clear);
    window.addEventListener("keydown", key);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", clear);
      window.removeEventListener("blur", clear);
      window.removeEventListener("keydown", key);
    };
  }, [run, setToast, rememberMove, viewport]);

  const beginDrag = (event: PointerEvent, mod: ModRow) => {
    if (
      mod.locked ||
      event.button !== 0 ||
      (event.target as Element).closest("button,input")
    )
      return;
    const ids = selected.has(mod.id)
      ? mods
          .filter(
            (row) =>
              selected.has(row.id) &&
              !row.locked &&
              !row.isSeparator &&
              !mods.some(
                (section) => section.id === row.sectionId && section.locked,
              ),
          )
          .map((row) => row.id)
      : [mod.id];
    if (ids.length > 1) setRulePrompt(null);
    session.current = {
      ids,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      x: event.clientX,
      y: event.clientY,
      active: false,
    };
  };
  return {
    dragged,
    dropId,
    ghost,
    beginDrag,
    suppressClick: () => performance.now() < suppressUntil.current,
  };
}
