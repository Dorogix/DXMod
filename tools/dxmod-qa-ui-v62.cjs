// «Коллекции Nexus» E1 in the mock (lead QA, 09.12.2026): «Рецепты» → «Коллекция Nexus…» → a link that is no collection →
// error; the slug «tckf0m» → the card (name, author, revision, composition, size, premium line, optional tick); an old
// revision → «Есть новее» → the latest; «Открыть план» → progress → «Отменить» → back to the card without an error;
// again with the optional mods → «переведена в рецепт», the summary, the broken cycles, INI tweaks, «Пока не делается» →
// «Открыть план установки» → the recipe's plan in «Установить рецепт»; an 18+ collection on another game version; a
// retracted revision (no «Открыть план»); dark theme; a narrow window without horizontal scroll.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v62');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const root = () => page.getByTestId('col-root');
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    await page.getByRole('combobox', { name: 'Ещё' }).click();
    await page.getByRole('option', { name: 'Рецепты', exact: true }).click();
    await page.getByTestId('rcp-screen').waitFor();
  };
  const find = async link => {
    await page.getByTestId('col-link').fill(link);
    await page.getByTestId('col-find').click();
  };
  try {
    // C1. The button, a text that is no collection link → the core's error.
    await boot('light');
    await shot('00-recipes-button-light');
    await page.getByTestId('rcp-collection').click();
    await root().waitFor();
    await find('просто текст');
    await page.getByTestId('col-error').filter({ hasText: 'Это не ссылка на коллекцию Nexus' }).waitFor();
    checks.push('«Коллекция Nexus…» in «Рецепты» opens the window; a text that is no link → the core\'s error');

    // C2. An old revision → the card says «Есть новее» → the latest.
    await find('https://www.nexusmods.com/games/skyrimspecialedition/collections/tckf0m/revisions/10');
    await page.getByTestId('col-card').waitFor();
    const card = () => page.getByTestId('col-card').innerText();
    assert.match(await card(), /Северная классика/);
    assert.match(await card(), /Iskra/);
    assert.match(await card(), /ревизия 10/i);
    await page.getByTestId('col-newer').filter({ hasText: /Есть новее: ревизия 12/ }).waitFor();
    await page.getByTestId('col-newer').getByRole('button').click();
    await page.waitForFunction(() => /ревизия 12/i.test(document.querySelector('[data-testid="col-card"]')?.textContent || ''));
    assert.equal(await page.getByTestId('col-newer').count(), 0);
    assert.match(await card(), /248 модов/);
    assert.match(await card(), /12 необязательн/);
    assert.match(await card(), /41[,.]7 ГБ/);
    assert.match(await card(), /Premium/);
    assert.equal(await page.getByTestId('col-adult').count(), 0);
    assert.equal(await page.getByTestId('col-optional').isChecked(), false);
    await shot('01-card-light');
    checks.push('old revision → «Есть новее: ревизия 12» → the latest; the card: name, author, 248 + 12 optional, 41,7 ГБ, Premium line, optional tick off');

    // C3. «Открыть план» → progress → «Отменить» → back to the card, no red error.
    await page.getByTestId('col-import').click();
    await page.getByTestId('col-progress').waitFor();
    await page.getByTestId('col-cancel').click();
    await page.getByTestId('col-card').waitFor();
    await page.waitForTimeout(500);
    assert.equal(await page.getByTestId('col-done').count(), 0);
    assert.equal(await page.getByTestId('col-error').count(), 0, 'a cancel shows no error');
    checks.push('«Открыть план» → progress → «Отменить» → back to the card without an error');

    // C4. Again with the optional mods; another link typed in the field (no «Найти») must not change what is imported →
    // the summary → «Открыть план установки» → the recipe's plan.
    await page.getByTestId('col-optional').check();
    await page.getByTestId('col-link').fill('adlt18');
    await page.getByTestId('col-import').click();
    await page.getByTestId('col-done').waitFor({ timeout: 10000 });
    const done = await page.getByTestId('col-done').innerText();
    assert.match(done, /Северная классика/);
    assert.match(done, /переведена в рецепт/);
    const conv = await page.getByTestId('col-converted').innerText();
    assert.match(conv, /С Nexus/);
    assert.match(conv, /Выбор FOMOD/);
    assert.match(conv, /Плагинов в порядке автора/);
    assert.match(conv, /ещё 3 — про моды, которых нет в коллекции/);
    assert.doesNotMatch(conv, /Необязательных не взято/, 'all optional mods were taken');
    assert.match(await page.getByTestId('col-cycles').innerText(), /Lux\s*→\s*Lux Orbis/);
    assert.match(done, /Северная классика \[Skyrim\]\.ini/);
    assert.equal(await page.getByTestId('col-later').count(), 0, 'since E4 nothing of a collection is «пока не делается»');
    await shot('02-done-light');
    await page.getByTestId('col-open-plan').click();
    await root().waitFor({ state: 'detached' });
    await page.getByTestId('rin-summary').waitFor({ timeout: 10000 });
    assert.match(await page.getByTestId('rin-root').innerText(), /Северная классика\.dxrecipe|\.dxrecipe/);
    // E2: the plan of a collection recipe says what the install does beyond a plain recipe; the install result too.
    const coll = await page.getByTestId('rin-collection').innerText();
    assert.match(coll, /Коллекция Nexus «Северная классика» · ревизия 12/);
    assert.match(coll, /свои INI .* и свои сейвы/);
    assert.match(coll, /SkyrimPrefs\.ini — необязательная, не применяется/);
    assert.match(coll, /Ночь \[Fallout4\]\.ini → Fallout4\.ini — такого INI у профиля нет, не применится/);
    assert.match(coll, /Плагинов вне списка автора: 3/);
    assert.match(coll, /Правил порядка плагинов: 14 — только для этого профиля/);
    // E4: patches, Replicate, newer files by the author's policy.
    assert.match(await page.getByTestId('rin-collection-patches').innerText(), /Бинарные патчи автора: 2 — в модах Lux/);
    assert.match(await page.getByTestId('rin-collection-replicate').innerText(), /Как у автора: Northern Roads Patches — без установщика/);
    assert.match(await page.getByTestId('rin-collection-newer').innerText(), /последняя версия — JK Skyrim;.*архив Nexus.*— Lux;/);
    await page.getByTestId('rir-install').click();
    await page.getByTestId('rir-confirm-yes').click();
    await page.locator('[data-testid="rir-result"][data-state="done"]').waitFor({ timeout: 15000 });
    const res = await page.getByTestId('rir-collection').innerText();
    assert.match(res, /Правки INI применены: Северная классика \[Skyrim\]\.ini/);
    assert.match(res, /Необязательные правки не применялись/);
    assert.match(res, /Включено плагинов вне списка автора: 3, расставлено «Умной сортировкой»: 3/);
    assert.match(res, /по номеру варианта: Northern Roads/);
    assert.match(res, /Патчей автора применено: 1/);
    assert.match(res, /Патч к «meshes\\lux\\bridge01\.nif» в «Lux» пропущен: файл не тот, что правил автор/);
    assert.match(res, /Разложено по списку автора: Northern Roads Patches/);
    assert.match(res, /«JK Skyrim» — новее, чем в списке \(последняя версия\): 1\.2 → 1\.4/);
    await shot('02b-installed-collection-light');
    await page.getByTestId('rin-instructions').first().waitFor();
    assert.match(await page.getByTestId('rin-instructions').first().innerText(), /Указания автора: .*LoversLab/);
    // Once per hand-over: «Сравнить» chosen, away to «Моды» and back → «Рецепты» stays on «Сравнить».
    await page.getByTestId('rcp-tab-compare').click();
    await page.getByRole('button', { name: 'Моды', exact: true }).first().click();
    await page.getByRole('combobox', { name: 'Ещё' }).click();
    await page.getByRole('option', { name: 'Рецепты', exact: true }).click();
    await page.getByTestId('rcp-screen').waitFor();
    await page.waitForTimeout(400);
    assert.equal(await page.getByTestId('rcp-tab-compare').getAttribute('aria-current'), 'page', 'the collection recipe must not reopen on a later visit');
    checks.push('E2: the collection plan block (own INIs and saves, INI tweaks with the optional one not applied, plugins outside the list, rules for this profile only) and the install result block (tweaks applied / skipped, plugins enabled and placed, FOMOD by index)');
    checks.push('another link typed after «Найти» is ignored (the shown collection is imported); author instructions on a manual row; the recipe opens once (a later visit keeps «Сравнить»); with the optional mods → «переведена в рецепт», summary (Nexus, FOMOD, plugins, «ещё 3 — про моды не из коллекции»), cycles «Lux → Lux Orbis», INI tweak, no «Пока не делается» since E4 → «Открыть план установки» opens the recipe plan');

    // C5. 18+ on another game version; a retracted revision; errors of the core.
    await page.getByTestId('rcp-collection').click();
    await root().waitFor();
    await find('adlt18');
    await page.getByTestId('col-card').waitFor();
    await page.getByTestId('col-adult').waitFor();
    assert.match(await page.getByTestId('col-game-note').innerText(), /1\.6\.640/);
    assert.equal(await page.getByTestId('col-optional').count(), 0, 'no optional mods → no tick');
    await find('gone00');
    await page.getByTestId('col-retracted').waitFor();
    assert.equal(await page.getByTestId('col-import').isDisabled(), true);
    await find('zzzzzz');
    await page.getByTestId('col-error').filter({ hasText: 'не найдена' }).waitFor();
    checks.push('18+ card with the game-version note and no optional tick; a retracted revision blocks «Открыть план»; an unknown slug → «не найдена»');

    // C5b. «Add to Vortex» on the site: the link opens the window with its card; under «готово» it waits for a click.
    await page.keyboard.press('Escape');
    await root().waitFor({ state: 'detached' });
    const fire = url => page.evaluate(async url => (await import('/src/api/nexusMock.ts')).nexusMockControls.collectionLink(url), url);
    await fire('nxm://skyrimspecialedition/collections/tckf0m/revisions/12');
    await page.getByTestId('col-card').waitFor();
    assert.match(await page.getByTestId('col-card').innerText(), /Северная классика/);
    await page.getByTestId('col-import').click();
    await page.getByTestId('col-done').waitFor({ timeout: 10000 });
    await fire('nxm://skyrimspecialedition/collections/adlt18/revisions/4');
    await page.getByTestId('col-pending').waitFor();
    assert.equal(await page.getByTestId('col-open-plan').count(), 1, '«готово» stays with its button');
    await page.getByTestId('col-pending').getByRole('button', { name: 'Открыть её' }).click();
    await page.getByTestId('col-adult').waitFor();
    assert.match(await page.getByTestId('col-card').innerText(), /Ночные истории/);
    checks.push('a collection nxm link opens the window with its card; one that comes under «готово» waits («Пришла ссылка на другую коллекцию» → «Открыть её»)');

    // C6. Dark theme and a narrow window.
    await boot('dark');
    await page.getByTestId('rcp-collection').click();
    await find('tckf0m');
    await page.getByTestId('col-card').waitFor();
    await shot('03-card-dark');
    await page.setViewportSize({ width: 560, height: 900 });
    await page.waitForTimeout(400);
    const overflow = await page.evaluate(() => { const el = document.querySelector('[data-testid="col-root"]'); return el ? el.scrollWidth - el.clientWidth : -1; });
    assert.ok(overflow <= 1, `horizontal overflow ${overflow}`);
    await shot('04-narrow-dark');
    checks.push('dark theme; a 560 px window without horizontal scroll');

    const bad = errors.filter(e => !/favicon|ResizeObserver/.test(e));
    assert.deepEqual(bad, [], bad.join('\n'));
    console.log(JSON.stringify({ ok: true, checks }, null, 1));
  } catch (error) {
    await page.screenshot({ path: path.join(output, 'failed.png') }).catch(() => {});
    console.log(JSON.stringify({ ok: false, failure: String(error && error.stack || error), checks, errors }, null, 1));
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
