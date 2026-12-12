// «Умные патчи» stage B — pair patches on Nexus in the mock (ChatGPT PairPatchFinder + lead wiring, 23.11.2026):
// the mod inspector's «Патчи на Nexus» (found / cache / refresh / framework / error / no Nexus id) and the installer's
// success screen (a plain Nexus archive → compact finder, state none). window.open is stubbed (no network).
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v44');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  await page.addInitScript(() => { window.__opened = []; window.open = (...a) => { window.__opened.push(a[0]); return null; }; });
  const dialog = () => page.getByRole('dialog');
  const finder = () => dialog().locator('.ppn-root');
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
  };
  const inspect = async name => {
    await page.getByRole('button', { name: 'Моды', exact: true }).first().click();
    const search = page.getByRole('textbox', { name: 'Поиск по модам' });
    await search.fill(name);
    const row = page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}$`) }) }).first();
    await row.dblclick();
    await dialog().waitFor();
  };
  const closeDialog = async () => { await page.keyboard.press('Escape'); await dialog().waitFor({ state: 'detached' }); };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // B1. Found: two patches in view, the add-on folded, 18+, «выключен», «Почему», installed, «Открыть на Nexus».
      await inspect('Prisma UI');
      await finder().getByRole('button', { name: 'Найти патчи на Nexus' }).waitFor();
      assert.match(await finder().locator('.ppn-description').innerText(), /какие моды требуют «Prisma UI» вместе с другими вашими модами/);
      await finder().getByRole('button', { name: 'Найти патчи на Nexus' }).click();
      await finder().getByText('Ищу на Nexus…').waitFor();
      await finder().locator('.ppn-summary').waitFor();
      assert.match(await finder().locator('.ppn-summary__main').innerText(), /Нашлось: 2 патча для пары/);
      assert.match(await finder().locator('.ppn-summary').innerText(), /Проверено 46 из 46 зависимых модов/);
      assert.equal(await finder().locator('.ppn-summary').getByText(/Из кэша/).count(), 0);
      const visible = finder().locator('.ppn-results > .ppn-candidate-list > .ppn-card');
      assert.equal(await visible.count(), 2);
      assert.equal(await visible.nth(0).locator('.ppn-card__title').innerText(), 'Prisma UI - Lifecast Patch');
      assert.match(await visible.nth(0).locator('.ppn-partners').innerText(), /Патч для «Prisma UI» \+ «Cinematic - Lifecast Prisma UI»/);
      assert.equal(await visible.nth(0).locator('.ppn-adult').count(), 0);
      await visible.nth(1).locator('.ppn-adult').waitFor();
      assert.match(await visible.nth(1).locator('.ppn-partners').innerText(), /«Bijin Warmaidens SE» \(выключен\)/);
      assert.equal(await finder().locator('details.ppn-other').count(), 1, 'no patch needs more mods in the demo: one group');
      const other = finder().locator('details.ppn-other');
      assert.equal(await other.evaluate(d => d.open), false, 'the add-on group is folded');
      assert.match(await other.locator(':scope > summary').innerText(), /Ещё моды, которые требуют оба мода \(дополнения и переводы\): 1/);
      await other.locator(':scope > summary').click();
      assert.match(await other.locator('.ppn-partners').innerText(), /^Требует «Prisma UI» \+ «SkyUI 6\.11»/);
      assert.match(await other.locator('.ppn-warning').innerText(), /Нужен ещё: Prisma Widgets Core — его нет в сборке/);
      await visible.nth(0).locator('.ppn-why summary').click();
      assert.match(await visible.nth(0).locator('.ppn-why ul').innerText(), /в названии: patch/);
      assert.match(await finder().locator('.ppn-installed').innerText(), /У вас уже стоят:\s*Cinematic - Lifecast Prisma UI/);
      await visible.nth(0).getByRole('button', { name: 'Открыть на Nexus' }).click();
      await page.waitForFunction(() => window.__opened.length > 0);
      assert.equal(await page.evaluate(() => window.__opened.at(-1)), 'https://www.nexusmods.com/skyrimspecialedition/mods/300201?tab=files');
      assert.equal(await finder().locator('.ppn-error').count(), 0);
      await shot(`01-inspector-found-${theme}`);
      checks.push(`${theme}: inspector «Prisma UI» — «Нашлось: 2 патча», add-on folded (missing shown), 18+, «выключен», «Почему», «У вас уже стоят», «Открыть на Nexus» opens the files tab`);

      // B2. Reopen: the cache answers («Из кэша»); «Обновить» asks Nexus again.
      await closeDialog();
      await inspect('Prisma UI');
      await finder().getByRole('button', { name: 'Найти патчи на Nexus' }).click();
      await finder().locator('.ppn-summary').getByText(/Из кэша, \d{2}\.\d{2}\.\d{4}/).waitFor();
      await finder().getByRole('button', { name: 'Обновить' }).click();
      await finder().locator('.ppn-summary').waitFor();
      assert.equal(await finder().locator('.ppn-summary').getByText(/Из кэша/).count(), 0, 'refresh is not from the cache');
      await closeDialog();
      checks.push(`${theme}: reopened — «Из кэша, дд.мм.гггг»; «Обновить» goes to Nexus again`);

      // B3. Framework, error, a mod without a Nexus page.
      await inspect('Unofficial Skyrim Special Edition Patch');
      await finder().getByRole('button', { name: 'Найти патчи на Nexus' }).click();
      await finder().locator('.ppn-note').getByText(/От этого мода зависят 6 120 модов на Nexus/).waitFor();
      assert.match(await finder().locator('.ppn-results').innerText(), /Зависимых модов на Nexus: 6\s120/);
      assert.equal(await finder().getByRole('button', { name: /Попробовать|Обновить/ }).count(), 0, 'framework: no retry');
      await shot(`02-inspector-framework-${theme}`);
      await closeDialog();
      await inspect('SkyUI 6.11');
      await finder().getByRole('button', { name: 'Найти патчи на Nexus' }).click();
      await finder().locator('.ppn-error-block').getByText('Nexus: лимит запросов — попробуйте позже').waitFor();
      await finder().getByRole('button', { name: 'Повторить' }).waitFor();
      await closeDialog();
      await inspect('S.L.A.C.K.');
      await dialog().locator('.vd-inspector-files').waitFor();
      assert.equal(await finder().count(), 0, 'no Nexus page, no finder');
      await closeDialog();
      checks.push(`${theme}: framework note, no retry button; error note + «Повторить»; no finder without a Nexus id`);

      // B4. Installer success screen: a plain Nexus archive → compact finder, state none.
      await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
      await page.getByRole('button', { name: 'Установить Moonlit Movement', exact: true }).click();
      await page.locator('.installer-modal').waitFor();
      await page.locator('.installer-modal').getByRole('button', { name: 'Установить', exact: true }).click();
      await page.locator('.install-success').waitFor({ timeout: 60000 });
      const compact = page.locator('.install-success .ppn-root--compact');
      assert.equal(await compact.locator('h3').innerText(), 'Патчи на Nexus для «Moonlit Movement»');
      assert.equal(await compact.locator('.ppn-description').count(), 0, 'compact: no long description');
      await compact.getByRole('button', { name: 'Найти патчи на Nexus' }).click();
      await compact.locator('.ppn-empty').getByText(/^Подходящих патчей для «Moonlit Movement» на Nexus не нашлось\.$/).waitFor();
      assert.match(await compact.innerText(), /Зависимых модов на Nexus: 2/);
      await shot(`03-installer-none-${theme}`);
      checks.push(`${theme}: installer success — compact «Патчи на Nexus для «Moonlit Movement»», state none («Зависимых модов на Nexus: 2»)`);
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
    await page.screenshot({ path: path.join(require('node:os').tmpdir(), 'dxmod-qa-v44-failure.png') }).catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
