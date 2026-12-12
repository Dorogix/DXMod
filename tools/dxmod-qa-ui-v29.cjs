// Mock only: npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, process.env.DXMOD_QA_OUTPUT || '../design/screenshots/ui-v29');
fs.mkdirSync(output, { recursive: true });
const checks = [], errors = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1600, height: 1200 }, reducedMotion: 'reduce', timezoneId: 'Europe/Kyiv' });
  page.setDefaultTimeout(12000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const nav = async name => { const direct = page.locator('.nav-tab').filter({ hasText: new RegExp(`^${name}$`) }); if (await direct.count()) { await direct.click(); return; } await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const card = tool => page.locator(`[data-regen-tool="${tool}"]`);
  const undoButton = tool => card(tool).getByRole('button', { name: 'Вернуть прежний вывод', exact: true });
  const dialog = () => page.getByRole('dialog', { name: /Пересборка/ });
  const calls = method => page.evaluate(method => window.__regenCalls.filter(r => r.method === method), method);
  const boot = async (query = '', theme = 'light', width = 1600) => {
    await page.setViewportSize({ width, height: width < 1600 ? 900 : 1200 });
    await page.goto(`http://127.0.0.1:1421/${query}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.mod-row').first().waitFor();
    await page.evaluate(async () => {
      const { api, apiMode } = await import('/src/api'); if (apiMode !== 'mock') throw new Error('QA requires mock mode');
      window.__regenCalls = [];
      for (const method of ['planRebuild', 'rebuildOutput', 'cancelRebuild', 'undoRebuild', 'setRegenOutputMod', 'setRegenSettings', 'launch']) {
        const original = api[method]; api[method] = (...args) => { window.__regenCalls.push({ method, args }); return original(...args); };
      }
    });
    await nav('Инструменты'); await page.locator('[data-tool-id="pandora"]').waitFor();
    await page.waitForFunction(() => document.querySelector('.regen-badge') || document.querySelector('.regen-banner'));
  };
  const measure = async label => {
    const value = await page.evaluate(() => {
      const roots = [...document.querySelectorAll('.regen-dialog,.regen-card,.regen-details,.regen-run,.regen-settings')].filter(e => e.getClientRects().length);
      const text = [...document.querySelectorAll('.regen-card p,.regen-card button,.regen-badge,.regen-basis,.regen-dialog p,.regen-dialog label')].filter(e => e.getClientRects().length);
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, minFont: Math.min(...text.map(e => parseFloat(getComputedStyle(e).fontSize))), overflow: roots.filter(e => e.scrollWidth > e.clientWidth + 2).map(e => e.className) };
    });
    layouts.push({ label, ...value }); assert(value.documentWidth <= value.width, `${label}: document overflow`); assert(value.minFont >= 12, `${label}: font`); assert.deepEqual(value.overflow, [], `${label}: panel overflow`);
  };
  try {
    await boot();
    assert.match(await card('pandora').locator('summary').innerText(), /Свежий.*по записи DXMod/s);
    assert.match(await card('bodyslide').locator('summary').innerText(), /Вероятно устарел.*по журналу инструмента/s);
    assert.match(await card('synthesis').innerText(), /Вероятно устарел/);
    assert.match(await card('texgen').innerText(), /Может быть устаревшим/);
    const initial = await call('getRegenStatus');
    for (const item of initial.items) {
      assert.equal(item.undo.available, false, `${item.tool}: no backup before rebuild`);
      assert.equal(item.undo.builtAt, null);
      assert(item.undo.reason, `${item.tool}: unavailable reason`);
      assert.equal(await undoButton(item.tool).count(), 0);
    }
    assert.equal(await card('texgen').locator('.regen-undo').count(), 0);
    await shot('00-badges-light');
    await page.locator('[data-tool-id="dyndolod"]').getByRole('button', { name: '2 DynDOLOD', exact: true }).click();
    assert.match(await card('dyndolod').innerText(), /Может быть устаревшим.*по времени файлов/s);
    assert.match(await card('xlodgen').innerText(), /Может быть устаревшим/);
    await card('pandora').locator('summary').click();
    assert.match(await card('pandora').innerText(), /16.11.*20:41/s); assert.match(await card('pandora').innerText(), /39 с/);
    assert.match(await card('pandora').locator('.regen-notes').innerText(), /Fill Her Up.*8 списков FNIS/s);
    assert.equal(await card('pandora').locator('.regen-reasons li').count(), 0);
    await card('bodyslide').locator('summary').click();
    assert.match(await card('bodyslide').innerText(), /3 733.*пресетом.*не знает/s);
    assert.match(await card('bodyslide').innerText(), /41 модель.*никогда/s);
    await card('synthesis').locator('summary').click(); assert.match(await card('synthesis').innerText(), /104.*46/s);
    await card('dyndolod').locator('summary').click(); assert.match(await card('dyndolod').innerText(), /12 плагинов.*BaboInteractiveDia.esp: 4 803/s);
    for (const tool of ['pandora', 'bodyslide', 'synthesis']) {
      assert.equal(await card(tool).locator('.regen-undo').innerText(), initial.items.find(s => s.tool === tool).undo.reason);
      assert.equal(await card(tool).locator('.regen-undo p').evaluate(e => getComputedStyle(e).color === getComputedStyle(e.closest('.regen-details').querySelector('dt')).color), true);
    }
    for (const tool of ['dyndolod', 'xlodgen']) assert.equal(await card(tool).locator('.regen-undo').count(), 0);
    assert.equal((await calls('undoRebuild')).length, 0);
    checks.push('all six mocks start unavailable with reasons; gray unavailable line; never-rebuilt LOD hides the whole undo block; no undo calls');
    assert.equal(await card('synthesis').getByRole('button', { name: /^Пересобрать/ }).count(), 0);
    await card('dyndolod').getByRole('button', { name: 'Открыть с настройками', exact: true }).click();
    await dialog().waitFor(); assert.match(await dialog().innerText(), /С окном инструмента.*часы/s);
    await dialog().getByRole('alert').filter({ hasText: 'DynDOLOD не найден' }).waitFor();
    assert.equal(await dialog().getByRole('button', { name: 'Открыть с настройками', exact: true }).isDisabled(), true); await shot('01-window-plan-light');
    await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    await card('pandora').scrollIntoViewIfNeeded(); await measure('details light'); await shot('02-details-light');
    checks.push('all six generator badges, exact/log/times basis, real output evidence, separate notes, BodySlide counts/preset, Synthesis 104/46, DynDOLOD 12/4803 and window-only hours plan');

    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    const feature = page.getByRole('dialog', { name: 'Фишки DXMod', exact: true }).locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Автоперегенерация', exact: true }) });
    assert(!/скоро/.test(await feature.innerText())); await feature.getByTitle('Открыть Автоперегенерацию').click(); await card('pandora').waitFor();
    checks.push('showcase available feature opens workshop');

    await boot('?regen=patches');
    assert.match(await card('pandora').innerText(), /Устарел: 2 причины/);
    const chip = page.locator('.regen-launch-chip').filter({ hasText: 'Pandora' }); await chip.click();
    await dialog().getByRole('checkbox').first().waitFor();
    assert.match(await dialog().innerText(), /≈ 40 с.*Pandora оставляет новые патчи выключенными/s);
    assert.equal(await dialog().getByRole('checkbox').count(), 2);
    for (const checkbox of await dialog().getByRole('checkbox').all()) assert.equal(await checkbox.isChecked(), false);
    assert.equal((await calls('rebuildOutput')).length, 0);
    await dialog().getByRole('checkbox', { name: /Estrus OStim/ }).check();
    await measure('Pandora plan light'); await shot('03-pandora-plan-light');
    await dialog().getByRole('button', { name: 'Пересобрать', exact: true }).click();
    await dialog().getByTestId('regen-running').waitFor();
    assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isDisabled(), true);
    await shot('04-running-light');
    await dialog().waitFor({ state: 'hidden' });
    assert.deepEqual((await calls('rebuildOutput')).map(r => r.args), [['pandora', true, { tickPatches: ['estrus'], preset: null, outputMod: null }]]);
    assert.match(await card('pandora').innerText(), /Свежий/);
    await card('pandora').locator('summary').click();
    assert.deepEqual((await call('getRegenStatus')).items[0].undo, { available: true, builtAt: initial.items[0].output.builtAt, reason: null });
    assert.equal(await undoButton('pandora').isEnabled(), true);
    assert.match(await card('pandora').locator('.regen-undo').innerText(), /Прежний вывод собран 16.11.*20:41/s);
    await card('pandora').locator('.regen-undo').scrollIntoViewIfNeeded(); await measure('undo available light'); await shot('02-details-undo-light');
    await undoButton('pandora').click();
    await page.waitForFunction(() => document.querySelector('[data-regen-tool="pandora"]')?.innerText.includes('Устарел: 2'));
    assert.deepEqual((await calls('undoRebuild')).at(-1).args, ['pandora']);
    assert.equal((await call('getRegenStatus')).items[0].undo.available, false);
    assert.equal(await undoButton('pandora').count(), 0);
    assert.match(await card('pandora').locator('.regen-undo').innerText(), /Прежний вывод уже возвращён/);
    await assert.rejects(call('undoRebuild', 'pandora'), /Прежний вывод уже возвращён/);
    await nav('Машина времени'); await page.locator('.regen-timeline').first().waitFor();
    assert.match(await page.locator('.regen-timeline').first().innerText(), /Pandora.*пересобрано.*причин: 2/s); await shot('05-timeline-light');
    checks.push('launch chip, unchecked new Pandora patches, only chosen patch sent, running phases and launch lock, fresh completion, undo, timeline result/reasons');

    await boot('?regen=stale'); await card('bodyslide').getByRole('button', { name: /^Пересобрать/ }).click();
    const bodySelect = dialog().getByRole('combobox', { name: 'Пресет BodySlide', exact: true }); await bodySelect.waitFor();
    const submit = dialog().getByRole('button', { name: 'Пересобрать', exact: true }); assert.equal(await submit.isDisabled(), true);
    await bodySelect.selectOption('- Zeroed Sliders -'); assert.equal(await submit.isDisabled(), false);
    assert.match(await dialog().innerText(), /Комплектов: 41.*Нужно свободного места/s); await shot('06-bodyslide-plan-light');
    await submit.click(); await dialog().getByTestId('regen-running').waitFor(); await dialog().waitFor({ state: 'hidden' });
    assert.equal((await calls('rebuildOutput')).at(-1).args[2].preset, '- Zeroed Sliders -');
    assert.equal((await call('getRegenStatus')).items.find(s => s.tool === 'bodyslide').undo.available, false);
    assert.equal(await undoButton('bodyslide').count(), 0);
    await card('bodyslide').locator('summary').click(); await card('bodyslide').getByRole('combobox', { name: 'Папка вывода BodySlide' }).fill('Cinematic - BodySlide Character Parts');
    await card('bodyslide').getByRole('button', { name: 'Это папка вывода', exact: true }).click();
    await page.waitForFunction(() => window.__regenCalls.some(r => r.method === 'setRegenOutputMod'));
    assert.deepEqual((await calls('setRegenOutputMod')).at(-1).args, ['bodyslide', 'Cinematic - BodySlide Character Parts', true]);
    checks.push('BodySlide unknown preset requires choice, outfits/space/warnings, preset sent and unusual output mod declaration');

    await boot('?regen=stale');
    await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).click();
    const issue = page.locator('[data-issue-id="regen:pandora"]'); await issue.waitFor();
    await issue.getByRole('button', { name: 'Пересобрать и играть', exact: true }).click();
    await dialog().getByRole('button', { name: 'Пересобрать и играть', exact: true }).waitFor();
    assert.equal((await calls('launch')).length, 0); await shot('07-preflight-plan-light');
    await dialog().getByRole('button', { name: 'Пересобрать и играть', exact: true }).click();
    await page.waitForFunction(() => window.__regenCalls.some(r => r.method === 'launch'));
    assert.equal((await calls('launch')).length, 1);
    assert.equal((await calls('rebuildOutput')).length, 1);
    checks.push('preflight regenTool action plans first, rebuild completes then launches once');

    await boot('?regen=stale'); await page.getByRole('button', { name: 'Настройки', exact: true }).click();
    const settings = page.getByTestId('regen-settings'); await settings.waitFor();
    assert.equal(await settings.getByRole('checkbox', { name: 'Пересобирать Pandora автоматически', exact: true }).isChecked(), false);
    await settings.getByRole('checkbox', { name: 'Пересобирать Pandora автоматически', exact: true }).check();
    await page.waitForFunction(() => window.__regenCalls.filter(r => r.method === 'setRegenSettings').length === 1);
    await settings.getByRole('checkbox', { name: 'Предлагать пересборку перед игрой', exact: true }).uncheck();
    await page.waitForFunction(() => window.__regenCalls.filter(r => r.method === 'setRegenSettings').length === 2);
    assert.equal((await call('getRegenSettings')).offerBeforeLaunch, false);
    await settings.getByRole('checkbox', { name: 'Уведомлять, когда вывод устарел', exact: true }).uncheck();
    await page.waitForFunction(() => window.__regenCalls.filter(r => r.method === 'setRegenSettings').length === 3);
    assert.equal((await call('getRegenSettings')).toast, false); await shot('08-settings-light');
    await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).click(); await issue.waitFor();
    assert.equal(await issue.getByRole('button', { name: 'Пересобрать и играть', exact: true }).count(), 0);
    checks.push('three persisted settings, automatic Pandora off by default with honest note, preflight offer respects setting');

    await boot('?regen=queued'); await page.getByTestId('regen-queued').waitFor();
    assert.match(await page.getByTestId('regen-queued').innerText(), /BodySlide.*В очереди/s); await shot('09-queued-light');
    await page.getByRole('button', { name: 'Отменить очередь', exact: true }).click(); await page.getByTestId('regen-queued').waitFor({ state: 'hidden' });
    await page.getByRole('button', { name: 'Отменить', exact: true }).click(); await page.getByTestId('regen-running').waitFor({ state: 'hidden' });
    assert.equal((await calls('cancelRebuild')).length, 2);
    await boot('?regen=recovery'); assert.match(await page.locator('.regen-banner').innerText(), /откат прерванной сборки/); assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isDisabled(), true); await shot('10-recovery-light');
    await boot('?regen=output-off'); assert.match(await card('pandora').innerText(), /Вывод выключен/);
    await boot('?regen=no-output'); assert.match(await card('texgen').innerText(), /Нет вывода/);
    await boot('?regen=unknown'); assert.match(await card('pandora').innerText(), /Не проверить/);
    checks.push('queued/running phase and detail, cancel queue then run, recovery banner/launch lock, output-off/no-output/unknown badges');

    await boot('?regen=stale&regenBlocked'); await page.locator('.regen-launch-chip').filter({ hasText: 'Pandora' }).click();
    await dialog().getByText('Недостаточно свободного места для резервной копии вывода.', { exact: true }).waitFor();
    assert.equal(await dialog().getByRole('button', { name: 'Пересобрать', exact: true }).isDisabled(), true);
    assert.equal((await calls('rebuildOutput')).length, 0); await shot('10a-blocked-light');
    await boot('?regen=failed'); await page.locator('.regen-launch-chip').filter({ hasText: 'Pandora' }).click();
    await dialog().getByRole('button', { name: 'Пересобрать', exact: true }).click();
    await dialog().getByRole('alert').filter({ hasText: 'не пройдена' }).waitFor();
    assert.equal((await calls('launch')).length, 0); assert.equal((await call('getRegenStatus')).items[0].verdict, 'stale');
    assert.equal((await call('getRegenStatus')).items[0].undo.available, false);
    assert.equal(await undoButton('pandora').count(), 0);
    await dialog().getByRole('button', { name: 'Отмена', exact: true }).click(); await nav('Машина времени');
    await page.locator('.regen-timeline.regen-result-failed').waitFor();
    await boot('?regen=stale'); await page.locator('.regen-launch-chip').filter({ hasText: 'Pandora' }).click();
    await dialog().getByRole('button', { name: 'Пересобрать', exact: true }).click(); await dialog().getByTestId('regen-running').waitFor();
    await dialog().getByRole('button', { name: 'Отменить', exact: true }).click(); await dialog().getByRole('alert').filter({ hasText: 'Пересборка отменена' }).waitFor();
    assert.equal((await call('getRegenStatus')).items[0].verdict, 'stale'); assert.equal((await calls('launch')).length, 0);
    assert.equal((await call('getRegenStatus')).items[0].undo.available, false);
    assert.equal(await undoButton('pandora').count(), 0);
    await dialog().getByRole('button', { name: 'Отмена', exact: true }).click(); await nav('Машина времени'); await page.locator('.regen-timeline.regen-result-interrupted').waitFor();
    checks.push('blocked plan prevents writes; real failed/cancelled runs preserve stale status, suppress launch and record failed/interrupted timeline badges');

    await boot('?regen=stale');
    const queued = await page.evaluate(async () => {
      const { api } = await import('/src/api');
      const one = api.rebuildOutput('pandora', true, {});
      const two = api.rebuildOutput('bodyslide', true, { preset: '- Zeroed Sliders -' });
      await new Promise(r => setTimeout(r, 30));
      const snapshot = await api.getRegenStatus();
      let limit = ''; try { await api.rebuildOutput('synthesis', false); } catch (e) { limit = e.message; }
      const results = await Promise.all([one, two]);
      return { running: snapshot.running.tool, queued: snapshot.queued.tool, limit, results: results.map(r => r.ok), report: await api.getRegenStatus() };
    });
    assert.equal(queued.running, 'pandora'); assert.equal(queued.queued, 'bodyslide'); assert.match(queued.limit, /очереди уже есть/); assert.deepEqual(queued.results, [true, true]);
    assert.equal(queued.report.running, null); assert.equal(queued.report.queued, null); assert.equal(queued.report.items[1].verdict, 'fresh');
    assert.equal(queued.report.items[0].undo.available, true); assert.equal(queued.report.items[1].undo.available, false);
    checks.push('stateful mock executes one run and one queued run sequentially, rejects third request, then clears run/queue');
    checks.push('successful Pandora rebuild exposes backup date; undo consumes backup and rejects a second return; BodySlide, failed and cancelled rebuilds stay unavailable');

    await boot();
    await page.evaluate(async () => {
      const { api } = await import('/src/api');
      const original = api.getRegenStatus;
      api.getRegenStatus = async () => { const report = await original(); for (const item of report.items) delete item.undo; return report; };
      await api.setModsEnabled([], true); // Trigger the same status refresh as a mod change, without changing mods.
    });
    await card('pandora').locator('summary').click();
    await card('pandora').locator('.regen-undo').getByText('Ядро DXMod не сообщает о прежнем выводе.', { exact: true }).waitFor();
    assert.equal(await page.getByRole('button', { name: 'Вернуть прежний вывод', exact: true }).count(), 0);
    assert.equal((await calls('undoRebuild')).length, 0);
    checks.push('older core reports without undo hide return even for a DXMod-built output, show a gray fallback and never invoke undo');

    await boot('?regen=stale'); await card('pandora').locator('summary').click();
    await card('pandora').locator('.regen-reasons').getByRole('button', { name: 'Показать в списке модов', exact: true }).click();
    await page.locator('.mod-row[aria-selected="true"]').filter({ hasText: 'ANIM - Werewolf and Vampire Lord for OStim (Lirael)' }).waitFor();
    await call('setActiveProfile', 'V5.4 LORE');
    // The profile selector normally refreshes App state; reload the page through the UI API boundary.
    await page.evaluate(async () => { const { api } = await import('/src/api'); const s = await api.getRegenStatus(); if (s.items[0].output.mod !== 'Pandora_Output' || s.items[0].output.builtBy !== 'elsewhere') throw new Error('LORE fixture mismatch'); });
    checks.push('reason links focus concrete mod; LORE uses author-built Pandora_Output');

    await boot('?regen=notice'); await page.locator('.toast').filter({ hasText: '843' }).waitFor();
    await page.getByRole('button', { name: 'Скрыть уведомление', exact: true }).click();
    await call('setRegenSettings', await call('getRegenSettings'));
    await page.waitForTimeout(100); assert.equal(await page.locator('.toast').filter({ hasText: '843' }).count(), 0);
    checks.push('notice is toasted once despite repeated report event');

    for (const [theme, width] of [['light', 1600], ['dark', 1600], ['light', 1280], ['dark', 1280]]) {
      await boot('?regen=patches', theme, width); await card('pandora').locator('summary').click(); await card('pandora').scrollIntoViewIfNeeded();
      await measure(`details ${theme} ${width}`); await shot(`11-details-${theme}-${width}`);
      if (theme === 'dark' && width === 1600) await shot('02-details-dark');
      await page.locator('.regen-launch-chip').filter({ hasText: 'Pandora' }).click(); await dialog().getByRole('checkbox').first().waitFor();
      await measure(`plan ${theme} ${width}`); await shot(`12-plan-${theme}-${width}`);
    }
    checks.push('light/dark full and compact 1280px screenshots; >=12px text and no document/panel overflow');

    await boot('?regenLegacy'); assert.match(await page.locator('.regen-banner').innerText(), /старое ядро/);
    assert.equal(await page.locator('.regen-launch-chip').count(), 0);
    await page.getByRole('button', { name: 'Настройки', exact: true }).click(); await settings.waitFor(); assert.equal(await settings.getByRole('checkbox').first().isDisabled(), true); await shot('13-old-core-light');
    checks.push('missing-command core shows honest fallback, no badges/chips or writable settings, workshop stays usable');

    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); const calls = [], callbacks = new Map(); let id = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = { transformCallback: fn => { callbacks.set(++id, fn); return id; }, unregisterCallback: id => callbacks.delete(id), invoke: async (cmd, args) => { calls.push({ cmd, args }); if (cmd === 'plugin:event|listen') return 1; if (cmd === 'get_regen_status') return { profile: 'test', items: [] }; return {}; } };
      try {
        await tauri.getRegenStatus(); await tauri.planRebuild('pandora'); await tauri.rebuildOutput('pandora', true, { tickPatches: ['estrus'] }); await tauri.cancelRebuild(); await tauri.undoRebuild('pandora'); await tauri.setRegenOutputMod('bodyslide', 'Cinematic', true); await tauri.getRegenSettings(); await tauri.setRegenSettings({ autoPandora: false, toast: true, offerBeforeLaunch: true });
        let delivered = 0; const off = tauri.onRegen(() => delivered++); await new Promise(r => setTimeout(r, 30)); off(); await new Promise(r => setTimeout(r, 30));
        return { calls, delivered };
      } finally { delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__; }
    });
    assert.deepEqual(adapter.calls.slice(0, 8), [
      { cmd: 'get_regen_status', args: {} }, { cmd: 'plan_rebuild', args: { tool: 'pandora' } }, { cmd: 'rebuild_output', args: { tool: 'pandora', unattended: true, opts: { tickPatches: ['estrus'] } } },
      { cmd: 'cancel_rebuild', args: {} }, { cmd: 'undo_rebuild', args: { tool: 'pandora' } }, { cmd: 'set_regen_output_mod', args: { tool: 'bodyslide', mod: 'Cinematic', isOutput: true } },
      { cmd: 'get_regen_settings', args: {} }, { cmd: 'set_regen_settings', args: { s: { autoPandora: false, toast: true, offerBeforeLaunch: true } } },
    ]);
    assert.equal(adapter.calls.filter(r => r.cmd === 'get_regen_status').length, 2); assert.equal(adapter.calls.find(r => r.cmd === 'plugin:event|listen').args.event, 'regen'); assert.equal(adapter.delivered, 1);
    const legacy = await page.evaluate(async () => { const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async cmd => { throw `Command ${cmd} not found`; } }; try { return { report: await tauri.getRegenStatus(), settings: await tauri.getRegenSettings() }; } finally { delete window.__TAURI_INTERNALS__; } });
    assert.deepEqual(legacy.report.items, []); assert.equal(legacy.report.profile, ''); assert.equal(legacy.settings.autoPandora, false);
    checks.push('Tauri exact 8 commands/payloads, regen event and one initial read, unsubscribe, actual missing-command adapter fallback');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, layouts, errors, adapter }, null, 2));
    if (fs.existsSync(path.join(output, 'FAILED.png'))) fs.unlinkSync(path.join(output, 'FAILED.png'));
    console.log(JSON.stringify({ passed: true, checks, screenshots: output }, null, 2));
  } catch (error) { await shot('FAILED').catch(() => {}); fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, layouts, errors, failure: String(error) }, null, 2)); throw error; }
  finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
