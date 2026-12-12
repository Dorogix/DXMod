// Separate mock server only: cd app && npx vite --port 1421 --strictPort
// node tools/dxmod-qa-ui-v23.cjs. Does not start Tauri or access port 1420.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v23');
fs.mkdirSync(output, { recursive: true });
const checks = [], errors = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, reducedMotion: 'reduce', timezoneId: 'Europe/Kyiv' });
  const page = await context.newPage(); page.setDefaultTimeout(12000);
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', entry => { if (entry.type() === 'error') errors.push(entry.text()); });
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const screen = page.getByRole('region', { name: 'Сейвы', exact: true }), dialog = page.getByRole('dialog');
  const nav = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const measure = async label => {
    const result = await page.evaluate(() => {
      const roots = [...document.querySelectorAll('.sv-screen,.sv-dialog')];
      const text = roots.flatMap(root => [...root.querySelectorAll('p,b,small,code,button,span,legend,label,time,td,th,h3,h4')]).filter(el => el.getClientRects().length && el.textContent.trim());
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, minFont: Math.min(...text.map(el => parseFloat(getComputedStyle(el).fontSize))), rootOverflow: roots.filter(root => root.scrollWidth > root.clientWidth + 2).map(root => root.className) };
    });
    layouts.push({ label, ...result }); assert(result.documentWidth <= result.width, `${label}: page overflow`); assert(result.minFont >= 12, `${label}: font ${result.minFont}`); assert.deepEqual(result.rootOverflow, [], `${label}: root overflow`);
  };
  const instrument = () => page.evaluate(async () => {
    const { api } = await import('/src/api'); window.__saveCalls = [];
    for (const method of ['listSaveInfos', 'listSaves', 'diagnoseSave', 'planSaveClean', 'cleanSave', 'restoreSaveBackup', 'trashSave', 'openFolder']) {
      const original = api[method]; api[method] = (...args) => { window.__saveCalls.push({ method, args }); return original(...args); };
    }
  });
  const countCalls = method => page.evaluate(method => window.__saveCalls.filter(row => row.method === method).length, method);
  const boot = async (query = '', theme = 'light') => {
    await page.goto(`http://localhost:1421/${query}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.mod-row').first().waitFor(); await instrument(); await nav('Сейвы'); await screen.waitFor();
    await page.waitForFunction(() => document.querySelectorAll('.sv-card').length > 0 || document.querySelector('.sv-error'));
  };
  const scanned = () => page.waitForFunction(() => document.querySelectorAll('.sv-card[data-health="unknown"]').length === 0);
  const open = async (number = 35) => { await screen.getByRole('button', { name: `Диагностика Save${number}`, exact: true }).click(); await page.locator('.sv-counts').waitFor(); };
  const chooseCollector = async () => {
    await screen.getByRole('button', { name: 'Выбрать исправление', exact: true }).click(); await dialog.getByTestId('save-clean-choose').waitFor();
    assert.equal(await dialog.getByRole('button', { name: 'Предпросмотр', exact: true }).isDisabled(), true);
    await dialog.getByLabel('Обнулить OCollectorMCM', { exact: true }).check(); await dialog.getByLabel('Обнулить ocollectormain', { exact: true }).check();
  };
  try {
    await boot('?saveScan=slow');
    // 42 since b9ed85d (live-test fix, 17.11): the mock keeps one legacy «Save42_…_DXModLv5» level-up copy of Save41
    // without metadata to demonstrate the filename fallback (v25 checks it); it is the newest row and copies Save41's header.
    assert.equal(await page.locator('.sv-card').count(), 42);
    assert((await page.locator('.sv-health-unknown').count()) > 0);
    await shot('03-scan-in-progress'); await measure('scan');
    await boot(); await scanned();
    const rows = await call('listSaveInfos');
    assert.equal(rows.length, 42); assert(rows.every((row, i) => !i || Date.parse(rows[i - 1].time) >= Date.parse(row.time)));
    assert.equal(rows[0].number, 41); assert.equal(rows[0].health, 'ok'); assert.equal((await call('diagnoseSave', rows[0].file)).counts.activeThreads, 17);
    assert.equal(await page.locator('.sv-character').count(), 1); assert.equal(await page.locator('.sv-trend polyline').count(), 1);
    assert((await page.locator('.sv-thumbnail img').first().evaluate(el => el.complete && el.naturalWidth > 0)));
    assert.equal(await page.locator('.sv-card').first().evaluate(el => getComputedStyle(el).animationName), 'none');
    await shot('01-saves-light'); await measure('grid light');
    await boot('', 'dark'); await scanned(); await shot('02-saves-dark'); await measure('grid dark');
    await boot(); await scanned();
    await screen.getByRole('button', { name: 'Открыть папку сейвов', exact: true }).click();
    assert.deepEqual(await page.evaluate(() => window.__saveCalls.find(row => row.method === 'openFolder').args), ['saves']);
    await page.getByRole('button', { name: 'Скрыть уведомление', exact: true }).click();
    await screen.getByLabel(/Только с проблемами/).check(); assert.equal(await page.locator('.sv-card').count(), 3);
    assert.deepEqual(await page.locator('.sv-card').evaluateAll(rows => rows.map(row => row.dataset.save)), ['Save40', 'Save35', 'Save29']);
    await open();
    const save35 = rows.find(row => row.number === 35), before = await call('diagnoseSave', save35.file);
    assert.equal(before.counts.activeThreads, 209); assert.equal(before.counts.suspendedStacks, 198);
    assert.equal(before.threadGroups[0].script, 'OCollectorMCM'); assert.equal(before.threadGroups[0].count, 193);
    assert.match(await screen.locator('.sv-growth').innerText(), /\+1,2 МБ, \+180 потоков/);
    assert.match(await page.locator('.sv-stuck').innerText(), /OnConfigManagerReady.*×193/s);
    await shot('04-bad-save-details'); await measure('bad details');
    await page.locator('.sv-stuck').scrollIntoViewIfNeeded(); await shot('04b-bad-save-threads');
    checks.push('42 saves (one legacy level-up copy), Лунарис, newest-first grouping, thumbnails, trend, live scan, Save41=17, Save35=209/198, filter, growth, folder helper, light/dark');

    await chooseCollector();
    assert.equal(await dialog.getByLabel('Обнулить WIFunctionsScript', { exact: true }).isChecked(), false);
    assert.match(await dialog.innerText(), /193.*приостановлено/s);
    assert.equal(await countCalls('cleanSave'), 0);
    await page.setViewportSize({ width: 1600, height: 1200 });
    await dialog.evaluate(el => el.scrollTop = 0); await shot('05-clean-choose'); await measure('choose');
    await dialog.getByRole('button', { name: 'Предпросмотр', exact: true }).click();
    await dialog.getByTestId('save-clean-preview').waitFor();
    assert.equal(await dialog.locator('.sv-plan-items strong').innerText(), '2');
    assert.match(await dialog.innerText(), /dxmod\\saves-backup/); assert.match(await dialog.innerText(), /ReSaver/); assert.match(await dialog.innerText(), /НОВЫЙ слот/);
    assert.equal(await countCalls('cleanSave'), 0); await shot('06-clean-preview'); await measure('preview');
    await dialog.getByRole('button', { name: 'Назад к выбору', exact: true }).click();
    assert.equal(await dialog.getByLabel('Обнулить OCollectorMCM', { exact: true }).isChecked(), true);
    await dialog.getByRole('button', { name: 'Предпросмотр', exact: true }).click(); await dialog.getByTestId('save-clean-preview').waitFor();
    await dialog.getByRole('button', { name: 'Очистить с резервной копией', exact: true }).dblclick();
    await dialog.getByTestId('save-clean-result').waitFor();
    assert.equal(await countCalls('cleanSave'), 1);
    const after = await call('diagnoseSave', save35.file);
    assert.equal(after.counts.activeThreads, 207); assert.equal(after.counts.suspendedStacks, 198);
    assert.equal(after.threadGroups.find(g => g.script === 'OCollectorMCM' && g.event === 'OnConfigManagerReady').count, 193);
    assert.equal(after.threadGroups.filter(g => g.mod === 'The Collector' && g.event === 'OnInit').length, 0);
    assert.equal(after.counts.scriptInstances, before.counts.scriptInstances);
    assert.equal(after.growth.threadsDelta, 178);
    const sent = await page.evaluate(() => window.__saveCalls.find(row => row.method === 'cleanSave').args);
    assert.deepEqual(sent, [save35.file, ['zero-threads'], ['OCollectorMCM', 'ocollectormain']]);
    const resultRow = dialog.locator('tr').filter({ has: page.getByText('Активные потоки', { exact: true }) });
    assert.match(await resultRow.innerText(), /209.*207/s);
    await shot('07-before-after'); await measure('result');
    await dialog.getByRole('button', { name: 'К диагностике сейва', exact: true }).click();
    await page.setViewportSize({ width: 1600, height: 1000 });
    await screen.getByRole('button', { name: 'Вернуть оригинал', exact: true }).click();
    assert.equal(await countCalls('restoreSaveBackup'), 0); await shot('08-restore-confirmation'); await measure('restore');
    await dialog.getByRole('button', { name: 'Отмена', exact: true }).click(); assert.equal(await countCalls('restoreSaveBackup'), 0);
    await screen.getByRole('button', { name: 'Вернуть оригинал', exact: true }).click();
    await dialog.getByRole('button', { name: 'Да, вернуть оригинал', exact: true }).click(); await dialog.waitFor({ state: 'hidden' });
    assert.equal((await call('diagnoseSave', save35.file)).counts.activeThreads, 209);
    await screen.getByRole('button', { name: 'Убрать сейв', exact: true }).click();
    assert.match(await dialog.innerText(), /dxmod\\replaced\\saves, не удаляется/); assert.equal(await countCalls('trashSave'), 0);
    await shot('09-trash-confirmation'); await measure('trash');
    await page.keyboard.press('Escape'); assert.equal(await countCalls('trashSave'), 0);
    await screen.getByRole('button', { name: 'Убрать сейв', exact: true }).click();
    await dialog.getByRole('button', { name: 'Перенести сейв', exact: true }).click(); await dialog.waitFor({ state: 'hidden' });
    assert.equal((await call('listSaveInfos')).length, 41); assert(!(await call('listSaveInfos')).some(row => row.file === save35.file));
    checks.push('explicit script selection, preview counts/warnings and safety text, preserved choice, double-click single write, 209→207 with 198 suspended intact, original restore, cancel/Escape and confirmed trash');

    await open(29); assert.match(await screen.innerText(), /OldCampfireQuest/); assert.match(await screen.innerText(), /OldCampfire\.esp/);
    await screen.getByRole('button', { name: 'Выбрать исправление', exact: true }).click();
    await dialog.getByRole('button', { name: 'Предпросмотр', exact: true }).click(); await dialog.getByTestId('save-clean-preview').waitFor();
    assert.equal(await dialog.locator('.sv-plan-items strong').innerText(), '64');
    await dialog.getByRole('button', { name: 'Очистить с резервной копией', exact: true }).click(); await dialog.getByTestId('save-clean-result').waitFor();
    await dialog.getByRole('button', { name: 'К диагностике сейва', exact: true }).click();
    const removed = (await call('listSaveInfos')).find(row => row.number === 29), removedAfter = await call('diagnoseSave', removed.file);
    assert.equal(removedAfter.counts.undefinedScripts, 0); assert.deepEqual(removedAfter.missingPlugins, ['OldCampfire.esp']);
    await screen.getByRole('button', { name: 'Все сейвы', exact: true }).click(); await open(40);
    await screen.getByRole('button', { name: 'Выбрать исправление', exact: true }).click(); await dialog.getByRole('button', { name: 'Предпросмотр', exact: true }).click();
    await dialog.getByTestId('save-clean-preview').waitFor(); assert.equal(await dialog.locator('.sv-plan-items strong').innerText(), '8');
    await dialog.getByRole('button', { name: 'Очистить с резервной копией', exact: true }).click(); await dialog.getByTestId('save-clean-result').waitFor();
    await dialog.getByRole('button', { name: 'К диагностике сейва', exact: true }).click();
    assert.equal((await call('diagnoseSave', rows.find(row => row.number === 40).file)).counts.unattachedInstances, 0);
    checks.push('undefined-script and missing-plugin evidence; remove-undefined=64; missing plugin stays; remove-unattached=8');

    await boot(); await scanned();
    const selectiveFile = (await call('listSaveInfos')).find(row => row.number === 35).file;
    assert.equal((await call('planSaveClean', selectiveFile, ['zero-threads'], ['OCollectorMCM'])).fixes[0].count, 1);
    await call('cleanSave', selectiveFile, ['zero-threads'], ['OCollectorMCM']);
    const partial = await call('diagnoseSave', selectiveFile);
    assert.equal(partial.counts.activeThreads, 208); assert.match(partial.problems.find(row => row.id === 'collector-running').title, /^1 выполняющийся поток/);
    await call('cleanSave', selectiveFile, ['zero-threads'], ['ocollectormain']);
    assert.equal((await call('diagnoseSave', selectiveFile)).counts.activeThreads, 207);
    await call('restoreSaveBackup', selectiveFile); assert.equal((await call('diagnoseSave', selectiveFile)).counts.activeThreads, 209);
    await call('restoreSaveBackup', selectiveFile); assert.equal((await call('diagnoseSave', selectiveFile)).counts.activeThreads, 209);
    checks.push('selective single-script cleaning leaves the other running thread; multiple clean passes and repeated restore preserve the first original');

    await boot('?saveBlocked'); await scanned(); await open(); await chooseCollector();
    await dialog.getByRole('button', { name: 'Предпросмотр', exact: true }).click(); await dialog.getByTestId('save-clean-blocked').waitFor();
    assert.equal(await dialog.getByRole('button', { name: 'Очистить с резервной копией', exact: true }).isDisabled(), true);
    assert.equal(await countCalls('cleanSave'), 0); await shot('11-clean-blocked');
    // A changed plan must be reviewed again, rather than silently applied.
    await boot(); await scanned(); await open(); await chooseCollector();
    await dialog.getByRole('button', { name: 'Предпросмотр', exact: true }).click(); await dialog.getByTestId('save-clean-preview').waitFor();
    await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.planSaveClean; api.planSaveClean = async (...args) => { const plan = await original(...args); return { ...plan, warnings: [...plan.warnings, 'Состав сейва изменился после проверки.'] }; }; });
    await dialog.getByRole('button', { name: 'Очистить с резервной копией', exact: true }).click();
    await dialog.getByRole('alert').waitFor(); assert.match(await dialog.getByRole('alert').innerText(), /План изменился/); assert.equal(await countCalls('cleanSave'), 0);
    await dialog.getByRole('button', { name: 'Очистить с резервной копией', exact: true }).click(); await dialog.getByTestId('save-clean-result').waitFor(); assert.equal(await countCalls('cleanSave'), 1);
    await boot('?saveMissing=diagnose_save'); await scanned();
    await screen.getByRole('button', { name: 'Диагностика Save35', exact: true }).click(); await screen.getByRole('alert').waitFor();
    assert.match(await screen.getByRole('alert').innerText(), /версия ядра/); assert.equal(await screen.getByRole('button', { name: 'Выбрать очистку', exact: true }).count(), 0);
    for (const command of ['plan_save_clean', 'clean_save', 'restore_save_backup', 'trash_save']) {
      await boot(`?saveMissing=${command}`); await scanned(); await open();
      if (command === 'trash_save') {
        await screen.getByRole('button', { name: 'Убрать сейв', exact: true }).click(); await dialog.getByRole('button', { name: 'Перенести сейв', exact: true }).click();
      } else {
        await chooseCollector(); await dialog.getByRole('button', { name: 'Предпросмотр', exact: true }).click();
        if (command !== 'plan_save_clean') {
          await dialog.getByTestId('save-clean-preview').waitFor(); await dialog.getByRole('button', { name: 'Очистить с резервной копией', exact: true }).click();
          if (command === 'restore_save_backup') {
            await dialog.getByTestId('save-clean-result').waitFor(); await dialog.getByRole('button', { name: 'К диагностике сейва', exact: true }).click();
            await screen.getByRole('button', { name: 'Вернуть оригинал', exact: true }).click(); await dialog.getByRole('button', { name: 'Да, вернуть оригинал', exact: true }).click();
          }
        }
      }
      await dialog.getByRole('alert').waitFor(); assert.match(await dialog.getByRole('alert').innerText(), /версия ядра/);
    }
    await boot('?saveError=list_save_infos'); await screen.getByRole('alert').waitFor();
    assert.match(await screen.getByRole('alert').innerText(), /доступ к файлу закрыт/); assert.equal(await countCalls('listSaves'), 0);
    checks.push('blocked plan cannot clean; changed plan requires review again; each missing diagnose/plan/clean/restore/trash command handled; operational read errors do not become legacy fallback');

    await boot('?savesLegacy'); await page.getByTestId('saves-legacy').waitFor();
    assert.equal(await page.locator('.sv-card').count(), 3); assert.equal(await page.locator('.sv-card-open:disabled').count(), 3); assert.equal(await page.locator('.sv-spin').count(), 0);
    assert((await countCalls('listSaves')) > 0); assert.equal(await countCalls('diagnoseSave'), 0);
    await shot('10-old-core-fallback'); await measure('old core');
    await boot(); await scanned();
    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    const feature = dialog.locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Доктор сейвов', exact: true }) });
    assert.equal(await feature.locator('.soon-mark').innerText(), 'v1 · демо'); await feature.getByRole('button').click(); await screen.waitFor();
    await page.getByRole('button', { name: 'Инструменты', exact: true }).click();
    await page.locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Доктор сейвов', exact: true }) }).getByRole('button').click(); await screen.waitFor();
    await page.setViewportSize({ width: 1280, height: 800 }); await measure('compact grid'); await shot('12-compact-grid');
    await open(); await measure('compact details'); await shot('13-compact-details'); await chooseCollector(); await measure('compact choose');
    // Shared modal keeps keyboard focus inside the dialog and restores the trigger.
    await dialog.locator('button').last().focus(); await page.keyboard.press('Tab');
    assert.equal(await dialog.getByRole('button', { name: 'Закрыть окно', exact: true }).evaluate(el => el === document.activeElement), true);
    await page.keyboard.press('Escape'); await dialog.waitFor({ state: 'hidden' });
    await screen.getByRole('button', { name: 'Все сейвы', exact: true }).click();
    await page.emulateMedia({ reducedMotion: 'no-preference' }); await page.waitForFunction(() => document.body.dataset.motion === 'active');
    assert.equal(await page.locator('.sv-card').first().evaluate(el => getComputedStyle(el).animationName), 'sv-appear');
    await page.getByRole('button', { name: 'Настройки', exact: true }).click(); await page.getByRole('button', { name: 'Выключены', exact: true }).click(); await nav('Сейвы');
    assert.equal(await page.locator('.sv-card').first().evaluate(el => getComputedStyle(el).animationName), 'none');
    await page.emulateMedia({ reducedMotion: 'reduce' }); await page.setViewportSize({ width: 1600, height: 1000 });
    checks.push('legacy read-only list, both feature entry points, 1280×800 and 12px minimum, focus trap, reduced motion, effects off');

    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); const calls = [], handlers = new Map(); let callbackId = 0;
      let fail = false, initial = null; const pushed = [];
      window.__TAURI_INTERNALS__ = { transformCallback: cb => { handlers.set(++callbackId, cb); return callbackId; }, unregisterCallback: () => {}, invoke: async (cmd, args) => {
        calls.push({ cmd, args }); if (cmd.startsWith('plugin:event|')) return 1;
        if (fail) throw 'disk read failed';
        return cmd === 'list_save_infos' ? [{ file: 'sample.ess' }] : {};
      } };
      const off = tauri.onSaves(rows => { if (!initial) initial = rows; pushed.push(rows); }); await new Promise(resolve => setTimeout(resolve, 30));
      const handler = calls.find(row => row.cmd === 'plugin:event|listen').args.handler;
      handlers.get(handler)({ event: 'saves', payload: [{ file: 'live.ess' }] }); off();
      handlers.get(handler)({ event: 'saves', payload: [{ file: 'unsubscribed.ess' }] });
      await tauri.diagnoseSave('sample.ess'); await tauri.planSaveClean('sample.ess', ['zero-threads'], ['OCollectorMCM']); await tauri.cleanSave('sample.ess', ['zero-threads'], ['OCollectorMCM']); await tauri.restoreSaveBackup('sample.ess'); await tauri.trashSave('sample.ess');
      fail = true; let readError = ''; try { await tauri.listSaveInfos(); } catch (error) { readError = error.message; }
      delete window.__TAURI_INTERNALS__; return { calls, initial, pushed, readError };
    });
    assert.deepEqual(adapter.initial, [{ file: 'sample.ess' }]); assert.equal(adapter.calls.filter(row => row.cmd === 'list_save_infos').length, 2);
    assert.equal(adapter.calls.find(row => row.cmd === 'plugin:event|listen').args.event, 'saves');
    assert.deepEqual(adapter.pushed, [[{ file: 'sample.ess' }], [{ file: 'live.ess' }]]);
    for (const command of ['diagnose_save', 'restore_save_backup', 'trash_save']) assert.deepEqual(adapter.calls.find(row => row.cmd === command).args, { file: 'sample.ess' });
    for (const command of ['plan_save_clean', 'clean_save']) assert.deepEqual(adapter.calls.find(row => row.cmd === command).args, { file: 'sample.ess', fixes: ['zero-threads'], threadScripts: ['OCollectorMCM'] });
    assert.equal(adapter.readError, 'disk read failed'); checks.push('exact Tauri commands and payloads, saves event, one initial snapshot per subscription, errors propagate');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, layouts, errors, adapter }, null, 2));
    console.log(JSON.stringify({ passed: true, checks, screenshots: output }, null, 2));
  } catch (error) {
    await shot('FAILED').catch(() => {}); fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, layouts, errors, failure: String(error) }, null, 2)); throw error;
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
