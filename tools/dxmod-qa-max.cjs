// Read-only check of the live DXMod window maximised (owner's monitor 2560x1440 @ 100%).
// Usage: node dxmod-qa-max.cjs <cdp port> <out dir>
// Clicks only the title-bar maximise button (and restores it at the end).
const { createRequire } = require("module");
const req = createRequire("D:/DORYX-UI-QA/package.json");
const { chromium } = req("playwright");
const [port, out] = process.argv.slice(2);

(async () => {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  const page = browser.contexts()[0].pages()[0];
  const max = page.locator('button[aria-label="Развернуть"]').first();
  await max.click();
  await page.waitForTimeout(2500);
  const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio, zoom: getComputedStyle(document.documentElement).zoom || "", rootFont: getComputedStyle(document.documentElement).fontSize }));
  console.log("VIEWPORT", JSON.stringify(vp));
  const fonts = await page.evaluate(() => {
    const sizes = {};
    for (const el of document.querySelectorAll("body *")) {
      if (![...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim())) continue;
      const r = el.getBoundingClientRect();
      if (!r.width || !r.height) continue;
      // effective size on screen includes CSS zoom of ancestors
      let z = 1, p = el;
      while (p && p.nodeType === 1) { const zz = parseFloat(getComputedStyle(p).zoom); if (zz && zz !== 1) z *= zz; p = p.parentElement; }
      const fs = Math.round(parseFloat(getComputedStyle(el).fontSize) * z * 10) / 10;
      sizes[fs] = (sizes[fs] || 0) + 1;
    }
    return Object.entries(sizes).sort((a, b) => a[0] - b[0]).slice(0, 6);
  });
  console.log("SMALLEST ON-SCREEN FONTS (px, count)", JSON.stringify(fonts));
  await page.screenshot({ path: `${out}\\real-max-2560.png` });
  await page.screenshot({ path: `${out}\\real-max-2560-crop-left.png`, clip: { x: 0, y: 0, width: 900, height: 700 } });
  await page.screenshot({ path: `${out}\\real-max-2560-crop-list.png`, clip: { x: 900, y: 500, width: 900, height: 500 } });
  await max.click();
  await page.waitForTimeout(1500);
  console.log("RESTORED", JSON.stringify(await page.evaluate(() => ({ w: innerWidth, h: innerHeight }))));
  await browser.close().catch(() => {});
})().catch((e) => { console.error("QA FAILED", e); process.exit(1); });
