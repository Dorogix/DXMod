// «Русификатор» stage D «Русские названия» through Dynamic String Distributor in the mock (ChatGPT panel + dialog,
// lead wiring, 22.11.2026): the panel before the first build, the plan (summary, warnings, skipped, plugin list with
// a filter), unticking a plugin re-plans, the build, the tags per regression, «Сборка изменилась» after a rescan,
// «Обновить» keeps the unticked plugin, «Убрать». Mock only:
//   npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v41');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const screen = () => page.getByRole('region', { name: 'Русификатор', exact: true });
  const panel = () => page.getByRole('region', { name: 'Русские названия через DSD', exact: true });
  const dialog = () => page.locator('.rr-nm-dialog');
  const regression = plugin => screen().locator('.rr-regression').filter({ has: page.getByRole('heading', { name: plugin, exact: true }) });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const nav = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const overflow = () => page.evaluate(() => [...document.querySelectorAll('.rr-nm-panel, .rr-nm-panel *, .rr-nm-dialog, .rr-nm-dialog *')].filter(el => el.scrollWidth > el.clientWidth + 1 && !['visible', 'hidden', 'clip'].includes(getComputedStyle(el).overflowX)).map(el => el.className));
  const settled = async () => { await dialog().locator('.rr-nm-replanning').waitFor({ state: 'detached', timeout: 8000 }); };
  const boot = async (theme = 'light') => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await nav('Русификатор'); await screen().locator('.rr-summary').waitFor();
    await screen().getByRole('tab', { name: /Английские названия поверх русских/ }).click();
    await panel().waitFor();
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // D1. Before the first build: the panel offers the build; no tags yet.
      const p0 = await panel().innerText();
      assert.match(p0, /Можно вернуть русские названия: 502 записи в 3 плагинах/);
      assert.match(p0, /без нового плагина в порядке загрузки/);
      assert.equal(await regression('LightingOverhaulPatch.esp').locator('.rr-nm-tag').count(), 0, 'no tags before the mod exists');
      assert.equal(await screen().getByText('появится на отдельном этапе').count(), 0, 'the old footnote is gone');
      await shot(`01-panel-${theme}`);
      checks.push(`${theme}: the panel offers «Вернуть русские названия: 502 записи в 3 плагинах»`);

      // D2. The plan: summary, DSD, warning (Synthesis), skipped, three plugins ticked.
      await panel().getByRole('button', { name: 'Вернуть русские названия' }).click();
      await dialog().locator('.rr-nm-summary').waitFor(); await settled();
      const plan = await dialog().innerText();
      assert.match(plan, /Будет записано: 500 записей в 3 файлах DSD/);
      assert.match(plan, /Мод: DXMod - Русские названия \(DSD\) \(будет создан\)/);
      assert.match(plan, /Dynamic String Distributor 1\.5\.2 — мод «Dynamic String Distributor»/);
      assert.match(plan, /synthesis\.esp — вывод Synthesis/);
      assert.match(plan, /Мастер записи не активен — 2/);
      assert.match(plan, /Riverwood Inn → Таверна Ривервуда \(из RussianWorld\.esp\)/);
      assert.equal(await dialog().getByRole('checkbox').count(), 3);
      for (const cb of await dialog().getByRole('checkbox').all()) assert.equal(await cb.isChecked(), true);
      assert.equal(await dialog().getByRole('button', { name: 'Вернуть названия' }).isEnabled(), true);
      assert.deepEqual(await overflow(), []);
      await shot(`02-plan-${theme}`);
      checks.push(`${theme}: plan — 500 записей в 3 файлах, DSD 1.5.2, Synthesis warning, skipped 2, all ticked, button enabled`);

      // D3. The filter and unticking synthesis.esp: a new plan (433 in 2 files, no Synthesis warning).
      await dialog().getByRole('searchbox', { name: 'Найти плагин' }).fill('synth');
      assert.equal(await dialog().getByRole('checkbox').count(), 1);
      await dialog().getByRole('checkbox', { name: 'synthesis.esp' }).uncheck();
      await dialog().getByRole('searchbox', { name: 'Найти плагин' }).fill('');
      await settled();
      await dialog().getByText('Будет записано: 433 записи в 2 файлах DSD').waitFor();
      assert.doesNotMatch(await dialog().innerText(), /вывод Synthesis: если пересобрать/);
      assert.equal(await dialog().getByRole('checkbox', { name: 'synthesis.esp' }).isChecked(), false);
      checks.push(`${theme}: filter «synth» shows 1 plugin; unticking it re-plans to 433 записи в 2 файлах`);

      // D4. Build → success → tags.
      await dialog().getByRole('button', { name: 'Вернуть названия' }).click();
      await dialog().locator('.rr-nm-success').waitFor();
      const ok = await dialog().innerText();
      assert.match(ok, /Готово: 2 файла DSD в моде «DXMod - Русские названия \(DSD\)»/);
      assert.match(ok, /самый низкий приоритет/);
      assert.match(ok, /Резервная копия списков: demo/);
      await shot(`03-success-${theme}`);
      await dialog().getByRole('button', { name: 'Закрыть' }).click();
      await dialog().waitFor({ state: 'detached' });
      const p1 = await panel().innerText();
      assert.match(p1, /Русские названия возвращены: 435 записей/);
      assert.match(p1, /Записей в файлах DSD: 435/);
      assert.match(p1, /Не включено плагинов: 1/);
      assert.match(p1, /Проверьте в игре 2–3 названия/);
      assert.equal(await regression('LightingOverhaulPatch.esp').locator('.rr-nm-tag').innerText(), 'Возвращено через DSD');
      assert.equal(await regression('synthesis.esp').locator('.rr-nm-tag').innerText(), 'Не включено');
      assert.equal(await regression('Beast Folk - Patch.esp').locator('.rr-nm-tag').innerText(), 'Возвращено через DSD');
      await shot(`04-built-${theme}`);
      checks.push(`${theme}: build → «Готово: 2 файла DSD», panel «возвращены: 435», tags per plugin`);

      // D5. A rescan finds 4 new English names → «Сборка изменилась»; «Обновить» keeps synthesis.esp unticked.
      await screen().getByRole('button', { name: 'Проверить снова' }).click();
      await panel().getByText('Сборка изменилась').waitFor({ timeout: 8000 });
      assert.match(await panel().innerText(), /новых английских названий: 4/);
      assert.equal(await regression('LightingOverhaulPatch.esp').locator('.rr-nm-tag').innerText(), 'Возвращено 412 из 416');
      await shot(`05-stale-${theme}`);
      await panel().getByRole('button', { name: 'Обновить русские названия' }).click();
      await dialog().locator('.rr-nm-summary').waitFor(); await settled();
      assert.equal(await page.getByRole('heading', { name: 'Обновить русские названия' }).count(), 1);
      assert.match(await dialog().innerText(), /\(будет обновлён\)/);
      assert.equal(await dialog().getByRole('checkbox', { name: 'synthesis.esp' }).isChecked(), false, 'the unticked plugin stays unticked');
      await dialog().getByRole('button', { name: 'Обновить названия' }).click();
      await dialog().locator('.rr-nm-success').waitFor();
      await dialog().getByRole('button', { name: 'Закрыть' }).click();
      await panel().getByText('Русские названия возвращены: 439 записей').waitFor();
      checks.push(`${theme}: rescan → «Сборка изменилась: 4», «Обновить» keeps the unticked plugin, back to fresh`);

      // D5b (review fixes). An unticked name stored in another case still shows unticked; unticking every
      // plugin while the mod exists is a clearing rebuild, not a block.
      await page.evaluate(() => import('/src/api').then(m => m.api.buildRussianNames(['SYNTHESIS.ESP'])));
      await panel().getByRole('button', { name: 'Изменить' }).click();
      await dialog().locator('.rr-nm-summary').waitFor(); await settled();
      assert.equal(await dialog().getByRole('checkbox', { name: 'synthesis.esp' }).isChecked(), false, 'case-insensitive: SYNTHESIS.ESP = synthesis.esp');
      await dialog().getByRole('button', { name: 'Снять все' }).click();
      await settled();
      await dialog().getByText('Будет записано: 0 записей в 0 файлах DSD').waitFor();
      const clearing = await dialog().innerText();
      assert.match(clearing, /Записей не останется: DXMod очистит файлы своего мода/);
      assert.doesNotMatch(clearing, /Не выбрано ни одного плагина/);
      assert.equal(await dialog().getByRole('button', { name: 'Обновить названия' }).isEnabled(), true, 'a clearing rebuild is allowed');
      await dialog().getByRole('button', { name: 'Обновить названия' }).click();
      await dialog().locator('.rr-nm-success').waitFor();
      await dialog().getByRole('button', { name: 'Закрыть' }).click();
      const pc = await panel().innerText();
      assert.match(pc, /Записей в файлах DSD: 0/);
      assert.match(pc, /Не включено плагинов: 3/);
      assert.doesNotMatch(pc, /Сборка изменилась/);
      // Already empty: no second clearing — the usual block.
      await panel().getByRole('button', { name: 'Изменить' }).click();
      await dialog().locator('.rr-nm-summary').waitFor(); await settled();
      assert.match(await dialog().innerText(), /Не выбрано ни одного плагина — отметьте хотя бы один/);
      assert.equal(await dialog().getByRole('button', { name: 'Обновить названия' }).isEnabled(), false);
      await page.keyboard.press('Escape');
      await dialog().waitFor({ state: 'detached' });
      checks.push(`${theme}: a name stored as SYNTHESIS.ESP shows unticked; «Снять все» with the mod → clearing rebuild (0 записей), not blocked; an empty mod is not cleared again`);

      // D6. «Убрать» → the panel offers the build again, the tags are gone.
      await panel().getByRole('button', { name: 'Убрать' }).click();
      await panel().getByText(/Можно вернуть русские названия/).waitFor();
      assert.equal(await regression('LightingOverhaulPatch.esp').locator('.rr-nm-tag').count(), 0);
      checks.push(`${theme}: «Убрать» → back to «Можно вернуть…», tags gone`);

      // D7. Narrow window: the dialog fits, no overflow.
      if (theme === 'light') {
        await page.setViewportSize({ width: 760, height: 900 });
        await panel().getByRole('button', { name: 'Вернуть русские названия' }).click();
        await dialog().locator('.rr-nm-summary').waitFor(); await settled();
        assert.deepEqual(await overflow(), []);
        const box = await dialog().boundingBox();
        assert.ok(box && box.x >= 0 && box.x + box.width <= 760, `dialog box ${JSON.stringify(box)}`);
        await shot('06-narrow-light');
        await page.keyboard.press('Escape');
        await dialog().waitFor({ state: 'detached' });
        await page.setViewportSize({ width: 1280, height: 1000 });
        checks.push('760 px: the plan fits, no overflow; Escape closes it');
      }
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
    await page.screenshot({ path: path.join(require('node:os').tmpdir(), 'dxmod-qa-v41-failure.png') }).catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
