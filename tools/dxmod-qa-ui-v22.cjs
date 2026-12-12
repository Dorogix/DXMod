// Run a separate mock server: cd app && npx vite --port 1421 --strictPort
// node tools/dxmod-qa-ui-v22.cjs. Never starts Tauri or accesses port 1420.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v22');
fs.mkdirSync(output, { recursive: true });
const checks = [], errors = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, reducedMotion: 'reduce', timezoneId: 'Europe/Kyiv' });
  const page = await context.newPage();
  page.setDefaultTimeout(12000);
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', entry => { if (entry.type() === 'error') errors.push(entry.text()); });
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const nav = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const dialog = page.getByRole('dialog');
  const screen = page.getByRole('region', { name: 'Охотник на вылеты', exact: true });
  const camera = 'SkyrimSE.exe+02B789A';
  const group = signature => page.locator('.ch-group').filter({ has: page.getByText(signature, { exact: true }) });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const measure = async label => {
    const result = await page.evaluate(() => {
      const roots = [...document.querySelectorAll('.ch-screen,.ch-dialog,.ch-stage-chip')];
      const text = roots.flatMap(root => [...root.querySelectorAll('p,b,small,code,button,span,summary,select,legend,label,time')]).filter(el => el.getClientRects().length && el.textContent.trim());
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth,
        minFont: Math.min(...text.map(el => parseFloat(getComputedStyle(el).fontSize))),
        rootOverflow: roots.filter(root => root.scrollWidth > root.clientWidth + 2).map(root => root.className) };
    });
    layouts.push({ label, ...result });
    assert(result.documentWidth <= result.width, `${label}: page overflow`);
    assert(result.minFont >= 12, `${label}: font ${result.minFont}`);
    assert.deepEqual(result.rootOverflow, [], `${label}: root overflow`);
  };
  const instrument = () => page.evaluate(async () => {
    const { api } = await import('/src/api');
    window.__huntCalls = [];
    for (const method of ['getCrashGroups', 'listCrashReports', 'listCrashes', 'listSaves', 'startHunt', 'huntLaunch', 'huntAnswer', 'stopHunt', 'setModsEnabled', 'launch', 'planRestore', 'restoreSnapshot']) {
      const original = api[method];
      api[method] = (...args) => { window.__huntCalls.push({ method, args }); return original(...args); };
    }
  });
  const boot = async (theme = 'light', query = '') => {
    await page.goto(`http://localhost:1421/${query}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.mod-row').first().waitFor(); await instrument();
    await nav('Вылеты'); await page.locator('.ch-group,.ch-legacy').first().waitFor();
  };
  const answerStep = async () => {
    await dialog.getByRole('button', { name: 'Запустить игру для проверки', exact: true }).click();
    await dialog.getByTestId('hunt-detected').waitFor();
    const state = await call('getHunt');
    assert(state.current.detected === 'crash' || state.current.detected === 'no-crash');
    if (state.current.detected === 'crash') assert.equal(await dialog.getByRole('button', { name: 'Вылет повторился', exact: true }).getAttribute('aria-pressed'), 'true');
    else await dialog.getByRole('button', { name: 'Вылета не было', exact: true }).click();
    await dialog.getByRole('button', { name: 'Подтвердить результат', exact: true }).click();
    await page.waitForFunction(step => !document.querySelector('.ch-answer') && (!document.querySelector('.ch-step-top') || !document.querySelector('.ch-step-top').textContent.includes(`Шаг ${step} ·`)), state.step);
    return state;
  };
  try {
    await boot();
    const groups = await call('getCrashGroups');
    assert.equal(await page.locator('.ch-group').count(), 3);
    assert.deepEqual(await page.locator('.ch-signature code').allTextContents(), groups.map(row => row.signature));
    const fixture = groups.find(row => row.signature === camera);
    assert.equal(fixture.count, 2); assert.equal(fixture.suspects[0].weight, .8); assert.equal(fixture.startedAfter[0].score, .9);
    assert.match(await group(camera).innerText(), /22:12/); assert.match(await group(camera).innerText(), /23:15/);
    await shot('01-groups-light'); await measure('groups light');
    assert.equal(await page.locator('.ch-group').first().evaluate(el => getComputedStyle(el).animationName), 'none');
    await page.evaluate(() => localStorage.setItem('dx-theme', 'dark')); await page.reload(); await page.locator('.mod-row').first().waitFor(); await nav('Вылеты'); await page.locator('.ch-group').first().waitFor();
    await shot('02-groups-dark'); await measure('groups dark');
    await page.evaluate(() => localStorage.setItem('dx-theme', 'light')); await page.reload(); await page.locator('.mod-row').first().waitFor(); await instrument(); await nav('Вылеты');
    await group(camera).getByRole('button').click();
    await page.getByTestId('started-after').waitFor();
    assert.match(await screen.innerText(), /Включён «Improved Camera SE»/); assert.match(await screen.innerText(), /21:45/);
    assert.equal(await page.locator('.ch-report').count(), 2);
    await page.locator('.ch-report').first().locator('summary').click();
    assert.match(await page.locator('.ch-report').first().innerText(), /EXCEPTION_ACCESS_VIOLATION/);
    await page.locator('.ch-report').first().getByRole('button', { name: 'Открыть лог', exact: true }).click();
    await shot('03-group-started-after'); await measure('details');
    await screen.getByRole('button', { name: 'Показать в Машине времени', exact: true }).click();
    await page.locator('[data-event-id="camera-enable"][data-selected="true"]').waitFor();
    assert.match(await page.locator('.tm-inspector').innerText(), /Improved Camera SE/);
    await nav('Вылеты'); await group(camera).getByRole('button').click();
    await screen.getByRole('button', { name: 'Откатить на последнюю рабочую сборку', exact: true }).click();
    await dialog.locator('.tm-plan-summary').waitFor();
    assert.match(await dialog.innerText(), /Снимок перед включением камеры/);
    assert.equal(await page.evaluate(() => window.__huntCalls.filter(row => row.method === 'restoreSnapshot').length), 0);
    await shot('04-restore-confirmation');
    await dialog.getByRole('button', { name: 'Закрыть окно', exact: true }).click();
    await nav('Вылеты'); await group('SkyrimSE.exe+0C3E7A0').getByRole('button').click();
    await page.getByTestId('history-note').waitFor(); await shot('05-empty-history');
    checks.push('newest-first groups, evidence, short report, open-log helper, exact timeline deep link, existing restore plan with confirmation, empty history');

    await screen.getByRole('button', { name: 'Все группы вылетов', exact: true }).click();
    await group(camera).getByRole('button').click();
    // Camera is off in the older timeline fixture. Enable through the normal API so
    // the result can exercise the explicitly confirmed primary-profile mutation.
    const cameraMod = (await call('listMods')).find(mod => mod.name === 'Improved Camera SE');
    await call('setModsEnabled', [cameraMod.id], true);
    await screen.getByRole('button', { name: 'Найти виновника', exact: true }).click();
    await dialog.locator('.ch-sources label').first().getByText('40', { exact: true }).waitFor();
    assert.equal(await dialog.getByLabel('Тестовое сохранение').locator('option').count(), 4);
    assert.match(await dialog.innerText(), /Не сохраняйтесь/);
    await shot('06-hunt-setup'); await measure('setup');
    await dialog.getByRole('button', { name: 'Начать охоту', exact: true }).click();
    await dialog.locator('.ch-step-top').waitFor();
    assert.equal((await call('getHunt')).candidates.length, 40);
    await dialog.getByRole('button', { name: 'Свернуть мастер', exact: true }).click();
    await page.locator('.ch-stage-chip').waitFor(); await shot('07-stage-chip');
    // The main moon still launches the real profile through api.launch.
    await call('setPreflightMode', 'off');
    await page.evaluate(async () => { const { api } = await import('/src/api'); api.launch = async title => { window.__huntCalls.push({ method: 'launch', args: [title] }); }; });
    await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).click();
    if (await dialog.count()) await dialog.locator('.pf-play').click();
    assert.equal(await page.evaluate(() => window.__huntCalls.filter(row => row.method === 'huntLaunch').length), 0);
    assert.equal(await page.evaluate(() => window.__huntCalls.filter(row => row.method === 'launch').length), 1);
    await page.reload(); await page.locator('.mod-row').first().waitFor();
    // Other demo modules reset their mod rows on reload; restore the same enabled
    // main-profile fixture before recording the result action.
    const reloadedCamera = (await call('listMods')).find(mod => mod.name === 'Improved Camera SE');
    await call('setModsEnabled', [reloadedCamera.id], true);
    await instrument();
    await page.locator('.ch-stage-chip').waitFor(); await page.locator('.ch-stage-chip').click();
    await screen.getByRole('button', { name: 'Продолжить охоту', exact: true }).first().click();
    assert.equal((await call('getHunt')).step, 1);
    await dialog.getByRole('button', { name: 'Запустить игру для проверки', exact: true }).click();
    await dialog.getByTestId('hunt-detected').waitFor();
    await shot('08-step-detected'); await measure('detected');
    const first = await call('getHunt');
    await dialog.getByRole('button', { name: 'Не уверен', exact: true }).click();
    await dialog.getByRole('button', { name: 'Подтвердить результат', exact: true }).click();
    await dialog.getByText('Шаг 2 · осталось примерно 6 запусков', { exact: true }).waitFor();
    assert.deepEqual((await call('getHunt')).candidates, first.candidates);
    await dialog.getByRole('button', { name: 'Прервать охоту', exact: true }).click();
    await shot('09-abort-confirmation');
    await dialog.getByRole('button', { name: 'Продолжить охоту', exact: true }).click();
    const outcomes = [];
    while (!(await call('getHunt')).culprit) outcomes.push((await answerStep()).current.detected);
    const result = await call('getHunt');
    assert.deepEqual(result.culprit, ['Improved Camera SE']);
    assert.equal(outcomes.length, 6); assert(outcomes.includes('crash') && outcomes.includes('no-crash'));
    await shot('10-hunt-result'); await measure('result');
    await dialog.getByRole('button', { name: 'Выключить в основном профиле', exact: true }).click();
    assert.equal(await page.evaluate(() => window.__huntCalls.filter(row => row.method === 'setModsEnabled').length), 0);
    await shot('11-disable-confirmation');
    await dialog.getByRole('button', { name: 'Подтвердить выключение', exact: true }).click();
    await dialog.getByText('Уже выключено в основном профиле', { exact: true }).waitFor();
    assert.equal((await call('listMods')).find(mod => mod.name === 'Improved Camera SE').enabled, false);
    await dialog.getByRole('button', { name: 'Показать мод', exact: true }).click();
    await page.getByRole('textbox', { name: 'Поиск по модам', exact: true }).waitFor();
    await nav('Вылеты'); await screen.getByRole('button', { name: 'Продолжить охоту', exact: true }).first().click();
    await dialog.getByRole('button', { name: 'Завершить', exact: true }).click();
    assert.equal((await call('getHunt')).active, false);
    assert.equal(await page.locator('.ch-stage-chip:visible').count(), 0);
    checks.push('40-candidate setup; primary PLAY uses normal launch; restart persistence; 3-second detection; crash preselection; unsure preserves candidates; mixed outcomes find camera in 6 launches; confirmed normal mod API; show mod; finish removes chip');

    // Exercise actual stop(true/false) paths and preserve source/save choices.
    await screen.getByRole('button', { name: 'Найти виновника', exact: true }).click();
    await dialog.getByLabel('Группа вылетов').selectOption(camera);
    await dialog.locator('input[value="suspects"]').check();
    await dialog.getByLabel('Тестовое сохранение').selectOption({ index: 2 });
    await dialog.getByRole('button', { name: 'Начать охоту', exact: true }).click();
    await dialog.locator('.ch-step-top').waitFor();
    const selected = await call('getHunt'); assert.equal(selected.signature, camera); assert.match(selected.save, /Save142/);
    await dialog.getByRole('button', { name: 'Прервать охоту', exact: true }).click();
    await dialog.getByRole('button', { name: 'Прервать и сохранить профиль', exact: true }).click();
    assert.equal((await call('getHunt')).active, false);
    const stopCalls = await page.evaluate(() => window.__huntCalls.filter(row => row.method === 'stopHunt'));
    assert.deepEqual(stopCalls.map(row => row.args), [[false], [true]]);
    checks.push('save/group/source selection, abort confirmation, keep-profile stop(true), normal stop(false)');

    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    const feature = dialog.locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Охотник на вылеты', exact: true }) });
    assert.match(await feature.locator('.soon-mark').innerText(), /v1/);
    await feature.getByRole('button').click(); await screen.waitFor();
    await page.setViewportSize({ width: 1280, height: 800 }); await measure('compact groups'); await shot('12-compact-groups');
    await screen.getByRole('button', { name: 'Найти виновника', exact: true }).click();
    await dialog.locator('.ch-sources').waitFor(); await measure('compact setup'); await shot('13-compact-setup');
    await dialog.getByRole('button', { name: 'Отмена', exact: true }).click();
    await page.setViewportSize({ width: 1600, height: 1000 });
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.waitForFunction(() => document.body.dataset.motion === 'active');
    const motion = await page.locator('.ch-group').first().evaluate(el => getComputedStyle(el).animationName);
    assert.equal(motion, 'ch-cascade');
    await page.getByRole('button', { name: 'Настройки', exact: true }).click(); await page.getByRole('button', { name: 'Выключены', exact: true }).click(); await nav('Вылеты');
    assert.equal(await page.locator('.ch-group').first().evaluate(el => getComputedStyle(el).animationName), 'none');
    await page.emulateMedia({ reducedMotion: 'reduce' });
    checks.push('feature v1 opens hunter, 1280×800 layout and 12px text, effects-off and reduced-motion');

    await boot('light', '?crashLegacy');
    assert.match(await screen.innerText(), /Разбор и охота недоступны/);
    assert.equal(await page.locator('.ch-card').count(), 2);
    assert.equal(await screen.getByRole('button', { name: 'Найти виновника', exact: true }).isDisabled(), true);
    assert((await page.evaluate(() => window.__huntCalls.filter(row => row.method === 'listCrashes').length)) >= 1);
    await shot('14-old-core-fallback'); await measure('legacy');
    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri');
      const calls = [], handlers = new Map(); let callbackId = 0;
      window.__TAURI_INTERNALS__ = { transformCallback: cb => { handlers.set(++callbackId, cb); return callbackId; }, unregisterCallback: () => {}, invoke: async (cmd, args) => {
        calls.push({ cmd, args }); if (cmd.startsWith('plugin:event|')) return 1;
        if (cmd === 'get_hunt') throw 'Command get_hunt not found';
        if (cmd === 'get_crash_groups') throw 'disk read failed';
        return cmd === 'list_saves' || cmd === 'list_crash_reports' ? [] : {};
      } };
      let initial = null; const off = tauri.onHunt(state => { initial = state; });
      await new Promise(resolve => setTimeout(resolve, 25));
      off();
      await tauri.listCrashReports(); await tauri.listSaves();
      const opts = { signature: 'test', candidates: 'suspects', save: null };
      await tauri.startHunt(opts); await tauri.huntLaunch(); await tauri.huntAnswer('crash'); await tauri.stopHunt(true);
      let readError = ''; try { await tauri.getCrashGroups(); } catch (error) { readError = error.message; }
      delete window.__TAURI_INTERNALS__;
      return { calls, initial, readError };
    });
    assert.equal(adapter.initial.active, false);
    assert.equal(adapter.calls.filter(row => row.cmd === 'get_hunt').length, 1);
    assert.equal(adapter.calls.find(row => row.cmd === 'plugin:event|listen').args.event, 'hunt');
    assert.deepEqual(adapter.calls.find(row => row.cmd === 'start_hunt').args.opts, { signature: 'test', candidates: 'suspects', save: null });
    assert.deepEqual(adapter.calls.find(row => row.cmd === 'hunt_answer').args, { outcome: 'crash' });
    assert.deepEqual(adapter.calls.find(row => row.cmd === 'stop_hunt').args, { keepProfile: true });
    assert.equal(adapter.readError, 'disk read failed');
    checks.push('old-core v0 list, exact Tauri commands/arguments and hunt event, one get_hunt snapshot per subscription, operational errors are not masked');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, layouts, errors, adapter }, null, 2));
    console.log(JSON.stringify({ passed: true, checks, screenshots: output }, null, 2));
  } catch (error) {
    await shot('FAILED').catch(() => {});
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, layouts, errors, failure: String(error) }, null, 2));
    throw error;
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
