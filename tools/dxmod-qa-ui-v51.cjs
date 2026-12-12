// «Рецепты» D2 «Установка из скачанного» in the mock (lead QA, 30.11.2026): under the plan — the counts and the profile;
// «Установить» asks first («Отмена» changes nothing); the install with its progress, away and back while it runs; the
// result (chips, FOMOD chosen by DXMod, plugins without mods folded, warnings); «Сделать профиль активным»; «Отменить
// установку» asks first, then «Установка отменена» and the install card again; a stop and «Продолжить»; a taken name keeps
// «Установить» off; a narrow window; both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v51');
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
  const spy = () => page.evaluate(async () => {
    const { api } = await import('/src/api');
    if (!api.__spied) {
      api.__spied = { installs: [], active: [] };
      const [install, activate] = [api.installRecipe, api.setActiveProfile];
      api.installRecipe = (o) => { api.__spied.installs.push(o.profileName); return install.call(api, o); };
      api.setActiveProfile = (p) => { api.__spied.active.push(p); return activate.call(api, p); };
    }
    return api.__spied;
  });
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await spy();
    await openRecipes();
    await page.getByTestId('rcp-tab-install').click();
    await page.getByTestId('rin-open').click();
    await page.getByTestId('rin-summary').waitFor();
    await page.getByTestId('rir-root').waitFor();
  };
  const toRun = () => page.getByTestId('rir-root').evaluate(el => el.scrollIntoView({ block: 'start' }));
  const chip = async kind => Number((await page.locator(`[data-testid="rir-chip"][data-kind="${kind}"] strong`).innerText()).trim());
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // R1. The install card: the counts, «Установить» asks first, «Отмена» changes nothing.
      const card = await page.getByTestId('rir-root').innerText();
      assert.match(card, /Создастся профиль «Моя сборка — дополнение»: уже есть 3, поставится сейчас 2 \(из «Загрузок» и из рецепта\), скачается и поставится 4, останется на потом 4 \(выбрать файл/);
      assert.match(card, /MO2 должен быть закрыт/);
      // E3 (09.12): «Скачать недостающее» is on by default — this check is about D2 alone.
      if (await page.getByTestId('rir-fetch').count()) await page.getByTestId('rir-fetch').uncheck();
      await page.getByTestId('rir-install').click();
      await page.getByTestId('rir-confirm').waitFor();
      assert.match(await page.getByTestId('rir-confirm').innerText(), /Установить в новый профиль «Моя сборка — дополнение»\?/);
      await page.getByTestId('rir-confirm-no').click();
      assert.equal(await page.getByTestId('rir-confirm').count(), 0);
      assert.deepEqual((await spy()).installs, [], 'nothing installed without «Да»');
      await toRun();
      await shot(`01-install-card-${theme}`);
      checks.push(`${theme}: the install card — «уже есть 3, поставится сейчас 2, позже — 8», MO2 closed; «Установить» asks, «Отмена» installs nothing`);

      // R2. Install; away and back while it runs; the result.
      // E3 (09.12): «Скачать недостающее» is on by default — this check is about D2 alone.
      if (await page.getByTestId('rir-fetch').count()) await page.getByTestId('rir-fetch').uncheck();
      await page.getByTestId('rir-install').click();
      await page.getByTestId('rir-confirm-yes').click();
      await page.getByTestId('rir-progress').waitFor();
      assert.match(await page.getByTestId('rir-progress').innerText(), /Установка рецепта/);
      await page.getByTestId('rcp-tab-compare').click();
      await page.getByTestId('rcp-tab-install').click();
      await page.getByTestId('rir-result').waitFor({ timeout: 10000 });
      assert.equal(await page.getByTestId('rir-result').getAttribute('data-state'), 'done');
      assert.deepEqual([await chip('installed'), await chip('kept'), await chip('profile'), await chip('later')], [2, 4, 10, 10]);
      assert.equal(await chip('generate'), 1);
      assert.match(await page.getByTestId('rir-result').innerText(), /Пересоберите после установки/);
      assert.equal(await chip('download'), 4);
      assert.match(await page.getByTestId('rir-fomod').innerText(), /FOMOD выбран DXMod:[\s\S]*Ivy Riverwood Overhaul/);
      const plugins = page.getByTestId('rir-plugins');
      assert.match(await plugins.locator('summary').innerText(), /Плагины без модов: 6/);
      assert.equal(await plugins.evaluate(el => el.open), false);
      assert.match(await page.getByTestId('rir-result').innerText(), /Ещё не в профиле: 8 модов/);
      assert.equal(await page.getByTestId('rir-stop').count(), 0);
      assert.deepEqual((await spy()).installs, ['Моя сборка — дополнение']);
      await toRun();
      await shot(`02-done-${theme}`);
      checks.push(`${theme}: «Да, установить» → progress «Установка рецепта», away and back — the result «Установлено» (2 / 4 / 10 / later 10 with «Пересобрать», download 4), FOMOD by DXMod, plugins folded, warnings`);

      // R3. «Сделать профиль активным».
      await page.getByTestId('rir-activate').click();
      await page.waitForFunction(async () => (await import('/src/api')).api.__spied.active.length === 1);
      assert.deepEqual((await spy()).active, ['Моя сборка — дополнение']);

      // R4. «Отменить установку» asks; «Нет»; then «Да, отменить» → «Установка отменена» and the install card again.
      await page.getByTestId('rir-undo').click();
      assert.match(await page.locator('.rir-undo-confirm').innerText(), /уйдут в dxmod\\replaced — ничего не удаляется/);
      await page.getByTestId('rir-undo-no').click();
      assert.equal(await page.locator('.rir-undo-confirm').count(), 0);
      await page.getByTestId('rir-undo').click();
      await page.getByTestId('rir-undo-yes').click();
      await page.locator('[data-testid="rir-result"][data-state="undone"]').waitFor();
      assert.match(await page.getByTestId('rir-result').innerText(), /Установка отменена/);
      assert.equal(await page.getByTestId('rir-undo').count(), 0);
      assert.equal(await page.getByTestId('rir-activate').count(), 0);
      await page.getByTestId('rir-install').waitFor();
      checks.push(`${theme}: «Сделать профиль активным» calls setActiveProfile with the new profile; «Отменить установку» asks («Нет» keeps it), then «Установка отменена» and «Установить» again`);

      // R5. A stop in the middle, then «Продолжить».
      // E3 (09.12): «Скачать недостающее» is on by default — this check is about D2 alone.
      if (await page.getByTestId('rir-fetch').count()) await page.getByTestId('rir-fetch').uncheck();
      await page.getByTestId('rir-install').click();
      await page.getByTestId('rir-confirm-yes').click();
      await page.getByTestId('rir-stop').click();
      await page.locator('[data-testid="rir-result"][data-state="stopped"]').waitFor();
      assert.match(await page.getByTestId('rir-result').innerText(), /Остановлено[\s\S]*«Продолжить» продолжит/);
      await toRun();
      await shot(`03-stopped-${theme}`);
      await page.getByTestId('rir-resume').click();
      await page.locator('[data-testid="rir-result"][data-state="done"]').waitFor({ timeout: 10000 });
      assert.equal(await page.getByTestId('rir-resume').count(), 0);
      checks.push(`${theme}: «Остановить» → «Остановлено» with «Продолжить» → «Установлено»`);

      // R6. A taken profile name keeps «Установить» off (after an undo the card is there again).
      await page.getByTestId('rir-undo').click();
      await page.getByTestId('rir-undo-yes').click();
      await page.getByTestId('rir-install').waitFor();
      await page.getByTestId('rin-profile').fill('V5.4 NO-LORE');
      await page.getByTestId('rin-profile-problem').filter({ hasText: 'уже есть' }).waitFor();
      assert.equal(await page.getByTestId('rir-install').isDisabled(), true);
      await page.getByTestId('rin-profile').fill('Моя сборка — дополнение');
      await page.getByTestId('rin-profile-problem').waitFor({ state: 'detached' });
      checks.push(`${theme}: a taken profile name keeps «Установить» off`);

      // R7. A narrow window.
      await page.setViewportSize({ width: 1060, height: 900 });
      await toRun();
      const over = await page.evaluate(() => {
        const s = document.querySelector('.rcp-screen'); const r = s.getBoundingClientRect();
        const all = [...s.querySelectorAll('[data-testid="rir-root"] *')];
        return { out: all.filter(e => e.getBoundingClientRect().right > r.right + 1).length, small: all.filter(e => e.children.length === 0 && e.textContent.trim() && parseFloat(getComputedStyle(e).fontSize) < 12).length };
      });
      assert.deepEqual(over, { out: 0, small: 0 });
      await shot(`04-narrow-${theme}`);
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
