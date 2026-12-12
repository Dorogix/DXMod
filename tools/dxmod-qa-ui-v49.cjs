// «Рецепты» C «Проверка на Nexus» in the mock (lead QA, 25.11.2026): step 3 of the export — nothing is asked on entry;
// «Проверить на Nexus», stop, the rest, again; chips, filters, search; a file picked, taken back, the suggested one; a mod
// left out and brought back; leaving while it runs; errors and the reasons of an early end; a reload keeps the picks; a narrow window; both
// themes. Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v49');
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
  // The mock's calls are counted on the api object: the screen must not ask Nexus by itself.
  const spy = () => page.evaluate(async () => {
    const { api } = await import('/src/api');
    if (!api.__spied) {
      api.__spied = { check: [], get: 0, pages: [] };
      const [check, get, open] = [api.checkRecipe, api.getRecipeCheck, api.openNexusPage];
      api.checkRecipe = (...a) => { api.__spied.check.push(a[1]); return api.__fail ? Promise.reject(api.__fail) : check.apply(api, a).then(r => (api.__stopped ? { ...r, stopped: api.__stopped, requestsNeeded: api.__needed ?? 7 } : r)); };
      api.getRecipeCheck = (...a) => { api.__spied.get += 1; return get.apply(api, a); };
      api.openNexusPage = (...a) => { api.__spied.pages.push(a); return open ? Promise.resolve() : undefined; };
    }
    return api.__spied;
  });
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await spy();
    await openRecipes();
    await page.getByTestId('rcp-tab-export').click();
    await page.getByTestId('rex-root').waitFor();
    await page.locator('label', { hasText: 'Только включённые' }).locator('input').uncheck();   // a disabled mod's page is gone
  };
  const toCheck = async () => {
    await page.getByTestId('rex-next').click();
    await page.getByTestId('rex-step-2').waitFor();
    await page.getByTestId('rex-summary').waitFor();
    await page.getByTestId('rex-next').click();
    await page.getByTestId('rex-step-3').waitFor();
    await settled();
  };
  const row = name => page.locator(`[data-testid="rck-row"][data-mod="${name}"]`);
  const state = name => row(name).getAttribute('data-state');
  const settled = async () => {
    await page.getByTestId('rck-summary').waitFor();
    await page.waitForTimeout(400);                                  // the debounce of a change
    await page.locator('[data-testid="rck-root"] .rex-updating').waitFor({ state: 'detached' });
  };
  const rows = () => page.getByTestId('rck-row').count();
  // The search is deferred: wait for the list to settle on n rows (a wrong count fails after the timeout).
  const rowsBe = n => page.waitForFunction(n => document.querySelectorAll('[data-testid="rck-row"]').length === n, n, { timeout: 5000 }).then(() => n, async () => rows());
  const chipOf = label => page.locator('[data-testid="rck-summary"] .rex-decision-chip').filter({ hasText: label });
  const chip = async label => Number((await chipOf(label).locator('strong').innerText()).trim());
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // Y1. Entering the step asks nothing: every link is «Не проверено», the price of a press is said.
      await toCheck();
      assert.deepEqual((await spy()).check, [], 'no request on entry');
      assert.equal(await page.getByTestId('rck-run').innerText().then(s => s.trim()), 'Проверить на Nexus');
      assert.match(await page.getByTestId('rck-root').innerText(), /примерно 2 запроса[\s\S]*не больше 40[\s\S]*не скачивается/i);
      assert.equal(await chip('Не проверено'), 10);
      assert.equal(await page.getByTestId('rck-filter').inputValue(), 'all');
      assert.equal(await rows(), 10);
      assert.match(await page.getByTestId('rex-step-3').innerText(), /Шаг 3 из 4/i);
      assert.match(await page.locator('.rex-offline').innerText(), /по нажатию/);
      const look = await page.getByTestId('rck-run').evaluate(el => {
        const c = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
        const rgb = v => { c.clearRect(0, 0, 1, 1); c.fillStyle = v; c.fillRect(0, 0, 1, 1); return [...c.getImageData(0, 0, 1, 1).data].slice(0, 3); };
        const lum = v => { const [r, g, b] = rgb(v).map(x => { x /= 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
        const s = getComputedStyle(el); const [a, b] = [lum(s.color), lum(s.backgroundColor)].sort((x, y) => y - x);
        return (a + 0.05) / (b + 0.05);
      });
      assert.ok(look >= 4.5, `main button contrast ${look.toFixed(2)}`);
      await shot(`01-unchecked-${theme}`);
      checks.push(`${theme}: nothing is asked on entry; 10 «Не проверено»; «примерно 2 запроса … не больше 40 … ничего не скачивается»; the button's contrast ${look.toFixed(1)}`);

      // Y2. A press, the progress, away and back while it runs, «Остановить», the rest, again.
      await page.getByTestId('rck-run').click();
      await page.getByTestId('rck-progress').waitFor();
      await page.getByTestId('rex-back').click();
      await page.getByTestId('rex-step-2').waitFor();
      await page.getByTestId('rex-next').click();
      await page.getByTestId('rck-progress').waitFor();
      assert.equal(await page.getByTestId('rck-run').count() === 0 || await page.getByTestId('rck-run').isDisabled(), true, 'no second press while it runs');
      await page.getByTestId('rck-stop').click();
      await page.getByTestId('rck-progress').waitFor({ state: 'detached' });
      await settled();
      const left = await chip('Не проверено');
      assert.ok(left > 0 && left < 10, `part is checked: ${left} left`);
      assert.equal((await page.getByTestId('rck-run').innerText()).trim(), 'Проверить остальное');
      await page.getByTestId('rck-run').click();
      await page.getByTestId('rck-refresh').waitFor();
      await settled();
      assert.match(await page.getByTestId('rck-root').innerText(), /Проверено:\s*25\.11\.2026/);
      assert.equal(await chipOf('Не проверено').count() === 0 || await chip('Не проверено') === 0, true);
      assert.deepEqual((await spy()).check, [false, false]);
      checks.push(`${theme}: away and back while it runs — the progress is still there; «Остановить» keeps the checked (${10 - left} of 10), «Проверить остальное», «Проверено: 25.11.2026»`);

      // Y3. The summary and the default filter: what needs a decision.
      assert.deepEqual([await chip('На месте'), await chip('Старая версия'), await chip('В архиве'), await chip('Выберите файл'), await chip('Не найден'), await chip('Страница закрыта')], [5, 1, 1, 1, 1, 1]);
      const root = await page.getByTestId('rck-root').innerText();
      assert.match(root, /Скачать с Nexus[\s\S]{0,20}6 файлов/);        // what is still there: ok and old
      assert.match(root, /На бесплатном аккаунте[\s\S]{0,20}6 нажатий/);
      assert.match(root, /18\+[\s\S]{0,6}1/);
      assert.match(root, /Место после установки[\s\S]{0,6}≈ \d/);
      assert.match(await page.getByTestId('rck-partial').innerText(), /Не посчитано 4 мода: файл не выбран, в архиве, удалён, не найден или страница закрыта/);
      assert.match(root, /В архиве: 1 — на странице мода этих файлов больше нет/);
      assert.equal(await page.locator('[data-testid="rck-root"] .rex-warning--danger').count(), 2, 'the archive and «Не найти» are red');
      const filter = page.getByTestId('rck-filter');
      const attention = await filter.locator('option', { hasText: 'Требуют решения' }).getAttribute('value');
      assert.equal(await filter.inputValue(), attention, 'the rows that need a decision come first');
      assert.equal(await rows(), 4);
      await shot(`02-attention-${theme}`);
      await page.getByTestId('rck-list').evaluate(el => el.scrollIntoView({ block: 'start' }));
      await shot(`02b-list-${theme}`);
      await chipOf('Старая версия').click();
      assert.equal(await rows(), 1);
      const ostim = await row('OStim Standalone').innerText();
      assert.match(ostim, /18\+/); assert.match(ostim, /7\.3\.5/); assert.match(ostim, /старая версия/); assert.match(ostim, /по версии — проверьте/); assert.match(ostim, /01\.07\.2026/);
      await filter.selectOption('all');
      assert.equal(await rows(), 10);
      await page.getByTestId('rck-search').fill('Address');
      assert.equal(await rowsBe(1), 1);
      assert.match(await row('Address Library for SKSE Plugins').innerText(), /по имени архива/);
      await page.getByTestId('rck-search').fill("Ivy's");          // the page's name, not the folder's
      assert.equal(await rowsBe(1), 1);
      await page.getByTestId('rck-search').fill('');
      await row('SkyUI').locator('.rex-mod-row__name').click();      // «Моды»; back to the same step
      await page.getByTestId('rex-root').waitFor({ state: 'detached' });
      await openRecipes();
      await page.getByTestId('rex-step-3').waitFor();
      await settled();
      checks.push(`${theme}: chips 5/1/1/1/1/1, 6 files = 6 presses, «Место после установки», «Не посчитано 4 мода», 18+ 1, red and amber warnings; «Требуют решения» first (4 rows), a chip filters, search by folder and page name`);

      // Y4. Choosing a file: at once in the list, the row stays, «выбрали вы»; the first item takes it back.
      await page.getByTestId('rck-filter').selectOption(attention);
      const ivy = row('Ivy Riverwood Overhaul');
      assert.equal(await state('Ivy Riverwood Overhaul'), 'choose');
      assert.match(await ivy.getByTestId('rck-file').locator('option').first().innerText(), /Выберите файл/);
      assert.match(await ivy.getByTestId('rck-file').locator('option').nth(2).innerText(), /Lite.*1\.6\.4.*дополнительный.*16\.10\.2026.*120/);
      await ivy.getByTestId('rck-file').selectOption('400502');
      assert.equal(await ivy.getByTestId('rck-file').inputValue(), '400502', 'the choice shows at once');
      await settled();
      assert.equal(await state('Ivy Riverwood Overhaul'), 'ok');
      assert.match(await ivy.innerText(), /выбрали вы/);
      assert.equal(await rows(), 4, 'a row worked with stays till the filter changes');
      await ivy.getByTestId('rck-file').selectOption({ index: 0 });
      await settled();
      assert.equal(await state('Ivy Riverwood Overhaul'), 'choose');
      await ivy.getByTestId('rck-file').selectOption('400501');
      await settled();
      checks.push(`${theme}: a file is chosen (at once, «выбрали вы», the row stays), taken back by the first item, chosen again`);

      // Y5. The suggested file; a mod left out (the decision of step 2).
      const ussep = row('Unofficial Skyrim Special Edition Patch');
      assert.match(await ussep.innerText(), /Автор убрал файл в архив/);
      await ussep.getByTestId('rck-suggested').click();
      assert.equal(await ussep.getByTestId('rck-file').inputValue(), '544001');
      await settled();
      assert.equal(await state('Unofficial Skyrim Special Edition Patch'), 'ok');
      assert.equal(await ussep.getByTestId('rck-suggested').count(), 0);
      await row('Legacy Animation Patch').getByTestId('rck-leave-out').click();
      await settled();
      assert.equal(await row('Legacy Animation Patch').count(), 0);
      assert.match(await page.getByTestId('rck-left-out').innerText(), /Не войдут в рецепт:[\s\S]*Legacy Animation Patch/);
      await page.getByTestId('rck-bring-back').click();
      await row('Legacy Animation Patch').waitFor();
      assert.equal(await page.getByTestId('rck-left-out').count(), 0);
      assert.equal(await state('Legacy Animation Patch'), 'page-gone');
      await row('Legacy Animation Patch').getByTestId('rck-leave-out').click();
      await settled();
      assert.equal(await chipOf('Страница закрыта').count() === 0 || await chip('Страница закрыта') === 0, true);
      assert.doesNotMatch(await page.locator('[data-testid="rck-summary"] .rex-decision-chips').innerText(), /закрыт/i);   // the chips; the note names the states it leaves out
      await shot(`03-decided-${theme}`);
      await page.getByTestId('rex-back').click();
      await page.getByTestId('rex-step-2').waitFor();
      await page.waitForTimeout(400);
      assert.equal(await page.locator('[data-testid="rex-row"][data-mod="Legacy Animation Patch"]').getByTestId('rex-decision').inputValue(), 'leave-out');
      assert.equal((await spy()).check.length, 2, 'no request but by the button');
      checks.push(`${theme}: «Взять предложенный» → 4.3.8; «Не включать в рецепт» and «Вернуть», then out again → step 2 says «Не включать», the state's number goes down; no request of its own`);

      // Y6. «Проверить заново», an early end with a reason, an error.
      await page.getByTestId('rex-next').click();
      await page.getByTestId('rex-step-3').waitFor();
      await settled();
      for (const [why, text, needed] of [['budget', /Нажмите ещё раз: осталось примерно 7 запросов/], ['budget', /Проверено не всё: нажмите ещё раз/, 0], ['rate-limit', /лимит запросов/], ['network', /Нет связи с Nexus/], ['auth', /не принял ключ/]]) {
        await page.evaluate(async ([why, needed]) => { const { api } = await import('/src/api'); api.__stopped = why; api.__needed = needed; }, [why, needed ?? null]);
        await page.getByTestId('rck-refresh').click();
        await page.getByTestId('rck-stopped').filter({ hasText: text }).waitFor();
        await page.evaluate(async () => { const { api } = await import('/src/api'); api.__stopped = null; api.__needed = null; });
        await page.waitForTimeout(150);
        if (await page.getByTestId('rck-refresh').count() === 0) { await page.getByTestId('rck-run').click(); await page.getByTestId('rck-refresh').waitFor(); }
      }
      await page.evaluate(async () => { (await import('/src/api')).api.__fail = new Error('Подключите аккаунт Nexus в Настройках.'); });
      await page.getByTestId('rck-refresh').click();
      await page.getByTestId('rck-error').filter({ hasText: 'Подключите аккаунт Nexus' }).waitFor();
      await page.evaluate(async () => { (await import('/src/api')).api.__fail = null; });
      assert.equal(await page.getByTestId('rck-refresh').isEnabled(), true, 'an error does not lock the button');
      checks.push(`${theme}: «Проверить заново»; budget (with and without a count) / rate limit / network / key — each with its own line; an error card, the button works after it`);

      // Y7. The picks go into the saving step and over a restart; the step can be skipped.
      await page.getByTestId('rex-next').click();
      await page.getByTestId('rex-step-4').waitFor();
      await page.reload();
      await page.locator('.workspace-heading h1').waitFor();
      await openRecipes();
      await page.getByTestId('rcp-tab-export').click();
      await page.getByTestId('rex-step-4').waitFor();
      const kept = await page.evaluate(() => { const k = Object.keys(localStorage).find(x => x.startsWith('dx-recipe-export:')); return JSON.parse(localStorage.getItem(k)).options.files; });
      assert.deepEqual(kept, { 'Ivy Riverwood Overhaul': 400501, 'Unofficial Skyrim Special Edition Patch': 544001 });
      await page.getByTestId('rex-back').click();
      await settled();
      checks.push(`${theme}: the picks are kept over a restart; step 4 and back`);

      // Y8. A narrow window.
      await page.getByTestId('rck-run').click();
      await page.getByTestId('rck-refresh').waitFor();
      await settled();
      await page.getByTestId('rck-filter').selectOption('all');
      await page.setViewportSize({ width: 1060, height: 900 });
      const over = await page.evaluate(() => { const s = document.querySelector('.rcp-screen'); const r = s.getBoundingClientRect(); return { w: s.scrollWidth - s.clientWidth, out: [...s.querySelectorAll('[data-testid="rck-root"] *')].filter(e => e.getBoundingClientRect().right > r.right + 1).length, small: [...s.querySelectorAll('[data-testid="rck-root"] *')].filter(e => e.children.length === 0 && e.textContent.trim() && parseFloat(getComputedStyle(e).fontSize) < 12).length }; });
      assert.deepEqual(over, { w: over.w > 1 ? -1 : over.w, out: 0, small: 0 });
      await shot(`04-narrow-${theme}`);
      await page.getByTestId('rck-list').evaluate(el => el.scrollIntoView({ block: 'start' }));
      await shot(`04b-narrow-list-${theme}`);
      await page.setViewportSize({ width: 1600, height: 1000 });
      checks.push(`${theme}: 1060 px — no sideways overflow, no text under 12 px`);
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
