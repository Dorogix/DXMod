import { memo, useEffect, useMemo, useRef, type MutableRefObject } from "react";
import portrait from "../assets/brand/mascot-v7.webp";
import moon from "../assets/brand/moon-disc.webp";
import branch from "../assets/brand/sakura-branch.webp";
import { AirEngine } from "./particles";

// The dark DoryX stage behind the installer card, back to front:
//   sky → stars → moon rays → moon (halo, clouds passing) → a sakura bough against the moon → far fog → heroine
//   (breath, hair shimmer, crimson rim) → ground mist → air canvas (moon dust, embers, petals) → a near sakura branch
//   out of focus → vignette and grain. The front canvas (near petals, bursts) sits over the card.
// Every layer sits in its own parallax wrapper (--px/--py from the pointer, -1…1); the inner element keeps its own
// idle animation, so the two transforms never fight. The magic seal and the card live in InstallerApp.

/** A seeded star field as box-shadows: two groups twinkle out of phase. */
function starField(seed: number, count: number): string {
  let s = seed;
  const next = () => { s = (s * 16807) % 2147483647; return s / 2147483647; };
  const out: string[] = [];
  for (let i = 0; i < count; i++) {
    const x = Math.round(next() * 920), y = Math.round(next() * 380);
    const a = (0.35 + next() * 0.6).toFixed(2);
    const big = next() > 0.86;
    out.push(`${x}px ${y}px 0 ${big ? "0.6px" : "0"} rgba(232,226,236,${a})`);
  }
  return out.join(",");
}

export const Scene = memo(function Scene({ engineRef, reduced }: { engineRef: MutableRefObject<AirEngine | null>; reduced: boolean }) {
  const back = useRef<HTMLCanvasElement>(null);
  const front = useRef<HTMLCanvasElement>(null);
  const stars = useMemo(() => [starField(7, 46), starField(19, 40)], []);

  useEffect(() => {
    if (!back.current || !front.current) return;
    let engine: AirEngine;
    try { engine = new AirEngine(back.current, front.current, reduced); } catch { return; }
    engineRef.current = engine;
    const observer = new ResizeObserver(() => engine.resize());
    observer.observe(back.current);
    engine.resize();
    engine.start();
    const visibility = () => { if (document.hidden) engine.stop(); else engine.start(); };
    document.addEventListener("visibilitychange", visibility);
    return () => { observer.disconnect(); document.removeEventListener("visibilitychange", visibility); engine.stop(); engineRef.current = null; };
    // the engine is created once; a change of reduced motion is passed on by the effect below
  }, [engineRef]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { engineRef.current?.setReduced(reduced); }, [reduced, engineRef]);

  return <div className="ix-scene" aria-hidden="true">
    <div className="ix-camera">
      <div className="ix-sky" />
      <div className="ix-par ix-par-stars"><i className="ix-stars ix-stars-a" style={{ boxShadow: stars[0] }} /><i className="ix-stars ix-stars-b" style={{ boxShadow: stars[1] }} /></div>
      <div className="ix-par ix-par-moon">
        <div className="ix-rays" />
        <div className="ix-moon-halo" />
        <img className="ix-moon" src={moon} alt="" draggable={false} />
        <div className="ix-moon-shade" />
        <div className="ix-clouds"><i className="ix-cloud c1" /><i className="ix-cloud c2" /><i className="ix-cloud c3" /></div>
      </div>
      <div className="ix-par ix-par-bough"><img className="ix-bough" src={branch} alt="" draggable={false} /></div>
      <div className="ix-par ix-par-fog-far"><i className="ix-fog f1" /><i className="ix-fog f2" /></div>
      <div className="ix-par ix-par-hero">
        <div className="ix-hero">
          <img className="ix-hero-img" src={portrait} alt="" draggable={false} />
          <i className="ix-hero-shimmer" style={{ maskImage: `url(${portrait})`, WebkitMaskImage: `url(${portrait})` }} />
          <i className="ix-hero-rim" style={{ maskImage: `url(${portrait})`, WebkitMaskImage: `url(${portrait})` }} />
        </div>
      </div>
      <div className="ix-par ix-par-fog-near"><i className="ix-fog f3" /><i className="ix-fog f4" /><i className="ix-fog f5" /></div>
      <canvas className="ix-air ix-air-back" ref={back} />
      <div className="ix-par ix-par-branch"><img className="ix-branch" src={branch} alt="" draggable={false} /></div>
    </div>
    <div className="ix-vignette" />
    <div className="ix-grain" />
    <canvas className="ix-air ix-air-front" ref={front} />
  </div>;
});
