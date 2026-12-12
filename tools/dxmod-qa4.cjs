// Read-only QA of UI v7 (owner's split concept) on the running DXMod window (real core) over CDP.
// Usage: node dxmod-qa4.cjs <cdp port> <out dir>
// Opens menus/dialogs/tabs only. Never clicks checkboxes, locks, drag handles, mode buttons,
// PLAY, «Применить», «Обновить» (network), folder items or «Открыть файлы».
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
  const shot = (n) => page.screenshot({ path: `${out}\\${n}.png` });
  const info = await page.evaluate(() => ({
    w: innerWidth, h: innerHeight,
    mode: document.body.innerText.includes("Mock") || document.body.innerText.includes("МОК") ? "mock" : "core",
    rows: document.querySelectorAll(".mod-row").length,
    title: document.querySelector("h1")?.innerText,
  }));
  console.log("INFO", JSON.stringify(info));
  await shot("v7-01-main");
  const fonts = await page.evaluate(() => {
    const sizes = {};
    for (const el of document.querySelectorAll("body *")) {
      if (![...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim())) continue;
      if (el.closest("svg")) continue;
      const r = el.getBoundingClientRect();
      if (!r.width || !r.height) continue;
      const fs = parseFloat(getComputedStyle(el).fontSize);
      sizes[fs] = (sizes[fs] || 0) + 1;
    }
    return Object.entries(sizes).sort((a, b) => a[0] - b[0]).slice(0, 4);
  });
  console.log("SMALLEST FONTS", JSON.stringify(fonts));
  const buttons = await page.evaluate(() => [...document.querySelectorAll("button, [role=tab], a")].map((b) => (b.getAttribute("aria-label") || b.innerText || "").trim()).filter(Boolean).slice(0, 80));
  console.log("BUTTONS", JSON.stringify(buttons));

  const tryClick = async (label, loc, name) => {
    if (await loc.count()) { await loc.first().click(); await page.waitForTimeout(1000); await shot(name); console.log("OPENED", label); await page.keyboard.press("Escape"); await page.waitForTimeout(500); return true; }
    console.log("NOT FOUND", label); return false;
  };
  await tryClick("Ещё", page.getByRole("button", { name: /^Ещё/ }), "v7-02-more");
  await tryClick("Фишки", page.locator('button[aria-label*="Фишки"], button[title*="Фишки"]'), "v7-03-features");
  await tryClick("Цель запуска", page.locator(".executables-dropdown .dropdown-trigger, .launch-target .dropdown-trigger"), "v7-04-launch");
  await tryClick("Открыть папку", page.getByRole("button", { name: /Открыть папку/ }), "v7-05-folders");
  await tryClick("Инструменты menu", page.getByRole("button", { name: /^Инструменты\s*$/ }).last(), "v7-06-tools");

  const sortBtn = page.getByText("Предпросмотр сортировки").first();
  if (await sortBtn.count()) {
    const t0 = Date.now();
    await sortBtn.click();
    await page.waitForFunction(() => /Применить выбранные|Порядок в норме|перемещать нечего/.test(document.body.innerText), null, { timeout: 60000 }).catch(() => {});
    await page.waitForTimeout(1000);
    console.log("SORT ready in", Date.now() - t0, "ms;", JSON.stringify((await page.evaluate(() => document.body.innerText.match(/Применить выбранные[^\n]*/) || [""]))[0]));
    await shot("v7-07-sort");
    await page.keyboard.press("Escape"); await page.waitForTimeout(600);
  } else console.log("NOT FOUND sort preview");

  const settings = page.locator('button[aria-label="Настройки"], button[title="Настройки"]');
  if (await settings.count()) { await settings.first().click(); await page.waitForTimeout(1200); await shot("v7-08-settings"); }
  const pl = page.getByRole("tab", { name: "Плагины" }).or(page.getByRole("button", { name: "Плагины", exact: true }));
  if (await pl.count()) { await pl.first().click(); await page.waitForTimeout(1500); await shot("v7-09-plugins"); }
  const md = page.getByRole("tab", { name: "Моды" }).or(page.getByRole("button", { name: "Моды", exact: true }));
  if (await md.count()) { await md.first().click(); await page.waitForTimeout(1000); }

  const max = page.locator('button[aria-label="Развернуть"]').first();
  if (await max.count()) {
    await max.click(); await page.waitForTimeout(2500);
    console.log("MAX", JSON.stringify(await page.evaluate(() => ({ w: innerWidth, h: innerHeight }))));
    await shot("v7-10-max-2560");
    await max.click(); await page.waitForTimeout(1200);
  }
  console.log("ERRORS", errors.length, JSON.stringify(errors.slice(0, 8)));
  await browser.close().catch(() => {});
})().catch((e) => { console.error("QA FAILED", e); process.exit(1); });
