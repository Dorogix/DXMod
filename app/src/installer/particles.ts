// The installer's living air: one requestAnimationFrame loop drawing two canvases.
//   back  (behind the card) — silver moon dust drifting in the moonbeam, crimson embers rising, far and middle
//                             sakura petals (the stars twinkle in CSS, behind the moon);
//   front (over the card)   — a few large out-of-focus petals and the one-off bursts («Готово»: petals, ✦ sparks and
//                             a shock ring; uninstall: silver dust).
// Sprites are pre-rendered once into small offscreen canvases; the loop only moves and stamps them. The loop stops
// when the window is hidden and never starts with prefers-reduced-motion (one still frame is drawn instead).

type Sprite = HTMLCanvasElement;

interface Petal { x: number; y: number; vx: number; vy: number; rot: number; spin: number; flip: number; flipSpeed: number; size: number; depth: number; sprite: number; alpha: number; }
interface Mote { x: number; y: number; vx: number; vy: number; size: number; phase: number; life: number; max: number; kind: "dust" | "ember"; }
interface Spark { x: number; y: number; vx: number; vy: number; rot: number; spin: number; size: number; life: number; max: number; kind: "star" | "petal" | "dust"; sprite: number; flip: number; }
interface Ring { x: number; y: number; life: number; max: number; radius: number; color: string; }

export interface Mood {
  /** 0…1: how lively the embers are (the install progress makes them rise faster and thicker). */
  heat: number;
  /** 0…1: moonbeam dust density. */
  dust: number;
}

export interface Pointer { x: number; y: number }   // -1…1 from the window centre

const rand = (a: number, b: number) => a + Math.random() * (b - a);
const TAU = Math.PI * 2;

function makeCanvas(w: number, h: number): Sprite {
  const c = document.createElement("canvas");
  c.width = Math.ceil(w); c.height = Math.ceil(h);
  return c;
}

/** A sakura petal: a rounded teardrop with the notch at the tip, shaded from the centre, optionally out of focus. */
function petalSprite(fill: string, edge: string, blur: number): Sprite {
  const s = 40, pad = blur * 3 + 2;
  const c = makeCanvas(s + pad * 2, s + pad * 2);
  const g = c.getContext("2d"); if (!g) return c;
  g.translate(pad + s / 2, pad + s / 2);
  if (blur > 0) g.filter = `blur(${blur}px)`;
  const grad = g.createRadialGradient(-4, -2, 1, 0, 0, s * 0.55);
  grad.addColorStop(0, fill); grad.addColorStop(1, edge);
  g.fillStyle = grad;
  g.beginPath();
  g.moveTo(0, s * 0.42);
  g.bezierCurveTo(-s * 0.42, s * 0.18, -s * 0.36, -s * 0.34, -s * 0.06, -s * 0.44);
  g.lineTo(0, -s * 0.34);
  g.lineTo(s * 0.06, -s * 0.44);
  g.bezierCurveTo(s * 0.36, -s * 0.34, s * 0.42, s * 0.18, 0, s * 0.42);
  g.fill();
  g.globalAlpha = 0.35; g.strokeStyle = "#ffffff"; g.lineWidth = 0.8;
  g.beginPath(); g.moveTo(0, s * 0.36); g.lineTo(0, -s * 0.2); g.stroke();
  return c;
}

function glowSprite(core: string, glow: string, r: number): Sprite {
  const c = makeCanvas(r * 2, r * 2);
  const g = c.getContext("2d"); if (!g) return c;
  const grad = g.createRadialGradient(r, r, 0, r, r, r);
  grad.addColorStop(0, core); grad.addColorStop(0.18, core); grad.addColorStop(0.45, glow); grad.addColorStop(1, "rgba(0,0,0,0)");
  g.fillStyle = grad; g.fillRect(0, 0, r * 2, r * 2);
  return c;
}

