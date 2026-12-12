// «Карта мира конфликтов» in the mock (ChatGPT WorldMapScreen + lead wiring and fixes, 23.11.2026): the nav entry,
// the world list (Tamriel first, badges), the canvas (a picture for Tamriel, a grid elsewhere), modes and layers
// change what is highlighted, zoom / pan redraw, a cell click opens the panel (pairs, plugins, records, copy FormID),
// «Показать мод в списке», the showcase card. Mock only:
//   npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v45');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: 'http://127.0.0.1:1421' });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (['error', 'warning'].includes(e.type()) && /passive|Unable to preventDefault/i.test(e.text())) errors.push(e.text()); if (e.type() === 'error') errors.push(e.text()); });
  const root = () => page.locator('.wmc-root');
  const canvas = () => root().locator('canvas.wmc-canvas');
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const nav = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  // Canvas pixels: a hash of the drawn image (changes when anything visible changes).
  const pixels = () => canvas().evaluate(c => { const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; let h = 0; for (let i = 0; i < d.length; i += 97) h = (h * 31 + d[i]) >>> 0; return h; });
  // The same hash once the picture has stopped changing: two equal hashes in a row, 100 ms apart (an animated
  // zoom or a scheduled redraw may still be running). Fails after 5 s of a picture that keeps changing.
  const settledPixels = async () => {
    let prev = await pixels();
    for (const end = Date.now() + 5000; Date.now() < end;) {
      await page.waitForTimeout(100);
      const next = await pixels();
      if (next === prev) return next;
      prev = next;
    }
    throw new Error('the map canvas did not stop changing within 5 s');
  };
  const redCells = () => canvas().evaluate(c => { const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; let n = 0; for (let i = 0; i < d.length; i += 4) if (d[i] > 170 && d[i] - d[i + 1] > 60 && d[i] - d[i + 2] > 50) n++; return n; });
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // M1. The nav entry; the scan line; the world list with Tamriel first and its badges.
      await nav('Карта мира');
      await root().getByText('Читаю плагины сборки…').waitFor();
      await root().locator('.wmc-header-meta').waitFor();
      assert.match(await root().locator('.wmc-header-meta').innerText(), /Плагинов с данными мира: 1\s384 из 3\s710 · проверено за 2,4 с/);
      const items = root().locator('.wmc-world-item');
      assert.equal(await items.count(), 3);
      assert.match(await items.nth(0).innerText(), /^Скайрим\s+Tamriel · Skyrim\.esm\s+потерь: \d+/);
      assert.equal(await items.nth(0).getAttribute('aria-pressed'), 'true');
      await canvas().waitFor();
      await page.waitForFunction(() => { const c = document.querySelector('canvas.wmc-canvas'); return c && c.width > 0; });
      await page.waitForTimeout(400); // the SVG picture loads, then a frame
      assert.match(await root().locator('.wmc-map-source').innerText(), /Демо: рисунок для примера/);
      const lostOnly = await redCells();
      assert.ok(lostOnly > 500, `red cells drawn (${lostOnly})`);
      assert.match(await canvas().getAttribute('aria-label'), /^Скайрим\. Подсвечено ячеек: \d+/);
      await shot(`01-tamriel-losses-${theme}`);
      checks.push(`${theme}: nav «Карта мира», scan line «1 384 из 3 710 · 2,4 с», 3 worlds with Скайрим first + badge, the picture, red cells drawn`);

      // M2. «Подробно» adds amber / grey; switching layers off removes highlights; legend follows the mode.
      const beforeDetail = await pixels();
      assert.equal(await root().locator('.wmc-legend-color').count(), 2);
      await root().getByRole('button', { name: 'Подробно', exact: true }).click();
      await page.waitForTimeout(120);
      assert.notEqual(await pixels(), beforeDetail, 'detailed mode draws more');
      assert.equal(await root().locator('.wmc-legend-color').count(), 4);
      await root().getByRole('button', { name: 'Потери', exact: true }).click();
      for (const l of ['Ландшафт', 'Навмеши', 'Объекты', 'Ячейка']) await root().getByLabel(l, { exact: true }).uncheck();
      await page.waitForTimeout(120);
      assert.equal(await redCells(), 0, 'no layer, no red');
      assert.match(await root().locator('.wmc-highlight-count').innerText(), /Подсвечено: 0/);
      for (const l of ['Ландшафт', 'Навмеши', 'Объекты', 'Ячейка']) await root().getByLabel(l, { exact: true }).check();
      checks.push(`${theme}: «Подробно» draws more and shows 4 legend colours; all layers off → nothing highlighted`);

      // M3. Zoom (buttons and wheel) and pan redraw the canvas (review: the view lives in a ref).
      const p0 = await settledPixels();
      await root().getByRole('button', { name: 'Увеличить карту' }).click();
      const p1 = await settledPixels();
      assert.notEqual(p1, p0, 'zoom button redraws');
      assert.match(await root().locator('.wmc-zoom').innerText(), /125%/);
      const box = await canvas().boundingBox();
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      await page.mouse.wheel(0, -300);
      const p2 = await settledPixels();
      assert.notEqual(p2, p1, 'wheel zoom redraws');
      await page.mouse.down(); await page.mouse.move(box.x + box.width / 2 + 120, box.y + box.height / 2 + 60, { steps: 6 }); await page.mouse.up();
      assert.notEqual(await settledPixels(), p2, 'pan redraws');
      await root().getByRole('button', { name: 'Весь мир' }).click();
      assert.equal(await settledPixels(), p0, '«Весь мир» returns to the first view');
      checks.push(`${theme}: zoom «+» / wheel / drag redraw, «Весь мир» returns to the first view`);

      // M4. A click on a red cell opens the panel: pairs, plugins (base folded), records, copy FormID, show mod.
      const hit = await canvas().evaluate(c => { const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; for (let y = 0; y < c.height; y += 3) for (let x = 0; x < c.width; x += 3) { const red = (px, py) => { const j = (py * c.width + px) * 4; return d[j] > 190 && d[j + 1] < 110 && d[j + 2] < 120; }; if (red(x, y) && red(x + 4, y) && red(x, y + 4) && red(x + 4, y + 4) && red(x + 2, y + 2)) return { x: x + 2, y: y + 2 }; } return null; });
      assert.ok(hit, 'a red pixel');
      await canvas().click({ position: { x: hit.x, y: hit.y } });
      const panel = root().locator('.wmc-cell-details');
      await panel.locator('.wmc-detail-heading h3').waitFor();
      assert.match(await panel.locator('.wmc-detail-heading h3').innerText(), /^Скайрим \(-?\d+, -?\d+\)$/);
      assert.match(await panel.locator('.wmc-pair-line').first().innerText(), /\.esp\s*→\s*.+\.esp/);
      assert.match(await panel.getByRole('button', { name: /Игра и Creation Club: 2/ }).innerText(), /Игра и Creation Club: 2/);
      assert.equal(await panel.locator('.wmc-plugin--base').count(), 0, 'base folded');
      await panel.getByRole('button', { name: /^Записи/ }).click();
      const firstRecord = panel.locator('.wmc-record').first();
      const formId = (await firstRecord.locator('.wmc-record-heading strong').innerText()).split(' ').pop();
      await firstRecord.getByRole('button', { name: /Скопировать FormID/ }).click();
      await firstRecord.getByText('Скопировано').waitFor();
      assert.equal(await page.evaluate(() => navigator.clipboard.readText()), formId);
      await shot(`02-cell-panel-${theme}`);
      // C1. Stage C: «Патчи на Nexus» on a pair → the pair search for the loser; the winner's patch first, marked.
      const pairLi = panel.locator('.wmc-pair-list li').filter({ has: page.getByRole('button', { name: 'Патчи на Nexus' }) }).first();
      await pairLi.getByRole('button', { name: 'Патчи на Nexus' }).click();
      const pf = pairLi.locator('.ppn-root--compact');
      await pf.getByRole('button', { name: 'Найти патчи на Nexus' }).click();
      await pf.locator('.ppn-summary').waitFor();
      const firstCard = pf.locator('.ppn-card').first();
      assert.match(await firstCard.locator('.ppn-card__title').innerText(), /Lifecast Patch/);
      assert.equal(await firstCard.locator('.ppn-preferred').innerText(), 'для этой пары');
      await shot(`05-pair-patches-${theme}`);
      // C2. «Перегенерировать» on a generator pair of the world list opens the rebuild of its tool (DynDOLOD).
      await root().locator('details.wmc-world-pairs > summary').click();
      await root().locator('.wmc-world-pair').filter({ hasText: 'Occlusion.esp' }).getByRole('button', { name: 'Перегенерировать' }).click();
      const rebuild = page.getByRole('dialog').filter({ hasText: 'ПЛАН ПЕРЕСБОРКИ' });
      await rebuild.waitFor();
      assert.match(await rebuild.innerText(), /Пересборка\s+DynDOLOD/i);
      await page.keyboard.press('Escape');
      await rebuild.waitFor({ state: 'detached' });
      checks.push(`${theme}: stage C — «Патчи на Nexus» on a pair finds «Prisma UI - Lifecast Patch» first, «для этой пары»; «Перегенерировать» on the Occlusion pair opens «Пересборка DynDOLOD»`);
      const modButton = panel.getByRole('button', { name: 'Показать мод в списке' }).first();
      const modName = await panel.locator('.wmc-plugin').first().locator('.wmc-plugin-mod').innerText();
      await modButton.click();
      await page.locator('.workspace-heading h1').filter({ hasText: /Порядок загрузки/ }).waitFor();
      assert.equal(await page.getByRole('textbox', { name: 'Поиск по модам' }).count() > 0, true);
      checks.push(`${theme}: a red cell → panel «Скайрим (x, y)», pair line, base folded, records, «Скопировать FormID» (clipboard = ${formId}), «Показать мод в списке» → Моды (${modName})`);

      // M5. A grid world (no picture): the grid caption, cells drawn; the showcase card opens the screen.
      await nav('Карта мира');
      await root().locator('.wmc-world-item').nth(1).waitFor();
      await root().locator('.wmc-world-item').filter({ hasText: 'Солстхейм' }).click();
      await root().locator('.wmc-map-source').filter({ hasText: 'Сетка ячеек (картинки нет)' }).waitFor();
      await page.waitForTimeout(150);
      assert.ok(await redCells() > 50, 'grid world has red cells');
      await shot(`03-solstheim-grid-${theme}`);
      checks.push(`${theme}: Солстхейм — grid caption, red cells drawn on the grid`);
    }
    // C3. The preflight line «world-map» (demo) → «Открыть «Карту мира»» opens the screen.
    await page.getByRole('button', { name: 'Моды', exact: true }).first().click();
    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    await page.locator('button[title="Открыть проверку сборки"]').click();
    const wmIssue = page.locator('[data-issue-id="world-map"]');
    await wmIssue.waitFor();
    assert.match(await wmIssue.innerText(), /Карта мира: 2\s020 ячеек с потерянными правками/);
    await wmIssue.getByRole('button', { name: 'Открыть «Карту мира»' }).click();
    await root().locator('.wmc-header-meta').waitFor();
    checks.push('preflight «Карта мира: 2 020 ячеек…» → «Открыть «Карту мира»» opens the screen');
    // Narrow window: one column, the world select instead of the list.
    await page.setViewportSize({ width: 1060, height: 1000 }); // the app's own minimum is 1024 px
    await page.waitForTimeout(150);
    assert.equal(await root().locator('.wmc-world-select').isVisible(), true);
    assert.equal(await root().locator('.wmc-world-list').isVisible(), false);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1), true, 'no horizontal page scroll');
    await shot('04-narrow-dark');
    checks.push('narrow 1060 px: the world select replaces the list, no horizontal scroll');
    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop/.test(e));
    assert.deepEqual(ignorable, []);
    checks.push('no console / page errors, no passive-wheel warnings');
    console.log(checks.map((c, i) => `${i + 1}. ${c}`).join('\n'));
    console.log(`OK ${checks.length} checks; screenshots in ${output}`);
  } catch (e) {
    console.log(checks.map((c, i) => `${i + 1}. ${c}`).join('\n'));
    console.error('FAILED:', e.message);
    console.error('errors:', errors);
    await page.screenshot({ path: path.join(require('node:os').tmpdir(), 'dxmod-qa-v45-failure.png') }).catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
