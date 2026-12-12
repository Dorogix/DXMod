// «Безопасное обновление» part 2 «После обновления» in the mock (lead QA, 30.11.2026): Downloads → Northern Roads →
// «Заменить» (a risky plan, «Понимаю») → «Установить» → the success screen shows the panel: the mid-playthrough alert,
// «Пересобрать» (DynDOLOD card), the preflight state, the newest save (a removed plugin → bad, removed scripts → warn,
// clean → ok, no saves → none, an error), «Открыть проверку» / «Открыть «Сейвы»» leave the installer; a new mod
// («Moonlit Movement») and «Другое имя» show no panel; a narrow window; both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v55');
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
  const panel = () => page.getByTestId('au-root');
  const state = id => page.getByTestId(id).getAttribute('data-state');
  // The mock's answers for this run: the plan by archive name («risky»), the newest save and its diagnosis.
  const setup = async ({ plan = 'risky', saves = 'one', diag = 'bad' } = {}) => page.evaluate(async ({ plan, saves, diag }) => {
    const { api } = await import('/src/api');
    api.__orig = api.__orig || { plan: api.planModUpdate, list: api.listSaveInfos, diag: api.diagnoseSave };
    api.planModUpdate = plan === 'error' ? async () => { throw new Error('Архив не читается (проверка)'); }
      : (archive, id, session) => api.__orig.plan(`D:\\Downloads\\x-${plan}.7z`, id, session);
    const save = { file: 'D:\\Saves\\Save 12 - Лидия.ess', name: 'Save 12 - Лидия', time: new Date().toISOString(), sizeBytes: 1, character: 'Лидия', level: 31, location: null,
      number: 12, race: null, gameDate: null, screenshot: null, coSaveBytes: null, plugins: 300, health: 'ok', healthNote: null, hasBackup: false };
    api.listSaveInfos = saves === 'none' ? async () => [] : saves === 'error' ? async () => { throw new Error('Папка сохранений недоступна (проверка)'); } : async () => [save];
    const base = { file: save.file, sizeBytes: 1, papyrusBytes: 1, counts: {}, threadGroups: [], growth: null, problems: [] };
    api.diagnoseSave = async () => {
      await new Promise(r => setTimeout(r, 150));
      if (diag === 'bad') return { ...base, missingPlugins: ['Northern Roads - Extras.esp', 'Old Patch.esp'], undefinedScripts: [{ script: 'OldQuestScript', instances: 3 }] };
      if (diag === 'warn') return { ...base, missingPlugins: [], undefinedScripts: [{ script: 'OldEffect', instances: 1 }] };
      if (diag === 'other') return { ...base, missingPlugins: ['Old Patch.esp'], undefinedScripts: [] };
      return { ...base, missingPlugins: [], undefinedScripts: [] };
    };
  }, { plan, saves, diag });
  const openReplace = async () => {
    await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
    await page.getByRole('button', { name: /(Установить|Переустановить) Northern Roads$/ }).first().click();
    await modal().waitFor();
    await page.getByTestId('ud-root').waitFor();
    await page.waitForFunction(() => !['pending'].includes(document.querySelector('[data-testid="ud-root"]')?.getAttribute('data-risk') || 'pending'));
  };
  const installNow = async () => {
    const consent = page.getByTestId('ud-consent');
    if (await consent.count()) await consent.locator('input').check();
    await modal().getByRole('button', { name: 'Установить', exact: true }).click();
    await page.locator('.install-success').waitFor({ timeout: 60000 });
  };
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
  };
  try {
    for (const theme of ['light', 'dark']) {
      // P1. Risky replace → the panel: alert, «Пересобрать», preflight, the save loses a removed plugin (bad) and keeps removed scripts.
      await boot(theme);
      await setup({ plan: 'risky', diag: 'bad' });
      await openReplace();
      await installNow();
      await panel().waitFor();
      assert.match(await panel().innerText(), /После обновления «Northern Roads»/);
      await page.getByTestId('au-mid').waitFor();
      await page.getByTestId('au-regen').waitFor();
      await page.waitForFunction(() => ['ok', 'issues'].includes(document.querySelector('[data-testid="au-preflight"]')?.getAttribute('data-state') || ''), null, { timeout: 20000 });
      await page.waitForFunction(() => document.querySelector('[data-testid="au-save"]')?.getAttribute('data-state') === 'bad');
      const saveText = await page.getByTestId('au-save').innerText();
      assert.match(saveText, /использует плагины, которых больше нет: «Northern Roads - Extras\.esp»/);
      assert.match(saveText, /данные убранных скриптов: «OldQuestScript»/);
      assert.match(saveText, /не связанных с этим обновлением: «Old Patch\.esp»/);
      assert.doesNotMatch(saveText, /нужные ему плагины на месте/);
      await page.getByTestId('au-save').scrollIntoViewIfNeeded();
      await shot(`01-risky-${theme}`);
      checks.push(`${theme}: risky replace → «После обновления «Northern Roads»»: alert, «Пересобрать», preflight ${await state('au-preflight')}, save «bad» (removed plugin red, removed script, old missing apart)`);

      // P2. «Открыть «Сейвы»» leaves the installer for the «Сейвы» tab.
      await page.getByTestId('au-open-saves').click();
      await modal().waitFor({ state: 'detached' });
      await page.locator('.workspace-heading h1', { hasText: /Сейв|Сохранен/ }).waitFor();
      checks.push(`${theme}: «Открыть «Сейвы»» closes the installer and opens «Сейвы»`);

      // P3. A safe replace, a clean save → ok with the character; no alert.
      await boot(theme);
      await setup({ plan: 'safe', diag: 'ok' });
      await openReplace();
      await installNow();
      await page.waitForFunction(() => document.querySelector('[data-testid="au-save"]')?.getAttribute('data-state') === 'ok');
      assert.match(await page.getByTestId('au-save').innerText(), /Сохранение «Save 12 - Лидия» \(Лидия, ур\. 31\) — нужные ему плагины на месте/);
      assert.equal(await page.getByTestId('au-mid').count(), 0);
      checks.push(`${theme}: safe replace, clean save → «ok» with «(Лидия, ур. 31)», no alert`);

      // P4. «Открыть проверку» leaves for the preflight check.
      await page.getByTestId('au-open-preflight').click();
      await modal().waitFor({ state: 'detached' });
      checks.push(`${theme}: «Открыть проверку» closes the installer`);

      // P5. No saves → none; a failing save list → error, the rest still works.
      await boot(theme);
      await setup({ plan: 'safe', saves: 'none' });
      await openReplace();
      await installNow();
      await page.waitForFunction(() => document.querySelector('[data-testid="au-save"]')?.getAttribute('data-state') === 'none');
      assert.match(await page.getByTestId('au-save').innerText(), /Сохранений нет — проверять нечего/);
      assert.equal(await page.getByTestId('au-regen').count(), 0);
      await boot(theme);
      await setup({ plan: 'safe', saves: 'error' });
      await openReplace();
      await installNow();
      await page.waitForFunction(() => document.querySelector('[data-testid="au-save"]')?.getAttribute('data-state') === 'error');
      assert.match(await page.getByTestId('au-save').innerText(), /Папка сохранений недоступна \(проверка\)/);
      await page.waitForFunction(() => ['ok', 'issues'].includes(document.querySelector('[data-testid="au-preflight"]')?.getAttribute('data-state') || ''), null, { timeout: 20000 });
      checks.push(`${theme}: no saves → «none», no «Пересобрать» for a safe plan; a failing save list → «error», preflight still shown`);

      // P5b. Only a plugin the update didn't touch is missing → «warn», never «на месте»; no plan at all → no «было и раньше».
      await boot(theme);
      await setup({ plan: 'safe', diag: 'other' });
      await openReplace();
      await installNow();
      await page.waitForFunction(() => document.querySelector('[data-testid="au-save"]')?.getAttribute('data-state') === 'warn');
      let other = await page.getByTestId('au-save').innerText();
      assert.match(other, /не связанных с этим обновлением: «Old Patch\.esp»/);
      assert.doesNotMatch(other, /на месте/);
      await boot(theme);
      await setup({ plan: 'error', diag: 'bad' });
      await openReplace();
      await installNow();
      await page.waitForFunction(() => document.querySelector('[data-testid="au-save"]')?.getAttribute('data-state') === 'warn');
      other = await page.getByTestId('au-save').innerText();
      assert.match(other, /отчёт «Что изменится» не посчитан/);
      assert.match(other, /«Northern Roads - Extras\.esp», «Old Patch\.esp»/);
      assert.doesNotMatch(other, /на месте|было и раньше/);
      assert.match(other, /данные скриптов, которых нет в игре: «OldQuestScript» \(не видно, связано ли это с обновлением\)/);
      checks.push(`${theme}: an unrelated missing plugin → «warn» without «на месте»; no plan → all missing plugins, «отчёт … не посчитан»`);

      // P6. No panel for «Другое имя» and for a new mod.
      await boot(theme);
      await setup({ plan: 'safe' });
      await openReplace();
      await modal().getByRole('button', { name: 'Другое имя', exact: true }).click();
      await installNow();
      assert.equal(await panel().count(), 0);
      await boot(theme);
      await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
      await page.getByRole('button', { name: 'Установить Moonlit Movement', exact: true }).click();
      await modal().waitFor();
      await installNow();
      assert.equal(await panel().count(), 0);
      checks.push(`${theme}: «Другое имя» and a new mod → no «После обновления» panel`);

      // P7. A narrow window: nothing sideways in the panel, no text under 12 px.
      await boot(theme);
      await setup({ plan: 'risky', diag: 'warn' });
      await openReplace();
      await installNow();
      await page.waitForFunction(() => document.querySelector('[data-testid="au-save"]')?.getAttribute('data-state') === 'warn');
      await page.setViewportSize({ width: 1060, height: 800 });
      await panel().evaluate(el => el.scrollIntoView({ block: 'start' }));
      const narrow = await panel().evaluate(el => {
        const r = el.getBoundingClientRect(), all = [...el.querySelectorAll('*')];
        return { out: all.filter(e => e.getBoundingClientRect().right > r.right + 1).length, small: all.filter(e => e.children.length === 0 && e.textContent.trim() && parseFloat(getComputedStyle(e).fontSize) < 12).length };
      });
      assert.deepEqual(narrow, { out: 0, small: 0 });
      await shot(`02-narrow-warn-${theme}`);
      await page.setViewportSize({ width: 1600, height: 1000 });
      checks.push(`${theme}: removed scripts only → «warn»; 1060 px — nothing sideways, no text under 12 px`);
    }
    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop|\(проверка\)/.test(e));
    assert.deepEqual(ignorable, []);
    console.log(JSON.stringify({ ok: true, checks, errors: ignorable }, null, 1));
  } catch (e) {
    await shot('failed').catch(() => {});
    console.log(JSON.stringify({ ok: false, checks, errors, failure: String(e && e.stack || e) }, null, 1));
    process.exitCode = 1;
  } finally { await browser.close(); }
})();
