// «Рецепты» A «Сравнение» in the mock (lead QA, 24.11.2026): the screen from «Ещё» and from the showcase card;
// defaults (left = the active profile's snapshot before the last change, right = that profile now); summary chips and groups; search; swap;
// two profiles (enabled / disabled, moved with sections, INI keys, the note); identical sides; a narrow window;
// both themes; no console errors.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v47');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
  };
  const openFromMore = async () => {
    await page.getByRole('combobox', { name: 'Ещё' }).click();
    await page.getByRole('option', { name: 'Рецепты', exact: true }).click();
    await page.getByTestId('rcp-screen').waitFor();
  };
  const summary = () => page.getByTestId('rcp-summary');
  const waitCompare = async () => { await summary().waitFor(); await page.locator('.rcp-skeleton').waitFor({ state: 'detached' }); };
  const chip = label => summary().locator('.rcp-summary-chip').filter({ hasText: label });
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);
      await openFromMore();
      await waitCompare();

      // C1. Defaults: left = the snapshot before the last change, right = the active profile now.
      const left = page.getByTestId('rcp-side-left'), right = page.getByTestId('rcp-side-right');
      assert.match(await left.locator('.rcp-snapshot-selected').innerText(), /24\.11, 12:10[\s\S]*Установлен «OApproach Reforged»/);
      assert.equal(await right.locator('select').inputValue(), 'V5.4 NO-LORE');
      assert.match(await summary().innerText(), /Снимок 24\.11 12:10 — Установлен «OApproach Reforged»[\s\S]*Профиль «V5\.4 NO-LORE» сейчас/);
      for (const [label, n] of [['Добавлены', '1'], ['Обновлены', '2'], ['Переставлены', '1'], ['Плагины', '1'], ['INI', '1']]) {
        assert.equal((await chip(label).locator('strong').innerText()).trim(), n, label);
      }
      assert.equal(await chip('Выключены').count(), 0, 'empty groups have no chip');
      assert.match(await page.getByTestId('rcp-group-updated').innerText(), /OStim Standalone[\s\S]*7\.3\.4[\s\S]*7\.3\.5[\s\S]*Improved Camera SE[\s\S]*без версии[\s\S]*1\.1\.0/);
      assert.match(await page.getByTestId('rcp-group-moved').innerText(), /OStim Standalone[\s\S]*2210 → 2208[\s\S]*\(-2\)/);
      assert.match(await page.getByTestId('rcp-group-ini').innerText(), /settings\.ini[\s\S]*General[\s\S]*LocalSaves[\s\S]*false[\s\S]*true/);
      // The screen scrolls itself; the page never does, and nothing overflows sideways.
      const box = await page.evaluate(() => { const s = document.querySelector('.rcp-screen'); return { scroll: s.scrollHeight > s.clientHeight, page: document.scrollingElement.scrollHeight <= innerHeight + 1, x: s.scrollWidth <= s.clientWidth + 1 }; });
      assert.deepEqual(box, { scroll: true, page: true, x: true });
      await shot(`01-defaults-${theme}`);
      checks.push(`${theme}: defaults = the snapshot before the last change → NO-LORE now; priorities «2210 → 2208»; chips 1/2/1/1/1, no empty chip; updated / moved / INI rows; the screen scrolls itself`);

      // C2. Search filters every group and shows «N из M».
      await page.getByTestId('rcp-search').fill('ostim');
      await page.waitForTimeout(200);
      assert.match(await chip('Обновлены').innerText(), /1 из 2/);
      assert.equal(await page.getByTestId('rcp-group-updated').locator('.rcp-updated-row').count(), 1);
      assert.match(await page.getByTestId('rcp-group-added').innerText(), /По запросу совпадений нет/);
      await page.getByTestId('rcp-search').fill('');
      checks.push(`${theme}: search «ostim» → «1 из 2» updated, other groups say no match`);

      // C3. Right = profile «V5.4 LORE» now: enabled / disabled, moves with sections, INI keys, the note.
      await right.getByRole('button', { name: 'Профиль сейчас' }).click();
      await right.locator('select').selectOption('V5.4 LORE');
      await page.waitForFunction(() => /V5\.4 LORE/.test(document.querySelector('[data-testid="rcp-summary"]')?.textContent ?? ''));
      await waitCompare();
      assert.match(await page.locator('.rcp-notes').innerText(), /Разные профили: папка модов общая/);
      assert.equal((await chip('Выключены').locator('strong').innerText()).trim(), '5');
      assert.equal((await chip('Включены').locator('strong').innerText()).trim(), '3');
      const changed = page.getByTestId('rcp-group-moved').locator('tr').filter({ hasText: 'Wildcat - Combat of Skyrim' });
      assert.match(await changed.innerText(), /1215 → 1402[\s\S]*\(\+187\)[\s\S]*БОЙ[\s\S]*ЛОР — БОЙ/);
      assert.equal(await changed.locator('td.rcp-section-changed').count(), 1, 'a new section is highlighted');
      assert.match(await page.getByTestId('rcp-group-ini').innerText(), /fUpdateBudgetMS[\s\S]*нет[\s\S]*1\.6/);
      // Sorting by name puts «Immersive Armors» first.
      await page.locator('#rcp-move-sort').selectOption('name');
      assert.match(await page.getByTestId('rcp-group-moved').locator('tbody tr').first().innerText(), /^Immersive Armors/);
      await shot(`02-profiles-${theme}`);
      checks.push(`${theme}: NO-LORE vs LORE → the note, 3 enabled / 5 disabled, Wildcat 1215 → 1402 (+187) with the new section highlighted, INI «нет → 1.6», sort by name`);

      // C4. Swap: the sides change places and the comparison follows.
      await page.getByTestId('rcp-swap').click();
      await page.waitForFunction(() => /Левая сторона\s*Профиль «V5\.4 LORE» сейчас/.test(document.querySelector('[data-testid="rcp-summary"]')?.textContent ?? ''));
      await waitCompare();
      assert.equal(await page.getByTestId('rcp-side-left').locator('select').inputValue(), 'V5.4 LORE');
      checks.push(`${theme}: «Поменять местами» → LORE on the left, compared again`);

      // C5. The same state on both sides: «Состояния совпадают».
      await page.getByTestId('rcp-side-right').getByRole('button', { name: 'Профиль сейчас' }).click();
      await page.getByTestId('rcp-side-right').locator('select').selectOption('V5.4 LORE');
      await page.locator('.rcp-identical').waitFor();
      assert.match(await page.locator('.rcp-identical').innerText(), /Состояния совпадают/);
      checks.push(`${theme}: the same profile on both sides → «Состояния совпадают»`);

      // C6. Narrow window: nothing overflows sideways.
      await page.setViewportSize({ width: 1060, height: 900 });
      await page.getByTestId('rcp-side-right').locator('select').selectOption('V5.4 CLASSIC');
      await waitCompare();
      const narrow = await page.evaluate(() => { const s = document.querySelector('.rcp-screen'); const sides = document.querySelector('.rcp-sides'); return { x: s.scrollWidth <= s.clientWidth + 1, sides: sides.scrollWidth <= sides.clientWidth + 1 }; });
      assert.deepEqual(narrow, { x: true, sides: true });
      await shot(`03-narrow-${theme}`);
      await page.setViewportSize({ width: 1600, height: 1000 });
      checks.push(`${theme}: 1060 px wide — no sideways overflow`);
    }

    // C7. The showcase card opens the screen.
    await page.getByRole('button', { name: /Фишки/ }).first().click();
    const card = page.locator('.feature-card').filter({ hasText: 'Рецепты' });
    assert.match(await card.locator('.soon-mark').innerText(), /v1/);
    await card.getByRole('button', { name: /Открыть/ }).click();
    await page.getByTestId('rcp-screen').waitFor();
    checks.push('showcase: «Рецепты» card is available («v1 · демо») and opens the screen');

    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop/.test(e));
    assert.deepEqual(ignorable, []);
    checks.push('no console or page errors');
    console.log(checks.map((c, i) => `${i + 1}. ${c}`).join('\n'));
    console.log(`OK ${checks.length} checks; screenshots in ${output}`);
  } catch (e) {
    console.log(checks.map((c, i) => `${i + 1}. ${c}`).join('\n'));
    console.error('FAILED:', e.message);
    console.error('errors:', errors);
    await page.screenshot({ path: path.join(require('node:os').tmpdir(), 'dxmod-qa-v47-failure.png') }).catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
