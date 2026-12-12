// From app/: npx vite --port 1421 --strictPort. Never starts Tauri or touches port 1420.
// Optional local dependencies: DXMOD_PLAYWRIGHT_MODULE and DXMOD_CHROME.
// Updated 03.12.2026: the Synthesis part follows the later intended changes of UI v18 (9d5741b, brief 20: step-by-step
// hint, prepare confirmation, «Что может затронуть диск C:») and UI v19 (2069218, brief 21: prepare enabled in needs-setup,
// 8 из 8 result) — the same checks as tools/dxmod-qa-ui-v18.cjs; the old static VFS note and the immediate prepare are gone.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const out = path.resolve(__dirname, '../design/screenshots/ui-v17');
fs.mkdirSync(out, { recursive: true });
const checks = [], errors = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1600, height: 1000 }, reducedMotion: 'reduce' });
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
  // Shots added by v18/v19 (21-, 22-) are kept in ui-v19 only; v17 refreshes its own set.
  const shot = name => /^2[12]-/.test(name) ? Promise.resolve() : page.screenshot({ path: path.join(out, `${name}.png`) });
  const card = id => page.locator(`[data-tool-id="${id}"]`);
  const confirm = page.getByRole('dialog');
  const prepareButton = () => card('synthesis').getByRole('button', { name: 'Подготовить патчеры', exact: true });
  const openSynthesisButton = () => confirm.getByRole('button', { name: 'Открыть Synthesis', exact: true });
  const warning = 'В этом окне ничего не запускайте — только дождитесь сборки и закройте его';
  const completionInstruction = 'Когда сборка у всех патчеров закончится без ошибок, закройте окно Synthesis';
  const prepare = async () => {
    assert.equal(await prepareButton().isEnabled(), true);
    await prepareButton().click();
    await confirm.getByRole('heading', { name: 'Подготовить патчеры', exact: true }).waitFor();
    assert.ok((await confirm.innerText()).includes(warning));
    assert.ok((await confirm.innerText()).includes(completionInstruction));
    assert.equal(await openSynthesisButton().isEnabled(), true);
    await openSynthesisButton().click();
  };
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
    // Built patchers must never be offered an out-of-VFS preparation action.
    await page.goto('http://localhost:1421/?synthesisReady');
    await page.locator('.mod-row').first().waitFor(); await tools();
    const readyFixture = await call('listTools');
    assert.ok(readyFixture.every(row => row.needsPrepare === false));
    assert.equal(await card('synthesis').getByRole('button', { name: 'Подготовить патчеры', exact: true }).count(), 0);
    assert.equal(await card('synthesis').locator('.workshop-steps').count(), 0);
    assert.equal(await card('synthesis').getByRole('button', { name: 'Запустить', exact: true }).isEnabled(), true);
    await page.evaluate(async () => { const { api } = await import('/src/api');
      api.prepareSynthesis = async () => { throw Error('Unexpected preparation of built patchers'); }; });
    await card('synthesis').getByRole('button', { name: 'Запустить', exact: true }).click();
    await card('synthesis').locator('.workshop-result').waitFor();
    assert.match(await card('synthesis').locator('.workshop-result').innerText(), /Synthesis: работа завершена/);
    assert.equal(await card('synthesis').getByRole('alert').count(), 0);
    checks.push('needsPrepare=false: button and steps hidden; Synthesis runs normally without preparation');

    await page.goto('http://localhost:1421');
    await page.locator('.mod-row').first().waitFor();
    await page.evaluate(() => document.fonts.ready);
    assert.equal(await page.evaluate(() => '__TAURI_INTERNALS__' in window), false);
    await tools();
    assert.deepEqual(await page.locator('.workshop-card').evaluateAll(rows => rows.map(row => row.dataset.toolId)), ['xedit', 'bodyslide', 'pandora', 'dyndolod', 'xlodgen', 'synthesis']);
    const fixture = await call('listTools');
    assert.equal(fixture.length, 9);
    for (const tool of fixture) assert.equal(tool.needsPrepare, tool.id === 'synthesis', tool.id);
    assert.equal(fixture.find(row => row.id === 'xedit').version, '4.1.5f');
    assert.equal(fixture.find(row => row.id === 'pandora').latest, '5.0.0-beta');
    assert.equal(fixture.find(row => row.id === 'dyndolod').state, 'missing');
    assert.equal(fixture.find(row => row.id === 'synthesis').state, 'needs-setup');
    assert.match(fixture.find(row => row.id === 'synthesis').problems[0], /патчеры Synthesis не собраны \(0 из 8 готовы\)/);
    assert.match(fixture.find(row => row.id === 'synthesis').problems[1], /нужен \.NET SDK 5 или новее/);
    assert.deepEqual(await card('synthesis').locator('.workshop-problems p').allTextContents(), fixture.find(row => row.id === 'synthesis').problems);
    assert.equal(await card('synthesis').getByRole('button', { name: 'Подготовить патчеры', exact: true }).count(), 1);
    assert.deepEqual(await card('synthesis').locator('.workshop-steps li').allTextContents(), [
      'Нажмите «Подготовить патчеры» — DXMod откроет Synthesis вне VFS.',
      'Дождитесь, пока Synthesis сам соберёт патчеры в своём окне.',
      `${completionInstruction}.`,
      'Нажмите «Запустить».',
    ]);
    assert.equal(await prepareButton().isEnabled(), true);
    await card('synthesis').scrollIntoViewIfNeeded();
    await shot('22-synthesis-needs-setup-without-sdk');
    await prepareButton().click();
    await confirm.getByRole('heading', { name: 'Подготовить патчеры', exact: true }).waitFor();
    assert.equal(await openSynthesisButton().isEnabled(), true);
    assert.ok((await confirm.innerText()).includes(completionInstruction));
    await close();
    await prepare();
    await card('synthesis').getByRole('alert').waitFor();
    assert.equal(await card('synthesis').getByRole('alert').innerText(), 'Чтобы собрать патчеры, Synthesis нужен .NET SDK 5 или новее: установите его кнопкой «Установить .NET SDK на диск сборки», затем повторите.');
    assert.equal((await call('listTools')).find(row => row.id === 'synthesis').lastRun, null);
    assert.equal((await call('listTools')).find(row => row.id === 'synthesis').state, 'needs-setup');
    assert.equal(await prepareButton().isEnabled(), true);
    assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isEnabled(), true);
    checks.push('needs-setup without SDK: both preparation buttons enabled; exact Russian core error is visible and releases the lock');
    const lodNote = 'Перед новым запуском прошлый вывод откладывается в dxmod\\replaced, чтобы старые и новые LOD не смешались';
    for (const id of ['dyndolod', 'xlodgen']) assert.ok((await card(id).innerText()).includes(lodNote));
    await measure('light 1600x1000'); await shot('01-tools-light');
    await card('synthesis').scrollIntoViewIfNeeded(); await shot('02-tools-lower-light');
    await theme('Тёмная'); await top(); await measure('dark 1600x1000'); await shot('03-tools-dark');
    await card('synthesis').scrollIntoViewIfNeeded(); await shot('04-tools-lower-dark');
    await theme('Светлая'); await top();
    checks.push('Six ordered cards, nine tools, realistic AE fixture, source/path/version/state/output, both themes');

    await card('xedit').getByRole('button', { name: 'Запустить', exact: true }).click();
    await card('xedit').locator('.workshop-running').waitFor();
    assert.equal(await prepareButton().isDisabled(), true);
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
    assert.ok((await card('dyndolod').innerText()).includes(lodNote));
    await card('dyndolod').getByRole('button', { name: '2 DynDOLOD', exact: true }).click();
    await card('dyndolod').scrollIntoViewIfNeeded(); await shot('15-dyndolod-note');
    await card('dyndolod').getByRole('button', { name: '1 TexGen', exact: true }).click();

    const preservation = 'Ваши настройки и пресеты (Config.xml, SliderPresets, Settings.json) останутся; заменённые файлы уходят в резервную папку dxmod\\replaced';
    await card('bodyslide').getByRole('button', { name: 'Обновить', exact: true }).click();
    assert.ok((await page.getByRole('dialog').innerText()).includes(preservation));
    await shot('16-bodyslide-update-confirmation'); await close();

    await card('pandora').getByRole('button', { name: 'Обновить', exact: true }).click();
    assert.match(await confirm.innerText(), /Pandora-Behaviour-Engine-Plus-5.0.0-beta.7z/);
    assert.match(await confirm.innerText(), /60 МБ/);
    assert.match(await confirm.innerText(), /Как мод/);
    assert.ok((await confirm.innerText()).includes(preservation));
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
    checks.push('BodySlide/Pandora preserve-settings update notice; LOD rotation note for TexGen/DynDOLOD/xLODGen; download metadata, Free/Premium and shared progress');

    await card('dyndolod').getByRole('button', { name: 'Скачать', exact: true }).click();
    assert.match(await confirm.innerText(), /В папку tools сборки/); await shot('11-tool-folder-confirmation');
    await confirm.getByRole('button', { name: 'Скачать и установить', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('[data-tool-id="dyndolod"] .workshop-badge').textContent.includes('Готов'));
    assert.equal((await call('listTools')).find(row => row.id === 'texgen').state, 'ready');
    assert.equal((await call('listTools')).find(row => row.id === 'dyndolod').state, 'ready');
    assert.match((await call('listTools')).find(row => row.id === 'dyndolod').path, /tools\\DynDOLOD\\DynDOLODx64.exe$/);
    const sdkButton = () => card('synthesis').getByRole('button', { name: 'Установить .NET SDK на диск сборки', exact: true });
    const installSdkButton = () => confirm.getByRole('button', { name: 'Установить на диск сборки', exact: true });
    const plan = await call('getDotnetSdkPlan');
    assert.deepEqual(plan, { installed: false, sdkVersion: '10.0.404', runtimes: ['9.0.23', '8.0.34'], totalBytes: 373 * 1024 ** 2,
      folder: 'D:\\TrueAE\\TRUEAE_V54_EXT\\tools\\dotnet', minSdk: '5', touchesC: [] });
    await page.evaluate(async () => { const { api } = await import('/src/api'); window.__sdkPlan = api.getDotnetSdkPlan; });
    await sdkButton().click(); await confirm.locator('.workshop-sdk-copy').waitFor();
    for (const value of ['10.0.404', '9.0.23, 8.0.34', '373 МБ', plan.folder, 'На диске C: ничего не меняется']) assert.ok((await confirm.innerText()).includes(value));
    assert.match(await confirm.innerText(), /Минимальная версия .NET SDK для Synthesis: 5/);
    assert.doesNotMatch(await confirm.innerText(), /200 МБ|8 или новее|всё же появится/);
    await shot('12-dotnet-sdk-confirmation'); await close();

    await page.evaluate(async () => { (await import('/src/api')).api.getDotnetSdkPlan = async () => ({ ...(await window.__sdkPlan()), touchesC: ['Synthesis читает файл настроек: C:\\Users\\Player\\AppData\\Roaming\\Synthesis\\Settings.json'] }); });
    await sdkButton().click(); await confirm.locator('.workshop-sdk-copy li').waitFor();
    assert.equal(await confirm.locator('.workshop-sdk-copy li').count(), 1);
    assert.match(await confirm.innerText(), /Что может затронуть диск C:/);
    assert.ok((await confirm.innerText()).includes('Synthesis читает файл настроек: C:\\Users\\Player\\AppData\\Roaming\\Synthesis\\Settings.json'));
    assert.doesNotMatch(await confirm.innerText(), /На диске C: ничего не меняется/);
    await shot('17-dotnet-sdk-touches-c'); await close();

    await page.evaluate(async () => { (await import('/src/api')).api.getDotnetSdkPlan = async () => ({ ...(await window.__sdkPlan()), installed: true }); });
    await sdkButton().click(); await confirm.getByRole('heading', { name: '.NET SDK уже установлен', exact: true }).waitFor();
    assert.equal(await installSdkButton().count(), 0); await shot('18-dotnet-sdk-already-installed'); await close();

    // Unknown fields and large sizes must also come from the core, always formatted in MB.
    await page.evaluate(async () => { (await import('/src/api')).api.getDotnetSdkPlan = async () => ({ ...(await window.__sdkPlan()),
      sdkVersion: null, runtimes: [], totalBytes: 1536 * 1024 ** 2, folder: 'E:\\Portable SDK', minSdk: '7' }); });
    await sdkButton().click(); await confirm.locator('.workshop-sdk-copy').waitFor();
    assert.match(await confirm.innerText(), /Версия не указана ядром/);
    assert.match(await confirm.innerText(), /Минимальная версия .NET SDK для Synthesis: 7/);
    assert.match((await confirm.innerText()).replace(/[\s\u202f\u00a0]/g, ''), /1536МБ/);
    assert.ok((await confirm.innerText()).includes('E:\\Portable SDK')); await close();
    await page.evaluate(async () => { (await import('/src/api')).api.getDotnetSdkPlan = async () => ({ ...(await window.__sdkPlan()), totalBytes: null }); });
    await sdkButton().click(); await confirm.getByText('Размер не указан ядром', { exact: true }).waitFor(); await close();

    await page.evaluate(async () => { (await import('/src/api')).api.getDotnetSdkPlan = () => new Promise(resolve => { window.__resolveSdk = resolve; }); });
    await sdkButton().click(); await confirm.getByText('Получаем план установки из ядра…', { exact: true }).waitFor();
    assert.equal(await installSdkButton().count(), 0); assert.doesNotMatch(await confirm.innerText(), /На диске C:/);
    await close(); await page.evaluate(async () => window.__resolveSdk(await window.__sdkPlan()));
    assert.equal(await confirm.count(), 0);

    await page.evaluate(async () => { (await import('/src/api')).api.getDotnetSdkPlan = async () => { throw Error('Command get_dotnet_sdk_plan not found'); }; });
    await sdkButton().click(); await confirm.getByRole('alert').waitFor();
    assert.match(await confirm.innerText(), /Эта версия ядра не сообщает план/);
    assert.equal(await installSdkButton().count(), 0); assert.equal(await page.locator('.workshop-card').count(), 6); await close();
    await page.evaluate(async () => { (await import('/src/api')).api.getDotnetSdkPlan = async () => { throw Error('Permission denied'); }; });
    await sdkButton().click(); await confirm.getByRole('alert').waitFor(); assert.match(await confirm.innerText(), /Permission denied/);
    await page.evaluate(async () => { (await import('/src/api')).api.getDotnetSdkPlan = window.__sdkPlan; });
    await confirm.getByRole('button', { name: 'Повторить', exact: true }).click(); await confirm.locator('.workshop-sdk-copy').waitFor();
    await confirm.getByRole('button', { name: 'Установить на диск сборки', exact: true }).click();
    await page.waitForFunction(() => !document.querySelector('[data-tool-id="synthesis"] .workshop-problems').textContent.includes('нужен .NET SDK'));
    const afterSdk = (await call('listTools')).find(row => row.id === 'synthesis');
    assert.equal(afterSdk.state, 'needs-setup');
    assert.equal(afterSdk.needsPrepare, true);
    assert.deepEqual(afterSdk.problems, [fixture.find(row => row.id === 'synthesis').problems[0]]);
    assert.equal(await prepareButton().isEnabled(), true);
    assert.equal(await card('synthesis').getByRole('button', { name: 'Запустить', exact: true }).count(), 0);
    assert.equal((await call('getDotnetSdkPlan')).installed, true);
    checks.push('SDK plan: exact versions/runtimes/MB/folder/minimum, both C: branches, installed without install, null fields, loading/closed request, old-core isolation and retry');

    await card('synthesis').scrollIntoViewIfNeeded(); await shot('19-synthesis-prepare-action');
    await prepareButton().click();
    await confirm.getByRole('heading', { name: 'Подготовить патчеры', exact: true }).waitFor();
    assert.ok((await confirm.innerText()).includes(warning));
    assert.ok((await confirm.innerText()).includes(completionInstruction));
    assert.equal(await openSynthesisButton().isEnabled(), true);
    assert.equal(await card('synthesis').locator('.workshop-running').count(), 0);
    assert.equal((await call('listTools')).find(row => row.id === 'synthesis').lastRun, null);
    await shot('21-synthesis-prepare-confirmation');
    await confirm.getByRole('button', { name: 'Отмена', exact: true }).click();
    assert.equal(await confirm.count(), 0);
    assert.equal((await call('listTools')).find(row => row.id === 'synthesis').lastRun, null);
    checks.push('Synthesis: four steps, exact warning, confirmation cancellation does not launch preparation');
    await page.evaluate(async () => { const { api } = await import('/src/api'); window.__prepare = api.prepareSynthesis;
      api.prepareSynthesis = async () => { throw Error('Command prepare_synthesis not found'); }; });
    await prepare(); await card('synthesis').getByRole('alert').waitFor();
    assert.match(await card('synthesis').getByRole('alert').innerText(), /Подготовка патчеров недоступна в этой версии ядра/);
    assert.equal(await page.locator('.workshop-card').count(), 6);
    assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isEnabled(), true);
    await page.evaluate(async () => { (await import('/src/api')).api.prepareSynthesis = async () => { throw Error('Build failed: patcher example'); }; });
    await prepare(); await card('synthesis').getByText('Build failed: patcher example', { exact: true }).waitFor();
    await page.evaluate(async () => { (await import('/src/api')).api.prepareSynthesis = window.__prepare; });
    await prepare(); await card('synthesis').locator('.workshop-running').waitFor();
    assert.match(await card('synthesis').locator('.workshop-running').innerText(), /Подготовка патчеров/);
    assert.equal(await page.getByRole('button', { name: 'ИГРАТЬ', exact: true }).isDisabled(), true);
    assert.equal(await card('synthesis').getByRole('button', { name: 'Запустить', exact: true }).isDisabled(), true);
    await page.getByRole('button', { name: 'Моды', exact: true }).click(); await tools();
    await card('synthesis').locator('.workshop-result').waitFor();
    assert.match(await card('synthesis').locator('.workshop-result').innerText(), /все патчеры собраны вне VFS \(8 из 8\)/);
    assert.match(await card('synthesis').locator('.workshop-result').innerText(), /00:03/);
    assert.equal(await card('synthesis').getByRole('button', { name: 'Запустить', exact: true }).isEnabled(), true);
    const afterPrepare = (await call('listTools')).find(row => row.id === 'synthesis');
    assert.equal(afterPrepare.state, 'ready');
    assert.equal(afterPrepare.needsPrepare, false);
    assert.deepEqual(afterPrepare.problems, []);
    assert.equal(await prepareButton().count(), 0);
    assert.equal(await card('synthesis').locator('.workshop-steps').count(), 0);
    await card('synthesis').scrollIntoViewIfNeeded(); await shot('20-synthesis-prepare-result');
    await card('synthesis').getByRole('button', { name: 'Запустить', exact: true }).click();
    await card('synthesis').locator('.workshop-running').waitFor(); await card('synthesis').locator('.workshop-result').waitFor();
    assert.match(await card('synthesis').locator('.workshop-result').innerText(), /Synthesis: работа завершена/);
    checks.push('needs-setup after SDK: only the patcher problem remains, both buttons enabled; preparation reports 8/8, clears needsPrepare, unlocks Run; running locks, tab persistence and errors verified');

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
      const sdkPlan = await (await import('/src/api')).api.getDotnetSdkPlan();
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
          if (cmd === 'get_dotnet_sdk_plan') return structuredClone(sdkPlan);
          if (cmd === 'prepare_synthesis') return { message: 'Патчеры собраны: 4', newFiles: 0, changedFiles: 0, outputMod: null, durationMs: 3000, exitCode: 0 };
          if (cmd === 'set_tool_output_mod' || cmd === 'set_tool_path') return fixture[0];
        },
      };
      const expect = (value, label) => { if (!value) throw Error(label); };
      try {
        await tauri.listTools(); await tauri.installTool('pandora'); await tauri.runTool('xedit');
        await tauri.setToolOutputMod('xedit', 'Test'); await tauri.setToolOutputMod('xedit', null);
        await tauri.setToolPath('xedit', 'D:\\Tool.exe'); await tauri.installDotnetSdk();
        expect((await tauri.getDotnetSdkPlan()).sdkVersion === sdkPlan.sdkVersion, 'SDK plan response');
        expect((await tauri.prepareSynthesis()).message === 'Патчеры собраны: 4', 'prepare response');
        expect(trace.some(row => row.cmd === 'install_tool' && row.args.id === 'pandora'), 'install args');
        expect(trace.some(row => row.cmd === 'run_tool' && row.args.id === 'xedit'), 'run args');
        expect(trace.some(row => row.cmd === 'set_tool_output_mod' && row.args.mod === 'Test' && row.args.id === 'xedit'), 'output args');
        expect(trace.some(row => row.cmd === 'set_tool_output_mod' && row.args.mod === null), 'overwrite args');
        expect(trace.some(row => row.cmd === 'set_tool_path' && row.args.exePath === 'D:\\Tool.exe' && row.args.id === 'xedit'), 'path args');
        expect(trace.some(row => row.cmd === 'install_dotnet_sdk'), 'SDK command');
        expect(trace.some(row => row.cmd === 'get_dotnet_sdk_plan' && Object.keys(row.args ?? {}).length === 0), 'SDK plan command');
        expect(trace.some(row => row.cmd === 'prepare_synthesis' && Object.keys(row.args ?? {}).length === 0), 'prepare command');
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
        for (const name of ['getDotnetSdkPlan', 'prepareSynthesis']) {
          try { await tauri[name](); throw Error('must fail'); } catch (error) { expect(/Command .* not found/.test(error.message), `missing ${name}`); }
        }
        let oldEvent;
        const stopOld = tauri.onTools(rows => { oldEvent = rows; });
        await new Promise(resolve => setTimeout(resolve, 30)); stopOld(); expect(oldEvent?.length === 0, 'old snapshot fallback');
        mode = 'error';
        try { await tauri.listTools(); throw Error('must fail'); } catch (error) { expect(error.message === 'Permission denied', 'real error swallowed'); }
        for (const name of ['getDotnetSdkPlan', 'prepareSynthesis']) {
          try { await tauri[name](); throw Error('must fail'); } catch (error) { expect(error.message === 'Permission denied', `real error swallowed: ${name}`); }
        }
        return { commands: [...new Set(trace.map(row => row.cmd))], snapshots: received.length };
      } finally { delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__; }
    });
    checks.push(`IPC: all eight commands/arguments, tools snapshot once, push, early/late unsubscribe, missing-only fallback and real errors (${ipc.commands.length} command names)`);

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
    for (const name of ['qa-failure.png', 'qa-failure.json']) {
      const file = path.join(out, name); if (fs.existsSync(file)) fs.unlinkSync(file);
    }
    fs.writeFileSync(path.join(out, 'qa-report.json'), JSON.stringify({ ok: true, checks, layouts, ipc, errors }, null, 2));
    console.log(JSON.stringify({ ok: true, checks, screenshots: out, errors }, null, 2));
  } catch (error) {
    await page.screenshot({ path: path.join(out, 'qa-failure.png') }).catch(() => {});
    fs.writeFileSync(path.join(out, 'qa-failure.json'), JSON.stringify({ checks, layouts, errors, error: String(error) }, null, 2));
    throw error;
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
