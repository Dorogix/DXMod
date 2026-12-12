// «Умные патчи» stage C — FOMOD auto-tick in the mock (ChatGPT FomodPicks + lead wiring, 23.11.2026): in «новичок»
// DXMod ticks the patch for the owner's mods on the first visit of a step («отмечено DXMod», unticking is the undo,
// a step shown again keeps the owner's choice); in «опытный» nothing is ticked, «Отметить рекомендованное» does it.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v43');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const dialog = () => page.locator('.installer-modal');
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const option = name => dialog().locator('label.fomod-option').filter({ has: page.locator('b', { hasText: new RegExp(`^${name}$`) }) });
  const stepTitle = () => dialog().locator('.fomod-step-heading h3').innerText();
  const next = async title => { await dialog().getByRole('button', { name: 'Далее', exact: true }).click(); await page.waitForFunction(t => document.querySelector('.installer-modal .fomod-step-heading h3')?.textContent === t, title); };
  const mode = m => page.evaluate(async m => { const { api } = await import('/src/api'); const s = await api.getInstallHelperSettings(); await api.setInstallHelperSettings({ ...s, mode: m }); }, m);
  const boot = async (theme = 'light') => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
  };
  const openSakura = async () => {
    await page.getByRole('button', { name: 'Установить Sakura Combat · Installer', exact: true }).click();
    await dialog().waitFor();
    await dialog().locator('.fomod-step-heading h3').waitFor();
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);
      await mode('beginner');

      // C1. «новичок»: step 1 has no picks; step 2 ticks «Патч камеры» with the marker and the bar.
      await openSakura();
      assert.equal(await stepTitle(), 'Ваш стиль боя');
      assert.equal(await dialog().locator('.fp-bar').count(), 0, 'no picks, no bar');
      await next('Визуальные эффекты');
      const camera = option('Патч камеры');
      await camera.locator('.fp-badge--auto').waitFor();
      assert.equal(await camera.locator('input').isChecked(), true, 'auto-ticked');
      assert.match(await camera.locator('.fp-badge--auto').innerText(), /отмечено DXMod/);
      assert.match(await camera.locator('.fp-badge--auto').getAttribute('title'), /патч для вашего мода: SmoothCam/);
      const bar = dialog().locator('.fp-bar--beginner');
      assert.match(await bar.innerText(), /DXMod отметил патчи для ваших модов:\s*Рассвет, Патч камеры\.\s*Не нужно — снимите галочку или верните прежний вариант\./);
      assert.equal(await option('Рассвет').locator('input').isChecked(), true, 'the radio pick replaced the default');
      assert.equal(await option('Лунный свет').locator('input').isChecked(), false);
      assert.match(await bar.locator('.fp-restore').innerText(), /В группе «Атмосфера» было: «Лунный свет»/);
      await bar.getByText('Почему').click();
      assert.match(await bar.locator('.fp-reasons__list').innerText(), /Патч камеры — патч для вашего мода: SmoothCam/);
      assert.equal(await option('Следы клинков').locator('input').isChecked(), false, 'a critical option is never ticked');
      await shot(`01-beginner-ticked-${theme}`);
      // «Вернуть как было» in the radio group (review fix): the installer's choice comes back; the bar now says «патч».
      await bar.getByRole('button', { name: 'Вернуть как было' }).click();
      assert.equal(await option('Лунный свет').locator('input').isChecked(), true);
      assert.equal(await option('Рассвет').locator('input').isChecked(), false);
      assert.equal(await dialog().locator('.fp-restore').count(), 0);
      assert.match(await dialog().locator('.fp-bar--beginner').innerText(), /DXMod отметил патч для ваших модов:\s*Патч камеры\.\s*Не нужно — снимите галочку\./);
      checks.push(`${theme}: «новичок» — step 2 ticks «Рассвет» (radio, replacing «Лунный свет») and «Патч камеры», badges, the bar, «Почему»; «Вернуть как было» restores the radio; the critical option stays unticked`);

      // C2. Unticking is the undo; Back and Next keep the owner's choice (no second auto-tick).
      await camera.locator('input').click();
      assert.equal(await camera.locator('input').isChecked(), false);
      await camera.locator('.fp-badge--suggested').waitFor();
      assert.equal(await dialog().locator('.fp-bar--beginner').count(), 0);
      assert.match(await dialog().locator('.fp-bar--quiet').innerText(), /DXMod советует патчи для ваших модов/);
      await dialog().getByRole('button', { name: 'Назад', exact: true }).click();
      await page.waitForFunction(() => document.querySelector('.installer-modal .fomod-step-heading h3')?.textContent === 'Ваш стиль боя');
      await next('Визуальные эффекты');
      assert.equal(await option('Патч камеры').locator('input').isChecked(), false, 'the owner\'s untick is kept');
      checks.push(`${theme}: unticking is the undo (badge «советует DXMod», quiet bar); Back + Next keep the owner's choice`);

      // C3. The last step: «Precision» ticked as well.
      await next('Компоненты и патчи');
      await option('Precision').locator('.fp-badge--auto').waitFor();
      assert.equal(await option('Precision').locator('input').isChecked(), true);
      assert.equal(await option('Звуки ударов').locator('input').isChecked(), false);
      await shot(`02-beginner-last-step-${theme}`);
      checks.push(`${theme}: the last step ticks «Precision» only`);
      await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
      await dialog().waitFor({ state: 'detached' });

      // C4. «опытный»: nothing ticked; «Отметить рекомендованное» ticks; the bar says done.
      await mode('experienced');
      await openSakura();
      await next('Визуальные эффекты');
      const cam = option('Патч камеры');
      assert.equal(await cam.locator('input').isChecked(), false, 'experienced: no auto-tick');
      const ebar = dialog().locator('.fp-bar--experienced');
      await ebar.waitFor();
      assert.match(await ebar.innerText(), /Есть патчи для ваших модов:\s*2[\s\S]*Патч камеры — патч для вашего мода/);
      await shot(`03-experienced-button-${theme}`);
      // The owner's own tick survives the button (review fix: the button adds, it does not reset the group).
      await option('Следы клинков').locator('input').click();
      await ebar.getByRole('button', { name: 'Отметить рекомендованное' }).click();
      assert.equal(await cam.locator('input').isChecked(), true);
      assert.equal(await option('Следы клинков').locator('input').isChecked(), true, 'the manual tick is kept');
      assert.equal(await option('Рассвет').locator('input').isChecked(), true);
      await cam.locator('.fp-badge--selected').waitFor();
      await dialog().locator('.fp-bar--complete').getByText('Патчи для ваших модов отмечены').waitFor();
      checks.push(`${theme}: «опытный» — no auto-tick, «Есть патчи: 2», the button ticks them and keeps the owner's manual tick, badge «советует DXMod», bar «отмечены»`);
      await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
      await dialog().waitFor({ state: 'detached' });
      await mode('beginner');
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
    await page.screenshot({ path: path.join(require('node:os').tmpdir(), 'dxmod-qa-v43-failure.png') }).catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
