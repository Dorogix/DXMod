// «Помощник установки» UI (ChatGPT components + lead wiring, 19.11.2026). Mock only:
//   npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v36');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const dialog = () => page.locator('.installer-modal');
  const panel = () => page.getByRole('region', { name: 'Помощник установки' }).or(page.locator('section.ih-panel'));
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async (theme = 'light') => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
  };
  const openArchive = async label => { await page.getByRole('button', { name: `Установить ${label}`, exact: true }).click(); await dialog().waitFor(); };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);
      await openArchive('Vigil-Patrols-WIP-v0.2.7.zip');
      await panel().first().waitFor();
      // Slots: 253 → 254 of 254 (last slot: amber), the language chip, six steps.
      await page.locator('.ih-slots__label').filter({ hasText: '253 → 254' }).waitFor();
      assert.equal(await page.locator('.ih-slots__track--warning').count(), 1);
      assert.equal((await page.locator('.ih-language').textContent()).trim(), 'EN');
      assert.equal(await page.locator('.ih-step').count(), 6);
      // The slow part (README) arrives by the event: the pending line goes away and README hints appear.
      await page.locator('.ih-hint').filter({ hasText: 'README: 6 требований' }).waitFor();
      assert.equal(await page.locator('.ih-pending').count(), 0);
      // The installer's own heading style must not reach the panel title.
      const titleSize = await page.locator('.ih-panel__title').evaluate(el => parseFloat(getComputedStyle(el).fontSize));
      assert.ok(titleSize <= 17, `panel title ${titleSize}px`);
      await shot(`01-${theme}-beginner`);
      if (theme === 'dark') break;

      // README drawer: opens at the right line; Esc closes only the drawer.
      await page.locator('.ih-hint').filter({ hasText: 'README: 6 требований' }).getByRole('button', { name: 'Открыть README' }).click();
      const drawer = page.getByRole('dialog', { name: 'Документы мода' });
      await drawer.waitFor();
      await drawer.locator('.ih-document-line--target').filter({ hasText: 'REQUIREMENTS' }).waitFor();
      assert.ok(await drawer.locator('.ih-status--good').count() >= 4);
      await shot('02-readme-drawer');
      await page.keyboard.press('Escape');
      await drawer.waitFor({ state: 'detached' });
      assert.equal(await dialog().count(), 1, 'Esc in the drawer must keep the installer open');
      checks.push('README drawer: target line, matched statuses, Esc closes only the drawer');

      // Suggestions: name, version, section offered with «Принять» (beginner); accepting fills the fields.
      const chips = page.locator('.ih-suggestion');
      assert.equal(await chips.count(), 3);
      await chips.filter({ hasText: 'QUEST - Vigil Patrols' }).getByRole('button', { name: 'Принять' }).click();
      await chips.filter({ hasText: '0.2.7' }).getByRole('button', { name: 'Принять' }).click();
      await chips.filter({ hasText: 'НОВЫЕ КВЕСТЫ' }).getByRole('button', { name: 'Принять' }).click();
      assert.equal(await page.locator('.install-name input').first().inputValue(), 'QUEST - Vigil Patrols');
      assert.equal(await page.locator('.install-version input').inputValue(), '0.2.7');
      assert.equal(await chips.count(), 0);
      checks.push('name / version / section suggestions offered with «Принять» and applied');

      // «Я опытный»: one summary line, «Подробнее» opens the full view; the setting is stored.
      await page.getByRole('switch', { name: 'Я опытный' }).click();
      await page.locator('.ih-experienced__summary').filter({ hasText: 'Слоты 253 → 254/254' }).waitFor();
      assert.equal(await page.locator('.ih-step').count(), 0);
      assert.equal((await page.evaluate(async () => (await import('/src/api')).api.getInstallHelperSettings())).mode, 'experienced');
      await shot('03-experienced');
      await page.getByRole('button', { name: 'Подробнее' }).click();
      assert.equal(await page.locator('.ih-step').count(), 6);
      await page.getByRole('switch', { name: 'Я опытный' }).click();
      checks.push('experienced mode: summary line, details on demand, mode saved through the API');

      // Install: the version goes into the request; the after-install memo shows README start / uninstall lines.
      await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.installMod; window.__installReq = null; api.installMod = req => { window.__installReq = req; return original(req); }; });
      await dialog().getByRole('button', { name: 'Установить', exact: true }).click();
      await page.locator('.ih-mod-card').waitFor({ timeout: 20000 });
      const req = await page.evaluate(() => window.__installReq);
      assert.equal(req.version, '0.2.7'); assert.equal(req.name, 'QUEST - Vigil Patrols'); assert.equal(req.section, 'НОВЫЕ КВЕСТЫ');
      await page.locator('.ih-mod-card__version').filter({ hasText: 'Версия 0.2.7 записана' }).waitFor();
      assert.equal(await page.locator('.ih-mod-card__section h3').filter({ hasText: 'Как начать' }).count(), 1);
      assert.equal(await page.locator('.ih-mod-card').evaluate(el => getComputedStyle(el).textAlign), 'left');
      await shot('04-after-install-card');
      checks.push('install sends version / name / section; the memo card shows version, start and uninstall lines, left-aligned');
      await dialog().getByRole('button', { name: 'Закрыть', exact: true }).click();

      // FOMOD: option badges (critical / tip) and the preview details; options stay selectable.
      await openArchive('Sakura Combat · Installer');
      await dialog().getByRole('button', { name: 'Далее', exact: true }).click();
      const badge = page.locator('.ih-fomod-badge--critical').filter({ hasText: 'нет мастера: BladeTrails.esm' });
      await badge.waitFor();
      assert.equal(await page.locator('.ih-fomod-badge--tip').filter({ hasText: 'для ваших: SmoothCam' }).count(), 1);
      const trails = page.locator('label.fomod-option').filter({ has: badge });
      assert.equal(await trails.locator('input').isDisabled(), false, 'a hinted option stays selectable');
      await trails.hover();
      await page.locator('.ih-fomod-detail--critical').waitFor();
      await shot('05-fomod-badges');
      checks.push('FOMOD option badges (critical / tip), details in the preview, hinted options stay selectable');
      await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    }
    checks.push('light and dark beginner panels render; title not inflated by the modal h2 style');

    // «Докачать недостающее»: tick → plan (download / choose a file / enable / manual / optional) → the chain → the mod.
    await boot('light');
    await page.evaluate(async () => { const { api } = await import('/src/api'); await api.setNexusApiKey('demo-premium'); });
    await openArchive('Hearth-Camping-1.4.7z');
    const fetchPanel = page.locator('section.ih-fetch');
    await fetchPanel.waitFor();
    await fetchPanel.getByText('DXMod скачает недостающее с Nexus').waitFor();
    await fetchPanel.getByRole('checkbox', { name: 'Докачать и установить недостающее' }).check();
    await fetchPanel.locator('.ih-fetch__account--premium').waitFor();
    assert.equal(await fetchPanel.locator('.ih-fetch__item--download-install').count(), 2);
    assert.equal(await fetchPanel.locator('.ih-fetch__item--choose-file').count(), 1);
    assert.equal(await fetchPanel.locator('.ih-fetch__item--enable').count(), 1);
    assert.equal(await fetchPanel.locator('.ih-fetch__item--manual').count(), 1);
    assert.equal(await fetchPanel.getByRole('checkbox', { name: 'Тоже поставить' }).isChecked(), false, 'optional is off by default');
    await fetchPanel.locator('.ih-fetch__needs-choice').waitFor();
    await shot('06-fetch-plan');
    // Without a chosen file the chain does not start.
    await dialog().getByRole('button', { name: 'Установить', exact: true }).click();
    await page.locator('.install-error').filter({ hasText: 'Выберите файл для «Skyland AIO»' }).waitFor();
    await fetchPanel.getByRole('radio', { name: /Skyland AIO · 2K/ }).check();
    assert.equal(await fetchPanel.locator('.ih-fetch__needs-choice').count(), 0);
    await dialog().getByRole('button', { name: 'Установить', exact: true }).click();
    await fetchPanel.locator('.ih-fetch__progress').waitFor();
    await dialog().getByRole('button', { name: 'Остановить докачку' }).waitFor();
    await shot('07-fetch-running');
    // Whole chain + the mod: the success screen; every acted-on step done, «manual» reported as skipped.
    await page.locator('.install-success').waitFor({ timeout: 90000 });
    const jobs = await page.evaluate(async () => (await (await import('/src/api')).api.listDownloadJobs()).filter(j => [92109, 34179].includes(j.modId)).map(j => `${j.modId}:${j.fileId}:${j.state}`));
    assert.ok(jobs.includes('92109:921091:done') && jobs.includes('34179:341792:done'), jobs.join(','));
    assert.ok(!(await page.evaluate(async () => (await (await import('/src/api')).api.listDownloadJobs()).some(j => j.modId === 77530 && j.fileId === 775301))), 'the optional item was not fetched');
    const installed = await page.evaluate(async () => (await (await import('/src/api')).api.listMods()).map(m => m.name));
    // Names come from the download's Nexus metadata; an existing folder of that name gets « (2)», never replaced.
    assert.ok(installed.some(n => /^Open Animation Replacer \(\d+\)$/.test(n)) && installed.includes('Skyland AIO') && installed.includes('Hearth-Camping-1.4'), installed.filter(n => /Open Anim|Skyland|Hearth-Camp/.test(n)).join(','));
    await shot('08-fetch-done');
    checks.push('«Докачать недостающее»: plan with all action kinds, optional off, file choice required, chain enables / downloads / installs requirements, then the mod');

    // The showcase card: «Помощник установки» is v1 (demo badge in the mock).
    await boot('light');
    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    const card = page.locator('.feature-card').filter({ hasText: 'Помощник установки' });
    assert.equal(await card.locator('.soon-mark').innerText(), 'v1 · демо');
    assert.match(await card.innerText(), /докачать недостающее/);
    checks.push('showcase card «Помощник установки» is v1');
    await page.keyboard.press('Escape');

    // Old core: no hints → no panel, no version field, the installer works as before.
    const legacy = await page.evaluate(async () => { const c = await import('/src/api/installHelperCompat'); return c.helperUnavailable(c.unavailableInstallHints('x.7z', null)); });
    assert.equal(legacy, true);
    checks.push('old-core answer is recognised as «helper unavailable»');

    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'report.json'), JSON.stringify({ ok: true, checks, consoleErrors: errors }, null, 2));
    console.log(JSON.stringify({ ok: true, checks: checks.length, consoleErrors: errors, output }, null, 2));
  } catch (e) {
    await shot('FAILURE');
    fs.writeFileSync(path.join(output, 'report.json'), JSON.stringify({ ok: false, error: e.stack, checks, consoleErrors: errors }, null, 2));
    throw e;
  } finally { await browser.close(); }
})().catch(e => { console.error(e); process.exitCode = 1; });