/** The brand's four-point star ✦ with a soft halo. */
function starSprite(color: string, halo: string): Sprite {
  const r = 24;
  const c = makeCanvas(r * 2, r * 2);
  const g = c.getContext("2d"); if (!g) return c;
  const grad = g.createRadialGradient(r, r, 0, r, r, r);
  grad.addColorStop(0, halo); grad.addColorStop(1, "rgba(0,0,0,0)");
  g.fillStyle = grad; g.fillRect(0, 0, r * 2, r * 2);
  g.translate(r, r); g.fillStyle = color;
  g.beginPath();
  const l = r * 0.92, w = r * 0.16;
  g.moveTo(0, -l); g.quadraticCurveTo(w, -w, l, 0); g.quadraticCurveTo(w, w, 0, l); g.quadraticCurveTo(-w, w, -l, 0); g.quadraticCurveTo(-w, -w, 0, -l);
  g.fill();
  return c;
}

export class AirEngine {
  private back: HTMLCanvasElement;
  private front: HTMLCanvasElement;
  private bctx: CanvasRenderingContext2D;
  private fctx: CanvasRenderingContext2D;
  private w = 0;
  private h = 0;
  private dpr = 1;
  private frame = 0;
  private last = 0;
  private running = false;
  private reduced: boolean;
  private petals: Petal[] = [];
  private motes: Mote[] = [];
  private seeded = false;
  private sparks: Spark[] = [];
  private rings: Ring[] = [];
  private petalSprites: Sprite[] = [];
  private nearSprites: Sprite[] = [];
  private emberSprite: Sprite;
  private dustSprite: Sprite;
  private starGlow: Sprite;
  private crimsonStar: Sprite;
  private emberClock = 0;
  private dustClock = 0;
  mood: Mood = { heat: 0.15, dust: 0.6 };
  pointer: Pointer = { x: 0, y: 0 };
  private smooth: Pointer = { x: 0, y: 0 };

  constructor(back: HTMLCanvasElement, front: HTMLCanvasElement, reduced: boolean) {
    this.back = back; this.front = front; this.reduced = reduced;
    const b = back.getContext("2d"); const f = front.getContext("2d");
    if (!b || !f) throw new Error("canvas 2d is unavailable");
    this.bctx = b; this.fctx = f;
    this.petalSprites = [
      petalSprite("#f1e6ee", "#c9a6b8", 0),
      petalSprite("#e3cbd7", "#a8788f", 0),
      petalSprite("#d0b4c1", "#7e4a60", 0),
    ];
    this.nearSprites = [
      petalSprite("#eadbe4", "#b08ca0", 3.2),
      petalSprite("#d8bccb", "#8e5870", 4.4),
    ];
    this.emberSprite = glowSprite("rgba(255,214,222,1)", "rgba(193,66,88,.55)", 10);
    this.dustSprite = glowSprite("rgba(244,240,247,.95)", "rgba(208,200,224,.28)", 6);
    this.starGlow = starSprite("#f4f0f7", "rgba(232,226,236,.35)");
    this.crimsonStar = starSprite("#ffd9e0", "rgba(193,66,88,.55)");
  }

  resize(): void {
    const r = this.back.getBoundingClientRect();
    this.w = Math.max(1, r.width); this.h = Math.max(1, r.height);
    this.dpr = Math.min(1.5, window.devicePixelRatio || 1);
    for (const [c, g] of [[this.back, this.bctx], [this.front, this.fctx]] as const) {
      c.width = Math.round(this.w * this.dpr); c.height = Math.round(this.h * this.dpr);
      g.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    }
    if (!this.seeded) this.seed();
    if (!this.running) this.draw();
  }

  private seed(): void {
    this.seeded = true;
    this.petals = [];
    for (let i = 0; i < 26; i++) this.petals.push(this.newPetal(true, i < 22 ? (i < 12 ? 0.35 : 0.7) : 1.4));
    this.motes = [];
    for (let i = 0; i < 26; i++) this.motes.push(this.newDust(true));
    for (let i = 0; i < 6; i++) this.motes.push(this.newEmber(true));
  }

