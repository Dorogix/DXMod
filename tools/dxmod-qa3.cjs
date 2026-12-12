// Read-only visual QA of UI v4 + smart sort on a running DXMod window (real core) over CDP.
// Usage: node dxmod-qa3.cjs <cdp port> <out dir>
// Never clicks toggles, drag handles, mode buttons, "Применить", "Обновить" (network), folder
// items (they open Explorer) or PLAY. Only opens dropdowns/menus/dialogs and closes them.
const { createRequire } = require("module");
const req = createRequire("D:/DORYX-UI-QA/package.json");
const { chromium } = req("playwright");
const [port, out] = process.argv.slice(2);

(async () => {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  const page = browser.contexts()[0].pages()[0];
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  await page.waitForTimeout(9000);
  const vp = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio, mode: document.body.innerText.includes("МОК-РЕЖИМ") ? "mock" : "core" }));
  console.log("VIEWPORT", JSON.stringify(vp));
  await page.screenshot({ path: `${out}\\real-01-main.png` });

  // smallest rendered font size of visible text
  const fonts = await page.evaluate(() => {
    const sizes = {};
    for (const el of document.querySelectorAll("body *")) {
      if (!el.childNodes.length || ![...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim())) continue;
      const r = el.getBoundingClientRect();
      if (!r.width || !r.height) continue;
      const fs = parseFloat(getComputedStyle(el).fontSize);
      sizes[fs] = (sizes[fs] || 0) + 1;
    }
    return Object.entries(sizes).sort((a, b) => a[0] - b[0]).slice(0, 6);
  });
  console.log("SMALLEST FONTS (px, count)", JSON.stringify(fonts));

  // launch targets dropdown
  const exe = page.locator(".executables-dropdown .dropdown-trigger").first();
  if (await exe.count()) {
    await exe.click(); await page.waitForTimeout(900);
    const info = await page.evaluate(() => {
      const opts = [...document.querySelectorAll('[role="listbox"] [role="option"]')];
      return { options: opts.length, withPng: opts.filter((o) => o.querySelector('img[src^="data:image/png"]')).length, titles: opts.slice(0, 25).map((o) => o.innerText.split("\n")[0]) };
    });
    console.log("LAUNCH", JSON.stringify(info));
    await page.screenshot({ path: `${out}\\real-02-launch.png` });
    await page.keyboard.press("Escape"); await page.waitForTimeout(500);
  } else console.log("LAUNCH trigger not found");

  // folder menu
  const fm = page.locator(".folder-menu button").first();
  if (await fm.count()) {
    await fm.click(); await page.waitForTimeout(900);
    const items = await page.evaluate(() => [...document.querySelectorAll('.folder-menu [role="menuitem"], .folder-menu [role="option"], .folder-menu li, .folder-menu button')].map((b) => (b.innerText || "").trim() + (b.disabled || b.getAttribute("aria-disabled") === "true" ? " [off]" : "")).filter(Boolean));
    console.log("FOLDERS", JSON.stringify(items));
    await page.screenshot({ path: `${out}\\real-03-folders.png` });
    await page.keyboard.press("Escape"); await page.waitForTimeout(500);
  } else console.log("FOLDER menu not found");

  // smart sort preview (read-only)
  const sortBtn = page.getByText("Предпросмотр сортировки").first();
  if (await sortBtn.count()) {
    const t0 = Date.now();
    await sortBtn.click();
    await page.waitForFunction(() => /Применить выбранные|Порядок в норме|перемещать нечего/.test(document.body.innerText), null, { timeout: 60000 }).catch(() => {});
    await page.waitForTimeout(1200);
    console.log("SORT ready in", Date.now() - t0, "ms");
    const txt = await page.evaluate(() => document.body.innerText);
    console.log("SORT stats", JSON.stringify((txt.match(/Проверено[^\n]*/) || [""])[0]));
    console.log("SORT masterlist", JSON.stringify((txt.match(/Список LOOT[^\n]*/) || [""])[0]));
    console.log("SORT apply", JSON.stringify((txt.match(/Применить выбранные[^\n]*/) || [""])[0]));
    await page.screenshot({ path: `${out}\\real-04-sort.png` });
    const dlg = page.locator('[role="dialog"]').first();
    if (await dlg.count()) { await dlg.hover(); await page.mouse.wheel(0, 900); await page.waitForTimeout(700); await page.screenshot({ path: `${out}\\real-05-sort-plugins.png` }); }
    const rulesTab = page.getByText(/^Правила/).first();
    if (await rulesTab.count()) { await rulesTab.click(); await page.waitForTimeout(900); await page.screenshot({ path: `${out}\\real-06-rules.png` }); }
    await page.keyboard.press("Escape"); await page.waitForTimeout(700);
  } else console.log("SORT button not found");

  // plugins screen
  const pl = page.getByText("Плагины", { exact: true }).first();
  if (await pl.count()) { await pl.click(); await page.waitForTimeout(1500); await page.screenshot({ path: `${out}\\real-07-plugins.png` }); }
  const md = page.getByText("Моды", { exact: true }).first();
  if (await md.count()) { await md.click(); await page.waitForTimeout(800); }

  console.log("ERRORS", errors.length, JSON.stringify(errors.slice(0, 10)));
  await browser.close().catch(() => {});
})().catch((e) => { console.error("QA FAILED", e); process.exit(1); });
