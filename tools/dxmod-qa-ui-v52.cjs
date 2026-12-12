// «Рецепты» D4 «Сверка с автором» in the mock (lead QA, 30.11.2026): under the install result — «Сверить с автором»,
// progress, chips, files line, the filter «Отличаются» first, examples and notes, search, «Собрать заново» (not active →
// «Сделайте профиль … активным»), «Сверить заново», hidden after an undo; a narrow window; both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v52');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const openRecipes = async () => {
    await page.getByRole('combobox', { name: 'Ещё' }).click();
    await page.getByRole('option', { name: 'Рецепты', exact: true }).click();
    await page.getByTestId('rcp-screen').waitFor();
  };
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await openRecipes();
    await page.getByTestId('rcp-tab-install').click();
    await page.getByTestId('rin-open').click();
    await page.getByTestId('rin-summary').waitFor();
    // E3 (09.12): «Скачать недостающее» is on by default — this check is about D2 alone.
    if (await page.getByTestId('rir-fetch').count()) await page.getByTestId('rir-fetch').uncheck();
    await page.getByTestId('rir-install').click();
    await page.getByTestId('rir-confirm-yes').click();
    await page.locator('[data-testid="rir-result"][data-state="done"]').waitFor({ timeout: 10000 });
  };
  const row = name => page.locator(`[data-testid="rvf-row"][data-name="${name}"]`);
  const rows = () => page.getByTestId('rvf-row').count();
  const chip = async state => Number((await page.locator(`[data-testid="rvf-chip"][data-state="${state}"] strong`).innerText()).trim());
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // V1. The card under the install result; «Сверить с автором» with its progress; the result.
      await page.getByTestId('rvf-root').waitFor();
      assert.match(await page.getByTestId('rvf-root').innerText(), /Только чтение — сборка не меняется/);
      await page.getByTestId('rvf-run').click();
      await page.getByTestId('rvf-progress').waitFor();
      await page.getByTestId('rvf-summary').waitFor();
      assert.deepEqual([await chip('same'), await chip('differs'), await chip('no-print'), await chip('absent')], [3, 2, 3, 8]);
      assert.match(await page.getByTestId('rvf-files').innerText(), /Проверено файлов: 1\s842 · нет: 3 · другой размер: 1 · лишних: 2/);
      assert.match(await page.getByTestId('rvf-root').innerText(), /Отличаются: 2 мода/);
      checks.push(`${theme}: «Сверить с автором» under the result, progress, chips 3/2/3/8, «Проверено файлов: 1 842 · нет: 3 · другой размер: 1 · лишних: 2», warnings`);

      // V2. «Отличаются» first, examples and notes; chips and search.
      assert.equal(await page.getByTestId('rvf-filter').inputValue(), 'differs');
      assert.equal(await rows(), 2);
      const ivy = await row('Ivy Riverwood Overhaul').innerText();
      assert.match(ivy, /нет: 3 · размер: 1 · лишних: 0/);
      assert.match(ivy, /нет: textures\\ivy\\riverwood_wall01\.dds/);
      assert.match(ivy, /FOMOD/);
      assert.match(ivy, /у автора выбрано иначе/);
      assert.match(await row('Мои настройки MCM').innerText(), /обычно пишет сама игра/);
      await page.getByTestId('rvf-list').evaluate(el => el.scrollIntoView({ block: 'start' }));
      await shot(`01-differs-${theme}`);
      await page.locator('[data-testid="rvf-chip"][data-state="absent"]').click();
      assert.equal(await rows(), 8);
      await page.locator('[data-testid="rvf-chip"][data-state="absent"]').click();
      assert.equal(await page.getByTestId('rvf-filter').inputValue(), 'all');
      assert.equal(await rows(), 16);
      await page.getByTestId('rvf-search').fill('SkyUI');
      await page.waitForFunction(() => document.querySelectorAll('[data-testid="rvf-row"]').length === 1);
      await page.getByTestId('rvf-search').fill('');
      checks.push(`${theme}: «Отличаются» first (2): counts, examples, FOMOD and the game-written note; a chip filters (8) and a second press shows all (16); search`);

      // V3. «Собрать заново»: not the active profile → the hint, no regen card.
      const gens = page.getByTestId('rvf-generators');
      assert.match(await gens.innerText(), /BodySlide[\s\S]*Bodyslide Output[\s\S]*Сделайте профиль «Моя сборка — дополнение» активным/);
      assert.match(await gens.innerText(), /DynDOLOD/);
      assert.equal(await gens.locator('.regen-card').count(), 0);
      await gens.evaluate(el => el.scrollIntoView({ block: 'start' }));
      await shot(`02-generators-${theme}`);
      checks.push(`${theme}: «Собрать заново» — BodySlide and DynDOLOD with their notes; not active → «Сделайте профиль … активным», no regen card`);

      // V4. «Сверить заново»; after an undo the card is gone.
      await page.getByTestId('rvf-again').click();
      await page.getByTestId('rvf-summary').waitFor();
      await page.getByTestId('rir-undo').click();
      await page.getByTestId('rir-undo-yes').click();
      await page.locator('[data-testid="rir-result"][data-state="undone"]').waitFor();
      assert.equal(await page.getByTestId('rvf-root').count(), 0, 'no verify after an undo');
      checks.push(`${theme}: «Сверить заново»; after «Отменить установку» the verify card is gone`);

      // V5. A narrow window (install again, verify, all rows).
      // E3 (09.12): «Скачать недостающее» is on by default — this check is about D2 alone.
      if (await page.getByTestId('rir-fetch').count()) await page.getByTestId('rir-fetch').uncheck();
      await page.getByTestId('rir-install').click();
      await page.getByTestId('rir-confirm-yes').click();
      await page.locator('[data-testid="rir-result"][data-state="done"]').waitFor({ timeout: 10000 });
      await page.getByTestId('rvf-run').click();
      await page.getByTestId('rvf-summary').waitFor();
      await page.getByTestId('rvf-filter').selectOption('all');
      await page.setViewportSize({ width: 1060, height: 900 });
      await page.getByTestId('rvf-list').evaluate(el => el.scrollIntoView({ block: 'start' }));
      const over = await page.evaluate(() => {
        const s = document.querySelector('.rcp-screen'); const r = s.getBoundingClientRect();
        const all = [...s.querySelectorAll('[data-testid="rvf-root"] *')];
        return { out: all.filter(e => e.getBoundingClientRect().right > r.right + 1).length, small: all.filter(e => e.children.length === 0 && e.textContent.trim() && parseFloat(getComputedStyle(e).fontSize) < 12).length };
      });
      assert.deepEqual(over, { out: 0, small: 0 });
      await shot(`03-narrow-${theme}`);
      await page.setViewportSize({ width: 1600, height: 1000 });
      checks.push(`${theme}: 1060 px — nothing sideways, no text under 12 px`);
    }
    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop/.test(e));
    assert.deepEqual(ignorable, []);
    console.log(JSON.stringify({ ok: true, checks, errors: ignorable }, null, 1));
  } catch (e) {
    await shot('failed').catch(() => {});
    console.log(JSON.stringify({ ok: false, checks, errors, failure: String(e && e.stack || e) }, null, 1));
    process.exitCode = 1;
  } finally { await browser.close(); }
})();