  private newPetal(anywhere: boolean, depth: number): Petal {
    const { w, h } = this;
    const near = depth > 1;
    return {
      x: anywhere ? rand(-40, w) : rand(-120, w * 0.85),
      y: anywhere ? rand(-40, h) : rand(-60, -20),
      vx: rand(10, 26) * depth, vy: rand(14, 30) * depth,
      rot: rand(0, TAU), spin: rand(-1.4, 1.4), flip: rand(0, TAU), flipSpeed: rand(1.2, 3),
      size: near ? rand(18, 28) : depth > 0.5 ? rand(7, 11) : rand(4, 6.5),
      depth, sprite: Math.floor(rand(0, near ? 2 : 3)), alpha: near ? rand(0.32, 0.5) : depth > 0.5 ? rand(0.65, 0.9) : rand(0.35, 0.55),
    };
  }

  /** Dust lives in the moonbeam: a band from the moon (upper middle) falling to the lower left, over the heroine. */
  private newDust(anywhere: boolean): Mote {
    const t = rand(0, 1);
    const bx = this.w * (0.44 - t * 0.34), by = this.h * (0.2 + t * 0.7);
    return { x: bx + rand(-70, 70), y: by + rand(-50, 50), vx: rand(-4, 6), vy: rand(-5, 4), size: rand(0.6, 1.6), phase: rand(0, TAU), life: anywhere ? rand(0, 6) : 0, max: rand(5, 9), kind: "dust" };
  }

  private newEmber(anywhere: boolean): Mote {
    return { x: rand(this.w * 0.02, this.w * 0.62), y: anywhere ? rand(this.h * 0.4, this.h) : this.h + 10, vx: rand(-6, 8), vy: -rand(16, 34), size: rand(0.5, 1.15), phase: rand(0, TAU), life: anywhere ? rand(0, 4) : 0, max: rand(4.5, 8), kind: "ember" };
  }

  start(): void {
    if (this.running || this.reduced) { this.draw(); return; }
    this.running = true; this.last = 0;
    const tick = (now: number) => {
      if (!this.running) return;
      const dt = this.last ? Math.min(0.05, (now - this.last) / 1000) : 0.016;
      this.last = now;
      this.step(dt, now / 1000);
      this.draw();
      this.frame = requestAnimationFrame(tick);
    };
    this.frame = requestAnimationFrame(tick);
  }

  stop(): void { this.running = false; cancelAnimationFrame(this.frame); }

  setReduced(reduced: boolean): void {
    this.reduced = reduced;
    if (reduced) { this.stop(); this.sparks = []; this.rings = []; this.draw(); } else this.start();
  }

