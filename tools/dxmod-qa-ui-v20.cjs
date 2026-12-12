// Run mock Vite separately: cd app && npx vite --port 1421 --strictPort.
// node tools/dxmod-qa-ui-v20.cjs (optional DXMOD_PLAYWRIGHT_MODULE / DXMOD_CHROME).
// Never launches Tauri or accesses port 1420.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtimePlaywright = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtimePlaywright) ? runtimePlaywright : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v20');
const reviewOutput = path.resolve(__dirname, '../design/screenshots/ui-v21');
fs.mkdirSync(output, { recursive: true });
fs.mkdirSync(reviewOutput, { recursive: true });
const checks = [], errors = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, reducedMotion: 'reduce', timezoneId: 'Europe/Kyiv' });
  const page = await context.newPage();
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const shot = name => page.screenshot({ path: path.join(output, name + '.png') });
  const reviewShot = name => page.screenshot({ path: path.join(reviewOutput, name + '.png') });
  const eventRow = id => page.locator(`[data-event-id="${id}"]`);
  const neutralMarker = async id => {
    const colors = await eventRow(id).evaluate(row => ({
      marker: getComputedStyle(row.querySelector('.tm-marker')).color,
      muted: getComputedStyle(row.querySelector('time')).color,
      success: row.classList.contains('tm-game-ok'), danger: row.classList.contains('tm-game-crash'),
      statusIcons: row.querySelectorAll('.tm-marker .lucide-check,.tm-marker .lucide-triangle-alert').length,
    }));
    assert.equal(colors.marker, colors.muted, id);
    assert.equal(colors.success, false, id);
    assert.equal(colors.danger, false, id);
    assert.equal(colors.statusIcons, 0, id);
  };
  const inspector = page.getByRole('complementary', { name: 'Выбранное событие' });
  const dialog = page.getByRole('dialog');
  const chooseFilter = name => page.getByRole('group', { name: 'Фильтры истории' }).getByRole('button', { name, exact: true }).click();
  const open = async (query = '', theme = 'light', configure = async () => {}) => {
    await page.goto('http://localhost:1421/' + query);
    await page.evaluate(theme => { localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload();
    await page.locator('.mod-row').first().waitFor();
    await page.evaluate(async () => {
      const { api } = await import('/src/api');
      window.__timelineCalls = [];
      for (const method of ['listTimeline', 'diffSnapshots', 'planRestore', 'restoreSnapshot', 'markSnapshot', 'pinSnapshot']) {
        const original = api[method];
        api[method] = (...args) => { window.__timelineCalls.push({ method, args }); return original(...args); };
      }
      const subscribe = api.onTimeline;
      api.onTimeline = cb => { window.__timelinePush = cb; return subscribe(cb); };
    });
    await configure();
    await page.getByRole('combobox', { name: 'Ещё', exact: true }).click();
    await page.getByRole('option', { name: 'Машина времени', exact: true }).click();
    await page.locator('.tm-screen').waitFor();
    await page.locator('.tm-event,.tm-unavailable,.tm-error').first().waitFor();
    await page.evaluate(() => document.fonts.ready);
  };
  const allHistory = async () => {
    while (!(await page.locator('.tm-load-more').innerText()).includes('все события')) {
      const previous = await page.locator('.tm-event').count();
      await page.locator('.tm-scroll').evaluate(el => { el.scrollTop = el.scrollHeight; });
      await page.waitForFunction(previous => document.querySelectorAll('.tm-event').length > previous || document.querySelector('.tm-load-more').textContent.includes('все события'), previous);
    }
    await page.locator('.tm-scroll').evaluate(el => { el.scrollTop = 0; });
  };
  const select = async id => {
    await eventRow(id).getByRole('button').first().click();
    await inspector.waitFor();
    if ((await call('listTimeline', { limit: 100, before: null })).find(event => event.id === id)?.snapshotId) await inspector.locator('[data-testid="snapshot-diff"]').waitFor();
  };
  const confirmEvent = async id => { await select(id); await inspector.getByRole('button', { name: 'Откатить сюда', exact: true }).click(); await dialog.locator('.tm-plan-summary').waitFor(); };
  const measure = async label => {
    const result = await page.locator('.tm-screen').evaluate(root => ({
      width: root.clientWidth, scroll: root.scrollWidth,
      minFont: Math.min(...[...root.querySelectorAll('*')].filter(el => el.textContent.trim() && el.getClientRects().length).map(el => parseFloat(getComputedStyle(el).fontSize))),
      overflow: [...root.querySelectorAll('.tm-best,.tm-inspector,.tm-filters,.tm-event')].filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className),
    }));
    assert.ok(result.scroll <= result.width + 1, JSON.stringify(result));
    assert.ok(result.minFont >= 12, JSON.stringify(result));
    assert.deepEqual(result.overflow, []);
    layouts.push({ label, ...result });
  };
  try {
    await open();
    assert.equal(await page.evaluate(() => '__TAURI_INTERNALS__' in window), false);
    assert.equal(await eventRow('camera-enable').count(), 1);
    assert.match(await page.getByTestId('last-working').innerText(), /Снимок перед включением камеры/);
    assert.match(await page.getByTestId('last-working').innerText(), /21:32/);
    assert.match(await page.locator('.tm-scroll').innerText(), /игра работала нормально · 41 мин/);
    await shot('01-timeline-light'); await measure('light 1600');
    await page.getByTestId('last-working').screenshot({ path: path.join(output, '10-last-working.png') });
    await page.getByTestId('last-working').screenshot({ path: path.join(reviewOutput, '03-last-working.png') });
    checks.push('timeline: newest first, crash/ok sessions, latest working point before latest crash');

    await allHistory();
    const fixture = await call('listTimeline', { limit: 100, before: null });
    // 27 events on three days since later features added their own mock events: «hunt-batch-update» (UI v22, bfd02c5),
    // «pulse-calm» / «pulse-overloaded» (Пульс Papyrus, UI v27, bc3e59e), «regen-pandora-16» (Автоперегенерация, UI v29, f878248).
    assert.equal(fixture.length, 27);
    assert.deepEqual([...new Set(fixture.map(row => row.at.slice(0, 10)))], ['2026-11-16', '2026-11-14', '2026-11-13']);
    assert.equal(await page.locator('.tm-event').count(), fixture.length);
    assert.deepEqual(await page.locator('.tm-event').evaluateAll(rows => rows.map(row => row.dataset.eventId)), fixture.map(row => row.id));
    assert.match(await page.locator('.tm-scroll').innerText(), /изменено вне DXMod/);
    assert.match(await page.locator('.tm-scroll').innerText(), /Рабочая сборка/);
    const pagedCalls = await page.evaluate(() => window.__timelineCalls.filter(call => call.method === 'listTimeline' && call.args[0].limit === 12));
    assert.equal(pagedCalls[0].args[0].before, null);
    assert.equal(pagedCalls[1].args[0].before, fixture[11].id);
    checks.push('before paging: all three days, no duplicate events, all original events loaded');

    const unknown = fixture.filter(event => event.game?.outcome === 'unknown');
    assert.deepEqual(unknown.map(event => event.id), ['game-interrupted-unknown', 'game-short-unknown']);
    assert.equal(unknown[0].title, 'Сеанс прерван: DXMod был закрыт');
    assert.equal(unknown[0].game.durationMs, null);
    assert.equal(unknown[1].title, 'Игра закрылась через 5 с (код 1) — не похоже на нормальную игру');
    assert.equal(unknown[1].game.durationMs, 5_000);
    for (const event of unknown) {
      assert.equal(await eventRow(event.id).locator('strong').innerText(), event.title);
      await neutralMarker(event.id);
      await select(event.id);
      await neutralMarker(event.id);
      assert.equal(await inspector.locator('h3').innerText(), event.title);
      if (event.id === 'game-short-unknown') assert.match(await inspector.innerText(), /5 с в игре/);
    }
    await inspector.getByRole('button', { name: 'Закрыть событие', exact: true }).click();
    await chooseFilter('Игра');
    await page.setViewportSize({ width: 1600, height: 1100 });
    await page.locator('.tm-scroll').evaluate(el => { el.scrollTop = 0; });
    await reviewShot('01-unknown-markers');
    await page.setViewportSize({ width: 1600, height: 1000 });
    await chooseFilter('Все');
    checks.push('both unknown fixtures use exact core titles and neutral grey markers, including when selected; short duration stays in seconds');

    for (const name of ['Изменения', 'Игра', 'Вылеты', 'Закреплённые']) {
      await chooseFilter(name);
      const expected = fixture.filter(event => name === 'Изменения' ? event.kind !== 'game' : name === 'Игра' ? event.kind === 'game' : name === 'Вылеты' ? event.game?.outcome === 'crash' : event.pinned);
      assert.equal(await page.locator('.tm-event').count(), expected.length, name);
      if (name === 'Вылеты') await shot('03-filters-crashes');
      if (name === 'Закреплённые') await shot('11-pinned-label');
    }
    await chooseFilter('Все');
    checks.push('all five filters return their exact event sets');
    await select('working-pinned'); await shot('04-selected-diff'); await measure('selected diff');
    const expectedDiff = await call('diffSnapshots', 'snapshot-working-pinned', 'current');
    // Plain substring: since UI v22 (bfd02c5, «hunt-batch-update») the diff lists 41 updated mods, and names such as
    // «All in one Address Library (Anniversary Edition)» are not valid as an unescaped regular expression.
    const selectedText = await inspector.innerText();
    for (const row of expectedDiff.modsUpdated) assert.ok(selectedText.includes(row.mod), row.mod);
    await inspector.getByRole('button', { name: 'Сравнить с…', exact: true }).click();
    await inspector.getByLabel('Второй снимок').selectOption('snapshot-camera-enable');
    await page.waitForFunction(() => document.querySelector('.tm-inspector [data-testid="snapshot-diff"]'));
    assert.match(await inspector.innerText(), /Включены/);
    assert.match(await inspector.innerText(), /Improved Camera SE/);
    await shot('05-compare-two-events');
    checks.push('selected diff current direction; compare chosen snapshots through API');

    await inspector.getByLabel('Метка снимка', { exact: true }).fill('Рабочая сборка · до камеры');
    const oldCount = await page.locator('.tm-event').count();
    await inspector.getByRole('button', { name: 'Сохранить метку', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('[data-event-id="working-pinned"] .tm-pin')?.textContent.includes('до камеры'));
    assert.equal(await page.locator('.tm-event').count(), oldCount);
    assert.equal((await call('listTimeline', { limit: 100, before: null })).find(row => row.id === 'working-pinned').label, 'Рабочая сборка · до камеры');
    await shot('12-pinned-label-edit');
    await inspector.getByRole('button', { name: 'Открепить', exact: true }).click();
    await page.waitForFunction(() => !document.querySelector('[data-event-id="working-pinned"] .tm-pin'));
    await inspector.getByRole('button', { name: 'Закрепить', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('[data-event-id="working-pinned"] .tm-pin'));
    checks.push('pin label push upserts in place, unpin/repin work without row duplication');

    await confirmEvent('baseline');
    assert.doesNotMatch(await dialog.innerText(), /missing/);
    assert.equal(await dialog.locator('.tm-missing small').innerText(), 'не найден — вернуть не получится');
    const missingPlan = await call('planRestore', 'snapshot-baseline');
    assert.match(missingPlan.warnings[0], /^Не вернуть: 1/);
    assert.equal(await dialog.locator('.tm-warnings').count(), 1);
    assert.deepEqual(await dialog.locator('.tm-warnings p').allTextContents(), missingPlan.warnings);
    assert.equal(await dialog.locator('.tm-safety').innerText(), 'Перед откатом сохраним снимок «До отката». После отката в ленте появится событие «Откат…»; чтобы вернуть всё как было, откатитесь на событие перед ним. Это же делает кнопка «Отменить».');
    assert.match(await dialog.innerText(), /SYS - Legacy Animation Patch/);
    assert.match(await dialog.innerText(), /из dxmod\/replaced/);
    assert.match(await dialog.innerText(), /из архива/);
    assert.match(await dialog.innerText(), /не удаляются/);
    assert.equal(await dialog.getByRole('button', { name: 'Подтвердить откат', exact: true }).isEnabled(), true);
    await shot('07-restore-missing');
    await page.setViewportSize({ width: 1600, height: 1400 });
    await dialog.locator('.tm-restore-content').evaluate(el => { el.scrollTop = 0; });
    await reviewShot('02-restore-missing');
    await page.setViewportSize({ width: 1600, height: 1000 });
    await dialog.getByRole('button', { name: 'Остаться здесь', exact: true }).click();
    checks.push('restore shows core warning exactly once, Russian missing status, archive/replaced provenance and precise pre-restore/Undo explanation');

    await confirmEvent('working-pinned');
    assert.equal(await dialog.locator('.tm-missing').count(), 0);
    assert.match(await dialog.innerText(), /Что изменится/);
    await shot('06-restore-normal');
    await dialog.getByRole('button', { name: 'Подтвердить откат', exact: true }).click();
    await page.getByRole('button', { name: 'Отменить', exact: true }).waitFor();
    await page.waitForFunction(() => document.querySelector('.tm-event .tm-restore-tag'));
    const restored = await call('listTimeline', { limit: 100, before: null });
    assert.equal(restored[0].kind, 'restore');
    assert.equal(restored[1].label, 'До отката');
    assert.equal(new Set(restored.map(row => row.id)).size, restored.length);
    await shot('09-restored-undo');
    await page.getByRole('button', { name: 'Отменить', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('.toast')?.textContent.includes('Откат отменён'));
    const restoredDiff = await call('diffSnapshots', restored[1].snapshotId, 'current');
    // Returned mod files stay on disk after Undo, but are disabled when absent from the old snapshot.
    assert.deepEqual(restoredDiff.modsAdded, ['OStim Community Resource']);
    for (const key of ['modsRemoved', 'modsEnabled', 'modsDisabled', 'modsUpdated', 'pluginsAdded', 'pluginsRemoved', 'pluginsEnabled', 'pluginsDisabled', 'iniChanged']) assert.deepEqual(restoredDiff[key], [], key);
    const undoPlan = await call('planRestore', restored[1].snapshotId);
    assert.deepEqual(undoPlan.modsToDisable, []);
    const resource = (await call('listMods')).find(row => row.name === 'OStim Community Resource');
    assert.equal(resource.enabled, false);
    checks.push('restore emits newest event once; Undo returns pre-restore configuration and retains extra mod files disabled');

    await page.getByRole('button', { name: 'Снимок сейчас', exact: true }).click();
    await dialog.getByLabel('Название снимка').fill('Перед новыми модами');
    await dialog.getByRole('button', { name: 'Сохранить снимок', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('.tm-inspector h3')?.textContent === 'Перед новыми модами');
    assert.equal((await call('listTimeline', { limit: 1, before: null }))[0].label, 'Перед новыми модами');
    checks.push('manual snapshot with optional label');

    await open('', 'dark'); await shot('02-timeline-dark'); await measure('dark 1600');
    await allHistory();
    for (const event of unknown) { await neutralMarker(event.id); await select(event.id); await neutralMarker(event.id); }
    checks.push('unknown markers stay neutral in dark theme, including selected state');
    await select('working-pinned'); await shot('13-selected-diff-dark');
    await page.setViewportSize({ width: 1280, height: 800 }); await measure('dark selected 1280'); await shot('14-compact-dark');
    await page.setViewportSize({ width: 1600, height: 1000 });
    await open('?timelineBlocked'); await allHistory(); await confirmEvent('working-pinned');
    assert.match(await dialog.innerText(), /Mod Organizer 2 запущен/);
    assert.equal(await dialog.getByRole('button', { name: 'Подтвердить откат', exact: true }).isDisabled(), true);
    await shot('08-restore-blocked');
    checks.push('blocked MO2 plan visible; mutation button disabled');
    await open('?timelineOldCore');
    await page.locator('.tm-unavailable').waitFor();
    assert.match(await page.locator('.tm-unavailable').innerText(), /Машина времени\s*недоступна/);
    assert.equal(await page.locator('.error-toast').count(), 0);
    await shot('15-old-core');
    checks.push('missing list_timeline gives calm old-core state with no error toast');

    await page.goto('http://localhost:1421/'); await page.locator('.mod-row').first().waitFor();
    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    const feature = dialog.locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Машина времени', exact: true }) });
    assert.match(await feature.innerText(), /v1/); assert.doesNotMatch(await feature.innerText(), /скоро/);
    await feature.getByRole('button').click(); await page.locator('.tm-event').first().waitFor();
    checks.push('feature card v1 opens timeline and closes showcase');

    await open(); await allHistory();
    // A running game updates its existing row, preserving id and position.
    const gameUpdate = { ...fixture.find(row => row.id === 'game-recovered'), game: { ...fixture.find(row => row.id === 'game-recovered').game, outcome: 'running', durationMs: null } };
    await page.evaluate(event => window.__timelinePush(event), gameUpdate);
    assert.match(await eventRow('game-recovered').innerText(), /Игра запущена/);
    await page.evaluate(event => window.__timelinePush(event), { ...unknown[1], id: 'game-recovered', at: gameUpdate.at });
    assert.equal(await eventRow('game-recovered').locator('strong').innerText(), unknown[1].title);
    await neutralMarker('game-recovered');
    await page.evaluate(event => window.__timelinePush(event), fixture.find(row => row.id === 'game-recovered'));
    assert.equal(await eventRow('game-recovered').count(), 1);
    assert.match(await eventRow('game-recovered').innerText(), /игра работала нормально · 41 мин/);
    const camera = (await call('listMods')).find(row => row.name === 'Improved Camera SE');
    const beforeMutation = (await call('listTimeline', { limit: 1, before: null }))[0];
    await call('setModsEnabled', [camera.id], true);
    await page.waitForFunction(() => document.querySelector('.tm-event strong')?.textContent.includes('Включены моды'));
    const changed = (await call('listTimeline', { limit: 1, before: null }))[0];
    assert.equal(changed.kind, 'enable');
    assert.deepEqual((await call('diffSnapshots', beforeMutation.snapshotId || 'snapshot-camera-disable', changed.snapshotId)).modsEnabled, ['Improved Camera SE']);
    await call('setModsEnabled', [camera.id], false);
    const cleanMark = await call('markSnapshot', 'До фикса');
    const report = await call('preflightReport');
    const fixable = report.issues.find(row => row.fixLabel && row.fixRisk === 'safe');
    assert.ok(fixable);
    await call('fixPreflight', fixable.id);
    const fixed = (await call('listTimeline', { limit: 1, before: null }))[0];
    assert.equal(fixed.kind, 'preflight-fix');
    assert.deepEqual((await call('diffSnapshots', cleanMark.snapshotId, fixed.snapshotId)).iniChanged, ['Skyrim.ini']);
    checks.push('timeline push updates game in place; actual mock mod changes and preflight fixes record consistent snapshots');

    const algorithms = await page.evaluate(async () => {
      const { lastWorkingSnapshot } = await import('/src/screens/Timeline');
      const make = (id, minute, game = null) => ({ id, at: `2026-11-14T21:${minute}:00+02:00`, kind: game ? 'game' : 'manual', snapshotId: game ? null : 's-' + id, game: game ? { outcome: game } : null });
      const events = [make('after-crash-ok', '50', 'ok'), make('after-crash', '45'), make('crash', '40', 'crash'), make('short-unknown', '38', 'unknown'), make('interrupted-unknown', '37', 'unknown'), make('unchecked', '35'), make('ok', '30', 'ok'), make('best', '25'), make('older', '20')];
      return [lastWorkingSnapshot(events)?.id, lastWorkingSnapshot(events.reverse())?.id, lastWorkingSnapshot([make('crash', '40', 'crash'), make('unknown', '30', 'unknown'), make('only', '20')]), lastWorkingSnapshot([make('ok', '30', 'ok'), make('only', '20')])];
    });
    assert.deepEqual(algorithms, ['best', 'best', null, null]);
    checks.push('best-point algorithm ignores untested changes, post-crash successes and unknown sessions; independent of input order');

    // Profile and instance histories are independent, including return to a previously opened profile.
    const profileSnapshot = await call('markSnapshot', 'Только NO-LORE');
    await call('setActiveProfile', 'V5.4 CLASSIC');
    assert.equal((await call('listTimeline', { limit: 100, before: null })).some(row => row.id === profileSnapshot.id), false);
    await call('markSnapshot', 'Только CLASSIC');
    await call('setActiveProfile', 'V5.4 NO-LORE');
    assert.equal((await call('listTimeline', { limit: 100, before: null })).some(row => row.id === profileSnapshot.id), true);
    await call('openInstance', 'D:\\DXMod-QA\\Other');
    assert.equal((await call('listTimeline', { limit: 100, before: null })).some(row => row.id === profileSnapshot.id), false);
    await call('openInstance', 'D:\\TrueAE\\TRUEAE_V54_EXT');
    assert.equal((await call('listTimeline', { limit: 100, before: null })).some(row => row.id === profileSnapshot.id), true);
    checks.push('mock history and profile state are isolated per instance/profile and survive switching back');

    await open(); await allHistory(); await confirmEvent('baseline');
    await dialog.getByRole('button', { name: 'Подтвердить откат', exact: true }).click();
    await page.getByRole('button', { name: 'Отменить', exact: true }).waitFor();
    assert.equal((await call('listMods')).some(row => row.name === 'SYS - Legacy Animation Patch'), false);
    assert.equal((await call('listPlugins')).some(row => row.name === 'OStimLegacy.esp'), false);
    checks.push('partial restore never fabricates missing mod files or their plugins');
    await page.getByRole('button', { name: 'Моды', exact: true }).click();
    await page.getByRole('button', { name: 'Отменить', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('.toast')?.textContent.includes('Откат отменён'));
    checks.push('Undo also works after leaving the timeline screen');

    await open(); await allHistory(); await confirmEvent('working-pinned');
    await dialog.getByRole('button', { name: 'Подтвердить откат', exact: true }).click();
    await page.getByRole('button', { name: 'Отменить', exact: true }).waitFor();
    await call('setActiveProfile', 'V5.4 CLASSIC');
    const classicBefore = (await call('listTimeline', { limit: 1, before: null }))[0].id;
    await page.getByRole('button', { name: 'Отменить', exact: true }).click();
    await page.locator('.tm-error').filter({ hasText: 'Для отката откройте исходную сборку и профиль.' }).waitFor();
    assert.equal((await call('listTimeline', { limit: 1, before: null }))[0].id, classicBefore);
    checks.push('Undo refuses to write into a different profile');

    // Verify the actual Tauri adapter without starting a native application.
    await open();
    const native = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri');
      const calls = [], callbacks = new Map(); let serial = 0, received = null;
      window.__TAURI_INTERNALS__ = { invoke: async (command, args) => { calls.push({ command, args }); return command === 'plugin:event|listen' ? 51 : {}; }, transformCallback: cb => { const id = ++serial; callbacks.set(id, cb); return id; } };
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
      await tauri.listTimeline({ limit: 12, before: 'event-a' }); await tauri.diffSnapshots('a', 'current');
      await tauri.planRestore('a'); await tauri.restoreSnapshot('a'); await tauri.pinSnapshot('event-a', true, 'Рабочая сборка'); await tauri.markSnapshot('Сейчас');
      const off = tauri.onTimeline(event => { received = event; });
      await new Promise(resolve => setTimeout(resolve, 0));
      const subscription = calls.find(call => call.command === 'plugin:event|listen');
      callbacks.get(subscription.args.handler)({ event: 'timeline', id: 51, payload: { id: 'event-push' } });
      off(); await new Promise(resolve => setTimeout(resolve, 0));
      delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__;
      return { calls, received };
    });
    assert.deepEqual(native.calls.slice(0, 6), [
      { command: 'list_timeline', args: { opts: { limit: 12, before: 'event-a' } } },
      { command: 'diff_snapshots', args: { from: 'a', to: 'current' } },
      { command: 'plan_restore', args: { snapshotId: 'a' } },
      { command: 'restore_snapshot', args: { snapshotId: 'a' } },
      { command: 'pin_snapshot', args: { eventId: 'event-a', pinned: true, label: 'Рабочая сборка' } },
      { command: 'mark_snapshot', args: { label: 'Сейчас' } },
    ]);
    assert.equal(native.calls[6].args.event, 'timeline');
    assert.deepEqual(native.calls[7], { command: 'plugin:event|unlisten', args: { event: 'timeline', eventId: 51 } });
    assert.deepEqual(native.received, { id: 'event-push' });
    checks.push('actual Tauri command names, camelCase arguments, timeline event payload and unsubscribe verified through IPC stub');

    const missing = async method => page.evaluate(async method => {
      const { api } = await import('/src/api'); const { tauri } = await import('/src/api/tauri');
      window.__TAURI_INTERNALS__ = { invoke: async command => { throw `Command ${command} not found`; } };
      api[method] = tauri[method];
    }, method);
    await open('', 'light', () => missing('listTimeline'));
    await page.locator('.tm-unavailable').waitFor();
    await shot('15-old-core');
    for (const method of ['diffSnapshots', 'planRestore', 'pinSnapshot', 'markSnapshot', 'restoreSnapshot']) {
      await open(); await allHistory();
      if (method !== 'markSnapshot' && method !== 'diffSnapshots') await select('working-pinned');
      if (method === 'restoreSnapshot') { await inspector.getByRole('button', { name: 'Откатить сюда', exact: true }).click(); await dialog.locator('.tm-plan-summary').waitFor(); }
      await missing(method);
      if (method === 'diffSnapshots') await eventRow('working-pinned').getByRole('button').first().click();
      if (method === 'planRestore') await inspector.getByRole('button', { name: 'Откатить сюда', exact: true }).click();
      if (method === 'pinSnapshot') await inspector.getByRole('button', { name: 'Сохранить метку', exact: true }).click();
      if (method === 'markSnapshot') { await page.getByRole('button', { name: 'Снимок сейчас', exact: true }).click(); await dialog.getByRole('button', { name: 'Сохранить снимок', exact: true }).click(); }
      if (method === 'restoreSnapshot') await dialog.getByRole('button', { name: 'Подтвердить откат', exact: true }).click();
      await page.locator('.tm-unavailable').waitFor();
      assert.equal(await page.locator('.error-toast').count(), 0, method);
    }
    checks.push('all six genuinely missing Tauri commands produce calm old-core UI, including missing commands during actions');

    await open('', 'light', async () => page.evaluate(async () => {
      const { api } = await import('/src/api'); const original = api.listTimeline; let fail = true;
      api.listTimeline = opts => { if (fail) { fail = false; return Promise.reject(Error('Диск временно недоступен')); } return original(opts); };
    }));
    await page.locator('.tm-error').filter({ hasText: 'Диск временно недоступен' }).waitFor();
    assert.equal(await page.locator('.tm-unavailable').count(), 0);
    await page.getByRole('button', { name: 'Повторить', exact: true }).click(); await page.locator('.tm-event').first().waitFor();
    checks.push('ordinary I/O errors stay actionable with Retry and are not mistaken for old-core compatibility');

    await open(); await allHistory(); await confirmEvent('working-pinned');
    await page.evaluate(async () => { const { api } = await import('/src/api');
      const original = api.listMods; let failed = false;
      api.listMods = async () => { if (!failed) { failed = true; throw Error('QA refresh interrupted'); } return original(); };
    });
    await dialog.getByRole('button', { name: 'Подтвердить откат', exact: true }).click();
    await page.getByRole('button', { name: 'Отменить', exact: true }).waitFor();
    assert.equal((await call('listTimeline', { limit: 1, before: null }))[0].kind, 'restore');
    await page.getByRole('button', { name: 'Отменить', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('.toast')?.textContent.includes('Откат отменён'));
    checks.push('post-restore refresh failure preserves success and the Undo action');

    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await open();
    await page.getByRole('button', { name: 'Настройки', exact: true }).click();
    await page.getByRole('button', { name: 'Выключены', exact: true }).click();
    await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name: 'Машина времени', exact: true }).click();
    assert.equal(await page.locator('.tm-event').first().evaluate(el => getComputedStyle(el).animationName), 'none');
    await page.getByRole('button', { name: 'Настройки', exact: true }).click(); await page.getByRole('button', { name: 'Включены', exact: true }).click();
    await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name: 'Машина времени', exact: true }).click();
    assert.equal(await page.locator('.tm-event').first().evaluate(el => getComputedStyle(el).animationName), 'tm-cascade');
    assert.equal(await page.locator('.tm-game-crash .tm-marker').first().evaluate(el => getComputedStyle(el).animationIterationCount), '1');
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.waitForFunction(() => getComputedStyle(document.querySelector('.tm-event')).animationName === 'none');
    checks.push('effects toggle and system reduced motion disable timeline animations; crash pulse has one iteration');
    assert.deepEqual(errors, []);
    const failureImage = path.join(output, 'failure.png');
    if (fs.existsSync(failureImage)) fs.unlinkSync(failureImage);
    fs.writeFileSync(path.join(output, 'report.json'), JSON.stringify({ ok: true, checks, layouts, errors }, null, 2));
    fs.writeFileSync(path.join(reviewOutput, 'report.json'), JSON.stringify({ ok: true, checks, layouts, errors }, null, 2));
    console.log(JSON.stringify({ ok: true, checks, layouts, screenshots: output, reviewScreenshots: reviewOutput }, null, 2));
  } catch (error) {
    await shot('failure').catch(() => {});
    fs.writeFileSync(path.join(output, 'report.json'), JSON.stringify({ ok: false, checks, layouts, errors, failure: error.stack }, null, 2));
    throw error;
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
