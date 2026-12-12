// Read-only visual QA of UI fixes (brief 04) on a running DXMod window over WebView2 CDP.
// Usage: node dxmod-qa2.cjs <cdp port> <out dir> <mode: main|firstrun>
// Never clicks toggles, drag handles, PLAY or anything that writes to the MO2 instance.
const { createRequire } = require("module");
const req = createRequire("D:/DORYX-UI-QA/package.json");
const { chromium } = req("playwright");
const [port, out, mode] = process.argv.slice(2);

(async () => {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  const page = browser.contexts()[0].pages()[0];
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  await page.waitForTimeout(7000);
  if (mode === "firstrun") {
    await page.screenshot({ path: `${out}\\v2-01-first-run.png` });
    console.log("TEXT", JSON.stringify((await page.evaluate(() => document.body.innerText)).slice(0, 400)));
  } else {
    await page.screenshot({ path: `${out}\\v2-02-main.png` });
    const info = await page.evaluate(() => ({
      tower: [...document.querySelectorAll("button, [role=button]")].map((b) => b.innerText.trim()).filter((t) => /^[А-ЯA-Z]/.test(t) && t === t.toUpperCase() && t.length > 3).slice(0, 8),
      body: document.body.innerText.match(/\d[\d\s]*мод[а-я]*[^\n]{0,80}/)?.[0],
      downloads: /Загрузка\s+0\s*%/.test(document.body.innerText),
    }));
    console.log("INFO", JSON.stringify(info));
    const sortBtn = page.getByText(/Предпросмотр сортировки/).first();
    if (await sortBtn.count()) { await sortBtn.click(); await page.waitForTimeout(1500); await page.screenshot({ path: `${out}\\v2-03-sort.png` }); console.log("SORT", JSON.stringify((await page.evaluate(() => document.body.innerText.match(/[^\n]*(разработк|скоро)[^\n]*/gi)) || []).slice(0, 6))); await page.keyboard.press("Escape"); await page.waitForTimeout(600); }
    const pl = page.getByText("Плагины", { exact: true }).first();
    if (await pl.count()) { await pl.click(); await page.waitForTimeout(1500); await page.screenshot({ path: `${out}\\v2-04-plugins.png` }); }
    const md = page.getByText("Моды", { exact: true }).first();
    if (await md.count()) { await md.click(); await page.waitForTimeout(800); }
  }
  console.log("ERRORS", errors.length, JSON.stringify(errors.slice(0, 10)));
  await browser.close().catch(() => {});
})().catch((e) => { console.error("QA FAILED", e); process.exit(1); });
