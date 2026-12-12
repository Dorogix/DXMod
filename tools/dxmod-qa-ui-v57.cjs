// «Безопасное обновление» part 4 «Примерить обновление» in the mock (lead QA, 01.12.2026): Downloads → Northern Roads →
// «Заменить» → «Примерить обновление» → the try-on dialog says the new version replaces the installed one only in the try-on,
// shows «Что изменится» (risky → start locked until «Понимаю»), the set has the staged new version «вместо» the old one →
// start → «Играть в примерке» → «Оставить или выбросить…» → «Оставить обновление» → the result says the mod was replaced;
// a plain new archive still offers «Примерить»; both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v57');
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
  const modal = () => page.locator('.installer-modal');
  const tryOnDialog = () => page.locator('.to-modal');
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    // «Что изменится» answers «risky» for any archive here.
    await page.evaluate(async () => {
      const { api } = await import('/src/api');
      const orig = api.__o4 = api.__o4 || api.planModUpdate;
      api.planModUpdate = (archive, id, session) => orig('D:\\Downloads\\x-risky.7z', id, session);
    });
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // T1. The installer replacing a mod offers «Примерить обновление».
      await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
      await page.getByRole('button', { name: /(Установить|Переустановить) Northern Roads$/ }).first().click();
      await modal().waitFor();
      await page.getByTestId('ud-root').waitFor();
      const tryButton = modal().getByRole('button', { name: 'Примерить обновление', exact: true });
      await tryButton.waitFor();
      await tryButton.click();
      await modal().waitFor({ state: 'detached' });
      checks.push(`${theme}: installer «Заменить» → «Примерить обновление» closes the installer`);

      // T2. The try-on dialog: the update banner, «Что изменится» (risky → start locked until «Понимаю»), the staged version «вместо» the old one.
      await tryOnDialog().waitFor();
      await page.getByTestId('tryon-update').waitFor();
      assert.match(await page.getByTestId('tryon-update').innerText(), /новая версия встанет вместо «Northern Roads».*только в примерочной/s);
      assert.match(await tryOnDialog().innerText(), /Примерить «Обновление «Northern Roads»»/);
      assert.match(await tryOnDialog().innerText(), /Вместо «Northern Roads», на его месте/);
      await page.waitForFunction(() => document.querySelector('.to-modal [data-testid="ud-root"]')?.getAttribute('data-risk') === 'risky');
      const start = tryOnDialog().getByRole('button', { name: 'Примерить обновление', exact: true });
      assert.equal(await start.isDisabled(), true);
      await tryOnDialog().getByTestId('ud-consent').locator('input').check();
      await page.waitForFunction(() => { const b = [...document.querySelectorAll('.to-modal button')].find(x => x.textContent.trim() === 'Примерить обновление'); return !!b && !b.disabled; });
      await shot(`01-tryon-update-${theme}`);
      checks.push(`${theme}: the try-on dialog — banner «вместо … только в примерочной», title «Обновление «Northern Roads»», «Вместо …, на его месте», «Что изменится» risky locks start until «Понимаю»`);

      // T3. Start → play → decide → «Оставить обновление» → the result says the mod was replaced.
      await start.click();
      await tryOnDialog().waitFor({ state: 'detached', timeout: 30000 });
      await page.getByRole('button', { name: 'Играть в примерке', exact: true }).first().click();
      const decide = page.getByRole('button', { name: 'Оставить или выбросить…', exact: true }).first();
      await page.waitForFunction(() => [...document.querySelectorAll('button')].some(b => b.textContent.trim() === 'Оставить или выбросить…' && !b.disabled), null, { timeout: 30000 });
      await decide.click().catch(() => {});
      await page.getByRole('heading', { name: 'Оставить обновление' }).waitFor({ timeout: 20000 });
      const keepText = await page.locator('.to-keep').innerText();
      assert.match(keepText, /Заменит «Northern Roads»/);
      assert.equal(await page.locator('.to-keep input[type="text"], .to-fields').count(), 0);
      await page.locator('.to-keep').getByRole('button', { name: 'Оставить обновление', exact: true }).click();
      await page.getByTestId('tryon-result').waitFor({ timeout: 20000 });
      assert.match(await page.getByTestId('tryon-result').innerText(), /Обновление «Northern Roads» оставлено: мод заменён новой версией/);
      await page.getByTestId('tryon-result').getByRole('button', { name: 'Готово', exact: true }).click();
      checks.push(`${theme}: start → play → «Оставить обновление» (no name/section fields, «Заменит «Northern Roads»») → «мод заменён новой версией»`);

      // T4. A plain new archive still offers the ordinary «Примерить».
      await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
      await page.getByRole('button', { name: 'Установить Moonlit Movement', exact: true }).click();
      await modal().waitFor();
      await modal().getByRole('button', { name: 'Примерить', exact: true }).waitFor();
      assert.equal(await modal().getByRole('button', { name: 'Примерить обновление', exact: true }).count(), 0);
      await modal().getByRole('button', { name: /^(Отмена|Закрыть)$/ }).first().click().catch(() => {});
      checks.push(`${theme}: a new mod's archive keeps the ordinary «Примерить»`);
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
