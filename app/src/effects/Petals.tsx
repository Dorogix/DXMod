import { memo, useEffect, useRef } from "react";
import { useApp } from "../state/store";

export const Petals = memo(function Petals() {
  const { effects, reduced } = useApp();
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const el = canvas.current; if (!el) return;
    const ctx = el.getContext("2d", { alpha: true }); if (!ctx) return;
    let width = 0, height = 0, frame = 0, last = 0;
    const petals = Array.from({ length: 22 }, (_, i) => ({ x: ((i * 137.51) % 100) / 100, y: ((i * 23.13) % 100) / 100, phase: i * 2.39, size: 2 + i % 4, speed: 0.012 + (i % 5) * 0.003 }));
    const draw = (now: number) => {
      if (now - last < 32) { frame = requestAnimationFrame(draw); return; }
      const delta = Math.min(0.05, (now - (last || now)) / 1000); last = now;
      ctx.clearRect(0, 0, width, height);
      petals.forEach(p => {
        if (effects !== "off" && !reduced) { p.y = (p.y + delta * p.speed) % 1.04; p.phase += delta * 0.5; }
        const x = p.x * width + Math.sin(p.phase) * 35, y = p.y * height;
        ctx.save(); ctx.translate(x, y); ctx.rotate(p.phase); ctx.scale(1, 0.5 + Math.abs(Math.sin(p.phase)) * 0.5);
        ctx.fillStyle = "rgba(235,218,229,.65)"; ctx.beginPath(); ctx.ellipse(0, 0, p.size, p.size * 0.42, 0.5, 0, Math.PI * 2); ctx.fill(); ctx.restore();
      });
      if (!document.hidden && effects !== "off" && !reduced) frame = requestAnimationFrame(draw);
    };
    const resize = () => { const r = el.getBoundingClientRect(); const dpr = Math.min(1.5, devicePixelRatio); width = r.width; height = r.height; el.width = width * dpr; el.height = height * dpr; ctx.setTransform(dpr, 0, 0, dpr, 0, 0); };
    const resume = () => { cancelAnimationFrame(frame); last = 0; if (!document.hidden) { draw(performance.now()); } };
    const observer = new ResizeObserver(() => { resize(); if (effects === "off" || reduced) draw(performance.now()); }); observer.observe(el);
    resize(); resume(); document.addEventListener("visibilitychange", resume);
    return () => { cancelAnimationFrame(frame); observer.disconnect(); document.removeEventListener("visibilitychange", resume); };
  }, [effects, reduced]);
  return <canvas className="stage-petals" ref={canvas} aria-hidden="true" />;
});

