// «Умные патчи» stage A «Советы LOOT» in the mock (ChatGPT screen + lead wiring, 22.11.2026): the nav entry, the
// counts, the sections (missing patches, redundant plugins, hubs, «Похоже, уже есть», other advice), LOOT links,
// «Почему так», hide / show again, «Ошибки», «Включить патч» / «Включить плагин», the two-step «Выключить лишний
// плагин», «Открыть установщик».
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v42');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const screen = () => page.getByRole('region', { name: 'Умные патчи', exact: true });
  const section = name => screen().locator('.sp-section').filter({ has: page.getByRole('heading', { name, level: 2 }) });
  const card = title => screen().locator('.sp-card').filter({ has: page.getByRole('heading', { name: title, exact: true }) });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const nav = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const overflow = () => page.evaluate(() => [...document.querySelectorAll('.sp-root, .sp-root *')].filter(el => el.scrollWidth > el.clientWidth + 1 && !['visible', 'hidden', 'clip'].includes(getComputedStyle(el).overflowX)).map(el => el.className));
  const stats = async () => (await screen().locator('.sp-stat').allTextContents()).map(s => s.trim());
  const boot = async (theme = 'light') => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await page.evaluate(() => import('/src/api').then(m => {
      window.__opened = [];
      m.api.openNexusPage = async (id, files) => { window.__opened.push(['nexus', id, files]); };
    }));
    await nav('Умные патчи');
    await screen().locator('.sp-stats').waitFor();
    await screen().locator('.sp-checking').waitFor({ state: 'detached' });
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // S1. Counts and sections.
      assert.deepEqual(await stats(), ['Не хватает патчей: 4', 'Ошибки: 3', 'Заметки: 3', 'Скрыто: 0']);
      assert.match(await screen().locator('.sp-header').innerText(), /Список LOOT от \d\d\.\d\d\.\d{4}[\s\S]*Проверено: [\s\S]*980 мс/);
      assert.equal(await section('Ошибки').locator('.sp-card').count(), 1, 'a LOOT error outside patches is in view');
      assert.equal(await section('Не хватает патча').locator('.sp-card').count(), 4);
      assert.equal(await section('Лишние плагины').locator('.sp-card').count(), 2);
      assert.equal(await section('Сборники патчей').locator('.sp-card').count(), 2);
      assert.match(await screen().locator('.sp-fold').nth(0).locator('summary').innerText(), /Похоже, уже есть \(\s*1 патч\s*\)/);
      assert.match(await screen().locator('.sp-fold').nth(1).locator('summary').innerText(), /Другие советы LOOT \(\s*5 советов\s*\)/);
      assert.deepEqual(await overflow(), []);
      await shot(`01-overview-${theme}`);
      checks.push(`${theme}: counts 4/2/3/0, sections 4 / 2 / 2, folds «Похоже, уже есть (1)» and «Другие советы (5)», no overflow`);

      // S2. A card: status, mod, LOOT text with a Nexus link, «Почему так», «Открыть страницу патча».
      const market = card('Нет патча: Market Stalls Expanded + Northern Reach');
      const mt = await market.innerText();
      assert.match(mt, /Нет в сборке[\s\S]*Мод: Market Stalls Expanded[\s\S]*Плагин: Market Stalls\.esp[\s\S]*Northern Reach/);
      assert.equal(await market.locator('strong').first().innerText(), 'Northern Reach', '**bold** rendered');
      await market.locator('.sp-inline-link').first().click();
      await market.getByText('Почему так').click();
      assert.match(await market.locator('.sp-evidence__content').innerText(), /ни один активный плагин не использует оба как мастера[\s\S]*Оригинал LOOT:[\s\S]*You seem to be using/);
      await market.getByRole('button', { name: 'Открыть страницу патча' }).click();
      assert.deepEqual(await page.evaluate(() => window.__opened), [['nexus', 300001, true], ['nexus', 300001, true]]);
      await shot(`02-card-${theme}`);
      checks.push(`${theme}: card — status, mod, bold, the LOOT link and «Открыть страницу патча» open Nexus 300001, «Почему так» with the English original`);

      // S3. Hide → «Скрытые советы» → show again.
      await card('Нет патча: Rune Magic + Blood Visuals').getByRole('button', { name: 'Скрыть' }).click();
      await screen().getByText('Скрытые советы (1)').waitFor();
      assert.deepEqual(await stats(), ['Не хватает патчей: 3', 'Ошибки: 3', 'Заметки: 3', 'Скрыто: 1']);
      await screen().getByText('Скрытые советы (1)').click();
      await screen().locator('.sp-hidden-item').getByRole('button', { name: 'Показать снова' }).click();
      await screen().getByText('Скрытые советы (1)').waitFor({ state: 'detached' });
      assert.deepEqual(await stats(), ['Не хватает патчей: 4', 'Ошибки: 3', 'Заметки: 3', 'Скрыто: 0']);
      checks.push(`${theme}: «Скрыть» → counts 3 / hidden 1 → «Показать снова» → back`);

      // S4. «Включить патч» (a disabled patch) and the two-step «Выключить лишний плагин».
      await card('Патч выключен: Quiet Roads + Lantern Paths').getByRole('button', { name: 'Включить патч' }).click();
      await card('Патч выключен: Quiet Roads + Lantern Paths').waitFor({ state: 'detached' });
      const shrine = card('Лишний плагин: Shrine of Dawn.esp');
      await shrine.getByRole('button', { name: 'Выключить лишний плагин' }).click();
      assert.match(await shrine.locator('.sp-confirm').innerText(), /Выключить Shrine of Dawn\.esp\s*\? DXMod сначала сохранит копию списков/);
      await shot(`03-confirm-${theme}`);
      await shrine.getByRole('button', { name: 'Отмена' }).click();
      assert.equal(await shrine.locator('.sp-confirm').count(), 0);
      await shrine.getByRole('button', { name: 'Выключить лишний плагин' }).click();
      await shrine.getByRole('button', { name: 'Да, выключить' }).click();
      await shrine.waitFor({ state: 'detached' });
      assert.deepEqual(await stats(), ['Не хватает патчей: 3', 'Ошибки: 2', 'Заметки: 3', 'Скрыто: 0']);
      const req = card('Не хватает: Frost Core.esm');
      await req.getByText('Почему так').click();
      assert.match(await req.locator('.sp-evidence__content').innerText(), /лежит в выключенном моде «Frost Core»/);
      await req.getByRole('button', { name: 'Включить плагин' }).click();
      await req.waitFor({ state: 'detached' });
      assert.deepEqual(await stats(), ['Не хватает патчей: 3', 'Ошибки: 1', 'Заметки: 3', 'Скрыто: 0']);
      checks.push(`${theme}: «Ошибки» shows the requirement with «Почему так» and «Включить плагин»`);
      checks.push(`${theme}: «Включить патч» removes the card; «Выключить лишний плагин» asks first (Отмена works), «Да, выключить» → errors 1`);

      // S5. Hubs: installed / open; «Похоже, уже есть» evidence; other advice groups.
      assert.match(await card('Сборник патчей: Classic Patch Hub').innerText(), /Уже стоит/);
      assert.equal(await card('Сборник патчей: Classic Patch Hub').getByRole('button', { name: 'Открыть сборник' }).count(), 0);
      assert.equal(await card('Сборник патчей: Interior Patch Collection').getByRole('button', { name: 'Открыть сборник' }).count(), 1);
      await screen().locator('.sp-fold').nth(0).locator('summary').click();
      assert.match(await card('Похоже, уже есть: Ember Lights + Campfire Life').innerText(), /Ember Lights - Patch - Campfire Life\.esp/);
      await screen().locator('.sp-fold').nth(1).locator('summary').click();
      assert.match(await screen().locator('.sp-fold').nth(1).innerText(), /Не хватает \(1\)[\s\S]*Совместимость \(1\)[\s\S]*Заметки \(3\)/);
      checks.push(`${theme}: hubs «Уже стоит» / «Открыть сборник»; «Похоже, уже есть» shows the evidence; other advice grouped`);

      // S6. «Переустановить и отметить патч» opens the installer with the archive; «Проверить снова» re-evaluates.
      await card('Патч есть в установщике: Camp Cooking Plus + Hearth Tales').getByRole('button', { name: 'Открыть установщик' }).click();
      await page.getByRole('dialog').first().waitFor();
      await page.getByRole('heading', { name: 'Camp Cooking Plus-100007-5-2' }).waitFor();
      await page.getByRole('button', { name: 'Отмена', exact: true }).last().click();
      await page.locator('.modal-backdrop').waitFor({ state: 'detached' });
      await screen().getByRole('button', { name: 'Проверить снова' }).click();
      await screen().locator('.sp-checking').waitFor({ state: 'detached' });
      assert.deepEqual(await stats(), ['Не хватает патчей: 3', 'Ошибки: 1', 'Заметки: 3', 'Скрыто: 0'], 'applied items stay applied after a refresh');
      checks.push(`${theme}: «Открыть установщик» opens the installer; «Проверить снова» keeps the applied state`);

      if (theme === 'light') {
        await page.setViewportSize({ width: 760, height: 900 });
        await page.waitForTimeout(200);
        assert.deepEqual(await overflow(), []);
        await shot('04-narrow-light');
        await page.setViewportSize({ width: 1280, height: 1000 });
        checks.push('760 px: no overflow');
      }
    }
    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop/.test(e));
    assert.deepEqual(ignorable, []);
    checks.push('no console or page errors');
    console.log(checks.map((c, i) => `${i + 1}. ${c}`).join('\n'));
    console.log(`OK ${checks.length} checks; screenshots in ${output}`);
  } catch (e) {
    console.log(checks.map((c, i) => `${i + 1}. ${c}`).join('\n'));
    console.error('FAILED:', e.message);
    console.error('errors:', errors);
    await page.screenshot({ path: path.join(require('node:os').tmpdir(), 'dxmod-qa-v42-failure.png') }).catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