  /** One celebration: petals and ✦ sparks thrown from (x, y) — client coordinates — plus a shock ring. */
  burst(clientX: number, clientY: number, kind: "celebrate" | "dust" | "spark" = "celebrate"): void {
    if (this.reduced) return;
    const r = this.back.getBoundingClientRect();
    const x = clientX - r.left, y = clientY - r.top;
    if (kind === "celebrate") {
      for (let i = 0; i < 34; i++) {
        const a = rand(0, TAU), v = rand(120, 360);
        this.sparks.push({ x, y, vx: Math.cos(a) * v, vy: Math.sin(a) * v - 60, rot: rand(0, TAU), spin: rand(-6, 6), size: rand(7, 13), life: 0, max: rand(1.4, 2.4), kind: "petal", sprite: Math.floor(rand(0, 3)), flip: rand(0, TAU) });
      }
      for (let i = 0; i < 14; i++) {
        const a = rand(0, TAU), v = rand(60, 220);
        this.sparks.push({ x, y, vx: Math.cos(a) * v, vy: Math.sin(a) * v, rot: rand(0, TAU), spin: rand(-2, 2), size: rand(8, 18), life: 0, max: rand(0.9, 1.6), kind: "star", sprite: i % 3 === 0 ? 1 : 0, flip: 0 });
      }
      this.rings.push({ x, y, life: 0, max: 1.1, radius: 230, color: "232,226,236" });
      this.rings.push({ x, y, life: -0.12, max: 1.2, radius: 170, color: "193,66,88" });
    } else if (kind === "dust") {
      for (let i = 0; i < 60; i++) {
        const a = rand(0, TAU), v = rand(20, 140);
        this.sparks.push({ x: x + rand(-60, 60), y: y + rand(-30, 30), vx: Math.cos(a) * v, vy: Math.sin(a) * v - 30, rot: 0, spin: 0, size: rand(3, 7), life: 0, max: rand(1.2, 2.6), kind: "dust", sprite: 0, flip: 0 });
      }
      this.rings.push({ x, y, life: 0, max: 1.3, radius: 200, color: "232,226,236" });
    } else {
      for (let i = 0; i < 10; i++) {
        const a = rand(0, TAU), v = rand(40, 140);
        this.sparks.push({ x, y, vx: Math.cos(a) * v, vy: Math.sin(a) * v, rot: rand(0, TAU), spin: rand(-3, 3), size: rand(6, 12), life: 0, max: rand(0.5, 0.9), kind: "star", sprite: 1, flip: 0 });
      }
    }
    if (!this.running) this.start();
  }

  private step(dt: number, t: number): void {
    const { w, h } = this;
    this.smooth.x += (this.pointer.x - this.smooth.x) * Math.min(1, dt * 4);
    this.smooth.y += (this.pointer.y - this.smooth.y) * Math.min(1, dt * 4);
    const wind = 1 + Math.sin(t * 0.35) * 0.35;
    for (let i = 0; i < this.petals.length; i++) {
      const p = this.petals[i];
      p.x += (p.vx * wind + Math.sin(t * 0.8 + p.flip) * 8 * p.depth) * dt;
      p.y += p.vy * dt;
      p.rot += p.spin * dt; p.flip += p.flipSpeed * dt;
      if (p.y > h + 50 || p.x > w + 60) this.petals[i] = this.newPetal(false, p.depth);
    }
    for (let i = 0; i < this.motes.length; i++) {
      const m = this.motes[i];
      m.life += dt; m.phase += dt;
      m.x += (m.vx + Math.sin(m.phase * 1.3) * (m.kind === "ember" ? 10 : 3)) * dt;
      m.y += m.vy * (m.kind === "ember" ? 1 + this.mood.heat * 1.6 : 1) * dt;
      if (m.life > m.max || m.y < -20) this.motes.splice(i--, 1);
    }
    // keep the air populated: dust by mood, embers by heat
    this.dustClock += dt; this.emberClock += dt;
    const dustCount = this.motes.reduce((n, m) => n + (m.kind === "dust" ? 1 : 0), 0);
    if (this.dustClock > 0.12 && dustCount < 14 + this.mood.dust * 26) { this.dustClock = 0; this.motes.push(this.newDust(false)); }
    const emberEvery = 0.85 - this.mood.heat * 0.68;
    if (this.emberClock > emberEvery) { this.emberClock = 0; this.motes.push(this.newEmber(false)); }
    for (let i = 0; i < this.sparks.length; i++) {
      const s = this.sparks[i];
      s.life += dt;
      const drag = s.kind === "petal" ? 1.6 : s.kind === "dust" ? 1.2 : 2.4;
      s.vx -= s.vx * drag * dt; s.vy -= s.vy * drag * dt;
      if (s.kind === "petal") s.vy += 70 * dt;
      if (s.kind === "dust") s.vy -= 12 * dt;
      s.x += s.vx * dt; s.y += s.vy * dt; s.rot += s.spin * dt; s.flip += 4 * dt;
      if (s.life > s.max) this.sparks.splice(i--, 1);
    }
    for (let i = 0; i < this.rings.length; i++) {
      this.rings[i].life += dt;
      if (this.rings[i].life > this.rings[i].max) this.rings.splice(i--, 1);
    }
  }

