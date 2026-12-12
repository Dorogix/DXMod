// Run against the separate mock server: cd app && npx vite --port 1421 --strictPort
// node tools/dxmod-qa-ui-v24.cjs. Never starts Tauri or touches the REAL window on 1420.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v24');
fs.mkdirSync(output, { recursive: true });
const checks = [], errors = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1200 }, reducedMotion: 'reduce', timezoneId: 'Europe/Kyiv' });
  const page = await context.newPage(); page.setDefaultTimeout(12000);
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', entry => { if (entry.type() === 'error') errors.push(entry.text()); });
  const screen = page.getByRole('region', { name: 'Сейвы', exact: true });
  const editor = page.getByTestId('save-level-editor'), plan = page.getByTestId('save-level-plan');
  const target = editor.getByRole('spinbutton', { name: 'Желаемый уровень', exact: true });
  const apply = editor.getByRole('button', { name: 'Создать сейв с повышением', exact: true });
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const countCalls = method => page.evaluate(method => window.__levelCalls.filter(row => row.method === method).length, method);
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const measure = async label => {
    const result = await page.evaluate(() => {
      const roots = [...document.querySelectorAll('.sv-screen,.sv-level-editor,.sv-level-success')];
      const text = roots.flatMap(root => [...root.querySelectorAll('p,b,small,code,button,span,label,h3,h4,input')]).filter(el => el.getClientRects().length && (el.textContent.trim() || el.tagName === 'INPUT'));
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, minFont: Math.min(...text.map(el => parseFloat(getComputedStyle(el).fontSize))), overflow: roots.filter(root => root.scrollWidth > root.clientWidth + 2).map(root => root.className) };
    });
    layouts.push({ label, ...result }); assert(result.documentWidth <= result.width, `${label}: document overflow`); assert(result.minFont >= 12, `${label}: font ${result.minFont}`); assert.deepEqual(result.overflow, [], `${label}: overflow`);
  };
  const boot = async (query = '', theme = 'light', waitForScan = true) => {
    await page.goto(`http://127.0.0.1:1421/${query}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.mod-row').first().waitFor();
    await page.evaluate(async () => {
      const { api, apiMode } = await import('/src/api'); if (apiMode !== 'mock') throw new Error('QA requires mock mode'); window.__levelCalls = [];
      for (const method of ['planLevelUp', 'applyLevelUp', 'openFolder', 'listSaveInfos']) {
        const original = api[method]; api[method] = (...args) => { window.__levelCalls.push({ method, args }); return original(...args); };
      }
    });
    await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name: 'Сейвы', exact: true }).click();
    await page.locator('.sv-card').first().waitFor();
    if (waitForScan) await page.waitForFunction(() => document.querySelectorAll('.sv-card[data-health="unknown"]').length === 0);
  };
  const open = async (number = 41) => { await screen.getByRole('button', { name: `Диагностика Save${number}`, exact: true }).click(); await editor.waitFor(); };
  const setTarget = async (value, xp) => { await target.fill(String(value)); await page.waitForFunction(xp => document.querySelector('.sv-level-xp strong')?.textContent === `+${xp.toLocaleString('ru-RU')} опыта`, xp); };
  try {
    // Since b9ed85d (live-test fix, 17.11) the mock has 42 saves: a legacy «Save42_…_DXModLv5» copy of Save41 (same header
    // number 41) is the newest row, so Save41 is found by name (as v25 does), and new copies are named in the game's own
    // format «Save43_<fields>.ess» without the old «_DXModLv5» suffix. The carry-weight line left the plan in ab2fd91
    // («honest level-up texts», mock aligned with the core); v25 checks the four current plan lines.
    await boot(); const originalRows = await call('listSaveInfos'), source = originalRows.find(row => row.name === 'Save41');
    assert.equal(originalRows.length, 42);
    const beforeDiagnosis = await call('diagnoseSave', source.file);
    await open(); await plan.waitFor(); assert.equal(await target.inputValue(), '3');
    assert.equal(await editor.getByRole('button', { name: 'Уменьшить уровень', exact: true }).isDisabled(), true);
    await setTarget(5, 450);
    assert.equal(await page.getByTestId('save-level-current').innerText(), 'ур. 2 · опыт 103 из 125');
    assert.match(await plan.innerText(), /553 опыта/); assert.match(await plan.innerText(), /3 повышения: 3 выбора характеристики.*3 очка перков/s);
    assert.match(await plan.locator('.sv-level-filename code').innerText(), /^Save43_.*\.ess$/); assert.doesNotMatch(await plan.innerText(), /DXModLv/);
    assert.match(await plan.innerText(), /После повышений сохранитесь в новую ячейку\./);
    for (const text of ['DXMod не меняет ваш сейв.', 'Tab → Навыки', 'Потом сохранитесь в новую ячейку.']) assert((await editor.innerText()).includes(text));
    assert.equal(await apply.isEnabled(), true); assert.equal(await countCalls('applyLevelUp'), 0);
    await measure('plan light'); await editor.scrollIntoViewIfNeeded(); await shot('01-editor-plan');
    const preview = await call('planLevelUp', source.file, 5);
    assert.deepEqual({ currentLevel: preview.currentLevel, currentXp: preview.currentXp, threshold: preview.threshold, targetLevel: preview.targetLevel, xpToAdd: preview.xpToAdd, newXp: preview.newXp, levelUps: preview.levelUps, blocked: preview.blocked }, { currentLevel: 2, currentXp: 103, threshold: 125, targetLevel: 5, xpToAdd: 450, newXp: 553, levelUps: 3, blocked: null });
    checks.push('Save41 exact 2/103/125 → target 5, +450, new XP 553; live plan, game-format Save43 filename, vanilla attribute/perk instructions');

    await editor.getByRole('button', { name: 'Увеличить уровень', exact: true }).click(); await page.waitForFunction(() => document.querySelector('.sv-level-xp strong')?.textContent === '+650 опыта');
    await editor.getByRole('button', { name: 'Уменьшить уровень', exact: true }).click(); await plan.waitFor();
    for (const invalid of ['2', '82', '4.5', '']) { await target.fill(invalid); assert.equal(await apply.isDisabled(), true); assert.match(await editor.getByRole('alert').innerText(), /Выберите целый уровень/); }
    await setTarget(81, 86900); assert.equal(await editor.getByRole('button', { name: 'Увеличить уровень', exact: true }).isDisabled(), true);
    await setTarget(5, 450);
    await apply.dblclick(); const success = page.getByTestId('save-level-success'); await success.waitFor();
    assert.equal(await countCalls('applyLevelUp'), 1);
    const applied = await page.evaluate(() => window.__levelCalls.find(row => row.method === 'applyLevelUp').args); assert.deepEqual(applied, [source.file, 5]);
    const afterRows = await call('listSaveInfos'), created = afterRows.find(row => !originalRows.some(old => old.file === row.file));
    assert.equal(afterRows.length, 43); assert(created); assert.equal(created.level, 2); assert.equal(created.hasBackup, false);
    assert.equal(created.coSaveBytes, source.coSaveBytes); assert.equal(created.sizeBytes, source.sizeBytes);
    assert.deepEqual(afterRows.find(row => row.file === source.file), source); assert.deepEqual(await call('diagnoseSave', source.file), beforeDiagnosis);
    assert.equal((await call('planLevelUp', created.file, 3)).currentXp, 553); assert.equal((await call('planLevelUp', source.file, 3)).currentXp, 103);
    const selected = page.locator('.sv-card[data-selected="true"]'); assert.equal(await selected.count(), 1); assert.equal(await selected.getAttribute('data-save'), created.name);
    assert.equal(await selected.locator('button').getAttribute('aria-current'), 'true'); assert.equal(await page.locator('.sv-card').first().getAttribute('data-save'), created.name);
    await success.getByRole('button', { name: 'Открыть папку сейвов', exact: true }).click(); assert.deepEqual(await page.evaluate(() => window.__levelCalls.find(row => row.method === 'openFolder').args), ['saves']);
    await page.getByRole('button', { name: 'Скрыть уведомление', exact: true }).click();
    await measure('success light'); await shot('03-success-new-save');
    checks.push('stepper/min/max/invalid input; one write on double click, exact arguments; copy added and selected in grid; source and diagnosis unchanged, level remains 2, copied co-save metadata; folder action');

    await boot(); await open(40); await page.getByTestId('save-level-blocked').waitFor();
    assert.match(await page.getByTestId('save-level-blocked').innerText(), /сжат/); assert.equal(await apply.isDisabled(), true); assert.equal(await countCalls('applyLevelUp'), 0);
    await measure('compressed save'); await editor.scrollIntoViewIfNeeded(); await shot('02-blocked-compressed');
    const compressed = (await call('listSaveInfos')).find(row => row.number === 40);
    const rejected = await page.evaluate(async file => { try { await (await import('/src/api')).api.applyLevelUp(file, 5); return ''; } catch (error) { return error.message; } }, compressed.file);
    assert.match(rejected, /сжат/); assert.equal((await call('listSaveInfos')).length, 42);
    checks.push('compressed Save40 explains refusal and disables creation; mock apply also refuses without adding a save');

    await boot('', 'dark'); await open(); await setTarget(5, 450); await measure('plan dark'); await editor.scrollIntoViewIfNeeded(); await shot('04-editor-dark');
    await page.setViewportSize({ width: 1280, height: 800 }); await measure('compact editor'); await editor.scrollIntoViewIfNeeded(); await shot('05-editor-compact');
    await apply.click(); await page.getByTestId('save-level-success').waitFor(); await measure('compact success'); await shot('06-success-compact');
    await page.setViewportSize({ width: 1600, height: 1200 });
    checks.push('light/dark and 1280×800 layouts, 12px minimum, no document/editor overflow');

    for (const command of ['plan_level_up', 'apply_level_up']) {
      await boot(`?saveMissing=${command}`); await open();
      if (command === 'apply_level_up') { await setTarget(5, 450); await apply.click(); }
      await page.getByTestId('save-level-unavailable').waitFor(); assert.match(await editor.innerText(), /окно и ядро DXMod разных версий/); assert.equal(await apply.isDisabled(), true);
      assert.equal((await call('listSaveInfos')).length, 42); assert.equal(await page.getByTestId('save-level-success').count(), 0);
      await page.locator('.sv-counts').waitFor(); // The save doctor remains usable.
      if (command === 'plan_level_up') await shot('07-old-core-fallback');
    }
    for (const command of ['plan_level_up', 'apply_level_up']) {
      await boot(`?saveError=${command}`); await open();
      if (command === 'apply_level_up') { await setTarget(5, 450); await apply.click(); }
      await editor.getByRole('alert').waitFor(); assert.match(await editor.getByRole('alert').innerText(), /доступ к файлу закрыт/); assert.equal(await apply.isDisabled(), true);
      assert.equal(await page.getByTestId('save-level-unavailable').count(), 0); assert.equal((await call('listSaveInfos')).length, 42);
    }
    checks.push('plan/apply missing-command fallback leaves doctor usable and writes no save; operational errors remain errors with a retry');

    await boot(); await open(); await setTarget(4, 275);
    await page.evaluate(async () => {
      const { api } = await import('/src/api'); const original = api.planLevelUp;
      api.planLevelUp = async (...args) => { const result = await original(...args); if (args[1] === 5) { await new Promise(resolve => setTimeout(resolve, 750)); window.__staleReturned = true; } return result; };
    });
    await target.fill('5'); await page.waitForFunction(() => window.__levelCalls.some(row => row.method === 'planLevelUp' && row.args[1] === 5));
    await target.fill('6'); assert.equal(await apply.isDisabled(), true); await page.waitForFunction(() => document.querySelector('.sv-level-xp strong')?.textContent === '+650 опыта');
    await page.waitForFunction(() => window.__staleReturned === true); assert.match(await plan.innerText(), /\+650 опыта/); assert.equal(await target.inputValue(), '6');
    // The preview is checked again before writing; a new blocker must stop creation.
    await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.planLevelUp; api.planLevelUp = async (...args) => ({ ...await original(...args), blocked: 'Игра запущена. Закройте Skyrim.' }); });
    await apply.click(); await page.getByTestId('save-level-blocked').waitFor(); assert.equal(await countCalls('applyLevelUp'), 0); assert.equal(await apply.isDisabled(), true);
    checks.push('late stale plans ignored, changing target disables write immediately; fresh plan detects a game-start blocker before apply');

    await boot(); await open(); await setTarget(5, 450);
    await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.planLevelUp; api.planLevelUp = async (...args) => { const result = await original(...args); return { ...result, warnings: [...result.warnings, 'Сейв изменился после проверки.'] }; }; });
    await apply.click(); await editor.getByRole('alert').waitFor(); assert.match(await editor.getByRole('alert').innerText(), /План изменился/); assert.equal(await countCalls('applyLevelUp'), 0);
    await editor.getByRole('button', { name: 'Пересчитать план', exact: true }).click(); await page.waitForFunction(() => !document.querySelector('.sv-level-editor .sv-error') && document.querySelector('.sv-level-plan'));
    await apply.click(); await page.getByTestId('save-level-success').waitFor(); assert.equal(await countCalls('applyLevelUp'), 1);
    checks.push('changed plan/warnings require a visible refreshed preview before creation');

    await boot('?saveScan=slow', 'light', false); await open(); await setTarget(5, 450); await apply.click(); await page.getByTestId('save-level-success').waitFor();
    assert.equal(await page.locator('.sv-card').count(), 43);
    await page.waitForFunction(() => document.querySelectorAll('.sv-card[data-health="unknown"]').length === 0);
    checks.push('creating a copy during the background scan still scans every one of the 43 saves');

    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); const calls = [];
      window.__TAURI_INTERNALS__ = { invoke: async (cmd, args) => { calls.push({ cmd, args }); return {}; } };
      try { await tauri.planLevelUp('sample.ess', 5); await tauri.applyLevelUp('sample.ess', 5); } finally { delete window.__TAURI_INTERNALS__; }
      return calls;
    });
    assert.deepEqual(adapter, [{ cmd: 'plan_level_up', args: { file: 'sample.ess', targetLevel: 5 } }, { cmd: 'apply_level_up', args: { file: 'sample.ess', targetLevel: 5 } }]);
    checks.push('Tauri exact plan_level_up/apply_level_up names and {file, targetLevel} payloads');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, layouts, errors, adapter }, null, 2));
    console.log(JSON.stringify({ passed: true, checks, screenshots: output }, null, 2));
  } catch (error) {
    await shot('FAILED').catch(() => {}); fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, layouts, errors, failure: String(error) }, null, 2)); throw error;
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
