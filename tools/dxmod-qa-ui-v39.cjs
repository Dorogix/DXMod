// «Русификатор» stages A + B (ChatGPT components + lead wiring, 21.11.2026): the radar and the Nexus
// translation search. Mock only:
//   npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v39');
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
      assert.deepEqual(await screen().locator('.rr-summary-chip').allInnerTexts(), ['Нет русского 4', 'Частично 4', 'Есть русский 1', 'Нечего переводить 1']);
      assert.notEqual(await screen().locator('.rr-summary-chip--partial').evaluate(e => getComputedStyle(e).color), await screen().locator('.rr-summary-chip--nothing').evaluate(e => getComputedStyle(e).color), '«Частично» has its own amber colour');
      assert.match(await screen().locator('.rr-summary__slots').innerText(), /254 из 254/);
      assert.match(await screen().locator('.rr-mcm').innerText(), /MCM: 2 меню покажут \$ключи/);
      assert.equal(await screen().getByRole('button', { name: 'Нужен перевод' }).getAttribute('aria-pressed'), 'true');
      const names = (await screen().locator('.rr-mod-row__name').allTextContents()).map(s => s.trim());
      assert.deepEqual(names, ['Northern Lanterns Expanded', 'Hearth Tales', 'Ash Spire Quests', 'Better Saddlebags', 'Camp Cooking Plus', 'Quiet Roads'], 'sorted by weight, trifles hidden');
      assert.deepEqual(await overflow(), []);
      const scroll = await screen().evaluate(el => ({ oy: getComputedStyle(el).overflowY, sh: el.scrollHeight, ch: el.clientHeight, results: el.querySelector('.rr-results').getBoundingClientRect().height, list: el.querySelector('.rr-mod-list').scrollHeight }));
      assert.equal(scroll.oy, 'auto', 'the screen scrolls itself');
      assert.ok(scroll.results >= scroll.list, `the results box is not squeezed: ${JSON.stringify(scroll)}`);
      await shot(`01-mods-${theme}`);
      checks.push(`${theme}: summary 4/4/1/1, MCM banner, «Нужен перевод» + «Скрыть мелочи», sorted by weight, screen scrolls, no overflow`);
      if (theme === 'dark') {
        await screen().locator('.rr-tr-searchbar').getByRole('button', { name: 'Найти переводы (6)' }).click();
        await screen().locator('.rr-tr-searchbar').getByRole('button', { name: 'Проверить заново' }).waitFor({ timeout: 8000 });
        const hearthDark = row('Hearth Tales');
        await hearthDark.getByRole('button', { name: 'Подробнее' }).click();
        await hearthDark.locator('.rr-tr-candidate').first().scrollIntoViewIfNeeded();
        assert.deepEqual(await overflow(), []);
        await shot('08-candidates-dark');
        checks.push('dark: search panel and candidate cards, no overflow');
        continue;
      }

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


      // B1. Nexus search panel: eligible rows, run with progress, summary, row tags.
      await nav('Русификатор'); await screen().locator('.rr-summary').waitFor();
      const bar = screen().locator('.rr-tr-searchbar');
      await screen().getByLabel('Скрыть мелочи (≤ 3 строки)').check();   // step 2 showed the trifles
      assert.match(await bar.innerText(), /Переводы на Nexus[\s\S]*официальный API Nexus/);
      const find = bar.getByRole('button', { name: 'Найти переводы (6)' });
      await find.click();
      await bar.getByText(/Проверено \d из 6 · запросов к Nexus: \d/).waitFor();
      await bar.getByRole('button', { name: 'Остановить' }).waitFor();
      await shot('06-search-running-light');
      await bar.getByRole('button', { name: 'Проверить заново' }).waitFor({ timeout: 8000 });
      await bar.locator('.rr-tr-search-progress').waitFor({ state: 'detached' });
      assert.deepEqual(await bar.locator('.rr-tr-summary .rr-tag').allInnerTexts(), ['Найден перевод: 3', 'Возможно: 1', 'Не найдено: 1', 'Номер Nexus — это перевод: 1']);
      assert.equal(await row('Northern Lanterns Expanded').locator('.rr-tr-search-tag').textContent(), 'Перевод на Nexus: 1');
      assert.equal(await row('Hearth Tales').locator('.rr-tr-search-tag').textContent(), 'Перевод на Nexus: 2 · уже стоит');
      assert.equal(await row('Ash Spire Quests').locator('.rr-tr-search-tag').textContent(), 'В meta.ini номер перевода');
      assert.equal(await row('Camp Cooking Plus').locator('.rr-tr-search-tag').textContent(), 'На Nexus перевода нет');
      checks.push('search panel: «Найти переводы (6)» → progress «Проверено N из 6 · запросов» + «Остановить» → summary 3/1/1/1, row tags');

      // B2. Candidates in the expanded row: version match, files, old files folded, «maybe» folded, open page.
      const lanternsB = row('Northern Lanterns Expanded');
      if (await lanternsB.getByRole('button', { name: 'Подробнее' }).count()) await lanternsB.getByRole('button', { name: 'Подробнее' }).click();   // step 3 may have left it open
      const cands = lanternsB.locator('.rr-tr-candidates');
      assert.match(await cands.innerText(), /Оригинал на Nexus: Northern Lanterns Expanded · версия 2\.3\.0 · у вас 2\.3\.0/);
      const candCard = cands.locator('.rr-tr-candidate').first();
      assert.match(await candCard.innerText(), /Northern Lanterns Expanded - RU[\s\S]*Для вашей версии \(2\.3\.0\)[\s\S]*требует оригинал[\s\S]*Основной[\s\S]*Дополнительный/);
      assert.equal(await candCard.getByRole('button', { name: 'Старые файлы (1)' }).getAttribute('aria-expanded'), 'false');
      assert.equal(await candCard.getByRole('button', { name: 'Поставить перевод' }).isEnabled(), true, 'stage C: install is live');
      assert.equal(await cands.getByRole('button', { name: 'Возможно, перевод (1)' }).getAttribute('aria-expanded'), 'false', '«maybe» folded when a translation exists');
      await page.evaluate(() => { window.__opened = []; window.open = url => { window.__opened.push(String(url)); return null; }; });
      await candCard.getByRole('button', { name: 'Открыть на Nexus', exact: true }).click();
      assert.deepEqual(await page.evaluate(() => window.__opened), ['https://www.nexusmods.com/skyrimspecialedition/mods/200101?tab=files']);
      await candCard.scrollIntoViewIfNeeded();
      await shot('07-candidates-light');
      checks.push('candidates: original line, «Для вашей версии», files by category, old files and «maybe» folded, «Поставить перевод» enabled (stage C), «Открыть на Nexus» → files tab');

      // B3. Other states: an installed older translation + 18+, a «maybe»-only row, the not-original note.
      const hearth = row('Hearth Tales');
      await hearth.getByRole('button', { name: 'Подробнее' }).click();
      const hearthText = await hearth.locator('.rr-tr-candidates').innerText();
      assert.match(hearthText, /Перевод для версии 1\.3 — у вас 1\.4[\s\S]*Уже стоит: Hearth Tales - RU/);
      assert.match(hearthText, /18\+[\s\S]*Для вашей версии \(1\.4\)/);
      const bags = row('Better Saddlebags');
      await bags.getByRole('button', { name: 'Подробнее' }).click();
      assert.equal(await bags.getByRole('button', { name: 'Возможно, перевод (1)' }).getAttribute('aria-expanded'), 'true', '«maybe» open when it is all there is');
      assert.match(await bags.locator('.rr-tr-candidates').innerText(), /догадки по названию[\s\S]*Файлы не загружались/);
      const ash = row('Ash Spire Quests');
      await ash.getByRole('button', { name: 'Подробнее' }).click();
      assert.match(await ash.locator('.rr-tr-candidates').innerText(), /оригинал — мод 100111[\s\S]*номер страницы перевода/);
      checks.push('states: older installed translation + 18+, «maybe»-only open, «не оригинал» note');

      // B4. Filter «Есть перевод на Nexus», a row search from the details, cached rerun.
      await screen().getByRole('button', { name: 'Есть перевод на Nexus' }).click();
      assert.deepEqual((await screen().locator('.rr-mod-row__name').allTextContents()).map(s => s.trim()), ['Northern Lanterns Expanded', 'Hearth Tales', 'Better Saddlebags', 'Quiet Roads']);
      await screen().getByRole('button', { name: 'Есть русский', exact: true }).click();
      const forts = row('Old Forts Restored');
      await forts.getByRole('button', { name: 'Подробнее' }).click();
      await forts.locator('.rr-tr-candidates').getByText('Ещё не искали').waitFor();
      await forts.getByRole('button', { name: 'Найти перевод' }).click();
      await forts.locator('.rr-tr-search-tag', { hasText: 'Перевод на Nexus: 1 · уже стоит' }).waitFor({ timeout: 8000 });
      await screen().getByRole('button', { name: 'Нужен перевод' }).click();
      checks.push('filter «Есть перевод на Nexus» (4 rows); «Найти перевод» from a row’s details');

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
      await screen().locator('.rr-tr-searchbar').getByRole('button', { name: 'Найти переводы (6)' }).click();
      await screen().locator('.rr-tr-searchbar').getByRole('button', { name: 'Проверить заново' }).waitFor({ timeout: 8000 });
      await row('Northern Lanterns Expanded').getByRole('button', { name: 'Подробнее' }).click();
      await row('Northern Lanterns Expanded').locator('.rr-tr-candidate').first().scrollIntoViewIfNeeded();
      assert.deepEqual(await overflow(), []);
      const cardBox = await row('Northern Lanterns Expanded').locator('.rr-tr-candidate').first().boundingBox();
      assert.ok(cardBox && cardBox.x >= 0 && cardBox.x + cardBox.width <= 760, `card box ${JSON.stringify(cardBox)}`);
      await shot('05-narrow-light');
      checks.push('760 px: no overflow, candidate card fits');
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