  private draw(): void {
    const b = this.bctx, f = this.fctx, { w, h } = this;
    const px = this.smooth.x, py = this.smooth.y;
    b.clearRect(0, 0, w, h); f.clearRect(0, 0, w, h);
    b.globalCompositeOperation = "lighter";
    // moon dust and embers
    for (const m of this.motes) {
      const fade = Math.min(1, m.life / 0.8, (m.max - m.life) / 1.2);
      if (fade <= 0) continue;
      if (m.kind === "dust") {
        b.globalAlpha = fade * (0.35 + 0.4 * (0.5 + 0.5 * Math.sin(m.phase * 2.2))) * (0.5 + this.mood.dust * 0.5);
        const s = 6 * m.size;
        b.drawImage(this.dustSprite, m.x - px * 6 - s, m.y - py * 4 - s, s * 2, s * 2);
      } else {
        b.globalAlpha = fade * (0.55 + 0.45 * Math.sin(m.phase * 7) ** 2) * (0.55 + this.mood.heat * 0.45);
        const s = 10 * m.size;
        b.drawImage(this.emberSprite, m.x - px * 10 - s, m.y - py * 7 - s, s * 2, s * 2);
      }
    }
    b.globalCompositeOperation = "source-over";
    // petals: far and middle behind the card, near ones over it
    for (const p of this.petals) {
      const g = p.depth > 1 ? f : b;
      const sprite = p.depth > 1 ? this.nearSprites[p.sprite % 2] : this.petalSprites[p.sprite];
      const shift = p.depth * 14;
      g.save();
      g.globalAlpha = p.alpha;
      g.translate(p.x - px * shift, p.y - py * shift * 0.7);
      g.rotate(p.rot);
      g.scale(1, 0.25 + 0.75 * Math.abs(Math.cos(p.flip)));
      const sz = p.size * 2;
      g.drawImage(sprite, -sz / 2, -sz / 2, sz, sz);
      g.restore();
    }
    // bursts
    for (const r of this.rings) {
      if (r.life < 0) continue;
      const k = r.life / r.max, ease = 1 - (1 - k) ** 3;
      f.save();
      f.globalAlpha = (1 - k) * 0.7;
      f.strokeStyle = `rgba(${r.color},1)`;
      f.lineWidth = 2.5 * (1 - k) + 0.5;
      f.shadowColor = `rgba(${r.color},.9)`; f.shadowBlur = 16;
      f.beginPath(); f.ellipse(r.x, r.y, r.radius * ease, r.radius * ease * 0.92, 0, 0, TAU); f.stroke();
      f.restore();
    }
    for (const s of this.sparks) {
      const k = s.life / s.max;
      const fade = Math.min(1, s.life / 0.08, (1 - k) * 1.6);
      if (fade <= 0) continue;
      f.save();
      f.translate(s.x, s.y);
      f.rotate(s.rot);
      if (s.kind === "petal") {
        f.globalAlpha = fade * 0.9;
        f.scale(1, 0.25 + 0.75 * Math.abs(Math.cos(s.flip)));
        f.drawImage(this.petalSprites[s.sprite], -s.size, -s.size, s.size * 2, s.size * 2);
      } else if (s.kind === "star") {
        f.globalCompositeOperation = "lighter";
        f.globalAlpha = fade;
        const twinkle = s.size * (0.75 + 0.35 * Math.sin(s.life * 18));
        f.drawImage(s.sprite ? this.crimsonStar : this.starGlow, -twinkle, -twinkle, twinkle * 2, twinkle * 2);
      } else {
        f.globalCompositeOperation = "lighter";
        f.globalAlpha = fade * 0.8;
        f.drawImage(this.dustSprite, -s.size, -s.size, s.size * 2, s.size * 2);
      }
      f.restore();
    }
    b.globalAlpha = 1; f.globalAlpha = 1;
  }
}
