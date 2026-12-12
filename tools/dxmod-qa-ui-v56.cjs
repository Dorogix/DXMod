// «Безопасное обновление» part 3 «Обновление как было» in the mock (lead QA, 30.11.2026): the FOMOD wizard of an archive that
// replaces a mod ticks the options of last time («как в прошлый раз»), a renamed plugin is reported on its old place, two
// replaces make one batch, «Откатить все обновления…» shows what comes back and restores the snapshot (the batch closes);
// both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v56');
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
  // The Sakura FOMOD archive pretends to replace «SkyUI 6.11»; plans are «safe»; the newest save is clean.
  const setup = async () => page.evaluate(async () => {
    const { api } = await import('/src/api');
    const orig = api.__o3 = api.__o3 || { analyze: api.analyzeArchive, plan: api.planModUpdate };
    api.analyzeArchive = async p => { const a = await orig.analyze(p); return /Sakura/i.test(p) ? { ...a, existingMod: 'SkyUI 6.11', suggestedName: 'SkyUI 6.11' } : a; };
    api.planModUpdate = (archive, id, session) => orig.plan('D:\\Downloads\\x-safe.7z', id, session);
  });
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await setup();
  };
  const openDownload = async pattern => {
    await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
    await page.getByRole('button', { name: pattern }).first().click();
    await modal().waitFor();
  };
  const install = async () => {
    await modal().getByRole('button', { name: 'Установить', exact: true }).click();
    await page.locator('.install-success').waitFor({ timeout: 60000 });
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // B1. FOMOD replacing a mod: the first step ticks the option of last time with its marker.
      await openDownload(/Установить Sakura Combat/);
      await page.getByTestId('fomod-previous').first().waitFor();
      const marked = await page.getByTestId('fomod-previous').count();
      assert.ok(marked >= 1);
      const label = await page.getByTestId('fomod-previous').first().evaluate(el => el.closest('label')?.querySelector('input')?.checked);
      assert.equal(label, true);
      await shot(`01-previous-${theme}`);
      checks.push(`${theme}: FOMOD replacing «SkyUI 6.11» — the option of last time is ticked with «как в прошлый раз» (${marked})`);
      // walk the wizard to its end and install (the batch opens)
      for (let i = 0; i < 12; i++) {
        const next = modal().getByRole('button', { name: /^(Далее|К итогу)$/ });
        if (!(await next.count())) break;
        await next.click();
        await page.waitForTimeout(300);
      }
      await install();
      await page.getByTestId('au-root').getByTestId('au-batch').waitFor();
      assert.match(await page.getByTestId('au-root').getByTestId('au-batch').innerText(), /обновлён 1 мод: «SkyUI 6\.11»/);
      checks.push(`${theme}: after the replace the batch has 1 mod («SkyUI 6.11»)`);
      await modal().getByRole('button', { name: 'Закрыть', exact: true }).click();
      await modal().waitFor({ state: 'detached' });

      // B2. A second replace joins the batch; the renamed plugin is reported.
      await openDownload(/(Установить|Переустановить) Northern Roads$/);
      await page.getByTestId('ud-root').waitFor();
      await page.waitForFunction(() => document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') === 'safe');
      await install();
      await page.getByTestId('au-renames').waitFor();
      assert.match(await page.getByTestId('au-renames').innerText(), /«Northern Roads\.esp» стал «Northern Roads\.esl» — он встал на прежнее место/);
      const batchText = await page.getByTestId('au-root').getByTestId('au-batch').innerText();
      assert.match(batchText, /обновлено 2 мода: «SkyUI 6\.11», «Northern Roads»/);
      checks.push(`${theme}: the second replace joins the batch (2 mods); «.esp стал .esl — на прежнем месте»`);

      // B3. The installer is closed: the batch stays one click away in «Обновления модов» (Downloads), the confirm lists what
      // comes back and that rebuilt outputs stay new; «Вернуть» restores, the card goes, the batch is closed.
      await modal().getByRole('button', { name: 'Закрыть', exact: true }).click();
      await modal().waitFor({ state: 'detached' });
      const card = page.locator('.nexus-updates [data-testid="au-batch"]');
      await card.waitFor();
      assert.match(await card.innerText(), /обновлено 2 мода: «SkyUI 6\.11», «Northern Roads»/);
      await card.getByTestId('au-batch-undo').click();
      await card.locator('.au-confirm').waitFor();
      const confirm = await card.innerText();
      assert.match(confirm, /Вернуть сборку к состоянию на/);
      assert.match(confirm, /пересобранные после обновлений, останутся новыми/);
      assert.doesNotMatch(confirm, /Вернутся прежние версии: \n/);
      await card.scrollIntoViewIfNeeded();
      await shot(`02-batch-confirm-${theme}`);
      await card.getByTestId('au-batch-restore').click();
      await page.locator('.toast[role=status]').filter({ hasText: 'Сборка возвращена к состоянию перед обновлениями' }).waitFor();
      await card.waitFor({ state: 'detached' });
      const open = await page.evaluate(async () => (await import('/src/api')).api.getUpdateBatch());
      assert.equal(open, null);
      checks.push(`${theme}: closed installer → the batch card in «Обновления модов» → confirm (what comes back, outputs stay new) → «Вернуть» → toast, the card goes, getUpdateBatch() = null`);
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
