// Read-only QA of the running DXMod window over WebView2 CDP: screenshots, console errors, scroll FPS.
// Does NOT click toggles, drag, PLAY or anything that writes to the MO2 instance.
const { createRequire } = require("module");
const req = createRequire("D:/DORYX-UI-QA/package.json");
const { chromium } = req("playwright");
const out = process.argv[2];

(async () => {
  const browser = await chromium.connectOverCDP("http://127.0.0.1:9333");
  const page = browser.contexts()[0].pages()[0];
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error" || m.type() === "warning") errors.push(`${m.type()}: ${m.text()}`); });
  page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  await page.waitForTimeout(6000); // let open + conflict index + sizes arrive
  const info = await page.evaluate(() => ({
    w: innerWidth, h: innerHeight,
    footer: document.querySelector(".app-footer")?.innerText,
    header: document.querySelector("header, .brand-header")?.innerText?.slice(0, 300),
    rowsInDom: document.querySelectorAll("[data-index]").length,
  }));
  console.log("INFO", JSON.stringify(info));
  await page.screenshot({ path: out + "\\core-01-main.png" });

  // Scroll FPS through the whole virtualised list.
  const fps = await page.evaluate(async () => {
    const els = [...document.querySelectorAll("*")].filter((e) => e.scrollHeight > e.clientHeight + 500 && /auto|scroll/.test(getComputedStyle(e).overflowY));
    const sc = els.sort((a, b) => b.scrollHeight - a.scrollHeight)[0];
    if (!sc) return { error: "no scroll container" };
    const total = sc.scrollHeight - sc.clientHeight;
    const frames = []; let last = performance.now(); const t0 = last; const dur = 6000;
    await new Promise((res) => { function step(now) { frames.push(now - last); last = now; const p = (now - t0) / dur; sc.scrollTop = total * Math.min(p, 1); if (p < 1) requestAnimationFrame(step); else res(); } requestAnimationFrame(step); });
    frames.shift();
    const s = [...frames].sort((a, b) => a - b); const avg = frames.reduce((a, b) => a + b, 0) / frames.length;
    sc.scrollTop = 0;
    return { scrollHeight: sc.scrollHeight, frames: frames.length, avgFps: +(1000 / avg).toFixed(1), p95ms: +s[Math.floor(s.length * 0.95)].toFixed(1), maxMs: +s[s.length - 1].toFixed(1), over33ms: frames.filter((f) => f > 33).length };
  });
  console.log("FPS", JSON.stringify(fps));

  // Plugins tab (navigation only).
  const tab = page.getByText("Плагины", { exact: true }).first();
  if (await tab.count()) { await tab.click(); await page.waitForTimeout(1500); await page.screenshot({ path: out + "\\core-02-plugins.png" }); }
  const crashes = page.getByText("Вылеты", { exact: true }).first();
  if (await crashes.count()) { await crashes.click(); await page.waitForTimeout(1500); await page.screenshot({ path: out + "\\core-03-crashes.png" }); }
  const mods = page.getByText("Моды", { exact: true }).first();
  if (await mods.count()) { await mods.click(); await page.waitForTimeout(800); }

  console.log("ERRORS", errors.length, JSON.stringify(errors.slice(0, 15)));
  await browser.close().catch(() => {});
})().catch((e) => { console.error("QA FAILED", e); process.exit(1); });
