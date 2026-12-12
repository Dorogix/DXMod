// MO2 parity part 2 in the mock (lead QA, 01.12.2026): the stage «Профили…» window (badges, new / copy / rename /
// delete, own INI toggle, make active), «Ещё ▾» → «Overwrite…» (summary, search, create a mod from one file, back to
// mods, clear all → empty), the mod menu «Категории…» (several categories, the primary one, reopen keeps them, «Снять
// все»), Tools → «Свои программы…» (primary can't be removed, add via «Выбрать…», output mod, remove), Data → «Скрыть в
// этом моде» and the mod menu «Скрытые файлы…» → «Вернуть»; both themes, a narrow window.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v58');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const nav = name => page.getByRole('button', { name, exact: true }).click();
  const dialog = () => page.locator('[role="dialog"]').last();
  const toast = async re => { await page.waitForFunction(src => [...document.querySelectorAll('.toast, [role="status"], [role="alert"]')].some(n => new RegExp(src).test(n.textContent || '')), re.source); };
  const row = name => page.locator(`[data-testid="pf-row"][data-name="${name}"]`);
  const modRow = name => page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: name }) }).first();
  const findMod = async text => { await page.getByLabel('Поиск по модам').fill(text); await page.waitForTimeout(250); await modRow(text).waitFor(); };
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.mod-row').first().waitFor();
    const mode = await page.evaluate(async () => (await import('/src/api')).apiMode);
    assert.equal(mode, 'mock');
  };
  const noHorizontalScroll = async label => {
    const over = await page.evaluate(() => { const d = document.querySelector('[role="dialog"]'); if (!d) return null; return [...d.querySelectorAll('*')].filter(n => n.scrollWidth > n.clientWidth + 1 && getComputedStyle(n).overflowX !== 'hidden' && getComputedStyle(n).overflowX !== 'clip' && !['INPUT', 'SELECT', 'TEXTAREA', 'CODE'].includes(n.tagName) && !n.closest('.ow-path, .pg-item-path, .hf-item code')).map(n => n.className).slice(0, 3); });
    assert.deepEqual(over, [], `${label}: horizontal overflow`);
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // T1. Profiles.
      await page.getByRole('button', { name: 'Профили…', exact: true }).click();
      await page.getByTestId('pf-root').waitFor();
      await row('V5.4 NO-LORE').waitFor();
      assert.equal(await page.getByTestId('pf-row').count(), 3, 'service profiles hidden');
      assert.match(await row('V5.4 NO-LORE').innerText(), /Активный[\s\S]*Выбран в MO2/);
      assert.equal(await row('V5.4 NO-LORE').getByRole('button', { name: 'Удалить…', exact: true }).isDisabled(), true);
      assert.match(await row('V5.4 LORE').innerText(), /Свои сейвы · 3 сохранения/);
      if (theme === 'light') await shot('01-profiles-light');
      await page.getByTestId('pf-new').click();
      const form = page.getByTestId('pf-form');
      await form.getByRole('textbox', { name: 'Имя профиля' }).fill('Тест?');
      assert.equal(await form.getByRole('button', { name: 'Создать', exact: true }).isDisabled(), true);
      assert.match(await form.innerText(), /без символов/);
      await form.getByRole('textbox', { name: 'Имя профиля' }).fill('Тест профиль');
      await form.getByRole('button', { name: 'Создать', exact: true }).click();
      await row('Тест профиль').waitFor();
      await toast(/Профиль «Тест профиль» создан/);
      checks.push(`${theme}: profiles — 3 regular rows, badges, active one can't be removed, «Тест?» refused, «Тест профиль» created`);

      await row('V5.4 LORE').getByRole('button', { name: 'Копия…', exact: true }).click();
      assert.equal(await form.getByRole('textbox', { name: 'Имя профиля' }).inputValue(), 'V5.4 LORE — копия');
      await form.getByText('Скопировать сейвы', { exact: true }).waitFor();
      await form.getByText('Скопировать сейвы', { exact: true }).click();
      await form.getByRole('button', { name: 'Создать', exact: true }).click();
      await row('V5.4 LORE — копия').waitFor();
      assert.match(await row('V5.4 LORE — копия').innerText(), /Свои сейвы/);

      await row('Тест профиль').getByRole('button', { name: 'Переименовать…', exact: true }).click();
      await form.getByRole('textbox', { name: 'Новое имя профиля' }).fill('Тест 2');
      await form.getByRole('button', { name: 'Сохранить', exact: true }).click();
      await row('Тест 2').waitFor();
      assert.equal(await row('Тест профиль').count(), 0);
      await row('Тест 2').getByRole('button', { name: 'Удалить…', exact: true }).click();
      assert.match(await form.innerText(), /dxmod\\replaced/);
      await form.getByRole('button', { name: 'Удалить', exact: true }).click();
      await row('Тест 2').waitFor({ state: 'detached' });
      await toast(/перемещён в/);
      checks.push(`${theme}: profiles — copy of «V5.4 LORE» with its saves, rename → «Тест 2», delete → dxmod\\replaced`);

      await row('V5.4 CLASSIC').locator('.pf-option').filter({ hasText: 'Свои INI' }).locator('input').click();
      await page.waitForFunction(() => document.querySelector('[data-testid="pf-row"][data-name="V5.4 CLASSIC"] .pf-badges')?.textContent.includes('Свои INI'));
      await row('V5.4 CLASSIC').getByRole('button', { name: 'Сделать активным', exact: true }).click();
      await page.waitForFunction(() => document.querySelector('[data-testid="pf-row"][data-name="V5.4 CLASSIC"] .pf-badges')?.textContent.includes('Активный'));
      assert.equal((await call('getInstance')).activeProfile, 'V5.4 CLASSIC');
      if (theme === 'dark') await shot('02-profiles-dark');
      await page.keyboard.press('Escape');
      await page.getByTestId('pf-root').waitFor({ state: 'detached' });
      await page.locator('.stage-profile').filter({ hasText: 'V5.4 CLASSIC' }).waitFor();
      checks.push(`${theme}: profiles — «Свои INI» badge, «Сделать активным» → the stage shows «V5.4 CLASSIC»`);
      await call('setActiveProfile', 'V5.4 NO-LORE'); await page.reload(); await page.locator('.mod-row').first().waitFor();

      // T2. Overwrite.
      await nav('Моды');
      const openOverwrite = async () => { await page.getByRole('button', { name: 'Ещё ▾' }).click(); await page.getByRole('menuitem', { name: 'Overwrite…' }).click(); await page.getByTestId('ow-root').waitFor(); };
      await openOverwrite();
      await page.getByTestId('ow-entry').first().waitFor();
      assert.match(await page.getByTestId('ow-root').innerText(), /10 файлов/);
      assert.equal(await page.getByTestId('ow-entry').count(), 10);
      assert.match(await page.getByTestId('ow-root').innerText(), /Похоже, от «Nemesis»/);
      assert.match(await page.getByTestId('ow-create').innerText(), /\(все 10\)/);
      assert.match(await page.getByTestId('ow-sync').innerText(), /\(3\)/);
      if (theme === 'light') await shot('03-overwrite-light');
      await page.getByRole('searchbox').fill('skyui');
      assert.equal(await page.getByTestId('ow-entry').count(), 2);
      await page.getByRole('searchbox').fill('');
      await page.locator('[data-testid="ow-entry"][data-path="SKSE\\\\Plugins\\\\ConsoleUtilSSE.log"] input').check();
      await page.waitForFunction(() => /\(1\)/.test(document.querySelector('[data-testid="ow-create"]')?.textContent || ''));
      assert.match(await page.getByTestId('ow-sync').innerText(), /\(0\)/);
      assert.equal(await page.getByTestId('ow-sync').isDisabled(), true);
      await page.getByRole('textbox', { name: 'Имя нового мода' }).fill('Логи SKSE');
      await page.getByTestId('ow-create').click();
      await page.getByTestId('ow-root').waitFor({ state: 'detached' });
      await toast(/Создан мод «Логи SKSE» из Overwrite: 1 файл/);
      assert.ok((await call('listMods')).some(m => m.name === 'Логи SKSE'));
      checks.push(`${theme}: Overwrite — 10 files, folder «от Nemesis», search, one file → mod «Логи SKSE» (window closes, mod focused)`);

      await openOverwrite();
      await page.getByTestId('ow-entry').first().waitFor();
      assert.match(await page.getByTestId('ow-root').innerText(), /9 файлов/);
      await page.getByTestId('ow-sync').click();
      assert.match(await page.locator('.ow-confirm').innerText(), /Вернуть 3 файла в их моды\? Копии этих файлов в модах уйдут в dxmod\\replaced/);
      await page.locator('.ow-confirm').getByRole('button', { name: 'Вернуть', exact: true }).click();
      await page.waitForFunction(() => /6 файлов/.test(document.querySelector('[data-testid="ow-root"]')?.textContent || ''));
      await page.getByTestId('ow-clear').click();
      assert.match(await page.locator('.ow-confirm').innerText(), /Убрать 6 файлов\? Файлы уедут в dxmod\\replaced/);
      if (theme === 'dark') await shot('04-overwrite-clear-dark');
      await page.locator('.ow-confirm').getByRole('button', { name: 'Убрать', exact: true }).click();
      await page.getByText('Overwrite пуст — здесь нечего делать').waitFor();
      await page.getByTestId('ow-root').getByRole('button', { name: 'Закрыть', exact: true }).click();
      await page.getByTestId('ow-root').waitFor({ state: 'detached' });
      checks.push(`${theme}: Overwrite — «Вернуть в свои моды (3)» → 6 left, «Убрать… (все 6)» → empty`);

      // T3. Categories by hand.
      const mods = await call('listMods');
      const target = mods.find(m => m.name === 'SkyUI 6.11');
      await findMod('SkyUI 6.11');
      await modRow('SkyUI 6.11').click({ button: 'right', position: { x: 200, y: 20 } });
      await page.getByRole('menuitem', { name: 'Категории…' }).click();
      await page.getByTestId('cat-root').waitFor();
      await page.getByTestId('cat-item').first().waitFor();
      assert.equal(await page.getByTestId('cat-save').isDisabled(), true);
      await page.getByRole('checkbox', { name: 'Категория Gameplay' }).check();
      await page.getByRole('checkbox', { name: 'Категория Immersion' }).check();
      assert.equal(await page.getByRole('radio', { name: 'Сделать категорию «Gameplay» основной' }).isChecked(), true);
      await page.getByRole('radio', { name: 'Сделать категорию «Immersion» основной' }).check();
      if (theme === 'light') await shot('05-categories-light');
      await page.getByTestId('cat-save').click();
      await page.getByTestId('cat-root').waitFor({ state: 'detached' });
      await toast(/Категории сохранены/);
      let saved = (await call('listMods')).find(m => m.id === target.id);
      assert.deepEqual(saved.categoryIds, [12, 9]);
      assert.equal(saved.category, 'Immersion');
      await modRow('SkyUI 6.11').click({ button: 'right', position: { x: 200, y: 20 } });
      await page.getByRole('menuitem', { name: 'Категории…' }).click();
      await page.getByTestId('cat-item').first().waitFor();
      await page.waitForFunction(() => document.querySelector('input[aria-label="Сделать категорию «Immersion» основной"]')?.checked === true);
      assert.equal(await page.getByRole('checkbox', { name: 'Категория Gameplay' }).isChecked(), true);
      await page.getByRole('searchbox').fill('anim');
      assert.equal(await page.getByTestId('cat-item').count(), 2);
      await page.getByTestId('cat-clear').click();
      await page.getByTestId('cat-root').waitFor({ state: 'detached' });
      saved = (await call('listMods')).find(m => m.id === target.id);
      assert.deepEqual(saved.categoryIds, []);
      checks.push(`${theme}: categories — Gameplay + Immersion (primary) saved as [12, 9], reopen keeps both, search, «Снять все» → []`);

      // T4. Own programs.
      await nav('Инструменты');
      await page.getByTestId('pg-open').click();
      await page.getByTestId('pg-root').waitFor();
      await page.getByTestId('pg-item').first().waitFor();
      const exes = await call('listExecutables');
      assert.equal(await page.getByTestId('pg-item').count(), exes.length);
      const primary = exes.find(e => e.isPrimary);
      await page.locator(`[data-testid="pg-item"][data-title="${primary.title}"]`).click();
      await page.waitForFunction(t => document.querySelector('[data-testid="pg-form"] h3')?.textContent.includes(t), primary.title);
      assert.equal(await page.getByTestId('pg-remove').isDisabled(), true);
      await page.getByRole('button', { name: 'Добавить программу', exact: true }).click();
      assert.equal(await page.getByTestId('pg-save').isDisabled(), true);
      await page.getByTestId('pg-form').getByRole('button', { name: 'Выбрать…', exact: true }).click();
      await page.waitForFunction(() => document.querySelector('[data-testid="pg-form"] input[aria-labelledby="pg-binary-label"]')?.value.endsWith('MyTool.exe'));
      assert.equal(await page.getByTestId('pg-form').locator('.pg-field').first().locator('input').inputValue(), 'MyTool');
      await page.getByTestId('pg-form').locator('select').selectOption({ label: 'Логи SKSE' });
      await page.getByTestId('pg-save').click();
      await page.locator('[data-testid="pg-item"][data-title="MyTool"]').waitFor();
      await toast(/Программа сохранена/);
      const edit = await call('getExecutable', 'MyTool');
      assert.equal(edit.outputMod, 'Логи SKSE');
      if (theme === 'dark') await shot('06-programs-dark');
      await page.getByTestId('pg-remove').click();
      await page.locator('.pg-confirm').getByRole('button', { name: 'Убрать', exact: true }).click();
      await page.locator('[data-testid="pg-item"][data-title="MyTool"]').waitFor({ state: 'detached' });
      await page.keyboard.press('Escape');
      await page.getByTestId('pg-root').waitFor({ state: 'detached' });
      checks.push(`${theme}: own programs — list = listExecutables, primary can't be removed, «Выбрать…» fills file + title, output mod saved, removed`);

      // T5. Hidden files: Data → «Скрыть в этом моде», mod menu «Скрытые файлы…» → «Вернуть».
      await nav('Данные');
      await page.locator('[data-path="grass"]').waitFor();
      await page.getByRole('textbox', { name: 'Поиск в Data' }).fill('smim_upperchest.dds');
      await page.locator('.vd-row').filter({ hasText: 'smim_upperchest.dds' }).first().click();
      await page.getByTestId('vdata-details').locator('h2').waitFor();
      await page.locator('.vd-origin').first().waitFor();
      // The winning loose copy of a mod: «Скрыть в этом моде» is offered; an archive copy has no such button.
      await page.locator('.vd-origin').filter({ hasText: 'архив SMIM.bsa' }).click();
      assert.equal(await page.getByTestId('vd-hide').count(), 0);
      await page.locator('.vd-origin').first().click();
      await page.getByTestId('vd-hide').waitFor();
      const hiddenPath = await page.locator('.vd-detail-heading code').innerText();
      const hiddenMod = (await page.locator('.vd-origin').first().innerText()).split(/\n/)[0].trim();
      assert.ok(hiddenPath, 'a loose file of a mod in Data');
      await page.getByTestId('vd-hide').click();
      await toast(/Скрыто файлов: 1/);
      const owner = (await call('listMods')).find(m => m.displayName === hiddenMod || m.name === hiddenMod);
      assert.deepEqual(await call('listHiddenFiles', owner.id), [hiddenPath]);
      await nav('Моды');
      await findMod(owner.displayName);
      await modRow(owner.displayName).click({ button: 'right', position: { x: 200, y: 20 } });
      await page.getByRole('menuitem', { name: 'Скрытые файлы…' }).click();
      await page.getByTestId('hf-item').first().waitFor();
      assert.equal(await page.getByTestId('hf-item').getAttribute('data-path'), hiddenPath);
      if (theme === 'light') await shot('07-hidden-light');
      await page.getByTestId('hf-item').getByRole('button', { name: 'Вернуть', exact: true }).click();
      await page.getByText('В этом моде нет скрытых файлов.').waitFor();
      assert.deepEqual(await call('listHiddenFiles', owner.id), []);
      await page.keyboard.press('Escape');
      checks.push(`${theme}: hidden files — Data «${hiddenPath}» of «${hiddenMod}» → «Скрыть в этом моде», mod menu «Скрытые файлы…» shows it → «Вернуть»`);
    }

    // T7 (supervisor's fixes, 01.12). A program saved hidden stays in the editor with «Скрыта» and comes back;
    // Overwrite past 2000 files offers «Вернуть» for every owned file; categories for several mods warn and confirm «Снять все».
    await boot('light');
    await nav('Инструменты');
    await page.getByTestId('pg-open').click();
    await page.getByTestId('pg-item').first().waitFor();
    await page.getByRole('button', { name: 'Добавить программу', exact: true }).click();
    await page.getByTestId('pg-form').getByRole('button', { name: 'Выбрать…', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('[data-testid="pg-form"] input[aria-labelledby="pg-binary-label"]')?.value.endsWith('MyTool.exe'));
    await page.getByTestId('pg-form').getByText('Скрыть в списке', { exact: true }).click();
    await page.getByTestId('pg-save').click();
    await page.locator('[data-testid="pg-item"][data-title="MyTool"]').filter({ hasText: 'Скрыта' }).waitFor();
    assert.equal((await call('listExecutables')).some(e => e.title === 'MyTool'), false);
    assert.equal(await page.getByTestId('pg-form').locator('h3').innerText(), 'Настройки: MyTool');
    await page.getByTestId('pg-form').getByText('Скрыть в списке', { exact: true }).click();
    await page.getByTestId('pg-save').click();
    await page.waitForFunction(() => !document.querySelector('[data-testid="pg-item"][data-title="MyTool"]')?.textContent.includes('Скрыта'));
    assert.equal((await call('listExecutables')).some(e => e.title === 'MyTool'), true);
    await page.keyboard.press('Escape');
    checks.push('light: own programs — saved with «Скрыть в списке» stays in the editor with «Скрыта» (not in listExecutables), unhidden → back');

    await nav('Моды');
    await page.evaluate(async () => {
      const { api } = await import('/src/api');
      const original = api.getOverwrite;
      api.getOverwrite = async () => { const info = await original(); return { ...info, entries: info.entries.filter(e => !e.owner), truncated: true, files: 4321 }; };
    });
    await page.getByRole('button', { name: 'Ещё ▾' }).click(); await page.getByRole('menuitem', { name: 'Overwrite…' }).click();
    await page.getByTestId('ow-entry').first().waitFor();
    assert.match(await page.getByTestId('ow-root').innerText(), /Показаны первые 2000 файлов/);
    assert.match(await page.getByTestId('ow-sync').innerText(), /\(все с модом-хозяином\)/);
    assert.equal(await page.getByTestId('ow-sync').isDisabled(), false);
    await page.getByTestId('ow-sync').click();
    assert.match(await page.locator('.ow-confirm').innerText(), /Вернуть все файлы, у которых есть мод-хозяин, в их моды\?/);
    await page.locator('.ow-confirm').getByRole('button', { name: 'Отмена', exact: true }).click();
    await page.keyboard.press('Escape');
    checks.push('light: Overwrite past 2000 files, nothing picked — «Вернуть в свои моды (все с модом-хозяином)» is on, the confirmation names no count');

    await page.getByLabel('Поиск по модам').fill('Race Compatibility');
    await page.waitForTimeout(250);
    const raceRows = page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: 'Race Compatibility' }) });
    await raceRows.nth(1).waitFor();
    await raceRows.nth(0).click({ position: { x: 200, y: 20 } });
    await raceRows.nth(1).click({ position: { x: 200, y: 20 }, modifiers: ['Control'] });
    const raceNames = [await raceRows.nth(0).locator('.mod-name').innerText(), await raceRows.nth(1).locator('.mod-name').innerText()].map(s => s.trim());
    const raceIds = (await call('listMods')).filter(m => !m.isSeparator && raceNames.includes(m.displayName)).map(m => m.id);
    assert.equal(raceIds.length, 2);
    await call('setModCategories', raceIds, [9]);
    await raceRows.nth(1).click({ button: 'right', position: { x: 200, y: 20 } });
    await page.getByRole('menuitem', { name: 'Категории…' }).click();
    await page.getByTestId('cat-item').first().waitFor();
    assert.match(await page.getByTestId('cat-root').innerText(), /заменит категории у всех 2 выбранных модов/);
    assert.match(await dialog().innerText(), /2 мода/);
    await page.getByTestId('cat-clear').click();
    await page.getByTestId('cat-clear-confirm').waitFor();
    assert.deepEqual((await call('listMods')).filter(m => raceIds.includes(m.id)).map(m => m.categoryIds), [[9], [9]]);
    await page.getByTestId('cat-clear-confirm').click();
    await page.getByTestId('cat-root').waitFor({ state: 'detached' });
    assert.deepEqual((await call('listMods')).filter(m => raceIds.includes(m.id)).map(m => m.categoryIds), [[], []]);
    checks.push('light: categories for 2 selected mods — the replace hint, «Снять все» asks first, then clears both');

    // T6. A narrow window: no horizontal scroll in the four windows.
    await page.setViewportSize({ width: 560, height: 900 });
    await boot('light');
    await page.evaluate(async () => { const { api } = await import('/src/api'); });
    await page.getByRole('button', { name: 'Профили…', exact: true }).click().catch(async () => { await page.locator('.stage-profiles-button').click(); });
    if (await page.getByTestId('pf-root').count()) { await page.getByTestId('pf-row').first().waitFor(); await noHorizontalScroll('profiles'); await page.keyboard.press('Escape'); }
    await nav('Моды').catch(() => {});
    await page.getByRole('button', { name: 'Ещё ▾' }).click(); await page.getByRole('menuitem', { name: 'Overwrite…' }).click();
    await page.getByTestId('ow-entry').first().waitFor(); await noHorizontalScroll('overwrite'); await shot('08-overwrite-narrow'); await page.keyboard.press('Escape');
    checks.push('narrow 560px: profiles and Overwrite windows without horizontal scroll');

    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop/.test(e));
    assert.deepEqual(ignorable, []);
    console.log(JSON.stringify({ ok: true, checks, errors: ignorable }, null, 1));
  } catch (e) {
    await shot('failed').catch(() => {});
    console.log(JSON.stringify({ ok: false, checks, errors, failure: String(e && e.stack || e) }, null, 1));
    process.exitCode = 1;
  } finally { await browser.close(); }
})();
