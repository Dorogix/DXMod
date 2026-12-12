// Separate mock server only: npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, process.env.DXMOD_QA_OUTPUT || '../design/screenshots/ui-v27');
fs.mkdirSync(output, { recursive: true });
const checks = [], errors = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1200 }, reducedMotion: 'reduce', timezoneId: 'Europe/Kyiv' });
  const page = await context.newPage(); page.setDefaultTimeout(12000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const nav = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async (query = '', theme = 'light', width = 1600) => {
    await page.setViewportSize({ width, height: width < 1600 ? 900 : 1200 });
    await page.goto(`http://127.0.0.1:1421/${query}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.mod-row').first().waitFor();
    await page.evaluate(async () => {
      const { api, apiMode } = await import('/src/api'); if (apiMode !== 'mock') throw new Error('QA requires mock mode');
      window.__pulseCalls = [];
      for (const method of ['planPapyrusLogging', 'setPapyrusLogging', 'openPulseLog', 'getPulseSession', 'listPulseSessions', 'diagnoseSave']) {
        const original = api[method]; api[method] = (...args) => { window.__pulseCalls.push({ method, args }); return original(...args); };
      }
    });
    await nav('Пульс'); await page.getByTestId('papyrus-logging').waitFor();
  };
  const measure = async label => {
    const result = await page.evaluate(() => {
      const roots = [...document.querySelectorAll('.pp-screen,.pp-panel,.pp-live,.pp-plan-dialog')];
      const text = [...document.querySelectorAll('.pp-screen p,.pp-screen button,.pp-screen span,.pp-screen code,.pp-plan')].filter(el => el.getClientRects().length && el.textContent.trim());
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, minFont: Math.min(...text.map(el => parseFloat(getComputedStyle(el).fontSize))), overflow: roots.filter(el => el.scrollWidth > el.clientWidth + 2).map(el => el.className) };
    });
    layouts.push({ label, ...result }); assert(result.documentWidth <= result.width, `${label}: document overflow`); assert(result.minFont >= 12, `${label}: font ${result.minFont}`); assert.deepEqual(result.overflow, [], `${label}: panel overflow`);
  };
  const calls = method => page.evaluate(method => window.__pulseCalls.filter(row => row.method === method), method);
  const history = () => page.getByRole('tab', { name: 'Прошлые игры', exact: true }).click();
  try {
    await boot(); const live = page.getByTestId('pulse-live'); await live.waitFor();
    assert.match(await live.innerText(), /Спокойно/); assert.match(await live.innerText(), /по журналу/); assert.match(await live.innerText(), /игра/); assert.match(await live.innerText(), /Последние 5 минут/);
    const calm = await call('getPulse'); assert.equal(calm.level, 'calm'); assert.equal(calm.rates.dumpsPerMin, 0);
    assert.match(await page.locator('[data-signal="load-noise"]').innerText(), /1 840 строк за 11 с/); assert.match(await page.locator('[data-signal="load-noise"]').innerText(), /19 строк за 80 с/);
    await measure('calm light'); await shot('01-calm-light'); checks.push('live calm level/source/phase, five-minute play rates and load-noise separation');
    await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.keyboard.press('Escape');
    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    const feature = page.locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Пульс Papyrus', exact: true }) });
    assert(!/скоро/.test(await feature.innerText())); await feature.getByTitle('Открыть Пульс Papyrus').click(); await live.waitFor();
    checks.push('showcase opens real Pulse screen and has no soon badge');

    const logging = page.getByTestId('papyrus-logging'); await logging.scrollIntoViewIfNeeded();
    assert.match(await logging.innerText(), /Legacy of the Dragonborn/); await logging.locator('summary').click(); assert.equal(await logging.locator('.pp-chain li').count(), 3);
    await shot('02-logging-chain-light');
    await logging.getByRole('button', { name: 'Выключить', exact: true }).click(); const plan = page.getByTestId('papyrus-logging-plan'); await plan.waitFor();
    assert.match(await plan.innerText(), /Создать свой мод DXMod/); assert.match(await plan.innerText(), /LegacyoftheDragonborn.ini/); assert.match(await plan.innerText(), /Резервная копия/); assert.match(await plan.innerText(), /Снимок Машины времени/);
    assert.equal((await calls('setPapyrusLogging')).length, 0); await measure('logging plan light'); await shot('03-logging-plan-light');
    await page.getByRole('button', { name: 'Отмена', exact: true }).click(); assert.equal((await calls('setPapyrusLogging')).length, 0);
    await logging.getByRole('combobox', { name: 'Debug.Trace', exact: true }).selectOption('off'); await logging.getByRole('button', { name: 'Выключить', exact: true }).click();
    await page.getByRole('button', { name: 'Подтвердить изменение', exact: true }).dblclick(); await plan.waitFor({ state: 'hidden' });
    assert.deepEqual((await calls('setPapyrusLogging')).map(row => row.args), [[false, false]]); assert.equal((await call('getPapyrusLogging')).logging, false);
    checks.push('LotD chain, plan action/file/backup/warnings, cancel writes nothing, explicit trace, confirmation writes exactly once');

    await boot('?pulse=overloaded'); await live.waitFor(); assert.match(await live.innerText(), /Papyrus перегружен/); assert.match(await live.innerText(), /по журналу и по сейву/);
    const overloaded = await call('getPulse'); assert.equal(overloaded.holders[0].script, 'OCollectorMCM'); assert.equal(overloaded.holders[0].dumpShare, .89);
    assert.equal(overloaded.errors[0].script, 'XPMSELib'); assert.equal(overloaded.snapshots.at(-1).top.count, 193); assert.equal(overloaded.minutes.reduce((sum, row) => sum + row.dumps, 0), 6644);
    assert.match(await page.locator('[data-signal="queue-growth"]').innerText(), /×28 → ×56 → ×193/);
    assert.match(await page.locator('.pp-biggest').innerText(), /Главный в очереди/); assert.match(await page.locator('.pp-hint').filter({ hasText: 'Больше всего ошибок' }).innerText(), /дампы стеков и сейвы/);
    await measure('overloaded light'); await shot('04-overloaded-light');
    await page.locator('.pp-columns').scrollIntoViewIfNeeded(); await shot('05-holders-errors-light');
    await page.locator('.pp-snapshots').scrollIntoViewIfNeeded(); assert.equal(await page.locator('.pp-snapshot').count(), 3); assert.match(await page.locator('.pp-snapshot').last().innerText(), /×188 → ×193/); await shot('06-snapshots-light');
    checks.push('overload 6644 dumps, 145–214/min, 89% Collector distinct from XPMSE errors, 28→56→193 growth, snapshots and trend');

    await history(); await page.locator('.pp-session-row').first().waitFor(); assert.equal(await page.locator('.pp-session-row').count(), 6);
    const summaries = await call('listPulseSessions', { limit: 15, before: null });
    assert.deepEqual(summaries.map(row => row.errorCount), [4, 4152, ...Array(13).fill(0)]);
    assert(summaries.every(row => !Object.hasOwn(row, 'errors')), 'session summaries expose errorCount only');
    const sessionDetail = await call('getPulseSession', 'pulse-overloaded');
    assert.equal(sessionDetail.errorCount, 4152); assert(Array.isArray(sessionDetail.errors)); assert.equal(sessionDetail.errors[0].script, 'XPMSELib');
    checks.push('session summaries and details expose numeric errorCount; summary omits errors and detail keeps the script array');
    await page.getByRole('button', { name: 'Ещё игры', exact: true }).click(); await page.waitForFunction(() => document.querySelectorAll('.pp-session-row').length === 12);
    await page.getByRole('button', { name: 'Ещё игры', exact: true }).click(); await page.waitForFunction(() => document.querySelectorAll('.pp-session-row').length === 15);
    assert.equal(await page.getByRole('button', { name: 'Ещё игры', exact: true }).count(), 0);
    assert.equal(new Set(await page.locator('.pp-session-row').evaluateAll(rows => rows.map(row => row.dataset.session))).size, 15);
    const crashRow = page.locator('[data-session="pulse-overloaded"]'); assert.match(await crashRow.innerText(), /Вылет/); await shot('07-session-list-light');
    assert.match(await crashRow.innerText(), /4.152 ошибки/);
    await crashRow.locator('.pp-session-open').click(); await page.getByTestId('pulse-session-detail').waitFor();
    assert.match(await page.getByTestId('pulse-session-detail').innerText(), /4.152 ошибки/);
    await page.getByRole('checkbox', { name: 'Сравнить с прошлой игрой', exact: true }).check(); assert.match(await page.getByTestId('pulse-comparison').innerText(), /1/);
    assert.equal(await page.locator('.pp-script .pp-tag').filter({ hasText: 'Новое' }).count(), 1);
    await page.getByRole('button', { name: 'Открыть журнал', exact: true }).click(); assert.deepEqual((await calls('openPulseLog')).at(-1).args, ['pulse-overloaded']);
    await measure('session detail light'); await shot('08-session-detail-light');
    await page.getByRole('button', { name: 'Машина времени', exact: true }).click();
    const eventRow = page.locator('.tm-event[data-event-id="pulse-overloaded"]'); await eventRow.waitFor(); await page.waitForFunction(() => document.querySelector('.tm-event[data-event-id="pulse-overloaded"]')?.dataset.selected === 'true');
    assert.match(await eventRow.getByTestId('pulse-badge').innerText(), /6.644 дампов/s); assert.match(await eventRow.getByTestId('pulse-badge').innerText(), /OCollectorMCM/);
    await shot('09-timeline-badge-light'); await nav('Вылеты');
    await page.getByRole('button', { name: 'Разобрать skse64_1_6_1170.dll+005D626', exact: true }).click(); await page.locator('.ch-report [data-testid="pulse-badge"]').waitFor();
    assert.match(await page.locator('.ch-report [data-testid="pulse-badge"]').innerText(), /Papyrus перегружен/); await shot('10-crash-badge-light');
    checks.push('all 15 sessions paged without duplicates, detail fetched, new errors marked, archived log command, linked timeline selects event, timeline/crash badges');

    await boot('?pulse=idle'); await live.waitFor(); assert.match(await live.innerText(), /ПЕРЕД ИГРОЙ/); assert.match(await live.innerText(), /по сейву/);
    const bad = page.locator('[data-signal="save-bad"]'); assert.match(await bad.innerText(), /Save35/); await shot('11-prelaunch-light');
    await bad.getByRole('button', { name: 'Открыть в «Докторе сейвов»', exact: true }).click(); await page.locator('.sv-counts').waitFor(); assert.match(await page.locator('.sv-detail-head h3').innerText(), /Save35/);
    assert.equal((await calls('diagnoseSave')).length, 1); checks.push('idle pre-launch Save35 signal opens exact save in doctor with no mutation');

    for (const phase of ['waiting-log', 'main-menu', 'loading', 'saving', 'ended']) { await boot(`?pulse=${phase}`); await live.waitFor(); assert.equal((await call('getPulse')).phase, phase); }
    await boot('?pulse=off'); await live.waitFor(); assert.match(await live.innerText(), /журнал выключен/); checks.push('waiting 90s, main menu, loading, saving, ended, logging-off sources');

    await boot('?pulse=overloaded', 'dark'); await live.waitFor(); await measure('overloaded dark'); await shot('12-overloaded-dark');
    await history(); await page.locator('[data-session="pulse-overloaded"] .pp-session-open').click(); await page.getByTestId('pulse-session-detail').waitFor(); await shot('13-session-detail-dark');
    await boot('?pulse=overloaded', 'dark', 1280); await live.waitFor(); await measure('overloaded compact dark'); await shot('14-overloaded-compact-dark');
    await logging.scrollIntoViewIfNeeded(); await logging.getByRole('button', { name: 'Выключить', exact: true }).click(); await plan.waitFor(); await measure('plan compact dark'); await shot('15-logging-plan-compact-dark');
    await boot('?pulse=idle', 'light', 1280); await live.waitFor(); await measure('prelaunch compact light'); await shot('16-prelaunch-compact-light');
    checks.push('light/dark and 1280px compact views with >=12px text and no panel/document overflow');

    // 1 440 data points must still use constant-size SVG/DOM. Push replacement through the API boundary.
    await page.evaluate(async () => { const { api } = await import('/src/api'); const base = await api.getPulse(); const many = Array.from({ length: 1440 }, (_, i) => ({ at: new Date(Date.UTC(2026, 10, 15, 0, i)).toISOString(), lines: i % 20 * 90, errors: i % 8, dumps: i % 215, marks: i % 10 === 0 ? ['save'] : i % 7 === 0 ? ['load'] : [] })); api.getPulse = async () => ({ ...base, phase: 'playing', minutes: many }); api.onPulse = cb => { void api.getPulse().then(cb); return () => {}; }; });
    await nav('Машина времени'); await nav('Пульс'); const strip = page.getByTestId('pulse-minutes'); await strip.waitFor(); assert.equal(await strip.locator('svg path').count(), 9); assert((await strip.locator('*').count()) < 50);
    await strip.getByRole('slider').fill('1400'); await page.keyboard.press('ArrowRight'); assert.equal(await strip.getByRole('slider').inputValue(), '1401'); await measure('1440 minutes compact');
    checks.push('1440 minutes use 9 SVG paths and <50 nodes; keyboard minute selection works');

    await boot('?pulseBlocked'); await live.waitFor(); await logging.getByRole('button', { name: 'Выключить', exact: true }).click(); await plan.waitFor(); assert.match(await plan.innerText(), /Закройте Skyrim и MO2/); assert.equal(await page.getByRole('button', { name: 'Подтвердить изменение' }).isDisabled(), true); assert.equal((await calls('setPapyrusLogging')).length, 0);
    await boot(); await live.waitFor(); await logging.getByRole('button', { name: 'Выключить', exact: true }).click(); await plan.waitFor();
    await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.planPapyrusLogging; api.planPapyrusLogging = async (...args) => ({ ...await original(...args), blocked: 'Игра запущена после просмотра плана.' }); });
    await page.getByRole('button', { name: 'Подтвердить изменение' }).click(); await plan.getByRole('status').waitFor(); assert.equal((await calls('setPapyrusLogging')).length, 0);
    checks.push('blocked plan cannot write; confirmation rechecks plan and catches newly started game');

    await boot('?pulseLegacy'); await page.getByTestId('pulse-unavailable').waitFor(); assert.equal(await live.count(), 0); assert.equal(await logging.getByRole('button', { name: 'Включить', exact: true }).isDisabled(), true); await shot('17-old-core-light');
    await boot('?pulseError=get_pulse'); await page.getByRole('alert').filter({ hasText: 'доступ к файлу закрыт' }).waitFor(); checks.push('old core and operational read errors render gracefully without invented calm data');

    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); const calls = [], callbacks = new Map(); let callbackId = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = { transformCallback: fn => { callbacks.set(++callbackId, fn); return callbackId; }, unregisterCallback: id => callbacks.delete(id), invoke: async (cmd, args) => { calls.push({ cmd, args }); if (cmd === 'plugin:event|listen') return 1; if (cmd === 'get_pulse') return { phase: 'idle' }; return {}; } };
      try {
        await tauri.getPulse(); await tauri.listPulseSessions({ limit: 6, before: null }); await tauri.getPulseSession('id'); await tauri.openPulseLog('id'); await tauri.getPapyrusLogging(); await tauri.planPapyrusLogging(false, null); await tauri.setPapyrusLogging(true, true);
        let delivered = 0; const off = tauri.onPulse(() => delivered++); await new Promise(r => setTimeout(r, 30)); off(); await new Promise(r => setTimeout(r, 30));
        return { calls, delivered };
      } finally { delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__; }
    });
    assert.deepEqual(adapter.calls.slice(0, 7), [{ cmd: 'get_pulse', args: {} }, { cmd: 'list_pulse_sessions', args: { opts: { limit: 6, before: null } } }, { cmd: 'get_pulse_session', args: { id: 'id' } }, { cmd: 'open_pulse_log', args: { id: 'id' } }, { cmd: 'get_papyrus_logging', args: {} }, { cmd: 'plan_papyrus_logging', args: { logging: false, trace: null } }, { cmd: 'set_papyrus_logging', args: { logging: true, trace: true } }]);
    assert.equal(adapter.calls.filter(row => row.cmd === 'get_pulse').length, 2); assert.equal(adapter.calls.find(row => row.cmd === 'plugin:event|listen').args.event, 'pulse'); assert.equal(adapter.delivered, 1);
    const legacyAdapter = await page.evaluate(async () => { const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async cmd => { throw `Command ${cmd} not found`; } }; try { return { pulse: await tauri.getPulse(), logging: await tauri.getPapyrusLogging() }; } finally { delete window.__TAURI_INTERNALS__; } });
    assert.equal(legacyAdapter.pulse.level, 'unknown'); assert.match(legacyAdapter.pulse.message, /окно и ядро DXMod разных версий/); assert.equal(legacyAdapter.logging.logging, null);
    checks.push('Tauri exact seven commands/payloads, pulse event + initial snapshot once, unsubscribe, missing-command unknown fallback');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, layouts, errors, adapter }, null, 2));
    if (fs.existsSync(path.join(output, 'FAILED.png'))) fs.unlinkSync(path.join(output, 'FAILED.png'));
    console.log(JSON.stringify({ passed: true, checks, screenshots: output }, null, 2));
  } catch (error) { await shot('FAILED').catch(() => {}); fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, layouts, errors, failure: String(error) }, null, 2)); throw error; }
  finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
