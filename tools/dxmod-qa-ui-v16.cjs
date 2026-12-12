// From app/: npx vite --port 1421 --strictPort. Never starts Tauri or touches port 1420.
// Optional local dependencies: DXMOD_PLAYWRIGHT_MODULE and DXMOD_CHROME.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const out = path.resolve(__dirname, '../design/screenshots/ui-v16');
fs.mkdirSync(out, { recursive: true });
const checks = [], errors = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1600, height: 1000 }, reducedMotion: 'reduce' });
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
  const shot = name => page.screenshot({ path: path.join(out, `${name}.png`) });
  const card = id => page.locator(`[data-tool-id="${id}"]`);
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const tools = async () => { await page.getByRole('button', { name: 'Инструменты', exact: true }).click(); await card('xedit').waitFor(); };
  const top = () => page.locator('.workshop-screen').evaluate(el => { el.scrollTop = 0; });
  const close = () => page.getByRole('button', { name: 'Закрыть окно', exact: true }).click();
  const theme = async name => { await page.getByRole('button', { name: 'Настройки', exact: true }).click(); await page.getByRole('button', { name, exact: true }).click(); await tools(); };
  const account = async name => {
    await page.getByRole('button', { name: 'Настройки', exact: true }).click();
    await page.locator('.nexus-dev summary').click();
    await page.locator('.nexus-dev').getByRole('button', { name, exact: true }).click();
    await page.waitForFunction(() => !document.querySelector('.nexus-dev .button').disabled);
    await tools();
  };
  const measure = async label => {
    const result = await page.locator('.workshop-screen').evaluate(root => ({
      width: root.clientWidth, scroll: root.scrollWidth,
      minFont: Math.min(...[...root.querySelectorAll('*')].filter(el => el.textContent.trim() && el.getClientRects().length).map(el => parseFloat(getComputedStyle(el).fontSize))),
      overflow: [...root.querySelectorAll('.workshop-card,.workshop-program,.workshop-grid')].filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className),
    }));
    assert.ok(result.scroll <= result.width + 1, JSON.stringify(result));
    assert.ok(result.minFont >= 12, JSON.stringify(result));
    assert.deepEqual(result.overflow, []);
    layouts.push({ label, ...result });
  };
  try {
    await page.goto('http://localhost:1421');
    await page.locator('.mod-row').first().waitFor();
    await page.evaluate(() => document.fonts.ready);
    assert.equal(await page.evaluate(() => '__TAURI_INTERNALS__' in window), false);
    await tools();
    assert.deepEqual(await page.locator('.workshop-card').evaluateAll(rows => rows.map(row => row.dataset.toolId)), ['xedit', 'bodyslide', 'pandora', 'dyndolod', 'xlodgen', 'synthesis']);
    const fixture = await call('listTools');
    assert.equal(fixture.length, 9);
    assert.equal(fixture.find(row => row.id === 'xedit').version, '4.1.5f');
    assert.equal(fixture.find(row => row.id === 'pandora').latest, '5.0.0-beta');
    assert.equal(fixture.find(row => row.id === 'dyndolod').state, 'missing');
    assert.equal(fixture.find(row => row.id === 'synthesis').state, 'needs-setup');
    await measure('light 1600x1000'); await shot('01-tools-light');
    await card('synthesis').scrollIntoViewIfNeeded(); await shot('02-tools-lower-light');
    await theme('Тёмная'); await top(); await measure('dark 1600x1000'); await shot('03-tools-dark');
    await card('synthesis').scrollIntoViewIfNeeded(); await shot('04-tools-lower-dark');
    await theme('Светлая'); await top();
    checks.push('Six ordered cards, nine tools, realistic AE fixture, source/path/version/state/output, both themes');

    await card('xedit').getByRole('button', { name: 'Запустить', exact: true }).click();
    await card('xedit').locator('.workshop-running').waitFor();
    assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isDisabled(), true);
    assert.match(await page.locator('.play-axis').getAttribute('title'), /пока инструмент открыт/);
    await assert.rejects(() => call('launch', 'Skyrim'), /пока инструмент открыт/);
    await page.waitForFunction(() => document.querySelector('[data-tool-id="xedit"] time')?.textContent === '00:01');
    await shot('05-running-tool');
    await page.getByRole('button', { name: 'Моды', exact: true }).click();
    assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isDisabled(), true);
    await tools();
    await card('xedit').locator('.workshop-result').waitFor();
    assert.match(await card('xedit').locator('.workshop-result').innerText(), /Новых файлов: 3.*Изменено: 12/s);
    assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isEnabled(), true);
    await top(); await shot('06-run-result');
    await card('xedit').getByRole('button', { name: 'Показать мод', exact: true }).click();
    await page.locator('.mod-row.selected').filter({ hasText: 'xEdit Output' }).waitFor();
    await tools(); assert.equal(await card('xedit').locator('.workshop-result').count(), 1);
    checks.push('Four-second run, live timer, game lock on every tab, launch guard, result counts persist, Show mod selects output');

    await card('bodyslide').getByRole('button', { name: 'Outfit Studio', exact: true }).click();
    await card('bodyslide').locator('.workshop-running').waitFor();
    assert.match(await card('bodyslide').locator('.workshop-running').innerText(), /Outfit Studio/);
    await card('bodyslide').locator('.workshop-result').waitFor();
    await card('xedit').getByRole('button', { name: 'Quick Auto Clean', exact: true }).click();
    await card('xedit').locator('.workshop-running').waitFor();
    assert.match(await card('xedit').locator('.workshop-running').innerText(), /Quick Auto Clean/);
    await card('xedit').locator('.workshop-result').waitFor();
    assert.match(await card('xedit').locator('.workshop-result').innerText(), /Quick Auto Clean: работа завершена/);
    checks.push('Quick Auto Clean and Outfit Studio use their own ToolId, running badge and results');

    await card('dyndolod').getByRole('button', { name: '2 DynDOLOD', exact: true }).click();
    await card('dyndolod').getByRole('combobox', { name: 'Выходной мод · DynDOLOD', exact: true }).click();
    await page.getByRole('listbox', { name: 'Выходной мод · DynDOLOD', exact: true }).waitFor();
    await shot('07-output-mod-selector');
    await page.getByRole('option', { name: 'Создать «DynDOLOD_Output»', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('[data-tool-id="dyndolod"] .dropdown-trigger').textContent.includes('DynDOLOD_Output'));
    assert.ok((await call('listMods')).some(row => row.name === 'DynDOLOD_Output'));
    await card('dyndolod').getByRole('combobox').click();
    await page.getByRole('textbox', { name: 'Поиск · Выходной мод · DynDOLOD', exact: true }).fill('Bodyslide Output OSTIM');
    await page.getByRole('option', { name: 'Bodyslide Output OSTIM', exact: true }).click();
    assert.equal((await call('listTools')).find(row => row.id === 'dyndolod').outputMod, 'Bodyslide Output OSTIM');
    await card('dyndolod').getByRole('combobox').click();
    await page.getByRole('option', { name: /В Overwrite/ }).click();
    assert.equal((await call('listTools')).find(row => row.id === 'dyndolod').outputMod, null);
    await card('dyndolod').getByRole('button', { name: '1 TexGen', exact: true }).click();
    assert.match(await card('dyndolod').locator('.workshop-location code').innerText(), /TexGenx64.exe/);
    checks.push('TexGen → DynDOLOD two-step flow, independent outputs, searchable mods, create mod and overwrite');

    await card('pandora').getByRole('button', { name: 'Обновить', exact: true }).click();
    const confirm = page.getByRole('dialog');
    assert.match(await confirm.innerText(), /Pandora-Behaviour-Engine-Plus-5.0.0-beta.7z/);
    assert.match(await confirm.innerText(), /60 МБ/);
    assert.match(await confirm.innerText(), /Как мод/);
    assert.match(await confirm.innerText(), /Mod Manager Download/);
    await shot('08-free-account-download');
    await page.keyboard.press('Escape'); assert.equal(await confirm.count(), 0);
    const before = (await call('listDownloadJobs')).length;
    await card('pandora').getByRole('button', { name: 'Обновить', exact: true }).click();
    // No external browser traffic is needed to prove which page the free branch asks to open.
    await page.evaluate(() => { window.__opened = []; window.open = (...args) => { window.__opened.push(args[0]); return null; }; });
    await confirm.getByRole('button', { name: 'Открыть страницу файла', exact: true }).click();
    await page.waitForFunction(() => window.__opened.length === 1);
    assert.match(await page.evaluate(() => window.__opened[0]), /nexusmods.com/);
    assert.equal((await call('listDownloadJobs')).length, before);
    assert.equal((await call('listTools')).find(row => row.id === 'pandora').state, 'update');
    await account('Premium');
    await card('pandora').getByRole('button', { name: 'Обновить', exact: true }).click();
    assert.match(await confirm.innerText(), /60 МБ/); assert.equal(await confirm.locator('.workshop-free').count(), 0);
    await shot('09-download-confirmation');
    await confirm.getByRole('button', { name: 'Скачать и установить', exact: true }).click();
    await card('pandora').locator('.workshop-download-progress').waitFor(); await shot('10-download-progress');
    await page.waitForFunction(() => document.querySelector('[data-tool-id="pandora"] .workshop-version').textContent === 'v5.0.0-beta');
    const installed = (await call('listDownloadJobs')).find(row => row.fileName.includes('Pandora-Behaviour'));
    assert.equal(installed.state, 'done'); assert.equal(installed.installed, true);
    assert.equal((await call('listTools')).find(row => row.id === 'pandora').state, 'ready');
    assert.match((await call('listTools')).find(row => row.id === 'pandora').path, /mods\\Pandora Behaviour Engine Plus\\Pandora Behaviour Engine\+\.exe$/);
    checks.push('Confirmation metadata, cancel/Escape, Free opens Nexus without direct download, Premium shared job/task progress and ready update');

    await card('dyndolod').getByRole('button', { name: 'Скачать', exact: true }).click();
    assert.match(await confirm.innerText(), /В папку tools сборки/); await shot('11-tool-folder-confirmation');
    await confirm.getByRole('button', { name: 'Скачать и установить', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('[data-tool-id="dyndolod"] .workshop-badge').textContent.includes('Готов'));
    assert.equal((await call('listTools')).find(row => row.id === 'texgen').state, 'ready');
    assert.equal((await call('listTools')).find(row => row.id === 'dyndolod').state, 'ready');
    assert.match((await call('listTools')).find(row => row.id === 'dyndolod').path, /tools\\DynDOLOD\\DynDOLODx64.exe$/);
    await card('synthesis').getByRole('button', { name: 'Установить .NET SDK на диск сборки', exact: true }).click();
    // Since UI v17 (90a219b, brief 19) the dialog shows the core's honest .NET SDK plan (as v17 checks it).
    assert.match(await confirm.innerText(), /373 МБ/);
    assert.match(await confirm.innerText(), /На диске C: ничего не меняется/);
    assert.match(await confirm.innerText(), /D:\\TrueAE\\TRUEAE_V54_EXT\\tools\\dotnet/);
    await shot('12-dotnet-sdk-confirmation');
    await confirm.getByRole('button', { name: 'Установить на диск сборки', exact: true }).click();
    // Since UI v18/v19 (9d5741b, 2069218) the SDK alone does not make Synthesis ready: only the patcher problem stays (as v18 checks).
    await page.waitForFunction(() => !document.querySelector('[data-tool-id="synthesis"] .workshop-problems').textContent.includes('нужен .NET SDK'));
    const afterSdk = (await call('listTools')).find(row => row.id === 'synthesis');
    assert.equal(afterSdk.state, 'needs-setup');
    assert.deepEqual(afterSdk.problems, [fixture.find(row => row.id === 'synthesis').problems[0]]);
    assert.equal(await card('synthesis').getByRole('button', { name: 'Подготовить патчеры', exact: true }).isEnabled(), true);
    assert.equal(await card('synthesis').getByRole('button', { name: 'Запустить', exact: true }).count(), 0);
    checks.push('Missing DynDOLOD installs both steps as a tool; SDK plan/build-drive/C: confirmation; after SDK only the patcher step remains');

    await card('xlodgen').getByRole('button', { name: 'Указать exe…', exact: true }).click();
    await card('xlodgen').getByRole('textbox', { name: 'Полный путь к exe', exact: true }).fill('invalid.exe');
    await card('xlodgen').getByRole('button', { name: 'Сохранить путь', exact: true }).click();
    await card('xlodgen').getByRole('alert').waitFor();
    await card('xlodgen').getByRole('textbox', { name: 'Полный путь к exe', exact: true }).fill('D:\\Build Tools\\xLODGenx64.exe');
    await card('xlodgen').getByRole('button', { name: 'Сохранить путь', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('[data-tool-id="xlodgen"] .workshop-location').textContent.includes('Указан вручную'));
    await card('xlodgen').getByRole('button', { name: 'Закрыть', exact: true }).click();
    assert.equal((await call('listTools')).find(row => row.id === 'xlodgen').path, 'D:\\Build Tools\\xLODGenx64.exe');
    const others = page.locator('.workshop-other'); await others.scrollIntoViewIfNeeded();
    await shot('13-other-build-programs');
    assert.ok(await others.getByRole('button', { name: 'Запустить Wrye Bash через VFS', exact: true }).isEnabled());
    assert.equal(await others.locator('.workshop-purpose').count(), 0);
    await page.evaluate(async () => { const { api } = await import('/src/api'); window.__oldLaunch = api.launch; window.__launches = []; api.launch = async title => { window.__launches.push(title); }; });
    await others.getByRole('button', { name: 'Запустить Wrye Bash через VFS', exact: true }).click();
    await page.waitForFunction(() => window.__launches.includes('Wrye Bash'));
    await page.evaluate(async () => { (await import('/src/api')).api.launch = window.__oldLaunch; });
    checks.push('Exe input validation, manual path/source, compact title/exe/icon list and legacy VFS launch');

    await top(); await page.setViewportSize({ width: 1280, height: 720 }); await measure('1280x720');
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.getByRole('button', { name: 'Настройки', exact: true }).click();
    await page.getByRole('button', { name: '130%', exact: true }).click(); await tools(); await measure('1920x1080 at 130%');
    assert.equal(await card('xedit').evaluate(el => getComputedStyle(el).animationName), 'none');
    await page.getByRole('button', { name: 'Настройки', exact: true }).click();
    await page.getByRole('button', { name: '100%', exact: true }).click();
    await page.getByRole('button', { name: 'Выключены', exact: true }).click();
    await page.emulateMedia({ reducedMotion: 'no-preference' }); await tools();
    assert.equal(await card('xedit').evaluate(el => getComputedStyle(el).animationName), 'none');
    await page.getByRole('button', { name: 'Настройки', exact: true }).click();
    await page.getByRole('button', { name: 'Включены', exact: true }).click(); await tools();
    assert.equal(await card('xedit').evaluate(el => getComputedStyle(el).animationName), 'workshop-enter');
    checks.push('Minimum 12px, no horizontal overflow at 1280x720 and 130%; effects toggle and reduced motion');

    // IPC adapter only: no desktop process. Prove the exact contract, pushes and old-core behavior.
    const ipc = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri.ts');
      const fixture = await (await import('/src/api')).api.listTools();
      const trace = [], received = [], callbacks = new Map(); let counter = 0, handler, mode = 'new';
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
      window.__TAURI_INTERNALS__ = {
        transformCallback(cb) { callbacks.set(++counter, cb); return counter; },
        async invoke(cmd, args) {
          trace.push({ cmd, args });
          if (cmd === 'plugin:event|listen') { if (args.event !== 'tools') throw Error('Wrong event'); handler = callbacks.get(args.handler); return 73; }
          if (cmd === 'plugin:event|unlisten') return;
          if (mode === 'old') throw `Command ${cmd} not found`;
          if (mode === 'error') throw 'Permission denied';
          if (cmd === 'list_tools') return structuredClone(fixture);
          if (cmd === 'run_tool') return { message: 'Done', newFiles: 1, changedFiles: 2, outputMod: 'Test', durationMs: 123, exitCode: 0 };
          if (cmd === 'set_tool_output_mod' || cmd === 'set_tool_path') return fixture[0];
        },
      };
      const expect = (value, label) => { if (!value) throw Error(label); };
      try {
        await tauri.listTools(); await tauri.installTool('pandora'); await tauri.runTool('xedit');
        await tauri.setToolOutputMod('xedit', 'Test'); await tauri.setToolOutputMod('xedit', null);
        await tauri.setToolPath('xedit', 'D:\\Tool.exe'); await tauri.installDotnetSdk();
        expect(trace.some(row => row.cmd === 'install_tool' && row.args.id === 'pandora'), 'install args');
        expect(trace.some(row => row.cmd === 'run_tool' && row.args.id === 'xedit'), 'run args');
        expect(trace.some(row => row.cmd === 'set_tool_output_mod' && row.args.mod === 'Test' && row.args.id === 'xedit'), 'output args');
        expect(trace.some(row => row.cmd === 'set_tool_output_mod' && row.args.mod === null), 'overwrite args');
        expect(trace.some(row => row.cmd === 'set_tool_path' && row.args.exePath === 'D:\\Tool.exe' && row.args.id === 'xedit'), 'path args');
        expect(trace.some(row => row.cmd === 'install_dotnet_sdk'), 'SDK command');
        const start = trace.length, stop = tauri.onTools(rows => received.push(rows));
        await new Promise(resolve => setTimeout(resolve, 30));
        expect(received.length === 1, 'snapshot delivery');
        expect(trace.slice(start).filter(row => row.cmd === 'list_tools').length === 1, 'fetch once');
        handler({ payload: [{ ...fixture[0], state: 'running' }] });
        expect(received[1][0].state === 'running', 'push delivery'); stop();
        handler({ payload: [] }); expect(received.length === 2, 'late event after stop');
        const early = tauri.onTools(rows => received.push(rows)); early();
        await new Promise(resolve => setTimeout(resolve, 30)); expect(received.length === 2, 'cancelled snapshot');
        mode = 'old'; expect((await tauri.listTools()).length === 0, 'old core fallback');
        let oldEvent;
        const stopOld = tauri.onTools(rows => { oldEvent = rows; });
        await new Promise(resolve => setTimeout(resolve, 30)); stopOld(); expect(oldEvent?.length === 0, 'old snapshot fallback');
        mode = 'error';
        try { await tauri.listTools(); throw Error('must fail'); } catch (error) { expect(error.message === 'Permission denied', 'real error swallowed'); }
        return { commands: [...new Set(trace.map(row => row.cmd))], snapshots: received.length };
      } finally { delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__; }
    });
    checks.push(`IPC: all six commands/arguments, tools snapshot once, push, early/late unsubscribe, missing-only fallback and real errors (${ipc.commands.length} command names)`);

    await page.setViewportSize({ width: 1600, height: 1000 }); await top();
    await page.evaluate(async () => { const { api } = await import('/src/api'); window.__runTool = api.runTool; api.runTool = async () => { throw Error('Permission denied'); }; });
    await card('xedit').getByRole('button', { name: 'Запустить', exact: true }).click();
    await card('xedit').getByRole('alert').waitFor();
    assert.match(await card('xedit').getByRole('alert').innerText(), /Permission denied/);
    assert.equal(await page.locator('.workshop-card').count(), 6);
    assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isEnabled(), true);
    await page.evaluate(async () => { (await import('/src/api')).api.runTool = window.__runTool; });
    checks.push('A real launch failure stays in the card, preserves the workshop and releases the local game lock');

    // Partial upgrade: list_tools exists, but a mutation is still unavailable in the running core.
    await page.setViewportSize({ width: 1600, height: 1000 }); await top();
    await page.evaluate(async () => { (await import('/src/api')).api.runTool = async () => { throw Error('Command run_tool not found'); }; });
    await card('xedit').getByRole('button', { name: 'Запустить', exact: true }).click();
    await page.locator('.workshop-compat').waitFor();
    assert.equal(await page.locator('.workshop-card').count(), 0);
    assert.equal(await page.locator('.workshop-program').count(), (await call('listExecutables')).filter(row => !row.isPrimary).length);
    assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isEnabled(), true);
    await shot('14-old-core-fallback');
    checks.push('Missing action command degrades gracefully to every MO2 executable with no game-lock leak');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(out, 'qa-report.json'), JSON.stringify({ ok: true, checks, layouts, ipc, errors }, null, 2));
    console.log(JSON.stringify({ ok: true, checks, screenshots: out, errors }, null, 2));
  } catch (error) {
    await page.screenshot({ path: path.join(out, 'qa-failure.png') }).catch(() => {});
    fs.writeFileSync(path.join(out, 'qa-failure.json'), JSON.stringify({ checks, layouts, errors, error: String(error) }, null, 2));
    throw error;
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
