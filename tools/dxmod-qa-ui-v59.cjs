// MO2 parity part 3, stage 1 in the mock (lead QA, 01.12.2026): Nexus marks and a mod's colour. Badges «одобрен» /
// «отслеживается», the mod menu's Nexus items by state (only for a mod with a Nexus number), «Одобрить» refused by Nexus →
// the reasons window, «Не буду одобрять» (local), un-tracking, «Ещё ▾» → «Сверить с Nexus», logged out → «Войдите в Nexus»,
// «Цвет…» for one mod and for a selection of two; both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v59');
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
  const modRow = name => page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: name }) }).first();
  const findMod = async text => { await page.getByLabel('Поиск по модам').fill(text); await page.waitForTimeout(250); await modRow(text).waitFor(); };
  const menuOf = async name => { await modRow(name).click({ button: 'right', position: { x: 200, y: 20 } }); await page.getByRole('menu').waitFor(); return page.getByRole('menuitem').allInnerTexts(); };
  const item = name => page.getByRole('menuitem', { name, exact: true });
  const byName = async name => (await call('listMods')).find(m => m.name === name);
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.mod-row').first().waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
  };
  const PRISMA = 'Cinematic - Lifecast Prisma UI', STAMINA = 'БЕСКОНЕЧНАЯ СТАМИНА';
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // T1. Logged out: the request is refused with «Войдите в Nexus»; «Не буду одобрять» needs no key.
      await findMod(STAMINA);
      const loggedOut = await menuOf(STAMINA);
      assert.ok(loggedOut.includes('Одобрить на Nexus') && loggedOut.includes('Не буду одобрять') && loggedOut.includes('Отслеживать на Nexus'), loggedOut.join(' | '));
      await item('Отслеживать на Nexus').click();
      await toast(/Аккаунт Nexus не подключён/);
      checks.push(`${theme}: logged out — the Nexus items are there, a request answers «Аккаунт Nexus не подключён»`);

      // T2. Logged in: «Одобрить» refused by Nexus → the reasons window; «Не буду одобрять» → the item goes.
      await call('setNexusApiKey', 'demo-free');
      await menuOf(STAMINA);
      await item('Одобрить на Nexus').click();
      await page.getByTestId('nexus-result').waitFor();
      assert.match(await page.getByTestId('nexus-result').innerText(), /не вышло: 1[\s\S]*БЕСКОНЕЧНАЯ СТАМИНА — Nexus: вы ещё не скачивали этот мод с этого аккаунта/);
      if (theme === 'light') await shot('01-nexus-refused-light');
      await page.getByTestId('nexus-result').getByRole('button', { name: 'Понятно' }).click();
      await page.getByTestId('nexus-result').waitFor({ state: 'detached' });
      await menuOf(STAMINA);
      await item('Не буду одобрять').click();
      await toast(/Отмечено «не буду одобрять»: 1/);
      assert.equal((await byName(STAMINA)).endorsed, 'never');
      const afterNever = await menuOf(STAMINA);
      assert.ok(afterNever.includes('Одобрить на Nexus') && !afterNever.includes('Не буду одобрять'), afterNever.join(' | '));
      await page.keyboard.press('Escape');
      checks.push(`${theme}: «Одобрить» refused by Nexus → the window names the mod and the reason; «Не буду одобрять» is local, the item goes`);

      // T3. A mod endorsed and tracked: both badges, the opposite items; «Перестать отслеживать» → the bell goes.
      await findMod(PRISMA);
      await modRow(PRISMA).getByLabel('Одобрен на Nexus').waitFor();
      await modRow(PRISMA).getByLabel('Отслеживается на Nexus').waitFor();
      const marked = await menuOf(PRISMA);
      assert.ok(marked.includes('Убрать одобрение на Nexus') && marked.includes('Перестать отслеживать на Nexus') && !marked.includes('Не буду одобрять'), marked.join(' | '));
      if (theme === 'dark') await shot('02-nexus-menu-dark');
      await item('Перестать отслеживать на Nexus').click();
      await toast(/Больше не отслеживается: 1/);
      await modRow(PRISMA).getByLabel('Отслеживается на Nexus').waitFor({ state: 'detached' });
      assert.equal((await byName(PRISMA)).tracked, false);
      // A request only where the mark changes (MO2): «Одобрить» on an endorsed mod sends nothing — «уже так: 1».
      const again = await call('setNexusMark', [(await byName(PRISMA)).id], 'endorse');
      assert.equal(again.unchanged, 1);
      assert.match(again.message, /уже так: 1/);
      checks.push(`${theme}: endorsed + tracked badges, «Убрать одобрение» / «Перестать отслеживать» offered, un-tracking removes the bell`);

      // T4. «Ещё ▾» → «Сверить с Nexus»: marks follow the Nexus lists (tracked again? no — Nexus forgot it; endorsed stays).
      await page.getByRole('button', { name: 'Ещё ▾' }).click();
      await item('Сверить с Nexus').click();
      await toast(/Сверено с Nexus: одобрено 1, отслеживается 0/);
      assert.equal((await byName(PRISMA)).endorsed, 'yes');
      assert.equal((await byName(STAMINA)).endorsed, 'never');
      checks.push(`${theme}: «Сверить с Nexus» — the lists win, a local «не буду» stays`);

      // T5. A mod without a Nexus number: no Nexus items.
      const plain = (await call('listMods')).find(m => !m.isSeparator && !m.nexusId && !m.backupOf && !/^(DLC|Creation Club|Unmanaged): /.test(m.name) && m.displayName.length > 3);
      await findMod(plain.displayName);
      const plainMenu = await menuOf(plain.displayName);
      assert.ok(!plainMenu.some(l => /Nexus|одобрять/.test(l)), plainMenu.join(' | '));
      assert.ok(plainMenu.includes('Цвет…'));

      // T6. «Цвет…» for one mod → the dot; for a selection of two → «Для всех выбранных модов: 2».
      await item('Цвет…').click();
      const colour = page.getByRole('dialog').filter({ hasText: 'Цвет мода' });
      await colour.getByRole('button', { name: 'Голубой' }).click();
      await colour.getByRole('button', { name: 'Применить' }).click();
      await toast(/Цвет мода изменён/);
      await modRow(plain.displayName).getByLabel('Свой цвет мода').waitFor();
      assert.equal((await byName(plain.name)).color, '#64a9dc');
      await page.getByLabel('Поиск по модам').fill('Race Compatibility');
      await page.waitForTimeout(250);
      const rows = page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: 'Race Compatibility' }) });
      await rows.nth(1).waitFor();
      const names = [await rows.nth(0).locator('.mod-name').innerText(), await rows.nth(1).locator('.mod-name').innerText()].map(s => s.trim());
      await rows.nth(0).click({ position: { x: 200, y: 20 } });
      await rows.nth(1).click({ position: { x: 200, y: 20 }, modifiers: ['Control'] });
      await rows.nth(1).click({ button: 'right', position: { x: 200, y: 20 } });
      await item('Цвет…').click();
      const many = page.getByRole('dialog').filter({ hasText: 'Цвет мода' });
      assert.match(await many.innerText(), /Для всех выбранных модов: 2/);
      await many.getByRole('button', { name: 'Бирюзовый' }).click();
      if (theme === 'light') await shot('03-mod-colour-light');
      await many.getByRole('button', { name: 'Применить' }).click();
      await toast(/Цвет изменён у 2 модов/);
      const colours = (await call('listMods')).filter(m => names.includes(m.displayName)).map(m => m.color);
      assert.deepEqual(colours, ['#55b9ae', '#55b9ae']);
      checks.push(`${theme}: a mod without a Nexus number has no Nexus items; «Цвет…» for one mod (dot in the row) and for 2 selected`);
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
