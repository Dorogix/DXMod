// Start from app/: npx vite --port 1421 --strictPort. This suite never starts Tauri.
// Optional: DXMOD_PLAYWRIGHT_MODULE, DXMOD_CHROME (existing local installations).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const out = path.resolve(__dirname, '../design/screenshots/ui-v14');
fs.mkdirSync(out, { recursive: true });
const checks = [];
const errors = [];
const layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  try {
    const page = await browser.newPage({ viewport: { width: 1600, height: 900 }, reducedMotion: 'reduce' });
    page.on('pageerror', error => errors.push(error.message));
    page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
    const shot = name => page.screenshot({ path: path.join(out, `${name}.png`) });
    const dismissToast = async () => { const button = page.getByRole('button', { name: 'Скрыть уведомление', exact: true }); if (await button.count()) await button.click(); };
    const control = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api/preflightMock.ts')).preflightMockControls[method](...args), { method, args });
    const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
    const close = () => page.getByRole('button', { name: 'Закрыть окно', exact: true }).click();
    const play = () => page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).click();
    const row = id => page.locator(`[data-issue-id="${id}"]`);
    const ready = () => control('ready');
    // preflightMockControls.clean() marks only the built-in samples as fixed; the «regen:*» lines that UI v29 (f878248)
    // feeds in from the regeneration mock stay, so the verdict is «Есть предупреждения» (see the QA report, 03.12.2026).
    // Until the mock clears them too, hide exactly those lines through the ordinary «Не показывать» API.
    const clean = async () => {
      await control('clean');
      const rest = (await control('snapshot')).issues;
      assert.deepEqual(rest.filter(row => !row.id.startsWith('regen:')).map(row => row.id), []);
      for (const row of rest) await call('ignorePreflight', row.id, true);
    };
    const theme = async value => {
      await page.getByRole('button', { name: 'Настройки', exact: true }).click();
      await page.getByRole('button', { name: value, exact: true }).click();
      await page.getByRole('button', { name: 'Моды', exact: true }).click();
    };
    const measure = async label => {
      const root = await page.locator('.pf-dialog').count() ? page.locator('.pf-dialog .pf-root') : page.locator('.pf-full');
      const result = await root.evaluate(root => {
        const rect = root.getBoundingClientRect();
        const text = [...root.querySelectorAll('button, p, h3, h4, small, .pf-kicker, .pf-issue-label')].filter(el => el.getClientRects().length);
        return { width: rect.width, scroll: root.scrollWidth, client: root.clientWidth,
          minFont: Math.min(...text.map(el => parseFloat(getComputedStyle(el).fontSize))),
          footer: root.querySelector('.pf-footer').getBoundingClientRect().bottom,
          viewport: innerHeight,
          horizontal: [...root.querySelectorAll('.pf-issue,.pf-items,.pf-footer')].filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className) };
      });
      assert.ok(result.scroll <= result.client + 1, JSON.stringify(result));
      assert.ok(result.minFont >= 12, JSON.stringify(result));
      assert.deepEqual(result.horizontal, []);
      if (await page.locator('.pf-dialog').count()) assert.ok(result.footer <= result.viewport - 10, JSON.stringify(result));
      layouts.push({ label, ...result });
    };
    await page.goto('http://localhost:1421');
    await page.locator('.mod-row').first().waitFor();
    await page.evaluate(() => document.fonts.ready);
    assert.equal(await page.evaluate(() => '__TAURI_INTERNALS__' in window), false);
    await ready();
    let report = await control('snapshot');
    assert.equal(new Set(report.issues.map(row => row.category)).size, 10);
    // 20 since UI v29 (f878248: the sample «generators:pandora» row gave way to 5 «regen:*» rows from Автоперегенерация)
    // and «Карта мира» stage C (911212c: the «world-map» row).
    assert.equal(report.issues.length, 20);
    assert.equal(report.issues.filter(row => row.fixRisk === 'safe').length, 3);
    assert.equal(report.issues.find(row => row.id === 'animations:empty').itemCount, 9);
    // Later mocks add their own demo mods/plugin: tool outputs (UI v16, efb4cfb), the timeline OStim/camera set and
    // «SYS - OStim Scenes.esp» (UI v20, 90d783c), the Lirael animation mod for regeneration (UI v29, f878248).
    assert.equal((await call('listMods')).filter(row => !row.isSeparator).length, 3495);
    assert.equal((await call('listPlugins')).length, 3708);
    checks.push('Realistic report: all 10 categories, all severities, 20 issues, capped items and 3 safe fixes');

    await shot('10-stage-badge');
    assert.equal(await page.locator('.pf-stage-badge').innerText(), '4');
    assert.match(await page.locator('.pf-stage-badge').getAttribute('title'), /4 ошибки/);
    await play(); await ready();
    await page.getByRole('heading', { name: 'Есть ошибки', exact: true }).waitFor();
    await measure('dialog light'); await shot('01-dialog-errors-light');
    assert.equal(await page.getByRole('button', { name: 'Всё равно играть', exact: true }).isEnabled(), true);
    await row('skse:slack').getByRole('button', { name: '1 объект', exact: true }).click();
    // Plain wording since UI v15 (1935420, «plain mock texts»).
    await row('skse:slack').getByText('Функции, которые должна дать DLL, недоступны', { exact: false }).waitFor();
    await shot('05-expanded-items');
    await row('skse:slack').getByRole('button', { name: 'Открыть папку', exact: true }).click();
    await page.getByRole('status').filter({ hasText: 'Демо · Папка: S.L.A.C.K.' }).waitFor();
    await row('skse:slack').getByRole('button', { name: 'Открыть файл', exact: true }).click();
    await page.getByRole('status').filter({ hasText: 'SLACK.pex' }).waitFor();
    await dismissToast();
    await row('skse:slack').getByRole('button', { name: 'Восстановить из архива', exact: true }).click();
    const confirm = page.getByRole('alertdialog');
    await confirm.waitFor(); assert.match(await confirm.innerText(), /резервная копия файлов/);
    assert.equal(await page.evaluate(() => document.activeElement.textContent), 'Отмена');
    await shot('06-changes-files-confirmation');
    await page.keyboard.press('Escape');
    assert.equal(await confirm.count(), 0);
    assert.equal(await page.locator('.pf-dialog').count(), 1);
    assert.ok((await control('snapshot')).issues.some(row => row.id === 'skse:slack'));
    await row('skse:slack').getByRole('button', { name: 'Восстановить из архива', exact: true }).click();
    await confirm.getByRole('button', { name: 'Подтвердить', exact: true }).click();
    await row('skse:slack').waitFor({ state: 'detached' });
    await page.getByRole('status').filter({ hasText: 'Восстановить из архива: готово.' }).waitFor();
    assert.equal(await page.locator('.pf-stage-badge').innerText(), '3');
    checks.push('Item open helpers, confirmation backup, cancel/Escape focus, fix result toast and cached badge update');

    await ready();
    await page.getByRole('button', { name: /Исправить всё безопасное/ }).click();
    await page.waitForFunction(() => !document.querySelector('[data-issue-id="plugins:master"]'));
    await page.getByRole('status').filter({ hasText: 'Исправлено: 3.' }).waitFor();
    report = await control('snapshot');
    assert.equal(report.issues.length, 17);
    assert.ok(report.issues.some(row => row.id === 'skse:slack'));
    assert.ok(report.issues.some(row => row.id === 'skse:scripts'));
    assert.equal(report.issues.filter(row => row.fixRisk === 'safe').length, 0);
    await page.locator('.pf-scroll').evaluate(el => { el.scrollTop = 0; });
    await shot('07-after-safe-fixes');
    checks.push('Fix all safe applies only 3 safe fixes, preserving every changes-files issue');
    await close(); await theme('Тёмная'); await play(); await ready(); await dismissToast();
    await shot('02-dialog-errors-dark'); await measure('dialog dark');
    await close(); await theme('Светлая'); await play();
    await control('reset');
    await page.getByText('Проверка продолжается…', { exact: true }).waitFor();
    await shot('04-scanning');
    const quick = await control('snapshot');
    assert.ok(quick.scanning && quick.issues.length < 20);
    await page.getByText('Проверка продолжается…', { exact: true }).waitFor({ state: 'detached' });
    assert.equal((await control('snapshot')).issues.length, 20);
    checks.push('Three-second progressive scan pushes heavy issues without reopening the dialog');

    await page.getByRole('button', { name: 'Подробнее', exact: true }).click();
    await page.getByRole('heading', { name: 'Проверка сборки', exact: true }).waitFor();
    await page.getByRole('radio', { name: /Не запускать при ошибках/ }).check();
    await assert.rejects(() => call('launch', 'Skyrim'), /Запуск остановлен предполётной проверкой/);
    await play(); await shot('08-mode-block');
    assert.equal(await page.getByRole('button', { name: 'Играть', exact: true }).isDisabled(), true);
    assert.match(await page.locator('.pf-dialog .pf-block-reason').innerText(), /устраните ошибки/);
    await close();
    await page.getByRole('radio', { name: /^Предупреждать/ }).check();
    await page.getByText('Проверка продолжается…', { exact: true }).waitFor({ state: 'detached' });
    await row('animations:empty').getByRole('button', { name: 'Не показывать', exact: true }).click();
    assert.equal((await control('snapshot')).ignored.length, 1);
    await page.locator('.pf-chips').getByRole('button', { name: /^Анимации/ }).click();
    assert.equal(await page.locator('.pf-scroll > .pf-category .pf-issue').count(), 2);
    await page.getByRole('textbox', { name: 'Поиск по проверке', exact: true }).fill('mt_idle.hkx');
    await page.locator('.pf-ignored summary').click();
    await row('animations:empty').waitFor();
    assert.match(await row('animations:empty').innerText(), /и ещё 6/);
    assert.equal(await page.locator('.pf-scroll > .pf-category').count(), 0);
    await row('animations:empty').getByRole('button', { name: '9 объектов', exact: true }).click();
    await dismissToast();
    await page.setViewportSize({ width: 1600, height: 1100 });
    await page.locator('.pf-screen').evaluate(el => { el.scrollTop = 0; });
    await shot('09-full-screen-filters-hidden'); await measure('full filters');
    await row('animations:empty').getByRole('button', { name: 'Показывать снова', exact: true }).click();
    assert.equal((await control('snapshot')).ignored.length, 0);
    assert.equal(await page.locator('.pf-scroll > .pf-category .pf-issue').count(), 1);
    await page.getByRole('button', { name: 'Очистить поиск', exact: true }).click();
    await page.locator('.pf-chips').getByRole('button', { name: /^Все / }).click();
    await page.getByRole('button', { name: 'Проверить снова', exact: true }).click();
    await page.getByText('Проверка продолжается…', { exact: true }).waitFor();
    await ready();
    checks.push('Full screen: modes, category counts, item/note/path search, hidden/restore, capped items, rescan');

    await page.getByRole('button', { name: 'Настройки', exact: true }).click();
    await page.getByRole('radio', { name: /Не запускать при ошибках/ }).check();
    await page.setViewportSize({ width: 1600, height: 900 });
    await dismissToast();
    await shot('11-settings-mode');
    assert.equal(await call('getPreflightMode'), 'block');
    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    // Every showcase card is «available» by now (the last one in UI v35, 607abf2), so pick the preflight card by its heading.
    const preflightCard = () => page.locator('.feature-card.available').filter({ has: page.getByRole('heading', { name: 'Предполётная проверка', exact: true }) });
    await preflightCard().locator('.feature-check').click();
    assert.equal(await page.getByRole('radio', { name: /Не запускать при ошибках/ }).isChecked(), true);
    await page.getByRole('radio', { name: /^Предупреждать/ }).check();
    await page.getByRole('button', { name: 'Инструменты', exact: true }).click();
    assert.match(await preflightCard().locator('.soon-mark').innerText(), /v1/);
    await preflightCard().locator('.feature-check').click();
    await clean(); await play(); await clean();
    await page.getByRole('dialog').getByRole('heading', { name: 'Можно играть', exact: true }).waitFor();
    assert.equal(await page.locator('.pf-stage-badge').count(), 0);
    await shot('03-dialog-ready');
    checks.push('Settings and full screen share mode; showcase and Tools open v1; clean verdict and stage badge removal');

    // Layout at the smaller supported window and 130% scaling, plus motion preferences.
    await close(); await ready();
    await page.setViewportSize({ width: 1280, height: 720 }); await play(); await ready();
    await measure('1280x720'); await close();
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.getByRole('button', { name: 'Настройки', exact: true }).click();
    await page.getByRole('button', { name: '130%', exact: true }).click();
    await play(); await ready(); await measure('1920x1080 at 130%');
    assert.equal(await page.locator('.pf-issue').first().evaluate(el => getComputedStyle(el).animationName), 'none');
    await close();
    await page.getByRole('button', { name: '100%', exact: true }).click();
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.getByRole('button', { name: 'Выключены', exact: true }).click();
    await play(); await ready();
    assert.equal(await page.locator('.pf-issue').first().evaluate(el => getComputedStyle(el).animationName), 'none');
    checks.push('No overflow and minimum 12px at 1280x720 and 130%; reduced motion and effects-off disable animation');
    await close();
    // Simulate IPC only, without opening or launching Tauri. The app remains on the mock API.
    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri.ts');
      const { PREFLIGHT_BLOCKED } = await import('/src/api/contract.ts');
      const fixture = (await import('/src/api/preflightMock.ts')).preflightMockControls.snapshot();
      const trace = [], received = [], callbacks = new Map();
      let kind = 'new', callbackId = 0, eventHandler, canOpenPath = false;
      let legacyIssues = [{ id: 'plugins:test', title: 'Missing master', detail: 'Test', severity: 'error', fixLabel: 'Disable' }];
      const storageKey = 'dx-preflight-mode:QA-v0';
      const expect = (value, text) => { if (!value) throw new Error(text); };
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
      window.__TAURI_INTERNALS__ = {
        transformCallback(cb) { callbacks.set(++callbackId, cb); return callbackId; },
        async invoke(cmd, args) {
          trace.push({ cmd, args });
          if (cmd === 'plugin:opener|open_path') { if (!canOpenPath) throw 'opener.open_path not allowed. Permission: opener:allow-open-path'; return; }
          if (cmd === 'plugin:opener|reveal_item_in_dir') return;
          if (cmd === 'plugin:event|listen') { eventHandler = callbacks.get(args.handler); return 77; }
          if (cmd === 'plugin:event|unlisten') return;
          if (cmd === 'get_instance') return { path: 'QA-v0' };
          if (cmd === 'preflight') return structuredClone(legacyIssues);
          if (kind === 'failure' && cmd === 'preflight_report') throw 'Permission denied';
          if (kind === 'old' && ['preflight_report', 'get_preflight_mode', 'set_preflight_mode'].includes(cmd)) throw `Command ${cmd} not found`;
          if (cmd === 'preflight_report') return fixture;
          if (cmd === 'get_preflight_mode') return 'warn';
          if (cmd === 'fix_preflight') {
            if (kind === 'old') { legacyIssues = []; return; }
            return { report: fixture, message: 'Fixed', backup: 'D:\\QA' };
          }
          if (cmd === 'fix_all_safe_preflight') return { report: fixture, message: 'Safe', backup: 'D:\\QA' };
          if (cmd === 'ignore_preflight') return fixture;
        },
      };
      try {
        await tauri.preflightReport();
        expect((await tauri.fixPreflight('test')).message === 'Fixed', 'Fix result lost');
        await tauri.fixAllSafePreflight(); await tauri.ignorePreflight('test', true);
        await tauri.getPreflightMode(); await tauri.setPreflightMode('block');
        expect(trace.some(row => row.cmd === 'fix_preflight' && row.args.issueId === 'test'), 'Wrong fix args');
        expect(trace.some(row => row.cmd === 'ignore_preflight' && row.args.issueId === 'test' && row.args.ignore === true), 'Wrong ignore args');
        expect(trace.some(row => row.cmd === 'set_preflight_mode' && row.args.mode === 'block'), 'Wrong mode args');
        const start = trace.length;
        const unsub = tauri.onPreflight(report => received.push(report));
        await new Promise(resolve => setTimeout(resolve, 30));
        expect(received.length === 1, 'Subscription must deliver one snapshot');
        expect(trace.slice(start).filter(row => row.cmd === 'preflight_report').length === 1, 'Snapshot must fetch once');
        eventHandler({ payload: { ...fixture, durationMs: 123 } });
        expect(received[1].durationMs === 123, 'Preflight push not delivered');
        unsub(); await new Promise(resolve => setTimeout(resolve, 10));
        const early = tauri.onPreflight(report => received.push(report)); early();
        await new Promise(resolve => setTimeout(resolve, 20));
        expect(received.length === 2, 'Cancelled subscription delivered snapshot');
        kind = 'old'; localStorage.removeItem(storageKey);
        expect(await tauri.getPreflightMode() === 'warn', 'Old core default mode');
        let report = await tauri.preflightReport();
        expect(report.issues[0].items.length === 0 && report.issues[0].ignorable === false && report.issues[0].category === 'plugins', 'v0 normalization failed');
        await tauri.setPreflightMode('block');
        expect(await tauri.getPreflightMode() === 'block', 'Old core mode persistence failed');
        try { await tauri.launch('Test'); throw new Error('Launch must reject'); } catch (error) { expect(error.message === PREFLIGHT_BLOCKED, 'Old core launch gate failed'); }
        expect(!trace.some(row => row.cmd === 'launch'), 'Blocked launch reached core');
        const nativePaths = await import('/src/api/index.ts?qa-native-open');
        expect(await nativePaths.openLocalPath('D:\\QA.txt') === 'revealed', 'Missing native permission did not reveal the file');
        canOpenPath = true;
        expect(await nativePaths.openLocalPath('D:\\QA.txt') === 'opened', 'Native open path did not open');
        expect(trace.some(row => row.cmd === 'plugin:opener|reveal_item_in_dir' && row.args.paths[0] === 'D:\\QA.txt'), 'Wrong reveal args');
        report = (await tauri.fixPreflight('plugins:test')).report;
        expect(report.issues.length === 0, 'Old void fix did not refresh v0 report');
        kind = 'failure';
        try { await tauri.preflightReport(); throw new Error('Must propagate'); } catch (error) { expect(error.message === 'Permission denied', 'Unrelated error was swallowed'); }
        return { commands: [...new Set(trace.map(row => row.cmd))], snapshots: received.length };
      } finally { delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__; localStorage.removeItem(storageKey); }
    });
    checks.push(`Tauri IPC adapter: all commands/arguments, snapshot/push/unsubscribe, v0 fallback/void fix/mode/block, open-path permission fallback and real errors propagated (${adapter.commands.length} commands)`);
    await page.getByRole('button', { name: 'Включены', exact: true }).click();
    await play(); await ready();
    assert.equal(await page.locator('.pf-dialog .pf-issue').first().evaluate(el => getComputedStyle(el).animationName), 'pf-cascade');
    assert.equal(await page.locator('.pf-dialog .pf-ring-fill').evaluate(el => getComputedStyle(el).animationName), 'pf-ring-in');
    await row('skse:runtime').getByRole('button', { name: 'Скрыть несовместимые DLL', exact: true }).click();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Подтвердить', exact: true }).click();
    await page.locator('.pf-resolved .pf-check-burst').waitFor();
    assert.equal(await page.locator('.pf-resolved').evaluate(el => getComputedStyle(el).animationName), 'pf-resolve');
    await row('skse:runtime').waitFor({ state: 'detached' });
    await control('reset');
    assert.equal(await page.locator('.pf-scanning span').evaluate(el => getComputedStyle(el).animationName), 'pf-shimmer');
    await clean();
    assert.equal(await page.locator('.pf-ready').evaluate(el => getComputedStyle(el).animationName), 'pf-calm-glow');
    checks.push('Active effects: issue cascade, verdict ring, successful-fix collapse/check burst, scanning shimmer and ready glow');
    await close();
    await page.getByRole('radio', { name: /^Не проверять/ }).check();
    await play(); assert.equal(await page.locator('.pf-dialog').count(), 0);
    await page.waitForFunction(() => document.querySelector('.dx-app').classList.contains('preparing'));
    checks.push('Mode off launches without a dialog');

    assert.deepEqual(errors, []);
    if (fs.existsSync(path.join(out, 'qa-failure.json'))) fs.unlinkSync(path.join(out, 'qa-failure.json'));
    fs.writeFileSync(path.join(out, 'qa-report.json'), JSON.stringify({ checks, layouts, errors }, null, 2));
    console.log(JSON.stringify({ ok: true, checks, screenshots: out, errors }, null, 2));
  } catch (error) {
    fs.writeFileSync(path.join(out, 'qa-failure.json'), JSON.stringify({ checks, layouts, errors, error: String(error) }, null, 2));
    throw error;
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
