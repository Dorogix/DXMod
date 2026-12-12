// «Рецепты» D1 «План установки» in the mock (lead QA, 29.11.2026): the «Установить рецепт» tab; open a recipe; the recipe
// card and its description; the new profile's name (taken, bad characters, fine); chips, stats, warnings; the filter
// «Требуют внимания» first, «Все» with sections, a chip, search; row details (renamed, archive in Downloads, archived at the
// author, link, Nexus page); a «have» mod leads to «Моды» and back; a reload keeps the plan; a file that is not a recipe;
// «Установить» is off; a narrow window; both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v50');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const openRecipes = async () => {
    await page.getByRole('combobox', { name: 'Ещё' }).click();
    await page.getByRole('option', { name: 'Рецепты', exact: true }).click();
    await page.getByTestId('rcp-screen').waitFor();
  };
  // The mock's calls are counted on the api object.
  const spy = () => page.evaluate(async () => {
    const { api } = await import('/src/api');
    if (!api.__spied) {
      api.__spied = { pages: [], links: [], plans: [] };
      const [plan, pick] = [api.planRecipeInstall, api.pickRecipeFile];
      api.planRecipeInstall = (o) => { api.__spied.plans.push(o.profileName); return plan.call(api, o).then(p => (api.__patch ? api.__patch(p) : p)); };
      api.pickRecipeFile = () => (api.__pick !== undefined ? Promise.resolve(api.__pick) : pick.call(api));
      api.openNexusPage = (...a) => { api.__spied.pages.push(a); return Promise.resolve(); };
      api.openRecipeLink = (url) => { api.__spied.links.push(url); return Promise.resolve(); };
    }
    return api.__spied;
  });
  const setPick = value => page.evaluate(async value => { (await import('/src/api')).api.__pick = value; }, value);
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await spy();
    await openRecipes();
    await page.getByTestId('rcp-tab-install').click();
    await page.getByTestId('rin-root').waitFor();
  };
  const row = name => page.locator(`[data-testid="rin-row"][data-name="${name}"]`);
  const rows = () => page.getByTestId('rin-row').count();
  const rowsBe = n => page.waitForFunction(n => document.querySelectorAll('[data-testid="rin-row"]').length === n, n, { timeout: 5000 }).then(() => n, async () => rows());
  const chip = async action => Number((await page.locator(`[data-testid="rin-chip"][data-action="${action}"] strong`).innerText()).trim());
  const settled = async () => { await page.getByTestId('rin-summary').waitFor(); await page.waitForTimeout(400); await page.locator('[data-testid="rin-root"] .rex-updating').waitFor({ state: 'detached' }); };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // Z1. Empty, then a recipe: its card, the description folded, the stage label.
      await page.getByTestId('rin-open').waitFor();
      assert.match(await page.locator('.rcp-stage-label').innerText(), /Новый профиль/);
      await shot(`01-empty-${theme}`);
      await page.getByTestId('rin-open').click();
      await settled();
      const card = await page.getByTestId('rin-recipe').innerText();
      assert.match(card, /Моя сборка — дополнение/); assert.match(card, /Версия 1\.2/); assert.match(card, /Автор: DoryX/); assert.match(card, /28\.11\.2026/);
      assert.match(card, /Дополнение к «TrueAE V5\.4»/); assert.match(card, /18\+/);
      assert.equal(await page.locator('[data-testid="rin-readme"]').evaluate(el => el.open), false);
      await page.locator('[data-testid="rin-readme"] summary').click();
      assert.match(await page.getByTestId('rin-readme').innerText(), /Сначала поставьте основную сборку/);
      checks.push(`${theme}: empty state, «Открыть рецепт…» → the recipe card (name, version, author, 28.11.2026, «Дополнение к «TrueAE V5.4»», 18+), the description folded and opened`);

      // Z2. The new profile's name: a taken one, bad characters, a fine one; the plan stays while it updates.
      const name = page.getByTestId('rin-profile');
      assert.equal(await name.inputValue(), 'Моя сборка — дополнение');
      assert.equal(await page.getByTestId('rin-profile-problem').count(), 0);
      await name.fill('V5.4 NO-LORE');
      await page.getByTestId('rin-profile-problem').filter({ hasText: 'уже есть' }).waitFor();
      assert.equal(await page.getByTestId('rin-progress').count(), 0, 'no big progress while the name is typed');
      await name.fill('Моя/сборка');
      await page.getByTestId('rin-profile-problem').filter({ hasText: 'нельзя' }).waitFor();
      await name.fill('');
      await page.waitForTimeout(700);
      assert.equal(await name.inputValue(), '', 'an emptied field is not filled again');
      await page.waitForFunction(() => document.querySelector('[data-testid="rin-profile"]').placeholder === 'Моя сборка — дополнение');   // the plan for an empty name
      assert.equal(await name.inputValue(), '');
      await name.fill('Моя сборка — проба');
      await page.getByTestId('rin-profile-problem').waitFor({ state: 'detached' });
      checks.push(`${theme}: the profile name — «уже есть» for an existing profile, «нельзя» for «/», an emptied field stays empty with the recipe's name as the hint, fine for a new one; no big progress while typing`);

      // Z3. Chips, stats and warnings.
      assert.deepEqual([await chip('have'), await chip('install'), await chip('download'), await chip('choose'), await chip('manual'), await chip('bundled'), await chip('generate'), await chip('game'), await chip('dxmod'), await chip('missing')], [3, 1, 4, 1, 2, 1, 1, 1, 1, 1]);
      const summary = await page.getByTestId('rin-summary').innerText();
      assert.match(summary, /16 модов в рецепте/);
      assert.match(summary, /5 файлов, не меньше 2,\d ГБ \(без размера: 1\)/);          // «Eyes of Beauty» has no size
      assert.match(summary, /На бесплатном аккаунте: 5 нажатий, не меньше \d+ мин/);
      assert.match(summary, /нужно не меньше 6,\d ГБ, свободно 412 ГБ на D:/);
      assert.match(summary, /у вас 1\.6\.1170 · в рецепте 1\.6\.1170 — совпадает/);
      assert.equal(await page.getByTestId('rin-game').count(), 0, 'no game card when the versions are the same');
      assert.match(summary, /3\s708, включено 3\s426/);           // ru-RU groups with a no-break space
      const warn = page.getByTestId('rin-warnings');
      assert.match(await warn.innerText(), /Мод основной сборки отсутствует/);
      assert.ok(await warn.locator('.rex-warning--danger').count() >= 1);
      assert.ok(await warn.locator('.rex-warning--warning').count() >= 1);
      await shot(`02-plan-${theme}`);
      checks.push(`${theme}: chips 3/1/4/1/2/1/1/1/1/1, «16 модов», 5 files = 5 presses «не меньше» (one without a size), the space «не меньше» against 412 GB on D:, the game «совпадает», plugins 3 708 / 3 426, red and amber warnings`);

      // Z3b. Nothing known of the sizes (a recipe whose only download is «выбрать файл»): no «0 Б», no time.
      await page.evaluate(async () => { (await import('/src/api')).api.__patch = p => ({ ...p, download: { files: 1, bytes: 0, unknown: 1, freeSeconds: 0, premium: false }, space: { ...p.space, needBytes: 0, unknown: 1 } }); });
      await name.fill('Моя сборка — проба 2');
      await page.getByTestId('rin-summary').filter({ hasText: 'размер неизвестен' }).waitFor();
      const unknownSizes = await page.getByTestId('rin-summary').innerText();
      assert.match(unknownSizes, /1 файл, размер неизвестен/);
      assert.match(unknownSizes, /На бесплатном аккаунте: 1 нажатие\n/);
      assert.match(unknownSizes, /нужно неизвестно сколько/);
      assert.doesNotMatch(unknownSizes, /0 Б|минут/);
      await page.evaluate(async () => { (await import('/src/api')).api.__patch = null; });
      await name.fill('Моя сборка — проба');
      await settled();
      checks.push(`${theme}: no size known — «1 файл, размер неизвестен», «1 нажатие» without a time, «нужно неизвестно сколько», no «0 Б»`);

      // Z4. Filters: what needs attention first, all with sections, a chip, search.
      assert.equal(await page.getByTestId('rin-filter').inputValue(), 'attention');
      assert.equal(await rows(), 5);
      await page.getByTestId('rin-filter').selectOption('all');
      assert.equal(await rows(), 16);
      assert.equal(await page.locator('.rin-separator').count(), 5);
      await page.locator('[data-testid="rin-chip"][data-action="download"]').click();
      assert.equal(await rows(), 4);
      assert.equal(await page.locator('.rin-separator').count(), 0);
      await page.locator('[data-testid="rin-chip"][data-action="download"]').click();
      assert.equal(await page.getByTestId('rin-filter').inputValue(), 'all');
      await page.getByTestId('rin-search').fill("Ivy's");            // the page's name, not the folder's
      assert.equal(await rowsBe(1), 1);
      await page.getByTestId('rin-search').fill('');
      checks.push(`${theme}: «Требуют внимания» first (5), «Все» 16 with 5 sections, a chip filters (4) and a second press goes back, search by the page's name`);

      // Z5. Row details, the link and the Nexus page.
      await page.getByTestId('rin-list').evaluate(el => el.scrollIntoView({ block: 'start' }));
      await shot(`03-list-${theme}`);
      assert.match(await row('Northern Roads').innerText(), /Встанет рядом: Northern Roads \(рецепт\)/);
      assert.match(await row('Ivy Riverwood Overhaul').innerText(), /Архив в Загрузках: Ivy's Riverwood Overhaul-151441/);
      assert.match(await row('Ivy Riverwood Overhaul').innerText(), /Выбор FOMOD из рецепта/);
      assert.match(await row('DDF NSFW Pack Vol.1 - NPC Voices').innerText(), /у автора: в архиве/);
      await row('FunnyBiz OStim').getByTestId('rin-link').click();
      await row('Snazzy Misc Locations AIO').getByTestId('rin-page').click();
      const spied = await spy();
      assert.deepEqual(spied.links, ['https://www.loverslab.com/files/file/00000-funnybiz-ostim/']);
      assert.deepEqual(spied.pages, [[147762, true]]);
      assert.equal(await row('Cinematic - Inari RaceMenu Integration').getByTestId('rin-link').count(), 0);
      checks.push(`${theme}: a renamed folder, an archive in Downloads, FOMOD from the recipe, «у автора: в архиве», «Открыть ссылку» and the Nexus page called with the right values, no link where there is none`);

      // Z6. The install part (D2) sits under the plan; its own checks are in v51.
      assert.match(await page.getByTestId('rir-root').innerText(), /Создастся профиль «Моя сборка — проба»: уже есть 3, поставится сейчас 2/);

      // Z7. A «have» mod leads to «Моды»; back, the tab and the plan are there; a reload keeps them.
      await page.getByTestId('rin-filter').selectOption('have');
      await row('SkyUI').locator('.rin-name-button').click();
      await page.getByTestId('rin-root').waitFor({ state: 'detached' });
      await openRecipes();
      await page.getByTestId('rin-summary').waitFor();
      assert.equal(await page.getByTestId('rin-profile').inputValue(), 'Моя сборка — проба');
      await page.reload();
      await page.locator('.workspace-heading h1').waitFor();
      await spy();
      await openRecipes();
      await page.getByTestId('rcp-tab-install').click();
      await settled();
      assert.equal(await page.getByTestId('rin-profile').inputValue(), 'Моя сборка — проба');
      checks.push(`${theme}: the install part under the plan names the new profile and the counts; a «have» mod opens «Моды», back and a reload keep the recipe and the profile name`);

      // Z8. A file that is not a recipe; another recipe after the error; a cancelled dialog changes nothing.
      await setPick(null);
      await page.getByTestId('rin-open-other').click();
      await page.waitForTimeout(300);
      assert.equal(await page.getByTestId('rin-error').count(), 0);
      await setPick('D:\\Downloads\\readme.txt');
      await page.getByTestId('rin-open-other').click();
      await page.getByTestId('rin-error').filter({ hasText: 'Это не рецепт DXMod' }).waitFor();
      await shot(`04-error-${theme}`);
      await setPick('D:\\Downloads\\Моя сборка — дополнение.dxrecipe');
      await page.getByTestId('rin-error').getByTestId('rin-open-other').click();
      await settled();
      assert.equal(await page.getByTestId('rin-error').count(), 0);
      assert.equal(await page.getByTestId('rin-profile').inputValue(), 'Моя сборка — дополнение', 'a new recipe starts with its own name');
      checks.push(`${theme}: a cancelled dialog changes nothing; «Это не рецепт DXMod» for a .txt; another recipe after the error`);

      // Z9. A narrow window: nothing sideways, no text under 12 px; the main button readable.
      await page.getByTestId('rin-filter').selectOption('all');
      await page.setViewportSize({ width: 1060, height: 900 });
      const over = await page.evaluate(() => {
        const s = document.querySelector('.rcp-screen'); const r = s.getBoundingClientRect();
        const all = [...s.querySelectorAll('[data-testid="rin-root"] *')];
        return { out: all.filter(e => e.getBoundingClientRect().right > r.right + 1).length, small: all.filter(e => e.children.length === 0 && e.textContent.trim() && parseFloat(getComputedStyle(e).fontSize) < 12).length, scroll: s.scrollWidth - s.clientWidth };
      });
      assert.deepEqual({ out: over.out, small: over.small }, { out: 0, small: 0 }, JSON.stringify(over));
      assert.ok(over.scroll <= 1, `sideways scroll ${over.scroll}`);
      await page.getByTestId('rin-list').evaluate(el => el.scrollIntoView({ block: 'start' }));
      await shot(`05-narrow-${theme}`);
      await page.setViewportSize({ width: 1600, height: 1000 });
      checks.push(`${theme}: 1060 px — nothing sideways, no text under 12 px`);
    }
    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop/.test(e));
    assert.deepEqual(ignorable, []);
    console.log(JSON.stringify({ ok: true, checks, errors: ignorable }, null, 1));
  } catch (e) {
    await shot('failed').catch(() => {});
    console.log(JSON.stringify({ ok: false, checks, errors, failure: String(e && e.stack || e) }, null, 1));
    process.exitCode = 1;
  } finally { await browser.close(); }
})();
