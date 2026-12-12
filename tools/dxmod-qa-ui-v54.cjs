// «Безопасное обновление» part 1 «Что изменится» in the mock (lead QA, 30.11.2026): the installer replacing an installed
// mod (Downloads → Northern Roads → «Заменить») shows the card: waiting, risky (reasons, mid-playthrough alert, details open,
// «Установить» locked until «Понимаю»), safe (no tick, details folded, toggle), a FOMOD archive before its steps, an error
// with «Повторить» (install still allowed), «Другое имя» hides the card; a narrow window; both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v54');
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
  const card = () => page.getByTestId('ud-root');
  const installButton = () => modal().getByRole('button', { name: 'Установить', exact: true });
  // The parent learns the card's answer one render later: wait for the button instead of reading it at once.
  const buttonState = async disabled => page.waitForFunction(d => { const b = [...document.querySelectorAll('.installer-modal button')].find(x => x.textContent.trim() === 'Установить'); return !!b && b.disabled === d; }, disabled, { timeout: 5000 });
  // Swap the mock's answer: the next card asks the mock with another archive name (it picks the verdict by the name), or fails.
  const answer = async kind => page.evaluate(async kind => {
    const { api } = await import('/src/api');
    api.__planOriginal = api.__planOriginal || api.planModUpdate;
    const orig = api.__planOriginal;
    api.planModUpdate = kind === 'error' ? async () => { await new Promise(r => setTimeout(r, 200)); throw new Error('Не удалось прочитать архив (проверка)'); }
      : kind === 'real' ? orig : (archive, id, session) => orig(`D:\\Downloads\\x-${kind}.7z`, id, kind === 'FOMOD' ? null : session);
  }, kind);
  const remount = async () => {
    await modal().getByRole('button', { name: 'Другое имя', exact: true }).click();
    await card().waitFor({ state: 'detached' });
    await modal().getByRole('button', { name: 'Заменить', exact: true }).click();
    await card().waitFor();
  };
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
    await page.getByRole('button', { name: /(Установить|Переустановить) Northern Roads$/ }).first().click();
    await modal().waitFor();
    await modal().locator('.existing-mod-choice').waitFor();
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // U1. «Заменить» is chosen for an installed mod: the card appears (waiting first), «Установить» waits for it.
      assert.equal(await modal().getByRole('button', { name: 'Заменить', exact: true }).getAttribute('aria-pressed'), 'true');
      await card().waitFor();
      await page.waitForFunction(() => document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') !== 'pending');
      checks.push(`${theme}: installer «Заменить» on «Northern Roads» → the «Что изменится» card (data-risk ${await card().getAttribute('data-risk')})`);

      // U2. Risky: reasons, the mid-playthrough alert, details open with plugins, «Установить» locked until «Понимаю».
      await answer('risky');
      await remount();
      await page.waitForFunction(() => document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') === 'risky');
      const text = await card().innerText();
      assert.match(text, /Опасно/);
      assert.match(text, /Не обновляйте посреди прохождения/);
      assert.ok(await card().getByTestId('ud-reasons').locator('li').count() >= 3);
      assert.match(await card().getByTestId('ud-files').innerText(), /\+14 новых · −5 пропадут · 31 изменится · 402 без изменений/);
      assert.equal(await card().getByTestId('ud-details-toggle').getAttribute('aria-expanded'), 'true');
      const plugins = await card().getByTestId('ud-plugins').innerText();
      assert.match(plugins, /станет лёгким \(ESL\)/);
      assert.match(plugins, /На него опираются: Патч совместимости A\.esp, Патч B\.esp/);
      assert.match(plugins, /пропадёт/);
      assert.match(text, /Ваши изменения/);
      assert.match(text, /по времени изменения файлов — может быть неточно/i);
      assert.match(text, /DynDOLOD/);
      await buttonState(true);
      assert.equal(await installButton().getAttribute('title'), 'Сначала посмотрите «Что изменится»');
      await card().getByTestId('ud-consent').locator('input').check();
      await buttonState(false);
      await shot(`01-risky-${theme}`);
      await card().getByTestId('ud-consent').locator('input').uncheck();
      await buttonState(true);
      checks.push(`${theme}: risky — «Опасно», mid-playthrough alert, ≥ 3 reasons, files «+14 · −5 · 31 · 402», details open (ESL, dependents, removed plugin, your changes by time, DynDOLOD), «Установить» locked → «Понимаю» unlocks → untick locks again`);

      // U3. Safe: no tick needed, details folded until «Подробнее».
      await answer('safe');
      await remount();
      await page.waitForFunction(() => document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') === 'safe');
      assert.match(await card().innerText(), /Безопасно/);
      assert.equal(await card().getByTestId('ud-consent').count(), 0);
      await buttonState(false);
      assert.equal(await card().getByTestId('ud-plugins').count(), 0);
      await card().getByTestId('ud-details-toggle').click();
      assert.match(await card().getByTestId('ud-plugins').innerText(), /без изменений/);
      if (theme === 'light') await shot('02-safe-light');
      checks.push(`${theme}: safe — «Безопасно», no tick, «Установить» open, details folded → «Подробнее» shows the plugins`);

      // U4. A FOMOD archive before its steps: only the verdict and the reason, no details, install not locked by the card.
      await answer('FOMOD');
      await remount();
      await page.waitForFunction(() => document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') === 'careful');
      assert.match(await card().getByTestId('ud-verdict').innerText(), /пройдите шаги установщика/);
      assert.equal(await card().getByTestId('ud-details-toggle').count(), 0);
      await buttonState(false);
      checks.push(`${theme}: FOMOD without its steps — verdict only, no details, the card doesn't lock «Установить»`);

      // U5. An error: the reason, «Повторить», install still allowed; «Повторить» asks again.
      await answer('error');
      await remount();
      await page.waitForFunction(() => document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') === 'error');
      assert.match(await card().innerText(), /Не удалось прочитать архив \(проверка\)/);
      assert.match(await card().innerText(), /Установить можно и так/);
      await buttonState(false);
      await answer('safe');
      await card().getByTestId('ud-retry').click();
      await page.waitForFunction(() => document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') === 'safe');
      checks.push(`${theme}: error — reason, «Установить можно и так», install open; «Повторить» → safe`);

      // U6. «Другое имя» hides the card and unlocks the button even after a risky plan.
      await answer('risky');
      await remount();
      await page.waitForFunction(() => document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') === 'risky');
      await buttonState(true);
      await modal().getByRole('button', { name: 'Другое имя', exact: true }).click();
      await card().waitFor({ state: 'detached' });
      await buttonState(false);
      checks.push(`${theme}: «Другое имя» hides the card and unlocks «Установить»`);

      // U7. A narrow window: nothing sideways in the card, no text under 12 px.
      await modal().getByRole('button', { name: 'Заменить', exact: true }).click();
      await page.waitForFunction(() => document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') === 'risky');
      await page.setViewportSize({ width: 1060, height: 800 });
      await card().evaluate(el => el.scrollIntoView({ block: 'start' }));
      const narrow = await card().evaluate(el => {
        const r = el.getBoundingClientRect(), all = [...el.querySelectorAll('*')];
        return { out: all.filter(e => e.getBoundingClientRect().right > r.right + 1).length, small: all.filter(e => e.children.length === 0 && e.textContent.trim() && parseFloat(getComputedStyle(e).fontSize) < 12).length };
      });
      assert.deepEqual(narrow, { out: 0, small: 0 });
      await shot(`03-narrow-${theme}`);
      await page.setViewportSize({ width: 1600, height: 1000 });
      await answer('real');
      checks.push(`${theme}: 1060 px — nothing sideways, no text under 12 px`);
    }
    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop|Не удалось прочитать архив \(проверка\)/.test(e));
    assert.deepEqual(ignorable, []);
    console.log(JSON.stringify({ ok: true, checks, errors: ignorable }, null, 1));
  } catch (e) {
    await shot('failed').catch(() => {});
    console.log(JSON.stringify({ ok: false, checks, errors, failure: String(e && e.stack || e) }, null, 1));
    process.exitCode = 1;
  } finally { await browser.close(); }
})();
