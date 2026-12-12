// «Удалить мод» in the mock (lead UI, 24.11.2026): the inspector's «Удалить мод» → inline confirm → removed (toast,
// row gone); «Отмена» keeps the mod; several selected rows → «Удалить» in the list foot → modal → removed.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v46');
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
    await page.getByRole('button', { name: 'Моды', exact: true }).first().click();
  };
  const search = async q => { await page.getByRole('textbox', { name: 'Поиск по модам' }).fill(q); };
  const row = name => page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}$`) }) });
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // R1. Inspector: «Удалить мод» → confirm → «Отмена» keeps it.
      await search('Prisma UI');
      await row('Prisma UI').first().dblclick();
      const dialog = page.getByRole('dialog').filter({ hasText: 'ИНСПЕКТОР МОДА' });
      await dialog.getByRole('button', { name: 'Удалить мод' }).click();
      const panel = dialog.locator('.rm-panel');
      assert.match(await panel.locator('h3').innerText(), /^Удалить «Prisma UI»\?$/);
      assert.match(await panel.innerText(), /Папка мода переедет в dxmod\\replaced — файлы не стираются\./);
      assert.match(await panel.innerText(), /Вернуть можно в «Машине времени»\./);
      await shot(`01-inspector-confirm-${theme}`);
      await panel.getByRole('button', { name: 'Отмена' }).click();
      assert.equal(await dialog.locator('.rm-panel').count(), 0);
      checks.push(`${theme}: inspector «Удалить мод» shows the confirm (dxmod\\replaced, «Машина времени»); «Отмена» closes it`);

      // R2. Confirm → removed: toast, inspector closed, row gone.
      await dialog.getByRole('button', { name: 'Удалить мод' }).click();
      await dialog.locator('.rm-panel').getByRole('button', { name: 'Удалить мод' }).click();
      await page.locator('.toast').filter({ hasText: /Удалён «Prisma UI»: папка перенесена в dxmod\\replaced, плагинов убрано: \d+/ }).waitFor();
      await dialog.waitFor({ state: 'detached' });
      assert.equal(await row('Prisma UI').count(), 0, 'the row is gone');
      checks.push(`${theme}: «Удалить мод» → toast «Удалён «Prisma UI»…», the inspector closes, the row is gone`);

      // R3. Two selected rows → «Удалить» in the foot → modal → removed.
      await search('SkyUI');
      const rows = page.locator('.mod-row').filter({ hasNot: page.locator('.separator') });
      const names = [await rows.nth(0).locator('.mod-name').innerText(), await rows.nth(1).locator('.mod-name').innerText()];
      await rows.nth(0).click();
      await rows.nth(1).click({ modifiers: ['Control'] });
      await page.locator('.scroll-foot').getByRole('button', { name: 'Удалить' }).click();
      const modal = page.getByRole('dialog').filter({ hasText: 'УДАЛЕНИЕ ИЗ СБОРКИ' });
      assert.match(await modal.locator('.rm-panel h3').innerText(), /^Удалить 2 мода\?$/);
      assert.equal(await modal.locator('.rm-list li').count(), 2);
      await shot(`02-list-confirm-${theme}`);
      await modal.getByRole('button', { name: 'Удалить моды' }).click();
      await page.locator('.toast').filter({ hasText: /Удалено модов: 2; папки перенесены в dxmod\\replaced/ }).waitFor();
      await modal.waitFor({ state: 'detached' });
      for (const n of names) assert.equal(await row(n).count(), 0, `${n} is gone`);
      checks.push(`${theme}: two selected rows → «Удалить» → «Удалить 2 мода?» → «Удалено модов: 2…», both rows gone (${names.join(', ')})`);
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
    await page.screenshot({ path: path.join(require('node:os').tmpdir(), 'dxmod-qa-v46-failure.png') }).catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
