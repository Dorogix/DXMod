import { forwardRef, useRef, type ButtonHTMLAttributes, type CSSProperties, type PointerEvent, type ReactNode, type Ref } from "react";
import { Check } from "lucide-react";

// Building blocks of the installer card: extruded titles, 2.5D buttons, the step rail, option tiles, the moon seal.

type Var = CSSProperties & Record<`--${string}`, string | number>;

/** A segment of an extruded title; `accent` lights it crimson from inside (the brand's X). */
export interface TitlePart { text: string; accent?: boolean }

/**
 * Extruded silver letters: a depth copy (stacked shadows toward the lower right, away from the moon), the readable
 * face (silver gradient, a lit bevel) and a shine copy that sweeps a highlight across now and then. With `fly` the
 * letters come in from depth one by one. Only the face is read by screen readers.
 */
export const Extruded = forwardRef<HTMLElement, { parts: TitlePart[]; tag: "h1" | "h2" | "div"; className?: string; id?: string; fly?: boolean }>(
  function Extruded({ parts, tag, className, id, fly = true }, ref) {
    const letters = (layer: string) => {
      let index = 0;
      return parts.map((part, p) => <span key={`${layer}${p}`} className={part.accent ? "ix-x-accent" : undefined}>
        {[...part.text].map(ch => {
          const i = index++;
          return <span key={i} className={ch === " " ? "ix-x-l ix-x-sp" : "ix-x-l"} style={{ "--i": i } as Var}>{ch === " " ? "\u00a0" : ch}</span>;
        })}
      </span>);
    };
    const cls = `ix-x ix-x-${tag}${fly ? " ix-x-fly" : ""}${className ? ` ${className}` : ""}`;
    // letters are inline blocks (each flies on its own), so screen readers get the plain text once, separately
    const inner = <>
      <span className="ix-x-depth" aria-hidden="true">{letters("d")}</span>
      <span className="ix-x-face" aria-hidden="true">{letters("f")}</span>
      <span className="ix-x-shine" aria-hidden="true">{letters("s")}</span>
      <span className="ix-sr">{parts.map(p => p.text).join("")}</span>
    </>;
    if (tag === "h1") return <h1 ref={ref as Ref<HTMLHeadingElement>} id={id} tabIndex={-1} className={cls}>{inner}</h1>;
    if (tag === "h2") return <h2 ref={ref as Ref<HTMLHeadingElement>} id={id} tabIndex={-1} className={cls}>{inner}</h2>;
    return <div ref={ref as Ref<HTMLDivElement>} id={id} className={cls}>{inner}</div>;
  });

type BtnKind = "primary" | "danger" | "glass" | "ghost";

/** A 2.5D button: a face on a visible edge, a glare that runs across on hover, a ring that ripples from the press. */
export const Btn = forwardRef<HTMLButtonElement, ButtonHTMLAttributes<HTMLButtonElement> & { kind?: BtnKind; icon?: ReactNode; onSpark?: (x: number, y: number) => void }>(
  function Btn({ kind = "glass", icon, children, className, onPointerDown, onSpark, ...rest }, ref) {
    const ripple = useRef<HTMLSpanElement>(null);
    const down = (event: PointerEvent<HTMLButtonElement>) => {
      onPointerDown?.(event);
      const el = ripple.current, rect = event.currentTarget.getBoundingClientRect();
      if (el) {
        el.style.setProperty("--rx", `${event.clientX - rect.left}px`);
        el.style.setProperty("--ry", `${event.clientY - rect.top}px`);
        el.classList.remove("go"); void el.offsetWidth; el.classList.add("go");
      }
      if (kind !== "ghost") onSpark?.(event.clientX, event.clientY);
    };
    return <button ref={ref} type="button" className={`ix-btn ix-btn-${kind}${className ? ` ${className}` : ""}`} onPointerDown={down} {...rest}>
      <span className="ix-btn-face">{icon}<span className="ix-btn-label">{children}</span></span>
      <span className="ix-btn-ripple" ref={ripple} aria-hidden="true" />
    </button>;
  });

export interface RailStep { key: string; label: string }

/** The steps as diamonds on a thread: done — silver, current — crimson with a pulse, ahead — dim. */
export function Rail({ steps, current }: { steps: RailStep[]; current: number }) {
  return <nav className="ix-rail" aria-label="Шаги">
    <ol>
      {steps.map((step, i) => <li key={step.key} className={i < current ? "done" : i === current ? "now" : "ahead"} aria-current={i === current ? "step" : undefined}>
        <span className="ix-rail-node" aria-hidden="true" />
        <span className="ix-sr">{step.label}{i < current ? " — пройден" : ""}</span>
      </li>)}
    </ol>
    <span className="ix-rail-text" aria-hidden="true">Шаг {current + 1} из {steps.length}<b>✦</b>{steps[current]?.label}</span>
  </nav>;
}

/** A glass option tile around a real checkbox (keyboard, screen readers and Enter keep working). */
export function Option({ icon, title, note, checked, onChange, testId, disabled }: { icon: ReactNode; title: string; note?: string; checked: boolean; onChange: (v: boolean) => void; testId?: string; disabled?: boolean }) {
  return <label className={`ix-opt${checked ? " on" : ""}`}>
    <input type="checkbox" className="ix-opt-input" checked={checked} disabled={disabled} onChange={e => onChange(e.target.checked)} data-testid={testId} />
    <span className="ix-opt-icon" aria-hidden="true">{icon}</span>
    <span className="ix-opt-text"><b>{title}</b>{note && <small>{note}</small>}</span>
    <span className="ix-opt-box" aria-hidden="true"><Check size={14} strokeWidth={3} /></span>
  </label>;
}

export type SealKind = "done" | "error" | "cancel" | "remove" | "removed";

/** The moon seal from the DXMod stage, with a sign engraved: ✓ done, a crack for an error, a dimmed moon for «Отменено». */
export const Seal = forwardRef<HTMLDivElement, { kind: SealKind; children: ReactNode }>(function Seal({ kind, children }, ref) {
  return <div ref={ref} className={`ix-seal ix-seal-${kind}`} aria-hidden="true">
    <span className="ix-seal-ring" />
    <span className="ix-seal-ring ix-seal-ring-2" />
    <span className="ix-seal-disc">{children}</span>
    {kind === "error" && <svg className="ix-seal-crack" viewBox="0 0 100 100"><path d="M52 4 L47 28 L58 40 L44 55 L53 68 L41 96" /><path d="M58 40 L76 46 L88 41" /><path d="M44 55 L26 60 L14 74" /></svg>}
    <span className="ix-seal-star">✦</span>
  </div>;
});

/** Visually hidden text for screen readers. */
export function Sr({ children }: { children: ReactNode }) {
  return <span className="ix-sr">{children}</span>;
}
