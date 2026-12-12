// MO2 parity part 3, stage 2 in the mock (lead QA, 02.12.2026): a BAIN package in the installer («Ruined Towers»: 00 Core
// ticked by default, plugins follow the chosen packages, «Описание пакета», none chosen → alert + «Установить» off, no
// «Примерить» for BAIN, install with 00 + 20 → the patch plugin is in the list; reinstall → «было в прошлый раз»), and
// «Плагины мода…» (optional plugin back to the game and out again); both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v60');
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
  const toast = async re => { await page.waitForFunction(src => [...document.querySelectorAll('.toast, [role="status"], [role="alert"]')].some(n => new RegExp(src).test(n.textContent || '')), re.source); };
  const modal = () => page.locator('.installer-modal');
  const pkg = name => page.locator(`[data-testid="bn-item"][data-name="${name}"] input`);
  const modRow = name => page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: name }) }).first();
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.mod-row').first().waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
  };
  const openBain = async () => {
    await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
    await page.getByRole('button', { name: /(Установить|Переустановить) Ruined Towers · BAIN$/ }).first().click();
    await modal().waitFor();
    await page.getByTestId('bn-root').waitFor();
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // B1. The BAIN block: 00 Core ticked by default, the plugins follow, the readme opens.
      await openBain();
      assert.match(await modal().innerText(), /BAIN \(части на выбор\)/);
      assert.equal(await page.getByTestId('bn-item').count(), 4);
      assert.equal(await pkg('00 Core').isChecked(), true);
      assert.equal(await pkg('20 Patch - Lux').isChecked(), false);
      assert.match(await page.getByTestId('bn-total').innerText(), /Выбрано 1 из 4/);
      assert.match(await page.getByTestId('bn-root').innerText(), /Не части пакета: docs, images/);
      assert.match(await page.getByTestId('bn-root').innerText(), /Папка Extras не похожа на Data — её не будет в моде[\s\S]*«Открыть папку»/);
      assert.equal(await modal().getByRole('button', { name: 'Примерить', exact: true }).count(), 0);
      // Live check 08.12: «Файлы установки» and the size line follow the ticks (BainPackage.preview).
      const tree = () => modal().locator('.preview-tree').evaluate(el => el.textContent || '');
      assert.match(await tree(), /tower01\.nif/);
      assert.doesNotMatch(await tree(), /lantern|Lux Patch/);
      assert.match(await modal().locator('.archive-meta small').innerText(), /в выбранных частях/);
      await page.getByTestId('bn-root').getByRole('button', { name: 'Описание пакета' }).click();
      await page.locator('.bn-readme-text').filter({ hasText: '20 Patch - Lux — патч для Lux' }).waitFor();
      await pkg('20 Patch - Lux').check();
      await page.waitForFunction(() => /Выбрано 2 из 4/.test(document.querySelector('[data-testid="bn-total"]')?.textContent || ''));
      assert.match(await modal().innerText(), /RuinedTowers - Lux Patch\.esp/);
      await page.waitForFunction(() => /RuinedTowers - Lux Patch\.esp/.test(document.querySelector('.installer-modal .preview-tree')?.textContent || ''));
      assert.doesNotMatch(await tree(), /lantern/);
      if (theme === 'light') await shot('01-bain-light');
      checks.push(`${theme}: BAIN block — 4 packages, 00 Core ticked, ignored folders named, no «Примерить», readme opens, the patch plugin and its file in «Файлы установки» appear when its package is ticked`);

      // B2. Nothing chosen → alert, «Установить» off; «Только основа» → only 00.
      await pkg('00 Core').uncheck();
      await pkg('20 Patch - Lux').uncheck();
      await page.getByTestId('bn-root').getByRole('alert').filter({ hasText: 'Отметьте хотя бы одну часть' }).waitFor();
      await page.waitForFunction(() => [...document.querySelectorAll('.installer-modal button')].find(b => b.textContent?.trim() === 'Установить')?.disabled === true);
      assert.match(await tree(), /Отметьте части пакета — здесь появятся их файлы/);
      assert.doesNotMatch(await tree(), /tower01/);
      assert.match(await modal().locator('.archive-meta small').innerText(), /0 Б · 0 файлов в выбранных частях/);
      await page.getByTestId('bn-core').click();
      await page.waitForFunction(() => /Выбрано 1 из 4/.test(document.querySelector('[data-testid="bn-total"]')?.textContent || ''));
      await pkg('20 Patch - Lux').check();
      checks.push(`${theme}: none chosen → «Отметьте хотя бы одну часть», «Установить» off, the file tree empty with a hint, 0 files; «Только основа» ticks 00 only`);

      // B3. Install 00 + 20 → the mod and both plugins.
      await modal().getByRole('button', { name: 'Установить', exact: true }).click();
      await page.waitForFunction(() => (document.querySelector('.installer-modal')?.textContent || '').includes('Ruined Towers') && /установлен/i.test(document.querySelector('.installer-modal')?.textContent || ''), null, { timeout: 30000 });
      const plugins = (await call('listPlugins')).map(p => p.name);
      assert.ok(plugins.includes('RuinedTowers.esp') && plugins.includes('RuinedTowers - Lux Patch.esp'), plugins.slice(-4).join(', '));
      assert.ok((await call('listMods')).some(m => m.name === 'Ruined Towers'));
      await page.keyboard.press('Escape');
      await modal().waitFor({ state: 'detached' }).catch(() => {});
      checks.push(`${theme}: install with 00 Core + 20 Patch - Lux → mod «Ruined Towers», both plugins in the list`);

      // B4. Reinstall: the last choice is ticked again and marked «было в прошлый раз».
      await openBain();
      await page.waitForFunction(() => /Выбрано 2 из 4/.test(document.querySelector('[data-testid="bn-total"]')?.textContent || ''));
      assert.match(await page.locator('[data-testid="bn-item"][data-name="20 Patch - Lux"]').innerText(), /было в прошлый раз/);
      assert.equal(await pkg('10 Lanterns').isChecked(), false);
      if (theme === 'dark') await shot('02-bain-reinstall-dark');
      await page.keyboard.press('Escape');
      await modal().waitFor({ state: 'detached' }).catch(() => {});
      checks.push(`${theme}: reinstall — 00 + 20 ticked again with «было в прошлый раз»`);

      // P1. «Плагины мода…»: the optional plugin back to the game, then out again.
      await page.getByRole('button', { name: 'Моды', exact: true }).click();
      await page.getByLabel('Поиск по модам').fill('СПУТНИК ДАГОТ УР');
      await page.waitForTimeout(250);
      await modRow('СПУТНИК ДАГОТ УР').click({ button: 'right', position: { x: 200, y: 20 } });
      await page.getByRole('menuitem', { name: 'Плагины мода…' }).click();
      await page.getByTestId('mp-root').waitFor();
      const optionalItem = page.locator('[data-testid="mp-item"][data-path="optional\\\\Sputnik - Old Patch.esp"]');
      await optionalItem.waitFor();
      assert.match(await page.getByTestId('mp-root').innerText(), /Необязательные\s+1/);
      if (theme === 'light') await shot('03-mod-plugins-light');
      await optionalItem.getByRole('button', { name: 'Вернуть Sputnik - Old Patch.esp в игру' }).click();
      await toast(/«Sputnik - Old Patch\.esp» снова в игре/);
      const back = page.locator('[data-testid="mp-item"][data-path="Sputnik - Old Patch.esp"]');
      await back.waitFor();
      assert.match(await back.innerText(), /выключен/);
      await back.getByRole('button', { name: 'Сделать Sputnik - Old Patch.esp необязательным' }).click();
      await toast(/убран из игры/);
      await optionalItem.waitFor();
      await page.keyboard.press('Escape');
      checks.push(`${theme}: «Плагины мода…» — the optional plugin back to the game (off) and out again to optional`);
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
