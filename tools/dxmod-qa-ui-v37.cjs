// «Разбор вылета» card on the «Вылеты» screen (ChatGPT component + lead wiring, 20.11.2026). Mock only:
//   npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v37');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const screen = () => page.getByRole('region', { name: 'Охотник на вылеты', exact: true });
  const card = () => page.locator('.ch-screen .cx-card');
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const nav = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const heading = () => page.locator('.workspace-heading h1').innerText();
  const boot = async (theme = 'light') => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    // Source links go to the system browser: record them instead of opening tabs.
    await page.evaluate(() => { window.__opened = []; window.open = url => { window.__opened.push(String(url)); return null; }; });
    await nav('Вылеты'); await page.locator('.ch-group').first().waitFor();
  };
  const openGroup = async signature => {
    if (await page.locator('.ch-back').count()) await page.locator('.ch-back').click();
    await page.getByRole('button', { name: `Разобрать ${signature}`, exact: true }).click();
    await page.locator('.ch-detail-title').waitFor();
  };
  const explainGroup = async () => { await screen().locator('.ch-actions').first().getByRole('button', { name: 'Объяснить', exact: true }).click(); await card().locator('.cx-card__content, .cx-error').first().waitFor(); };
  // Replaces api.explainCrash with crafted answers (crashId → result | { error } | { delay, result }).
  const patch = answers => page.evaluate(async answers => {
    const { api } = await import('/src/api');
    window.__explainCalls = [];
    api.explainCrash = async crashId => {
      window.__explainCalls.push(crashId);
      const a = answers[crashId];
      if (!a) throw new Error('нет ответа в тесте для ' + crashId);
      if (a.delay) await new Promise(r => setTimeout(r, a.delay));
      if (a.error) throw new Error(a.error);
      return structuredClone(a.result);
    };
  }, answers);
  const overflow = () => page.evaluate(() => [...document.querySelectorAll('.cx-root, .cx-root *')].filter(el => el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX !== 'visible').map(el => el.className));
  const base = (crashId, primary, extra = {}) => ({ crashId, logSha256: 'x', primary, alternatives: [], secondary: [], sameEventAs: null, datasetVersion: 1, unchecked: 2, ...extra });
  const match = (id, title, level = 'medium') => ({ id, tier: 'class', title, text: `${title}: текст.`, confidence: level === 'high' ? 0.85 : 0.6, level, evidence: [], actions: [], fixedBy: null, sources: [] });
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);
      // 1. The actor group: class answer «вероятно», one alternative, one secondary finding.
      await openGroup('SkyrimSE.exe+02B789A');
      await explainGroup();
      assert.equal(await card().count(), 1);
      assert.equal(await card().getByRole('heading', { name: 'Что случилось' }).count(), 1);
      assert.equal(await card().locator('.cx-primary .cx-type-label').innerText(), 'тип вылета');
      assert.equal(await card().locator('.cx-primary .cx-confidence').innerText(), 'вероятно');
      assert.equal(await card().locator('.cx-primary__title').innerText(), 'Вылет при фоновой подгрузке существа или NPC');
      assert.deepEqual(await card().locator('.cx-alternative h4').allInnerTexts(), ['Вылет при загрузке меша']);
      assert.deepEqual(await card().locator('.cx-secondary h4').allInnerTexts(), ['Памяти почти не оставалось']);
      assert.match(await card().locator('.cx-footer').innerText(), /версия 1/);
      await card().locator('summary', { hasText: 'Что в логе на это указывает' }).click();
      await card().locator('summary', { hasText: 'Откуда это известно' }).click();
      assert.equal(await card().locator('.cx-sources a').count(), 3);
      assert.deepEqual(await overflow(), []);
      await shot(`01-actor-${theme}`);
      checks.push(`${theme}: actor card — «вероятно», тип вылета, 1 alternative, 1 secondary, 3 sources, no overflow`);
      if (theme === 'dark') continue;

      // 2. A source link goes to the system browser, the app stays.
      const before = page.url();
      await card().locator('.cx-sources a').first().click();
      assert.deepEqual(await page.evaluate(() => window.__opened), ['https://github.com/alandtse/CrashLoggerSSE']);
      assert.equal(page.url(), before);
      checks.push('source link → openExternal (https), the window does not navigate');

      // 3. The report row: the older report gets its own card; only one card at a time.
      const older = screen().locator('.ch-report').nth(1);
      await older.getByRole('button', { name: 'Объяснить', exact: true }).click();
      await older.locator('.cx-card .cx-card__content').waitFor();
      assert.equal(await card().count(), 1);
      checks.push('report «Объяснить» → card inside that report, the group card closes');
      // 4. «Скрыть».
      await card().getByRole('button', { name: 'Скрыть' }).click();
      assert.equal(await card().count(), 0);
      checks.push('«Скрыть» removes the card');

      // 5. «Найти виновника «Охотником»» → the hunt wizard.
      await explainGroup();
      await card().locator('.cx-primary').getByRole('button', { name: 'Найти виновника «Охотником»' }).click();
      await page.locator('.ch-dialog').waitFor();
      checks.push('action hunt → the «Охотник» wizard opens');
      await boot('light');

      // 6. The save group: «уверенно», three actions; «Пульс Papyrus» opens the Пульс tab.
      await openGroup('skse64_1_6_1170.dll+005D626');
      await explainGroup();
      assert.equal(await card().locator('.cx-primary .cx-confidence').innerText(), 'уверенно');
      assert.equal(await card().locator('.cx-primary .cx-action').count(), 3);
      await shot('02-save-light');
      await card().getByRole('button', { name: 'Посмотреть нагрузку в «Пульсе Papyrus»' }).click();
      assert.equal(await heading(), 'Пульс');
      checks.push('save card «уверенно», 3 actions; pulse → tab «Пульс»');
      await nav('Вылеты'); await page.locator('.ch-group').first().waitFor();
      await openGroup('skse64_1_6_1170.dll+005D626'); await explainGroup();
      await card().getByRole('button', { name: 'Проверить сейв в «Докторе сейвов»' }).click();
      assert.equal(await heading(), 'Сейвы');
      checks.push('save-doctor → tab «Сейвы»');

      // 7. The animation group (one crash): «вероятно»; «Пересобрать Pandora» → «Инструменты».
      await nav('Вылеты'); await page.locator('.ch-group').first().waitFor();
      await openGroup('SkyrimSE.exe+0C3E7A0'); await explainGroup();
      assert.equal(await card().locator('.cx-primary .cx-confidence').innerText(), 'вероятно');
      await card().getByRole('button', { name: 'Пересобрать Pandora', exact: true }).click();
      assert.equal(await heading(), 'Инструменты');
      checks.push('animation card «вероятно»; rebuild-pandora → tab «Инструменты»');

      // 8. Crafted answers: unknown, same event in another group, error, latest click wins.
      await nav('Вылеты'); await page.locator('.ch-group').first().waitFor();
      await patch({
        'actor-2': { result: base('actor-2', null, { sameEventAs: 'old-1' }) },
        'old-1': { result: base('old-1', match('m-old', 'Ответ для того вылета', 'low')) },
        'save-2': { error: 'Лог вылета не найден на диске.' },
        'actor-1': { delay: 900, result: base('actor-1', match('m-slow', 'Медленный ответ')) },
      });
      await openGroup('SkyrimSE.exe+02B789A'); await explainGroup();
      assert.equal(await card().getByRole('heading', { name: 'База этот вылет не знает' }).count(), 1);
      await shot('03-unknown-light');
      await card().getByRole('button', { name: 'Найти виновника', exact: true }).waitFor();
      await card().getByRole('button', { name: 'Объяснить тот вылет' }).click();
      await page.locator('.ch-detail-title code', { hasText: 'SkyrimSE.exe+0C3E7A0' }).waitFor();
      await card().locator('.cx-primary__title', { hasText: 'Ответ для того вылета' }).waitFor();
      assert.equal(await card().locator('.cx-primary .cx-confidence').innerText(), 'возможно');
      checks.push('unknown → «База этот вылет не знает» + «Найти виновника»; «Объяснить тот вылет» opens the other group with its card («возможно»)');
      await openGroup('skse64_1_6_1170.dll+005D626'); await explainGroup();
      assert.equal(await card().getByRole('alert').innerText(), 'Лог вылета не найден на диске.');
      checks.push('error → role=alert with the core message');
      // Latest click wins: the slow answer for actor-1 must not replace the newer actor-2 card.
      await openGroup('SkyrimSE.exe+02B789A');
      await screen().locator('.ch-report').nth(1).getByRole('button', { name: 'Объяснить', exact: true }).click();
      await screen().locator('.ch-actions').first().getByRole('button', { name: 'Объяснить', exact: true }).click();
      await card().locator('.cx-unknown').waitFor();
      await page.waitForTimeout(1200);
      assert.equal(await card().count(), 1);
      assert.equal(await card().locator('.cx-unknown').count(), 1);
      assert.equal(await page.locator('.cx-primary__title', { hasText: 'Медленный ответ' }).count(), 0);
      checks.push('latest click wins: a late answer for an older click is dropped');

      // 10. The showcase card «Разбор вылета» is v1 and opens the «Вылеты» screen.
      await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
      const feature = page.locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Разбор вылета', exact: true }) });
      assert.equal(await feature.locator('.soon-mark').innerText(), 'v1 · демо');
      assert(await feature.evaluate(e => e.classList.contains('available')));
      assert.equal(await page.locator('.feature-card h4', { hasText: 'ИИ-разбор' }).count(), 0);
      await feature.getByRole('button', { name: /Кнопка «Объяснить» у вылета/ }).click();
      await screen().waitFor();
      assert.equal(await heading(), 'Охотник на вылеты');
      checks.push('showcase «Разбор вылета» v1 · демо → opens «Вылеты»');

      // 9. Narrow window: the card wraps without horizontal overflow.
      await page.setViewportSize({ width: 760, height: 900 });
      await boot('light'); await openGroup('SkyrimSE.exe+02B789A'); await explainGroup();
      assert.deepEqual(await overflow(), []);
      const box = await card().boundingBox();
      assert.ok(box && box.width <= 760, `card width ${box && box.width}`);
      await shot('04-actor-narrow');
      checks.push('760 px: no overflow inside the card');
      await page.setViewportSize({ width: 1280, height: 1000 });
    }
    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop/.test(e));
    assert.deepEqual(ignorable, []);
    checks.push('no console or page errors');
    console.log(checks.map((c, i) => `${i + 1}. ${c}`).join('\n'));
    console.log(`OK ${checks.length} checks; screenshots in ${output}`);
  } catch (e) {
    console.log(checks.map((c, i) => `${i + 1}. ${c}`).join('\n'));
    console.error('FAILED:', e.message);
    console.error('errors:', errors);
    await shot('zz-failure').catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
