// Mock only: npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, process.env.DXMOD_QA_OUTPUT || '../design/screenshots/ui-v30');
fs.mkdirSync(output, { recursive: true });
const errors = [], webglErrors = [], checks = [], metrics = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1706, height: 960 }, deviceScaleFactor: 1.5, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); if (/WebGL.*(error|invalid|failed)|GL_INVALID/i.test(e.text())) webglErrors.push(e.text()); });
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const nav = name => page.getByRole('button', { name, exact: true }).click();
  const screen = () => page.locator('.vdata-screen');
  const search = () => page.getByRole('textbox', { name: 'Поиск в Data' });
  const details = () => page.getByTestId('vdata-details');
  const shot = async name => { await page.evaluate(() => document.fonts.ready); if (/^(03|04|05|06|07|08|09)-/.test(name)) { const stage = page.locator('.vd-image-stage,.vd-mesh-stage').first(); if (await stage.count()) await stage.scrollIntoViewIfNeeded(); } await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const selectOption = async (label, name) => { await page.getByRole('combobox', { name: label, exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const boot = async (query = '', theme = 'light', width = 1706, scale = '100', height = width >= 2560 ? 1440 : width < 1400 ? 1000 : 960) => {
    await page.setViewportSize({ width, height });
    await page.goto(`http://127.0.0.1:1421/${query}`);
    await page.evaluate(({ theme, scale }) => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', scale); localStorage.setItem('dx-effects', 'off'); }, { theme, scale });
    await page.reload(); await page.locator('.mod-row').first().waitFor();
    await page.evaluate(async () => {
      const { api, apiMode } = await import('/src/api'); if (apiMode !== 'mock') throw new Error('QA must use mock on 1421');
      window.__vdataCalls = [];
      for (const method of ['listVData', 'searchVData', 'getFileOrigins', 'compareOrigins', 'getTexturePreview', 'getConflictPreview', 'getMeshPreview', 'revealVDataFile']) {
        const original = api[method]; api[method] = (...args) => { window.__vdataCalls.push({ method, args }); return original(...args); };
      }
    });
    await nav('Данные'); await page.locator('[data-path="grass"]').waitFor();
  };
  const findFile = async name => { await search().fill(name); await page.locator('.vd-row').filter({ hasText: name }).first().click(); await details().locator('h2').waitFor(); };
  const waitTexture = () => page.waitForFunction(() => { const imgs = [...document.querySelectorAll('.vd-image-stage img')]; return imgs.length && imgs.every(i => i.complete && i.naturalWidth); });
  const assertTextureVisible = async label => {
    const visibility = await page.locator('.vd-image-stage[data-mode="Шторка"]').evaluate(el => {
      const image = el.getBoundingClientRect(), panel = el.closest('.vd-detail-scroll').getBoundingClientRect();
      return { width: innerWidth, height: innerHeight, imageTop: image.top, imageBottom: image.bottom,
        fullyVisible: image.top >= Math.max(0, panel.top) - 1 && image.bottom <= Math.min(innerHeight, panel.bottom) + 1 && image.left >= panel.left && image.right <= panel.right };
    });
    layouts.push({ label, ...visibility }); assert(visibility.fullyVisible, `${label}: curtain clipped without manual scrolling`);
    assert.equal(await page.getByRole('slider', { name: 'Шторка сравнения' }).isVisible(), true);
  };
  const measure = async label => {
    const layout = await page.evaluate(() => {
      const roots = [...document.querySelectorAll('.vdata-screen,.vd-columns,.vd-file-details,.vd-preview,.vd-filters')].filter(e => e.getClientRects().length);
      const texts = [...document.querySelectorAll('.vdata-screen button,.vdata-screen p,.vdata-screen code,.vd-preview span')].filter(e => e.getClientRects().length);
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, minFont: Math.min(...texts.map(e => parseFloat(getComputedStyle(e).fontSize))), overflow: roots.filter(e => e.scrollWidth > e.clientWidth + 3).map(e => e.className), listHeight: document.querySelector('.vd-viewport')?.clientHeight };
    }); layouts.push({ label, ...layout }); assert(layout.documentWidth <= layout.width, `${label}: document overflow`); assert(layout.minFont >= 12, `${label}: font below 12px`); assert.deepEqual(layout.overflow, [], `${label}: content overflow`); assert(layout.listHeight >= 180);
  };
  try {
    await boot();
    assert.deepEqual(await page.locator('.nav-tab').allTextContents(), ['Моды', 'Плагины', 'Данные', 'Загрузки', 'Инструменты']);
    assert.match((await screen().locator('.vd-status').innerText()).replaceAll('\u00a0', ' '), /1 259 781 файл.*404 437.*41 669/);
    await screen().locator('.vd-status summary').click(); assert.match(await screen().innerText(), /MarketplaceTextures.bsa/); await screen().locator('.vd-status summary').click();
    assert.equal(await page.evaluate(() => performance.getEntriesByType('resource').some(e => /VDataMesh|three\.module|OrbitControls/.test(e.name))), false);
    await shot('00-data-root-light'); checks.push('tab follows Plugins; real-build totals, archive notes; three.js absent before mesh');

    await nav('Моды');
    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    const showcase = page.getByRole('dialog', { name: 'Фишки DXMod', exact: true });
    const dataFeature = root => root.locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Конфликты наглядно / Виртуальный Data', exact: true }) });
    const assertDataFeature = async root => {
      const feature = dataFeature(root);
      assert.match(await feature.getAttribute('class'), /\bavailable\b/);
      assert.equal(await feature.locator('.soon-mark').innerText(), 'v1 · демо');
      assert.doesNotMatch(await feature.innerText(), /скоро/);
      // «Карта клавиш» stopped being «скоро» in UI v35 (607abf2); v35 checks its own mark «v1 · демо» the same way.
      assert.equal(await root.locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Карта клавиш', exact: true }) }).locator('.soon-mark').innerText(), 'v1 · демо');
      return feature;
    };
    const modalFeature = await assertDataFeature(showcase);
    await shot('15-features-light');
    await modalFeature.getByTitle('Открыть Данные', { exact: true }).click();
    await screen().waitFor(); assert.equal(await showcase.count(), 0);
    assert.equal(await page.locator('.nav-tab.active').innerText(), 'Данные');
    await nav('Инструменты');
    const toolsFeature = await assertDataFeature(page.locator('.workshop-screen'));
    await toolsFeature.getByTitle('Открыть Данные', { exact: true }).click();
    await screen().waitFor(); await page.locator('[data-path="grass"]').waitFor();
    assert.equal(await page.locator('.nav-tab.active').innerText(), 'Данные');
    checks.push('Data feature is available without soon badge; showcase closes and both feature entry points open Data; other planned cards unchanged');

    await page.locator('[data-path="grass"]').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="vdata-total"]')?.textContent.includes('78'));
    const viewport = page.getByTestId('vdata-viewport');
    const perf = await viewport.evaluate(async el => {
      const times = [], longTasks = [];
      const observer = new PerformanceObserver(list => longTasks.push(...list.getEntries().map(e => e.duration))); observer.observe({ type: 'longtask', buffered: false });
      let previous = performance.now();
      for (let i = 0; i < 90; i++) { await new Promise(requestAnimationFrame); const now = performance.now(); times.push(now - previous); previous = now; el.scrollTop = i * 450; }
      observer.disconnect(); return { frames: times.length, p95: [...times].sort((a,b) => a-b)[Math.floor(times.length * .95)], maxFrame: Math.max(...times), longTasks, mounted: el.querySelectorAll('[role="row"]').length };
    });
    metrics.push({ scrolling: perf }); assert(perf.mounted < 40, 'list mounted too many rows'); assert(perf.p95 < 60, `scroll p95 ${perf.p95} ms`); assert(perf.longTasks.every(n => n < 150), 'scroll long task');
    await viewport.focus(); await page.keyboard.press('End'); await page.getByRole('row', { name: 'tamriel.78377.cgid', exact: true }).waitFor();
    const pages = await page.evaluate(() => window.__vdataCalls.filter(c => c.method === 'listVData' && c.args[0] === 'grass').map(c => c.args[1]));
    assert(pages.every(o => o.limit <= 500)); assert(pages.some(o => o.offset >= 78000)); assert(pages.length < 20, 'jump should request the final page directly');
    await shot('01-grass-78378-light'); checks.push('78,378-entry folder: bounded DOM, measured scrolling, paging <=500, direct End jump');
    await screen().getByRole('button', { name: 'Только конфликты', exact: true }).click(); await page.waitForFunction(() => document.querySelector('[data-testid="vdata-total"]')?.textContent.includes('17 элементов'));
    assert((await page.locator('.vd-badge').count()) > 0 && (await page.locator('.vd-badge').count()) <= 17);
    await screen().getByRole('button', { name: 'Сбросить фильтры', exact: true }).click();
    await page.getByRole('button', { name: 'Data', exact: true }).click();
    await selectOption('Тип файла', 'Тип: Меши'); await page.locator('[data-path="meshes"]').waitFor(); assert.equal(await page.locator('[data-path="textures"]').count(), 0);
    await screen().getByRole('button', { name: 'Сбросить фильтры', exact: true }).click();
    await selectOption('Источник файлов', 'Источник: Архивы'); await findFile('aurora.dds'); await waitTexture(); assert.match(await details().innerText(), /архив Skyrim - Textures0\.bsa/); // vanilla name since UI v33 (60ddfae)
    await screen().getByRole('button', { name: 'Сбросить фильтры', exact: true }).click();
    await page.getByRole('combobox', { name: 'Мод в Data', exact: true }).click();
    await page.locator('.dropdown-search input').fill('Static Mesh'); await page.getByRole('option').filter({ hasText: 'Static Mesh' }).first().click();
    await search().fill('smim_upperchest.dds'); await page.locator('.vd-row').filter({ hasText: 'smim_upperchest.dds' }).first().waitFor();
    const filtered = await page.evaluate(() => window.__vdataCalls.filter(c => c.method === 'searchVData').slice(-1)[0]); assert.equal(typeof filtered.args[1].modId, 'number');
    await screen().getByRole('button', { name: 'Сбросить фильтры', exact: true }).click();
    await findFile('smim_upperchest.dds'); await waitTexture();
    await assertTextureVisible('curtain-on-selection-1706'); await shot('02-origins-curtain-light');
    assert.match(await details().innerText(), /побеждает/); assert.match(await details().innerText(), /загружает SMIM-SE-Merged-All.esp/);
    await details().getByRole('button', { name: 'Сравнить содержимое', exact: true }).click(); await page.waitForFunction(() => document.querySelector('.vd-origins')?.textContent.includes('отличается'));
    await details().getByRole('button', { name: 'Открыть папку', exact: true }).click(); assert((await page.evaluate(() => window.__vdataCalls)).some(c => c.method === 'revealVDataFile'));
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']); await details().getByRole('button', { name: 'Скопировать путь', exact: true }).click(); assert.equal(await page.evaluate(() => navigator.clipboard.readText()), 'textures\\clutter\\smim\\smim_upperchest.dds');
    checks.push('conflict/type/source/searchable-mod filters; debounced search; winner/archive details, byte compare, reveal, clipboard');

    for (const name of ['RGBA', 'Альфа', 'R', 'G', 'B', 'RGB']) { await details().getByRole('button', { name, exact: true }).click(); await waitTexture(); }
    const range = page.getByRole('slider', { name: 'Шторка сравнения' }); await range.focus(); const old = Number(await range.inputValue()); await page.keyboard.press('ArrowRight'); assert.equal(Number(await range.inputValue()), old + 1);
    await details().getByRole('button', { name: 'Рядом', exact: true }).click(); await shot('03-side-light');
    assert.equal(await details().getByRole('button', { name: 'Разница', exact: true }).isDisabled(), true);
    await details().getByRole('button', { name: '1:1', exact: true }).click(); assert.match(await details().innerText(), /Размеры разные/);
    await page.getByRole('combobox', { name: 'Копия B', exact: true }).click(); await page.getByRole('option').filter({ hasText: 'SMIM.bsa' }).click(); await waitTexture();
    await page.getByRole('combobox', { name: 'Копия A', exact: true }).click(); await page.getByRole('option').filter({ hasText: 'Static Mesh' }).click(); await waitTexture();
    await details().getByRole('button', { name: 'Разница', exact: true }).click(); await details().getByRole('img', { name: 'Разница пикселей, усиление ×4' }).count();
    await page.locator('canvas[aria-label="Разница пикселей, усиление ×4"]').waitFor();
    await shot('04-difference-light');
    await findFile('stars_n.dds'); await waitTexture(); await details().getByRole('button', { name: 'Рельеф', exact: true }).click(); await waitTexture(); assert.equal(await details().getByRole('button', { name: 'Блеск', exact: true }).count(), 1);
    await details().getByRole('button', { name: 'Блеск', exact: true }).click(); await waitTexture(); await shot('05-normal-alpha-light');
    await findFile('clouds_wide.dds'); await waitTexture(); assert.match(await details().innerText(), /Пропорции разные/);
    await findFile('identical.dds'); await waitTexture(); await details().getByRole('button', { name: 'Сравнить содержимое', exact: true }).click(); await page.locator('.vd-identical').waitFor();
    checks.push('all texture channels, normal relief/gloss, keyboard curtain, pair pickers, true pixel difference, 1:1, size/aspect warnings, identical copies');

    await findFile('chest.nif'); await page.getByTestId('vdata-mesh-canvas').waitFor();
    await page.waitForFunction(() => document.querySelector('.vd-mesh-info')?.textContent.includes('треугольников'));
    assert.equal(await page.getByTestId('vdata-mesh-canvas').count(), 1); assert.equal(await page.locator('.vd-mesh-info>div').count(), 2);
    await details().getByRole('button', { name: 'Каркас', exact: true }).click(); await details().getByRole('button', { name: 'Без текстур', exact: true }).click();
    const canvas = page.getByTestId('vdata-mesh-canvas'), bounds = await canvas.boundingBox();
    await page.mouse.move(bounds.x + bounds.width / 3, bounds.y + bounds.height / 2); await page.mouse.down(); await page.mouse.move(bounds.x + bounds.width / 3 + 40, bounds.y + bounds.height / 2 + 30, { steps: 8 }); await page.mouse.up();
    await details().getByRole('button', { name: 'Сбросить вид', exact: true }).click(); await shot('06-mesh-light');
    await findFile('chest_le.nif'); await page.getByTestId('vdata-mesh-canvas').waitFor(); assert.match(await details().innerText(), /Skyrim LE/);
    await findFile('particles.nif'); await page.locator('.vd-mesh-info').waitFor(); assert.match(await details().innerText(), /только частицы/); assert.equal(await page.getByTestId('vdata-mesh-canvas').count(), 0);
    assert.equal(await page.locator('.vd-mesh-stage').isVisible(), false);
    await page.evaluate(async () => {
      const { api } = await import('/src/api'); const original = api.getMeshPreview;
      api.getMeshPreview = async (...args) => {
        const result = await original(...args);
        if (!window.__emptyMeshMode || !args[0].endsWith('chest.nif')) return result;
        return { ...result, geometryUrl: window.__emptyMeshMode === 'url' ? result.geometryUrl : null, parts: [], note: null,
          info: { ...result.info, parts: 0, vertices: 0, triangles: 0, bounds: null, skipped: [
            { type: 'BSTriShape', count: 2, reason: 'Повреждённые вершины' },
            { type: 'BSTriShape', count: 1, reason: 'Повреждённые индексы' },
          ] } };
      };
    });
    for (const mode of ['null', 'url']) {
      await page.evaluate(mode => { window.__emptyMeshMode = mode; }, mode);
      await findFile('chest.nif');
      const fallback = details().getByRole('status').filter({ hasText: 'Эту модель не удалось показать:' });
      await fallback.first().waitFor(); assert.equal(await fallback.count(), 2);
      for (const text of await fallback.allTextContents()) assert.equal(text, 'Эту модель не удалось показать: Повреждённые вершины; Повреждённые индексы');
      assert.equal(await page.locator('.vd-mesh-info p').filter({ hasText: 'Пропущено: BSTriShape' }).count(), 4);
      assert.equal(await page.getByTestId('vdata-mesh-canvas').count(), 0); assert.equal(await page.locator('.vd-mesh-stage').isVisible(), false);
      if (mode === 'null') await shot('14-mesh-all-skipped-light');
      await findFile('particles.nif'); await page.locator('.vd-mesh-info').waitFor();
    }
    await page.evaluate(() => { delete window.__emptyMeshMode; });
    checks.push('repeated skipped block types retain both reasons without React key errors; no blank stage/canvas when all parts are skipped, with or without a geometry URL');
    await page.evaluate(() => { window.__canvasGetContext = HTMLCanvasElement.prototype.getContext; HTMLCanvasElement.prototype.getContext = function(type, ...args) { return type === 'webgl2' ? null : window.__canvasGetContext.call(this, type, ...args); }; });
    await findFile('chest.nif'); await page.waitForFunction(() => document.querySelector('.vd-mesh')?.textContent.includes('3D-просмотр недоступен в этом окне'));
    await page.evaluate(() => { HTMLCanvasElement.prototype.getContext = window.__canvasGetContext; delete window.__canvasGetContext; });
    await details().getByRole('button', { name: 'Повторить 3D', exact: true }).click(); await page.getByTestId('vdata-mesh-canvas').waitFor();
    await page.getByRole('button', { name: 'Корень игры (Root)', exact: true }).click(); await page.getByRole('row', { name: 'skse64_loader.exe', exact: true }).click(); assert.match(await details().innerText(), /рядом с SkyrimSE.exe/);
    checks.push('lazy 3D: binary buffer, textured parts, one canvas/two viewports, orbit, wireframe, reset, LE/particles, unavailable WebGL and retry; Root');

    await nav('Моды');
    await page.evaluate(async () => {
      const { api } = await import('/src/api'); const original = api.getModConflicts;
      api.getModConflicts = async id => { const r = await original(id); return { ...r, overwrittenByTotal: r.overwrittenBy.length + 2200 }; };
    });
    await page.locator('.conflict-counts').filter({ has: page.locator('.loses').filter({ hasText: /[1-9]/ }) }).first().click(); await page.locator('.vd-conflict-action').first().waitFor();
    const conflict = page.locator('.conflict-files>div').filter({ has: page.getByRole('button', { name: 'Сравнить', exact: true }) }).first();
    const conflictPath = await conflict.locator('code').innerText();
    await conflict.getByRole('button', { name: 'Сравнить', exact: true }).click(); await page.getByRole('dialog', { name: 'Сравнение файла', exact: true }).waitFor(); await waitTexture(); await shot('07-conflict-modal-light');
    await page.getByRole('button', { name: 'Закрыть окно', exact: true }).click();
    await conflict.getByRole('button', { name: 'Открыть в «Данных»', exact: true }).click(); await details().locator('code').waitFor(); assert.equal(await details().locator('code').innerText(), conflictPath.replaceAll('/', '\\'));
    await page.locator('.vd-row[aria-selected="true"]').waitFor();
    await nav('Моды'); await page.locator('.conflict-counts').filter({ has: page.locator('.loses').filter({ hasText: /[1-9]/ }) }).first().click(); await page.getByRole('button', { name: 'Все в «Данных»', exact: true }).click(); assert.match(await page.getByRole('combobox', { name: 'Мод в Data', exact: true }).innerText(), /Мод:/);
    await nav('Моды'); await page.locator('.mod-row').first().dblclick(); await page.locator('.vd-inspector-files').waitFor(); assert.match(await page.locator('.vd-inspector-files').innerText(), /файлов.*побеждает.*проигрывает/s); await page.locator('.vd-inspector-files').getByRole('button').click(); assert.equal(await page.getByRole('dialog').count(), 0);
    await nav('Моды'); await page.locator('.conflict-counts').filter({ has: page.locator('.loses').filter({ hasText: /[1-9]/ }) }).first().click(); await page.locator('.vd-conflict-action').first().waitFor();
    const meshConflict = page.locator('.conflict-files>div').filter({ hasText: '.nif' }).first(); await meshConflict.getByRole('button', { name: 'Сравнить', exact: true }).click(); await page.getByTestId('vdata-mesh-canvas').waitFor(); await shot('08-mesh-modal-light'); await page.keyboard.press('Escape');
    checks.push('inline DDS/NIF compare modals; file/folder selection and mod-filter cap links; inspector file totals/navigation');

    await page.evaluate(async () => {
      const { api } = await import('/src/api'); const original = api.getModConflicts;
      api.getModConflicts = async id => { const r = await original(id); return { ...r, overwrittenBy: [{ path: 'grass/tamriel.78377.cgid', otherModId: id, otherModName: 'Seasonal Grass Cache' }], overwrittenByTotal: 1 }; };
    });
    await nav('Данные'); await nav('Моды'); await page.locator('.conflict-counts').filter({ has: page.locator('.loses').filter({ hasText: /[1-9]/ }) }).first().click();
    await page.getByRole('button', { name: 'Открыть в «Данных»', exact: true }).first().click(); await page.getByRole('row', { name: 'tamriel.78377.cgid', exact: true }).waitFor(); assert.equal(await page.getByRole('row', { name: 'tamriel.78377.cgid', exact: true }).getAttribute('aria-selected'), 'true');
    await details().getByRole('button', { name: 'Показать в моде', exact: true }).click(); await page.locator('.mod-row[aria-selected="true"]').filter({ hasText: 'Seasonal Grass Cache' }).waitFor();
    checks.push('incoming deep file link locates/selects final grass page; Show in mod focuses the actual mod');

    await boot();
    await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.searchVData; window.__failSearch = true; api.searchVData = (...args) => { if (args[0] === 'retry-fixture' && window.__failSearch) { return Promise.reject(new Error('Временная ошибка поиска')); } return original(...args); }; });
    await search().fill('retry-fixture'); await page.locator('.vd-list-error').waitFor(); await page.evaluate(() => { window.__failSearch = false; }); await page.locator('.vd-list-error').getByRole('button', { name: 'Повторить', exact: true }).click(); await page.waitForFunction(() => !document.querySelector('.vd-list-error') && document.querySelector('[data-testid="vdata-total"]')?.textContent === 'Найдено 0');
    checks.push('search failure retries the same query without switching to folder contents');

    await boot(); await page.locator('[data-path="grass"]').click(); await selectOption('Профиль', 'V5.4 LORE');
    await page.waitForFunction(async () => (await (await import('/src/api')).api.getInstance()).activeProfile === 'V5.4 LORE');
    await screen().getByRole('button', { name: 'grass', exact: true }).waitFor(); await page.getByRole('row', { name: 'tamriel.00000.cgid', exact: true }).waitFor();
    await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.listVData; api.listVData = async (p, opts) => { if (p === 'grass' && (await api.getInstance()).activeProfile === 'V5.4 CLASSIC') throw new Error('Папка grass не найдена'); return original(p, opts); }; });
    await selectOption('Профиль', 'V5.4 CLASSIC'); await page.locator('[data-path="grass"]').waitFor(); assert.equal(await screen().getByRole('button', { name: 'grass', exact: true }).count(), 0);
    checks.push('profile change preserves folder; missing folder falls back to nearest parent');

    for (const theme of ['light', 'dark']) {
      await boot('', theme, 1600, '100', 900); await findFile('smim_upperchest.dds'); await waitTexture();
      await assertTextureVisible(`curtain-on-selection-1600-900-${theme}`); await measure(`${theme}-1600-900`); await shot(`12-curtain-1600-900-${theme}`);
      // Selection must also reveal a new curtain after scrolling down to the sources of the previous file.
      await details().locator('.vd-sources').evaluate(el => el.scrollIntoView({ block: 'end' }));
      await findFile('smim_upperchest_n.dds'); await waitTexture(); await assertTextureVisible(`curtain-after-sources-1600-900-${theme}`);
    }
    checks.push('1600×900 light/dark: entire curtain image visible on selection without test scrolling, including after visiting previous sources');

    await boot(); await search().fill('tamriel');
    const cappedNotice = screen().getByRole('status').filter({ hasText: 'Показаны первые' }); await cappedNotice.waitFor();
    assert.equal((await cappedNotice.innerText()).replaceAll('\u00a0', ' '), 'Показаны первые 1 000 из 78 378 — уточните запрос');
    assert.equal(await page.getByTestId('vdata-viewport').getAttribute('aria-rowcount'), '1000'); await shot('13-search-capped-light');
    await search().fill('tamriel.78377.cgid'); await page.getByRole('row', { name: 'tamriel.78377.cgid', exact: true }).waitFor(); assert.equal(await cappedNotice.count(), 0);
    await search().fill(''); await page.locator('[data-path="grass"]').waitFor(); assert.equal(await cappedNotice.count(), 0);
    checks.push('capped search reports returned 1,000 of 78,378 matches with exact Russian copy; refinement and clearing remove the cap notice');

    for (const [theme, width, scale] of [['light', 1706, '100'], ['dark', 1706, '100'], ['light', 1280, '100'], ['dark', 1280, '100'], ['light', 2560, '150'], ['dark', 2560, '150']]) {
      await boot('', theme, width, scale); await findFile('smim_upperchest.dds'); await waitTexture(); await measure(`${theme}-${width}-${scale}`); await shot(`09-${theme}-${width}-${scale}`);
    }
    checks.push('light/dark/compact and 2560×1440 at 150% layouts; no overflow, text >=12px');
    await boot('?vdata=building'); assert.match(await screen().innerText(), /Архивы ещё читаются/); await shot('10-archives-building');
    await boot(); await page.goto('http://127.0.0.1:1421/?vdata=legacy'); await page.locator('.mod-row').first().waitFor(); await nav('Данные'); await page.getByRole('heading', { name: 'Нужна новая версия ядра' }).waitFor(); assert.match(await screen().innerText(), /Старое ядро/); await shot('11-old-core-light'); await nav('Моды'); await page.locator('.mod-row').first().waitFor();
    checks.push('archive-building status; old-core fallback keeps the rest of the app usable');

    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); const calls = [], callbacks = new Map(); let id = 0, delivered = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = { transformCallback: fn => { callbacks.set(++id, fn); return id; }, unregisterCallback: id => callbacks.delete(id), invoke: async (cmd, args) => { calls.push({ cmd, args }); return cmd === 'plugin:event|listen' ? 1 : { generation: 7 }; } };
      try {
        await tauri.getVDataStatus(); await tauri.listVData('grass', { offset: 78000, limit: 378 }); await tauri.searchVData('*.dds', { limit: 1000, modId: 4 }); await tauri.getFileOrigins('x.dds'); await tauri.compareOrigins('x.dds'); await tauri.getTexturePreview('x.dds', 'opaque', 2048, { view: 'alpha' }); await tauri.getConflictPreview('x.dds', null, 'b', 1024); await tauri.getMeshPreview('x.nif', 'opaque'); await tauri.revealVDataFile('x.dds', 'opaque');
        const stop = tauri.onVData(() => delivered++); await new Promise(r => setTimeout(r, 20));
        const handler = callbacks.get(calls.find(c => c.cmd === 'plugin:event|listen').args.handler); handler({ payload: { generation: 8 } }); stop(); handler({ payload: { generation: 9 } }); return { calls, delivered };
      } finally { delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__; }
    });
    assert.deepEqual(adapter.calls.filter(c => !c.cmd.startsWith('plugin:')).slice(0, 9), [
      { cmd: 'get_vdata_status', args: {} }, { cmd: 'list_vdata', args: { path: 'grass', opts: { offset: 78000, limit: 378 } } }, { cmd: 'search_vdata', args: { query: '*.dds', opts: { limit: 1000, modId: 4 } } }, { cmd: 'get_file_origins', args: { path: 'x.dds' } }, { cmd: 'compare_origins', args: { path: 'x.dds' } }, { cmd: 'get_texture_preview', args: { path: 'x.dds', origin: 'opaque', size: 2048, opts: { view: 'alpha' } } }, { cmd: 'get_conflict_preview', args: { path: 'x.dds', a: null, b: 'b', size: 1024 } }, { cmd: 'get_mesh_preview', args: { path: 'x.nif', origin: 'opaque' } }, { cmd: 'reveal_vdata_file', args: { path: 'x.dds', origin: 'opaque' } },
    ]);
    assert.equal(adapter.calls.filter(c => c.cmd === 'get_vdata_status').length, 2); assert.equal(adapter.calls.find(c => c.cmd === 'plugin:event|listen').args.event, 'vdata'); assert.equal(adapter.delivered, 2);
    const fallback = await page.evaluate(async () => { const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async cmd => { throw `Command ${cmd} not found`; } }; try { return await tauri.getVDataStatus(); } finally { delete window.__TAURI_INTERNALS__; } }); assert.equal(fallback.state, 'error'); assert.match(fallback.message, /Старое ядро/);
    const realError = await page.evaluate(async () => { const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async () => { throw 'Индекс повреждён'; } }; try { await tauri.getVDataStatus(); return ''; } catch (e) { return e.message; } finally { delete window.__TAURI_INTERNALS__; } }); assert.equal(realError, 'Индекс повреждён');
    checks.push('Tauri 9 exact commands/payloads, vdata event + one initial snapshot, unsubscribe, missing-command-only fallback');
    assert.deepEqual(errors, []); assert.deepEqual(webglErrors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, metrics, layouts, errors, webglErrors, adapter }, null, 2));
    if (fs.existsSync(path.join(output, 'FAILED.png'))) fs.unlinkSync(path.join(output, 'FAILED.png'));
    console.log(JSON.stringify({ passed: true, checks, metrics, screenshots: output }, null, 2));
  } catch (error) { await shot('FAILED').catch(() => {}); fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, metrics, layouts, errors, webglErrors, failure: String(error) }, null, 2)); throw error; }
  finally { await browser.close(); }
})().catch(e => { console.error(e); process.exitCode = 1; });
