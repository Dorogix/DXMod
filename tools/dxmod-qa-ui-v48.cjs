// «Рецепты» B «Экспорт рецепта» in the mock (lead QA, 24.11.2026): the tab; step 1 (full / addon, the base day found by
// DXMod, the base build's name); step 2 (summary, warnings, filters, decisions, a link typed key by key, a link taken
// away, addon include / exclude); leaving for «Моды» and a reload keep the draft; step 3 (save path, stop, export, the
// Nexus text, a changed decision makes the result stale, export again); a narrow window; both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v48');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: 'http://127.0.0.1:1421' });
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
    await page.getByTestId('rcp-tab-export').click();
    await page.getByTestId('rex-root').waitFor();
  };
  const row = name => page.locator(`[data-testid="rex-row"][data-mod="${name}"]`);
  const settled = async () => {
    await page.getByTestId('rex-summary').waitFor();
    await page.waitForTimeout(350);                                  // the debounce of a change
    await page.locator('.rex-plan-loading').waitFor({ state: 'detached' });
    await page.locator('.rex-updating').waitFor({ state: 'detached' });
  };
  const chip = async label => (await page.locator('.rex-decision-chip').filter({ hasText: label }).locator('strong').innerText()).trim();
  const warnings = async () => page.getByTestId('rex-warnings').innerText();
  const unify = s => s.split(String.fromCharCode(13)).join('');
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // X1. Step 1: full by default; addon → the base day found by DXMod, the name follows, the base build is named.
      await page.getByTestId('rex-step-1').waitFor();
      assert.equal(await page.getByTestId('rex-scope-full').getAttribute('aria-pressed'), 'true');
      assert.equal(await page.locator('#rex-name').inputValue(), 'V5.4 NO-LORE');
      await page.getByTestId('rex-scope-addon').click();
      await page.waitForFunction(() => !document.querySelector('[data-testid="rex-base-day"]')?.disabled);
      assert.equal(await page.getByTestId('rex-base-day').inputValue(), '2026-10-31');
      assert.match(await page.getByTestId('rex-base-day').locator('option:checked').innerText(), /31\.10\.2026 · .* · найдено DXMod/);
      assert.equal(await page.locator('#rex-name').inputValue(), 'V5.4 NO-LORE — дополнение');
      await page.getByTestId('rex-scope-addon').click();   // the same card again changes nothing
      assert.equal(await page.getByTestId('rex-base-day').inputValue(), '2026-10-31');
      await page.locator('#rex-author').fill('Автор');
      await page.getByTestId('rex-next').click();
      await settled();
      assert.match(await warnings(), /Основная сборка не названа/);
      await page.getByTestId('rex-back').click();
      await page.locator('#rex-base-name').pressSequentially('TrueAE V5.4');
      assert.equal(await page.locator('#rex-base-name').inputValue(), 'TrueAE V5.4');
      // The main button is readable: text and background contrast (WCAG) at least 4.5; its size is the class's.
      const look = await page.getByTestId('rex-next').evaluate(el => {
        const c = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
        const rgb = v => { c.clearRect(0, 0, 1, 1); c.fillStyle = v; c.fillRect(0, 0, 1, 1); return [...c.getImageData(0, 0, 1, 1).data].slice(0, 3); };
        const lum = v => { const [r, g, b] = rgb(v).map(x => { x /= 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
        const s = getComputedStyle(el); const [a, b] = [lum(s.color), lum(s.backgroundColor)].sort((x, y) => y - x);
        return { contrast: (a + 0.05) / (b + 0.05), size: s.fontSize };
      });
      assert.ok(look.contrast >= 4.5, `main button contrast ${look.contrast.toFixed(2)}`);
      assert.equal(look.size, '13px');
      await shot(`01-step1-addon-${theme}`);
      checks.push(`${theme}: step 1 — full by default; addon → base day 31.10.2026 «найдено DXMod», the name «… — дополнение»; an unnamed base build is warned about`);

      // X2. Step 2: summary, warnings, base rows, filters.
      await page.getByTestId('rex-next').click();
      await page.getByTestId('rex-step-2').waitFor();
      await settled();
      assert.match(await warnings(), /Без ссылки: 4/);
      assert.doesNotMatch(await warnings(), /не названа|разрешение/);
      assert.equal(await page.locator('select[aria-label="Фильтр по классу"]').inputValue(), 'addon', 'an addon shows the user\'s own mods first');
      assert.equal(await page.getByTestId('rex-row').count(), 12);
      await page.locator('select[aria-label="Фильтр по классу"]').selectOption('all');
      assert.equal(await chip('Из основы'), '12');
      assert.equal(await chip('Ссылка на Nexus'), '3');
      assert.match(await row('SkyUI').innerText(), /Основа[\s\S]*Из основы[\s\S]*В основе[\s\S]*Добавить в дополнение/);
      assert.match(await row('Ivy Riverwood Overhaul').innerText(), /Приоритет 0094[\s\S]*Страница Nexus #151441[\s\S]*Номер файла уточнит проверка[\s\S]*Версия 1\.6\.4/);
      await page.locator('select[aria-label="Фильтр по классу"]').selectOption('unknown');
      assert.equal(await page.getByTestId('rex-row').count(), 4);
      await page.locator('select[aria-label="Фильтр по классу"]').selectOption('all');
      checks.push(`${theme}: step 2 — «Без ссылки: 4», 12 from the base, 3 Nexus links, «Только дополнение» first (12 rows), row details («Приоритет 0094», «#151441»), class filter (4 unknown)`);

      // X3. A link typed key by key keeps the focus and the row; a decision shows at once; a link can be taken away.
      const link = row('FunnyBiz OStim').getByTestId('rex-link');
      await link.click();
      await link.evaluate(el => { el.dataset.qaSame = '1'; });
      await link.pressSequentially('https://example.org/funnybiz', { delay: 40 });
      assert.equal(await link.inputValue(), 'https://example.org/funnybiz');
      assert.deepEqual(await link.evaluate(el => [el.dataset.qaSame, document.activeElement === el]), ['1', true], 'the same input, still focused');
      await settled();
      assert.match(await warnings(), /Без ссылки: 3/);
      // Under «Только требующие внимания» a half-typed link that already looks right does not drop the row.
      await page.getByLabel('Только требующие внимания').check();
      await row('Werewolf and Vampire Lord OStim').waitFor();
      const half = row('Werewolf and Vampire Lord OStim').getByTestId('rex-link');
      await half.click();
      await half.pressSequentially('https://e', { delay: 30 });
      await page.waitForTimeout(1200);
      await settled();
      assert.deepEqual(await half.evaluate(el => [el.value, document.activeElement === el]), ['https://e', true], 'the row stays after a pause');
      await half.pressSequentially('xample.org/werewolf', { delay: 30 });
      assert.equal(await half.inputValue(), 'https://example.org/werewolf');
      await settled();
      await page.getByLabel('Только требующие внимания').uncheck();
      await page.getByLabel('Только требующие внимания').check();
      assert.equal(await row('Werewolf and Vampire Lord OStim').count(), 0, 'the filter set again leaves it out');
      await page.getByLabel('Только требующие внимания').uncheck();
      await row('Werewolf and Vampire Lord OStim').getByTestId('rex-link').fill('');
      await settled();
      const patches = row('Моя сборка - патчи').getByTestId('rex-decision');
      await patches.selectOption('bundle');
      assert.equal(await patches.inputValue(), 'bundle', 'the choice shows at once');
      await settled();
      assert.match(await warnings(), /Без ссылки: 2[\s\S]*копии чужих файлов: 12/i);
      const creatures = row('OCreatures Reforged').getByTestId('rex-link');
      assert.match(await creatures.inputValue(), /loverslab/);
      await creatures.fill('');
      await settled();
      assert.equal(await creatures.inputValue(), '', 'meta.ini link does not come back');
      assert.match(await warnings(), /Без ссылки: 3/);
      await creatures.fill('https://example.org/ocreatures');
      await settled();
      checks.push(`${theme}: a link typed key by key (same input, focus kept); «Положить целиком» at once + foreign copies; a link taken away stays away`);

      // X4. Include / exclude with honest labels; the authored build's mod put into an addon needs the author's permission.
      await row('SkyUI').getByRole('button', { name: 'Добавить в дополнение' }).click();
      await settled();
      assert.match(await row('SkyUI').innerText(), /С Nexus[\s\S]*Добавлен в дополнение вами[\s\S]*Вернуть в основу/);
      assert.equal(await chip('Ссылка на Nexus'), '4');
      await row('Ivy Riverwood Overhaul').getByRole('button', { name: 'Убрать из дополнения' }).click();
      await settled();
      assert.match(await row('Ivy Riverwood Overhaul').innerText(), /Не включать[\s\S]*Убран из дополнения[\s\S]*Вернуть в дополнение/);
      await row('Ivy Riverwood Overhaul').getByRole('button', { name: 'Вернуть в дополнение' }).click();
      await settled();
      assert.match(await row('Ivy Riverwood Overhaul').innerText(), /С Nexus[\s\S]*В дополнении[\s\S]*Убрать из дополнения/);
      await row('TRUE AE - MCM Presets').getByRole('button', { name: 'Добавить в дополнение' }).click();
      await settled();
      assert.match(await warnings(), /нужно разрешение её автора/);
      await row('TRUE AE - MCM Presets').getByRole('button', { name: 'Вернуть в основу' }).click();
      await settled();
      assert.doesNotMatch(await warnings(), /нужно разрешение её автора/);
      await shot(`02-step2-${theme}`);
      checks.push(`${theme}: include / exclude and back with honest labels; a base mod without a page in the addon → «нужно разрешение её автора»`);

      // X5. Leaving for «Моды» by a mod's name, the other tab and a reload keep the draft.
      await row('Моя сборка - патчи').locator('.rex-mod-row__name').click();
      await page.getByTestId('rex-root').waitFor({ state: 'detached' });
      await openRecipes();
      await page.getByTestId('rex-step-2').waitFor();
      await settled();
      assert.equal(await row('Моя сборка - патчи').getByTestId('rex-decision').inputValue(), 'bundle');
      await page.getByTestId('rcp-tab-compare').click();
      await page.getByTestId('rcp-summary').waitFor();
      await page.getByTestId('rcp-tab-export').click();
      assert.equal(await row('FunnyBiz OStim').getByTestId('rex-link').inputValue(), 'https://example.org/funnybiz');
      await page.reload();
      await page.locator('.workspace-heading h1').waitFor();
      await openRecipes();
      await page.getByTestId('rcp-tab-export').click();
      await page.getByTestId('rex-step-2').waitFor();
      await settled();
      assert.equal(await row('Моя сборка - патчи').getByTestId('rex-decision').inputValue(), 'bundle');
      assert.equal(await row('FunnyBiz OStim').getByTestId('rex-link').inputValue(), 'https://example.org/funnybiz');
      checks.push(`${theme}: «Моды» and back, «Сравнить» and back, a reload — step 2 with the decisions and links`);

      // X6. Step 3 (the Nexus check) can be skipped. Step 4: the path, the warnings before the export,
      // «Остановить» is neutral.
      await page.getByTestId('rex-next').click();
      await page.getByTestId('rex-step-3').waitFor();
      await page.getByTestId('rex-next').click();
      await page.getByTestId('rex-step-4').waitFor();
      assert.equal(await page.getByTestId('rex-export').isDisabled(), true, 'no path yet');
      assert.match(await page.locator('[data-testid="rex-step-4"] .rex-warnings').innerText(), /копии чужих файлов/i);
      await page.getByTestId('rex-pick-path').click();
      await page.getByText('D:\\DXMod\\Рецепты\\V5.4 NO-LORE — дополнение.dxrecipe').waitFor();
      await page.getByTestId('rex-export').click();
      await page.getByTestId('rex-cancel').click();
      await page.getByTestId('rex-cancelled').waitFor();
      assert.equal(await page.locator('.rex-error-card').count(), 0, 'a stop is not an error');
      checks.push(`${theme}: step 4 — «Экспортировать» off without a path; warnings shown before; «Остановить» → «Экспорт остановлен», not an error`);

      // X7. Export → the result and the Nexus text; leaving while it runs; a changed decision makes it stale.
      await page.getByTestId('rex-export').click();
      await page.locator('.rex-export-progress').waitFor();
      await page.getByRole('button', { name: 'Моды', exact: true }).first().click();   // away while it runs
      await page.getByTestId('rex-root').waitFor({ state: 'detached' });
      await openRecipes();
      await page.getByTestId('rex-result').waitFor();
      assert.match(await page.getByTestId('rex-result').innerText(), /Рецепт сохранён[\s\S]*V5\.4 NO-LORE — дополнение\.dxrecipe/);
      const text = await page.locator('.rex-nexus-page__text').inputValue();
      assert.match(text, /\[url=https:\/\/www\.nexusmods\.com\/skyrimspecialedition\/mods\/12604\]SkyUI\[\/url\]/);
      assert.match(text, /\[url=https:\/\/example\.org\/funnybiz\]FunnyBiz OStim\[\/url\]/);
      assert.match(text, /основную сборку «TrueAE V5\.4»/);
      await page.getByTestId('rex-copy-nexus').click();
      await page.getByTestId('rex-copy-nexus').filter({ hasText: 'Скопировано' }).waitFor();
      assert.equal(unify(await page.evaluate(() => navigator.clipboard.readText())), unify(text));
      await shot(`03-step4-result-${theme}`);
      await page.getByTestId('rex-back').click();
      await page.getByTestId('rex-step-3').waitFor();
      await page.getByTestId('rex-back').click();
      await page.getByTestId('rex-step-2').waitFor();
      await settled();
      await row('Мои настройки MCM').getByTestId('rex-decision').selectOption('leave-out');
      await settled();
      await page.getByTestId('rex-next').click();
      await page.getByTestId('rex-step-3').waitFor();
      await page.getByTestId('rex-next').click();
      await page.getByTestId('rex-stale').waitFor();
      assert.equal(await page.getByTestId('rex-result').count(), 0, 'the old result is not shown for other decisions');
      assert.equal((await page.getByTestId('rex-export').innerText()).trim(), 'Экспортировать');
      await page.getByTestId('rex-export').click();
      await page.getByTestId('rex-result').waitFor();
      assert.equal((await page.getByTestId('rex-export').innerText()).trim(), 'Экспортировать ещё раз');
      assert.doesNotMatch(await page.locator('.rex-nexus-page__text').inputValue(), /Мои настройки MCM/);
      checks.push(`${theme}: export goes on while away and its result waits; BBCode, «Скопировать»; a changed decision → stale → exported again without the left-out mod`);

      // X7b. A restart on step 4: no export before the plan and its warnings are there.
      await page.reload();
      await page.locator('.workspace-heading h1').waitFor();
      await openRecipes();
      await page.getByTestId('rcp-tab-export').click();
      await page.getByTestId('rex-step-4').waitFor();
      const early = await page.evaluate(() => ({ plan: !!document.querySelector('.rex-save-summary'), off: document.querySelector('[data-testid="rex-export"]').disabled, path: /dxrecipe/.test(document.querySelector('.rex-save-path__value').textContent) }));
      if (!early.plan) assert.equal(early.off, true, 'no export before the plan');
      assert.equal(early.path, true, 'the path is remembered');
      await page.locator('.rex-save-summary').waitFor();
      await page.locator('[data-testid="rex-step-4"] .rex-warnings').waitFor();
      await page.waitForFunction(() => !document.querySelector('[data-testid="rex-export"]').disabled);
      checks.push(`${theme}: a restart on step 4 — the path kept, «Экспортировать» only after the plan and its warnings (early: ${JSON.stringify(early)})`);

      // X8. Narrow window: nothing overflows sideways on steps 2, 3 and 4.
      await page.setViewportSize({ width: 1060, height: 900 });
      const fits = () => page.evaluate(() => { const s = document.querySelector('.rcp-screen'); return s.scrollWidth <= s.clientWidth + 1; });
      assert.equal(await fits(), true, 'step 4 fits');
      await page.getByTestId('rex-back').click();
      await page.getByTestId('rex-step-3').waitFor();
      assert.equal(await fits(), true, 'step 3 fits');
      await page.getByTestId('rex-back').click();
      await page.getByTestId('rex-step-2').waitFor();
      await settled();
      assert.equal(await fits(), true, 'step 2 fits');
      await shot(`04-narrow-step2-${theme}`);
      await page.setViewportSize({ width: 1600, height: 1000 });
      checks.push(`${theme}: 1060 px — steps 2, 3 and 4 have no sideways overflow`);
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
    await page.screenshot({ path: path.join(require('node:os').tmpdir(), 'dxmod-qa-v48-failure.png') }).catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
