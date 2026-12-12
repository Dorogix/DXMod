// Mock only. Start: npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, process.env.DXMOD_QA_OUTPUT || '../design/screenshots/ui-v33');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [], layouts = [];
(async () => {
  // The scroll timing is measured with the GPU (03.12: under SwiftShader software rendering the same code takes ≈ 37 ms a frame,
  // the commit that set the 25 ms bar too — the renderer, not the app; set DXMOD_QA_SWIFTSHADER=1 for the old software path).
  const soft = process.env.DXMOD_QA_SWIFTSHADER === '1' ? ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'] : [];
  const browser = await chromium.launch({ headless: true, args: soft, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1706, height: 1060 }, deviceScaleFactor: 1, reducedMotion: 'reduce', permissions: ['clipboard-read', 'clipboard-write'] });
  const page = await context.newPage(); page.setDefaultTimeout(20000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const screen = () => page.locator('.archives-screen'), dialog = () => page.getByRole('dialog');
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const more = async () => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name: 'BSA/BA2', exact: true }).click(); };
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async (scenario = '', theme = 'light', width = 1706) => {
    await page.setViewportSize({ width, height: width === 1280 ? 1000 : 1060 });
    await page.goto(`http://127.0.0.1:1421/${scenario ? '?archives=' + scenario : ''}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); localStorage.setItem('dx-effects', 'off'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    await more(); await screen().waitFor();
    if (scenario === 'legacy') await page.getByTestId('archives-legacy').waitFor(); else await screen().locator('.ar-header h2').waitFor();
  };
  const pick = async (name, origin) => {
    await screen().getByRole('textbox', { name: 'Фильтр архивов', exact: true }).fill(name);
    const row = screen().locator('.ar-archive-row').filter({ hasText: name }).filter(origin ? { hasText: origin } : {});
    await row.first().click(); await page.waitForFunction(name => document.querySelector('.ar-header h2')?.textContent === name, name);
  };
  const openFolder = async name => { await screen().getByTestId('archive-files').getByRole('button', { name, exact: true }).click(); };
  const openText = async () => { await openFolder('docs'); await openFolder('readme.txt'); await page.getByTestId('archive-text').waitFor(); };
  const close = async () => dialog().getByRole('button', { name: 'Закрыть', exact: true }).click();
  const extract = async () => { await screen().getByRole('button', { name: 'Распаковать всё', exact: true }).click(); await dialog().getByRole('button', { name: 'Распаковать', exact: true }).waitFor(); await page.waitForFunction(() => !document.querySelector('[role=dialog] [role=status]')); };
  const measure = async label => {
    const layout = await page.evaluate(() => { const root = document.querySelector('.archives-screen'), modal = document.querySelector('.ar-dialog'); const elements = [...root.querySelectorAll('button,p,span,strong,h2,h3,dt,dd,input,code'), ...(modal ? modal.querySelectorAll('button,p,span,strong,h2,h3,dt,dd,input,code') : [])].filter(e => e.getClientRects().length); return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, screenWidth: root.clientWidth, screenScrollWidth: root.scrollWidth, minFont: Math.min(...elements.map(e => parseFloat(getComputedStyle(e).fontSize))), listHeight: document.querySelector('.ar-file-viewport')?.clientHeight }; });
    layouts.push({ label, ...layout }); assert(layout.documentWidth <= layout.width, JSON.stringify(layout)); assert(layout.screenScrollWidth <= layout.screenWidth + 1); assert(layout.minFont >= 12, JSON.stringify(layout));
    if (layout.listHeight) assert(layout.listHeight >= 160);
  };
  try {
    await boot();
    const list = await call('listArchives'); assert.equal(list.archives.length, 499); assert.equal(list.archives.reduce((n, r) => n + r.files, 0), 656987);
    for (const [state, count] of [['loaded', 487], ['not-loaded', 4], ['shadowed', 2], ['disabled-mod', 6]]) assert.equal(list.archives.filter(r => r.state === state).length, count);
    assert.equal(list.archives.filter(r => r.modId === null).length, 17); assert.equal(list.archives.filter(r => r.sharedEntries > 0).length, 29); assert.equal(list.archives.filter(r => r.compressed).length, 183); assert.equal(list.archives.filter(r => r.embedNames).length, 24); assert.equal(Math.max(...list.archives.map(r => r.files)), 75408);
    for (const text of ['Загружаются', 'Не загружаются', 'Перекрыты другим модом', 'В выключенных модах']) await screen().getByRole('navigation', { name: 'Группы архивов' }).getByRole('button', { name: new RegExp(text) }).waitFor();
    assert.match(await screen().locator('.ar-header').innerText(), /Skyrim.ini/);
    await screen().locator('.ar-missing summary').click(); assert.match(await screen().locator('.ar-missing').innerText(), /Skyrim - Patch.bsa.*игра его пропускает/);
    await measure('initial'); await shot('01-archives-light'); checks.push('499 BSA, 656,987 entries, 487/4/2/6; 17 Data, 29 shared, 183 compressed, 24 embedded; all four groups and missing INI');

    await pick('Midnight Sun - Textures.bsa'); assert.match(await screen().locator('.ar-header').innerText(), /плагин.*900 записей/s);
    await screen().getByRole('combobox', { name: 'Сортировка архива', exact: true }).selectOption('name-desc');
    await page.waitForFunction(() => document.querySelector('.ar-file-row button')?.textContent === 'textures');
    await screen().getByRole('combobox', { name: 'Сортировка архива', exact: true }).selectOption('size');
    await page.waitForFunction(() => document.querySelector('.ar-file-row button')?.textContent === 'textures');
    await screen().getByRole('combobox', { name: 'Сортировка архива', exact: true }).selectOption('name');
    await screen().getByRole('button', { name: 'со скриптами', exact: true }).click(); await screen().getByRole('button', { name: 'сжатые', exact: true }).click(); assert.equal(await screen().locator('.ar-archive-row').count(), 1);
    await screen().getByRole('button', { name: 'со скриптами', exact: true }).click(); await screen().getByRole('button', { name: 'сжатые', exact: true }).click();
    await openFolder('textures'); await openFolder('sky'); await openFolder('aurora.dds'); await screen().getByRole('img', { name: 'Копия A', exact: true }).waitFor();
    assert.match(await screen().locator('.ar-preview').innerText(), /Перекрыт свободным файлом/); await screen().getByRole('button', { name: 'Альфа', exact: true }).click(); await shot('02-texture-light');
    await screen().getByRole('navigation', { name: 'Папка архива' }).getByRole('button', { name: 'Корень', exact: true }).click(); await openFolder('meshes'); await openFolder('clutter'); await openFolder('chest.nif'); await page.getByTestId('vdata-mesh-canvas').waitFor(); assert.match(await screen().locator('.ar-preview').innerText(), /Перекрыт архивом/); await screen().getByRole('button', { name: 'Каркас', exact: true }).click(); await shot('03-mesh-light');
    await screen().getByRole('navigation', { name: 'Папка архива' }).getByRole('button', { name: 'Корень', exact: true }).click(); await openText(); assert.match(await page.getByTestId('archive-text').innerText(), /прямо из архива/); await shot('04-text-light');
    checks.push('folder browsing/breadcrumbs; shared-data header; script/compression chips; texture/alpha, real mesh canvas/wireframe, text; entry winners');

    await screen().getByRole('combobox', { name: 'Тип файлов в архиве', exact: true }).selectOption('script');
    await page.waitForFunction(() => document.querySelector('.ar-search-results')?.textContent.includes('Найдено 1'));
    assert.equal(await screen().locator('.ar-search-results section').count(), 1);
    await screen().locator('.ar-search-results section button').click(); await page.getByTestId('archive-text').waitFor();
    assert.match(await page.getByTestId('archive-text').innerText(), /Scriptname/); await shot('04b-kind-filter');
    await screen().getByRole('combobox', { name: 'Тип файлов в архиве', exact: true }).selectOption('');
    await screen().getByRole('combobox', { name: 'Область поиска архивов', exact: true }).selectOption('selected');
    await screen().getByRole('textbox', { name: 'Поиск во всех архивах', exact: true }).fill('dragonborn.psc');
    await page.waitForFunction(() => document.querySelector('.ar-search-results')?.textContent.includes('Найдено 1'));
    assert.equal(await screen().locator('.ar-search-results section').count(), 1);
    await screen().getByRole('combobox', { name: 'Область поиска архивов', exact: true }).selectOption('all');
    await page.waitForFunction(() => document.querySelectorAll('.ar-search-results section').length > 1);
    checks.push('directory sorting by name/size; type filter searches the entire selected archive, including source scripts; archive-scoped search');

    await screen().getByRole('textbox', { name: 'Поиск во всех архивах', exact: true }).fill('dragonborn.psc');
    await screen().getByTestId('archive-search-results').locator('section').first().waitFor(); assert((await screen().locator('.ar-search-results section').count()) > 1);
    await screen().locator('.ar-search-results section').first().getByRole('button').first().click(); await page.getByTestId('archive-text').waitFor(); assert.match(await page.getByTestId('archive-text').innerText(), /Scriptname/); await shot('05-global-search');
    await screen().getByRole('button', { name: 'Очистить поиск архивов', exact: true }).click(); assert.match(await screen().locator('.ar-breadcrumbs').innerText(), /scripts.*source/s);
    await pick('Skyrim - Voices_en0.bsa'); assert.match(await screen().locator('.ar-header').innerText(), /Voices_ru0/); await openFolder('sound'); await openFolder('voice'); await openFolder('skyrim.esm');
    await page.waitForFunction(() => document.querySelector('[data-testid=archive-files]')?.getAttribute('aria-rowcount') === '75408');
    assert((await screen().locator('.ar-file-row').count()) < 40);
    await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.listArchive; window.__archivePages = []; api.listArchive = (...args) => { window.__archivePages.push(args[2].offset); return original(...args); }; });
    await screen().getByTestId('archive-files').focus(); await page.keyboard.press('End'); await screen().getByRole('button', { name: 'dialogue_75407.fuz', exact: true }).waitFor();
    const paging = await page.evaluate(() => window.__archivePages); assert(paging.includes(75000)); assert(paging.length < 8, paging.join(',')); assert((await screen().locator('.ar-file-row').count()) < 40);
    const timing = await page.evaluate(async () => { const el = document.querySelector('[data-testid=archive-files]'); const frames = []; let last = performance.now(); for (let i = 0; i < 60; i++) await new Promise(resolve => requestAnimationFrame(now => { frames.push(now - last); last = now; el.scrollTop -= 220; resolve(); })); return { frames: frames.length, meanMs: frames.reduce((a, b) => a + b) / frames.length, p95Ms: frames.sort((a, b) => a - b)[Math.floor(frames.length * .95)] }; });
    layouts.push({ label: 'voices-scroll', ...timing }); assert(timing.meanMs < 25, JSON.stringify(timing)); await shot('06-voices-virtualized'); checks.push('global search grouped by archive; exact hit preview; 75,408 voice entries, <40 mounted rows, direct end-page loading, scroll frame timing');

    await pick('Lux Via.bsa', 'Lux - Via'); assert.match(await screen().locator('.ar-header').innerText(), /тем же именем.*Lux Via meshes update/s);
    await pick('TheCleaner.bsa'); assert.match(await screen().locator('.ar-header').innerText(), /Выключен/);
    await boot('ba2'); await pick('Fallout4 - Textures.ba2'); assert.match(await screen().locator('.ar-header').innerText(), /Skyrim SE такие не загружает/); for (const label of ['Проверить', 'Распаковать всё']) assert(await screen().getByRole('button', { name: label, exact: true }).isDisabled()); await shot('07-ba2'); checks.push('shadowed archive, disabled mod, BA2 other-game explanation and disabled operations');

    await boot(); await pick('Midnight Sun - Textures.bsa'); await screen().getByRole('button', { name: 'Проверить', exact: true }).click(); await page.locator('.app-footer').getByRole('button', { name: 'Остановить', exact: true }).waitFor(); assert(await screen().getByRole('button', { name: 'Проверить', exact: true }).isDisabled());
    await dialog().getByRole('heading', { name: 'Архив цел', exact: true }).waitFor(); assert.match(await dialog().innerText(), /900 файлов хранят общие данные/); await dialog().getByRole('button', { name: 'Скопировать отчёт', exact: true }).click(); assert.match(await page.evaluate(() => navigator.clipboard.readText()), /Архив цел/); await shot('08-check-ok'); await close();
    await screen().getByRole('button', { name: 'проверены', exact: true }).click(); assert.equal(await screen().locator('.ar-archive-row').count(), 1); assert.equal(await screen().getByLabel('Проверен: цел', { exact: true }).count(), 1);
    await screen().getByRole('button', { name: 'Проверить все', exact: true }).click(); await dialog().getByRole('heading', { name: 'Архив цел', exact: true }).waitFor(); assert.equal((await call('listArchives')).archives.filter(r => r.check?.ok).length, 499); await close();
    await boot('errors'); await pick('Midnight Sun - Textures.bsa'); await screen().getByRole('button', { name: 'Проверить', exact: true }).click(); await dialog().getByRole('heading', { name: 'Проверка: найдены ошибки', exact: true }).waitFor(); assert.match(await dialog().locator('.ar-blocked').first().innerText(), /LZ4/); assert.match(await dialog().locator('.ar-notice').last().innerText(), /это нормально/); await shot('09-check-errors'); await close(); await screen().getByRole('button', { name: 'с ошибками', exact: true }).click(); assert.equal(await screen().getByLabel('Проверен: с ошибками', { exact: true }).count(), 1);
    checks.push('check progress, busy lock, ok with shared info, clipboard report, errors before info, integrity dot and checked/error filters');

    await boot(); await pick('Midnight Sun - Textures.bsa'); await openFolder('docs'); await screen().getByRole('checkbox', { name: 'Выбрать readme.txt', exact: true }).check(); await screen().getByRole('button', { name: 'Распаковать выбранное', exact: true }).click(); await page.waitForFunction(() => document.querySelector('.ar-dialog h2')?.textContent.includes('1 файлов'));
    assert.match(await dialog().innerText(), /свободный файл важнее любого архива/); await shot('10-extract-selection'); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    await extract(); await dialog().getByRole('textbox', { name: 'Имя нового мода', exact: true }).fill('../bad'); await dialog().getByRole('alert').waitFor(); assert(await dialog().getByRole('button', { name: 'Распаковать', exact: true }).isDisabled());
    await dialog().getByRole('textbox', { name: 'Имя нового мода', exact: true }).fill('Midnight Sun (распаковано)'); await page.waitForFunction(() => !document.querySelector('.ar-dialog [role=alert]') && !document.querySelector('.ar-dialog [role=status]')); await shot('11-extract-new-mod');
    await dialog().getByRole('button', { name: 'Распаковать', exact: true }).click(); await page.locator('.app-footer').getByRole('button', { name: 'Остановить', exact: true }).waitFor(); await shot('12-extract-progress'); await page.getByTestId('archive-extract-result').waitFor(); assert.match(await dialog().innerText(), /Пропущено 1/); assert.match(await dialog().innerText(), /Новый мод выключен/);
    const created = (await call('listMods')).find(m => m.name === 'Midnight Sun (распаковано)'); assert(created); assert.equal(created.enabled, false);
    const currentArchive = (await call('listArchives')).archives.find(r => r.name === 'Midnight Sun - Textures.bsa');
    const repeated = await call('planExtract', currentArchive.id, 'all', { kind: 'new-mod', name: created.name }); assert(repeated.resolvedPath.endsWith(created.name + ' 2'));
    const overlap = await call('planExtract', currentArchive.id, { paths: ['docs', 'docs\\readme.txt'] }, { kind: 'new-mod', name: 'Overlap' }); assert.equal(overlap.files, 1); assert.equal(overlap.unpackedBytes, 128000);
    await shot('13-extract-result'); await close();
    await extract(); await dialog().getByRole('button', { name: 'В папку вне сборки', exact: false }).click(); await dialog().getByRole('button', { name: 'Выбрать папку', exact: true }).click(); await page.waitForFunction(() => !document.querySelector('.ar-dialog [role=status]')); assert.match(await dialog().innerText(), /D:\\Archive exports/); await shot('14-extract-folder');
    await dialog().getByRole('textbox', { name: 'Папка вне сборки', exact: true }).fill('D:\\TrueAE\\mods'); await dialog().getByRole('alert').filter({ hasText: 'внутри сборки' }).waitFor(); assert(await dialog().getByRole('button', { name: 'Распаковать', exact: true }).isDisabled());
    await dialog().getByRole('textbox', { name: 'Папка вне сборки', exact: true }).fill('D:\\TrueAE\\overwrite'); await dialog().getByRole('alert').filter({ hasText: 'Overwrite DXMod' }).waitFor(); await shot('15-extract-refusal');
    await dialog().getByRole('textbox', { name: 'Папка вне сборки', exact: true }).fill('D:\\Archive exports'); await page.waitForFunction(() => !document.querySelector('.ar-dialog [role=alert]') && !document.querySelector('.ar-dialog [role=status]')); await dialog().getByRole('button', { name: 'Распаковать', exact: true }).click(); await page.getByTestId('archive-extract-result').waitFor(); assert.match(await dialog().innerText(), /новой папке вне сборки/); await close();
    await extract(); await dialog().getByRole('button', { name: 'Распаковать', exact: true }).click(); await page.locator('.app-footer').getByRole('button', { name: 'Остановить', exact: true }).click(); await page.getByTestId('archive-extract-result').waitFor(); assert.match(await dialog().innerText(), /в папке модов ничего не появилось/); await shot('16-extract-cancel'); await close();
    await screen().getByRole('button', { name: 'Проверить', exact: true }).click(); await page.locator('.app-footer').getByRole('button', { name: 'Остановить', exact: true }).click(); await dialog().getByRole('heading', { name: 'Проверка остановлена', exact: true }).waitFor(); await close();
    for (const scenario of ['low-space', 'blocked-mo2']) { await boot(scenario); await extract(); await dialog().getByRole('alert').waitFor(); assert(await dialog().getByRole('button', { name: 'Распаковать', exact: true }).isDisabled()); await shot('17-' + scenario); }
    checks.push('selected extraction, invalid mod name, disabled new-mod target, sizes/free space/loose note, skipped result; folder picker, inside-build and Overwrite refusals, folder result; extraction/check cancel; low-space/MO2 blocks');

    await boot(); await pick('Midnight Sun - Textures.bsa'); await openFolder('textures'); await openFolder('sky'); await openFolder('aurora.dds'); await screen().getByRole('button', { name: 'Открыть в «Данных»', exact: true }).click(); await page.getByTestId('vdata-details').waitFor(); assert.match(await page.getByTestId('vdata-details').innerText(), /aurora.dds/);
    await page.getByRole('button', { name: 'Показать в архиве', exact: true }).click(); await screen().waitFor(); await screen().locator('.ar-header h2').filter({ hasText: 'Skyrim - Textures0.bsa' }).waitFor(); await screen().locator('.ar-preview h3').filter({ hasText: 'aurora.dds' }).waitFor(); await shot('18-data-roundtrip');
    checks.push('Data link opens exact path; archive-copy action returns to exact archive/mod/path and preview');

    for (const [theme, width] of [['light', 1706], ['dark', 1706], ['light', 1280], ['dark', 1280]]) {
      await boot('', theme, width); await pick('Midnight Sun - Textures.bsa'); await openText(); await measure(`screen-${theme}-${width}`); await shot(`19-screen-${theme}-${width}`); await extract(); await measure(`dialog-${theme}-${width}`); await shot(`20-dialog-${theme}-${width}`);
    }
    await boot('legacy'); assert.match(await screen().innerText(), /Старое ядро/); assert.equal(await screen().locator('.ar-header').count(), 0); await shot('21-old-core');
    checks.push('light/dark at 1706/1280: screen/text preview and dialog, >=12px, no document or screen overflow; old-core empty fallback');

    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); const { unavailableArchives } = await import('/src/api/archivesCompat');
      const calls = [], callbacks = new Map(); let id = 0, delivered = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = { transformCallback: fn => { callbacks.set(++id, fn); return id; }, unregisterCallback: id => callbacks.delete(id), invoke: async (cmd, args) => { calls.push({ cmd, args }); return cmd === 'plugin:event|listen' ? 1 : unavailableArchives(); } };
      try {
        const opts = { offset: 500, limit: 500, sort: 'name', desc: false }, search = { archiveId: 'a1', limit: 100 }, preview = { view: 'alpha', face: 2 }, selection = { paths: ['textures'] }, target = { kind: 'new-mod', name: 'X' };
        await tauri.listArchives(); await tauri.listArchive('a1', 'textures', opts); await tauri.searchArchives('dragon*', search); await tauri.previewArchiveEntry('ref', 1024, preview); await tauri.checkArchive('a1'); await tauri.planExtract('a1', selection, target); await tauri.extractArchive('a1', selection, target); await tauri.cancelArchiveTask(); await tauri.pickExtractFolder(); await tauri.revealArchive('a1');
        const off = tauri.onArchives(() => delivered++); await new Promise(r => setTimeout(r, 20)); const handler = callbacks.get(calls.find(c => c.cmd === 'plugin:event|listen').args.handler); handler({ payload: unavailableArchives() }); off(); handler({ payload: unavailableArchives() }); return { calls, delivered, opts, search, preview, selection, target };
      } finally { delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__; }
    });
    assert.deepEqual(adapter.calls.filter(c => !c.cmd.startsWith('plugin:')).slice(0, 10), [ { cmd: 'list_archives', args: {} }, { cmd: 'list_archive', args: { archiveId: 'a1', folder: 'textures', opts: adapter.opts } }, { cmd: 'search_archives', args: { query: 'dragon*', opts: adapter.search } }, { cmd: 'preview_archive_entry', args: { ref: 'ref', size: 1024, opts: adapter.preview } }, { cmd: 'check_archive', args: { archiveId: 'a1' } }, { cmd: 'plan_extract', args: { archiveId: 'a1', selection: adapter.selection, target: adapter.target } }, { cmd: 'extract_archive', args: { archiveId: 'a1', selection: adapter.selection, target: adapter.target } }, { cmd: 'cancel_archive_task', args: {} }, { cmd: 'pick_extract_folder', args: {} }, { cmd: 'reveal_archive', args: { archiveId: 'a1' } } ]);
    assert.equal(adapter.calls.filter(c => c.cmd === 'list_archives').length, 2); assert.equal(adapter.calls.find(c => c.cmd === 'plugin:event|listen').args.event, 'archives'); assert.equal(adapter.delivered, 2);
    const fallback = await page.evaluate(async () => { const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async cmd => { throw `Command ${cmd} not found`; } }; try { const list = await tauri.listArchives(); let error = ''; try { await tauri.extractArchive('a', 'all', { kind: 'new-mod', name: 'X' }); } catch (e) { error = e.message; } return { list, error }; } finally { delete window.__TAURI_INTERNALS__; } });
    assert.equal(fallback.list.generation, -1); assert.deepEqual(fallback.list.archives, []); assert.match(fallback.error, /Старое ядро/);
    const genuine = await page.evaluate(async () => { const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async () => { throw 'Не удалось прочитать оглавление'; } }; try { await tauri.listArchives(); return ''; } catch (e) { return e.message; } finally { delete window.__TAURI_INTERNALS__; } }); assert.equal(genuine, 'Не удалось прочитать оглавление');
    checks.push('all 10 exact Tauri commands/payloads; archives event + one subscribe snapshot + unsubscribe; missing-only fallback, mutation refuses, genuine errors propagate');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, layouts, errors }, null, 2));
    if (fs.existsSync(path.join(output, 'FAILED.png'))) fs.unlinkSync(path.join(output, 'FAILED.png'));
    console.log(JSON.stringify({ passed: true, checks, layouts, screenshots: output }, null, 2));
  } catch (e) { await shot('FAILED').catch(() => {}); fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, layouts, errors, failure: String(e) }, null, 2)); throw e; }
  finally { await browser.close(); }
})().catch(e => { console.error(e); process.exitCode = 1; });
