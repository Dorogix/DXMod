// E3 «Скачивание» in the mock (lead QA, 09.12.2026): the install card offers «Скачать недостающее с Nexus» (on) and «Удалять
// скачанные архивы» (off), the button «Установить и скачать недостающее»; a free account — the fetch panel waits for «Slow
// download» (file 1 of 4), «Открыть страницу снова», the click (mock control), «Пропустить файл», «Остановить» →
// «Продолжить»… → done with the skipped one listed; Premium (a collection's recipe) — by itself, one MD5 failure listed;
// dark theme; a narrow window.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v63');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const click = () => page.evaluate(async () => (await import('/src/api/recipesMock.ts')).recipesMockControls.fetchClick());
  const panel = () => page.getByTestId('rfp-root');
  const state = s => page.locator(`[data-testid="rfp-root"][data-state="${s}"]`).waitFor({ timeout: 15000 });
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    await page.getByRole('combobox', { name: 'Ещё' }).click();
    await page.getByRole('option', { name: 'Рецепты', exact: true }).click();
    await page.getByTestId('rcp-screen').waitFor();
  };
  try {
    // F1. A plain recipe (a free account in the demo): the card's options and the button.
    await boot('light');
    await page.getByTestId('rcp-tab-install').click();
    await page.getByTestId('rin-open').click();
    await page.getByTestId('rin-summary').waitFor();
    const opts = await page.getByTestId('rir-fetch-options').innerText();
    assert.match(opts, /Скачать недостающее с Nexus: \d+ файл/);
    assert.match(opts, /бесплатный аккаунт: по одному нажатию «Slow download»/);
    assert.equal(await page.getByTestId('rir-fetch').isChecked(), true);
    assert.equal(await page.getByTestId('rir-delete-archives').isChecked(), false);
    assert.equal((await page.getByTestId('rir-install').innerText()).trim(), 'Установить и скачать недостающее');
    await page.getByTestId('rir-fetch').uncheck();
    assert.equal((await page.getByTestId('rir-install').innerText()).trim(), 'Установить');
    assert.equal(await page.getByTestId('rir-delete-archives').count(), 0);
    await page.getByTestId('rir-fetch').check();
    await page.getByTestId('rir-delete-archives').check();
    checks.push('install card: «Скачать недостающее» on, «Удалять архивы» off, the button follows the tick, free-account wording');

    // F2. Free flow: waits for «Slow download», re-open, click, skip, stop → resume, done.
    await page.getByTestId('rir-install').click();
    await page.getByTestId('rir-confirm-yes').click();
    await state('waiting-click');
    assert.match(await page.getByTestId('rfp-waiting').innerText(), /Файл 1 из 4: Northern Roads/);
    assert.match(await page.getByTestId('rfp-waiting').innerText(), /никогда не нажимает за вас/);
    assert.equal(await page.getByTestId('rir-result').count(), 0, 'no previous result while a run is going');
    await page.getByTestId('rfp-open-page').click();
    await page.waitForTimeout(300);
    assert.equal(await page.getByTestId('rfp-error').count(), 0);
    await shot('01-waiting-light');
    await click();
    await page.waitForFunction(() => /Файл 2 из 4/.test(document.querySelector('[data-testid="rfp-waiting"]')?.textContent || ''));
    await page.getByTestId('rfp-skip').click();
    await page.waitForFunction(() => /Файл 3 из 4/.test(document.querySelector('[data-testid="rfp-waiting"]')?.textContent || ''));
    await click();
    await page.waitForFunction(() => /Файл 4 из 4/.test(document.querySelector('[data-testid="rfp-waiting"]')?.textContent || ''));
    await click();
    await state('done');
    const done = await panel().innerText();
    assert.match(done, /Поставлено 3 из 4/);
    assert.match(done, /кроме 1 файла: скачайте его со страницы Nexus сами и поставьте через «Установить мод…»/);
    assert.doesNotMatch(done, /«Продолжить»/);
    assert.equal(await page.getByTestId('rfp-root').count(), 1, 'one fetch panel at a time');
    assert.match(await page.getByTestId('rfp-skipped').innerText(), /Пропущено: 1/);
    assert.match(await page.getByTestId('rfp-archives').innerText(), /удаляются после установки/);
    assert.match(await page.getByTestId('rfp-rate').innerText(), /Запросов к Nexus осталось/);
    await shot('02-free-done-light');
    checks.push('free flow: file 1 of 4 waits for «Slow download», «Открыть страницу снова», a click → 2 of 4, «Пропустить файл» → 3 of 4, done: 3 of 4 installed, 1 skipped, archives deleted, API calls left');

    // F3. Premium (a collection's recipe): by itself, one MD5 failure.
    await boot('light');
    await page.getByTestId('rcp-collection').click();
    await page.getByTestId('col-link').fill('tckf0m');
    await page.getByTestId('col-find').click();
    await page.getByTestId('col-import').click();
    await page.getByTestId('col-open-plan').click({ timeout: 15000 });
    await page.getByTestId('rin-summary').waitFor();
    assert.match(await page.getByTestId('rir-fetch-options').innerText(), /Premium: само, без нажатий/);
    await page.getByTestId('rir-install').click();
    await page.getByTestId('rir-confirm-yes').click();
    await state('done');
    const prem = await panel().innerText();
    assert.match(prem, /Поставлено 3 из 4/);
    assert.match(await page.getByTestId('rfp-failed').innerText(), /Не удалось: 1/);
    assert.equal(await page.getByTestId('rfp-waiting').count(), 0);
    assert.match(await page.getByTestId('rfp-archives').innerText(), /остаются в «Загрузках»/);
    checks.push('Premium (a collection): downloads by itself, 3 of 4 installed, 1 MD5 failure listed, archives stay');

    // F4. Stop while a free file waits → «Продолжить» offered; dark theme; narrow window.
    await boot('dark');
    await page.getByTestId('rcp-tab-install').click();
    await page.getByTestId('rin-open').click();
    await page.getByTestId('rin-summary').waitFor();
    await page.getByTestId('rir-install').click();
    await page.getByTestId('rir-confirm-yes').click();
    await state('waiting-click');
    await shot('03-waiting-dark');
    await page.getByTestId('rir-stop').click();
    await state('stopped');
    await page.getByTestId('rir-resume').waitFor();
    await page.setViewportSize({ width: 560, height: 900 });
    await page.waitForTimeout(400);
    const overflow = await page.evaluate(() => { const el = document.querySelector('[data-testid="rfp-root"]'); return el ? el.scrollWidth - el.clientWidth : -1; });
    assert.ok(overflow <= 1, `horizontal overflow ${overflow}`);
    checks.push('«Остановить» while a file waits → «Остановлено», «Продолжить» offered; dark theme; 560 px without horizontal scroll');

    const bad = errors.filter(e => !/favicon|ResizeObserver/.test(e));
    assert.deepEqual(bad, [], bad.join('\n'));
    console.log(JSON.stringify({ ok: true, checks }, null, 1));
  } catch (error) {
    await page.screenshot({ path: path.join(output, 'failed.png') }).catch(() => {});
    console.log(JSON.stringify({ ok: false, failure: String(error && error.stack || error), checks, errors }, null, 1));
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
