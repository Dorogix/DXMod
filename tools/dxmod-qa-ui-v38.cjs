// «Русификатор» stage A screen (ChatGPT component + lead wiring, 21.11.2026). Mock only:
//   npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v38');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const screen = () => page.getByRole('region', { name: 'Русификатор', exact: true });
  const row = name => screen().locator('.rr-mod-row').filter({ has: page.getByRole('heading', { name, exact: true }) });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`), fullPage: false }); };
  const nav = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const heading = () => page.locator('.workspace-heading h1').innerText();
  const overflow = () => page.evaluate(() => [...document.querySelectorAll('.rr-root, .rr-root *')].filter(el => el.scrollWidth > el.clientWidth + 1 && !['visible', 'hidden', 'clip'].includes(getComputedStyle(el).overflowX)).map(el => el.className));
  const boot = async (theme = 'light') => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    await nav('Русификатор'); await screen().locator('.rr-summary').waitFor();
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);
      // 1. Summary, MCM banner, default filter «Нужен перевод» with «Скрыть мелочи».
      assert.equal(await heading(), 'Русификатор');
      assert.match(await screen().locator('.rr-header__meta').innerText(), /Игра на русском \(sLanguage=RUSSIAN\)/);
      // Stage B (44bf16e) added the partial «Ash Spire Quests» row to the mock: 4/4/1/1, 6 rows needing translation,
      // 8 with trifles — the same expectations as v39.
      assert.deepEqual(await screen().locator('.rr-summary-chip').allInnerTexts(), ['Нет русского 4', 'Частично 4', 'Есть русский 1', 'Нечего переводить 1']);
      assert.notEqual(await screen().locator('.rr-summary-chip--partial').evaluate(e => getComputedStyle(e).color), await screen().locator('.rr-summary-chip--nothing').evaluate(e => getComputedStyle(e).color), '«Частично» has its own amber colour');
      assert.match(await screen().locator('.rr-summary__slots').innerText(), /254 из 254/);
      assert.match(await screen().locator('.rr-mcm').innerText(), /MCM: 2 меню покажут \$ключи/);
      assert.equal(await screen().getByRole('button', { name: 'Нужен перевод' }).getAttribute('aria-pressed'), 'true');
      const names = (await screen().locator('.rr-mod-row__name').allTextContents()).map(s => s.trim());
      assert.deepEqual(names, ['Northern Lanterns Expanded', 'Hearth Tales', 'Ash Spire Quests', 'Better Saddlebags', 'Camp Cooking Plus', 'Quiet Roads'], 'sorted by weight, trifles hidden');
      assert.deepEqual(await overflow(), []);
      await shot(`01-mods-${theme}`);
      checks.push(`${theme}: summary 4/4/1/1, MCM banner, «Нужен перевод» + «Скрыть мелочи», sorted by weight, no overflow`);
      if (theme === 'dark') continue;

      // 2. Filters: trifles, «Есть русский», search.
      await screen().getByLabel('Скрыть мелочи (≤ 3 строки)').uncheck();
      assert.equal(await screen().locator('.rr-mod-row').count(), 8);
      await screen().getByRole('button', { name: 'Есть русский', exact: true }).click();
      assert.deepEqual((await screen().locator('.rr-mod-row__name').allTextContents()).map(s => s.trim()), ['Old Forts Restored']);
      await screen().getByRole('button', { name: 'Все', exact: true }).click();
      await screen().getByPlaceholder('Поиск по моду или плагину').fill('saddle');
      assert.deepEqual((await screen().locator('.rr-mod-row__name').allTextContents()).map(s => s.trim()), ['Better Saddlebags']);
      await screen().getByPlaceholder('Поиск по моду или плагину').fill('');
      checks.push('filters: trifles shown 8, «Есть русский» 1, search by plugin name');

      // 3. Row details: plugin verdict, type chips, examples, menu state and its copy button.
      await screen().getByRole('button', { name: 'Нужен перевод' }).click();
      const lanterns = row('Northern Lanterns Expanded');
      await lanterns.getByRole('button', { name: 'Подробнее' }).click();
      assert.equal(await lanterns.getByRole('button', { name: 'Свернуть' }).getAttribute('aria-expanded'), 'true');
      assert.match(await lanterns.locator('.rr-detail-card').first().innerText(), /английский[\s\S]*оружие 353[\s\S]*Iron Lantern Shield/);
      assert.match(await lanterns.locator('.rr-menu-card').innerText(), /нет русского файла — \$ключи/);
      await shot('02-row-details-light');
      checks.push('row details: verdict, type chips, examples, menu «$ключи»');

      // 4. Hide / show again.
      await row('Quiet Roads').getByRole('button', { name: 'Не показывать' }).click();
      await row('Quiet Roads').waitFor({ state: 'detached' });
      await screen().getByLabel('Показать скрытые').check();
      await row('Quiet Roads').getByRole('button', { name: 'Показать снова' }).click();
      await screen().getByLabel('Показать скрытые').uncheck();
      await row('Quiet Roads').waitFor();
      checks.push('«Не показывать» hides, «Показать скрытые» + «Показать снова» brings it back');

      // 5. MCM copies: plan with a skipped BSA menu, make, the result, then remove.
      await screen().getByRole('button', { name: 'Сделать русские файлы из английских' }).click();
      const dialog = page.locator('.rr-modal');
      await dialog.getByRole('heading', { name: 'Будут созданы' }).waitFor();
      assert.match(await dialog.innerText(), /northernlanterns[\s\S]*Пропущено[\s\S]*bettersaddlebags/);
      await shot('03-copy-plan-light');
      await dialog.getByRole('button', { name: 'Сделать (1)' }).click();
      await dialog.getByText(/Готово: 1 файл в моде/).waitFor();
      await dialog.getByRole('button', { name: 'Закрыть', exact: true }).click();
      await screen().getByText(/Копии MCM лежат в моде/).waitFor();
      assert.match(await screen().locator('.rr-mcm').innerText(), /MCM: 1 меню покажут \$ключи/);
      await row('Northern Lanterns Expanded').locator('.rr-tag', { hasText: 'MCM: копия DXMod' }).waitFor();
      checks.push('MCM copy: plan (1 item, BSA skipped) → «Готово: 1 файл» → banner and row chip update');
      await screen().getByRole('button', { name: 'Убрать все копии' }).click();
      await page.locator('.rr-modal').getByRole('button', { name: 'Убрать копии' }).click();
      await page.locator('.rr-modal').getByText('Копии удалены из мода DXMod.').waitFor();
      await page.locator('.rr-modal').getByRole('button', { name: 'Закрыть', exact: true }).click();
      assert.equal(await screen().getByText(/Копии MCM лежат в моде/).count(), 0);
      checks.push('«Убрать все копии» → confirm → copies gone');

      // 6. Regressions tab and the rebuild button.
      // Stage D (052fd4e) added a third regression («Beast Folk - Patch.esp»); v39 counts 3 the same way.
      await screen().getByRole('tab', { name: /Английские названия поверх русских \(3\)/ }).click();
      assert.match(await screen().getByRole('tabpanel').innerText(), /LightingOverhaulPatch\.esp[\s\S]*412 записей[\s\S]*Riverwood Inn → Таверна Ривервуда/);
      await shot('04-regressions-light');
      await screen().getByRole('button', { name: 'Пересобрать Synthesis' }).click();
      assert.equal(await heading(), 'Инструменты');
      checks.push('regressions tab: rows, examples; «Пересобрать Synthesis» → «Инструменты»');

      // 7. Rescan shows progress, then the report again.
      await nav('Русификатор'); await screen().locator('.rr-summary').waitFor();
      await screen().getByRole('button', { name: 'Проверить снова' }).click();
      await screen().getByText(/Проверено [\d\s]+ из 3\s709 плагинов/).waitFor();
      await screen().getByRole('button', { name: 'Проверить снова' }).and(page.locator(':enabled')).waitFor({ timeout: 8000 });
      checks.push('«Проверить снова»: progress «Проверено N из 3 709 плагинов», then the report');

      // 8. «Показать в списке модов» goes to the mods list.
      await row('Hearth Tales').getByRole('button', { name: 'Показать в списке модов' }).click();
      assert.equal(await heading(), 'Порядок загрузки');
      checks.push('«Показать в списке модов» → «Моды»');

      // 9. Showcase card.
      await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
      const card = page.locator('.feature-card').filter({ has: page.getByRole('heading', { name: 'Русификатор-радар', exact: true }) });
      assert.equal(await card.locator('.soon-mark').innerText(), 'v1 · демо');
      await card.getByRole('button', { name: /Моды без русского, переводы и названия/ }).click();
      assert.equal(await heading(), 'Русификатор');
      checks.push('showcase «Русификатор-радар» v1 · демо → opens the screen');

      // 10. Narrow window.
      await page.setViewportSize({ width: 760, height: 900 });
      await boot('light');
      assert.deepEqual(await overflow(), []);
      // The whole page is wider at 760 px because of the app's launch panel (any tab); the screen itself must fit.
      const box = await screen().boundingBox();
      assert.ok(box && box.x >= 0 && box.x + box.width <= 760, `screen box ${JSON.stringify(box)}`);
      await shot('05-narrow-light');
      checks.push('760 px: no overflow');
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
