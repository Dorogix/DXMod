// «Русификатор» stage C in the mock (ChatGPT dialog + lead wiring, 21.11.2026): «Поставить перевод» from a
// candidate card — a local archive and a Premium download, the plan (same version + ESL flag, consent for
// non-text differences, blocked other version, FOMOD → normal installer, «выше копии»), install, the list of
// translations installed by DXMod and «Убрать перевод». Mock only:
//   npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v40');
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
  const dialog = () => page.locator('.rr-ti-dialog');
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const nav = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const overflow = () => page.evaluate(() => [...document.querySelectorAll('.rr-root, .rr-root *, .rr-ti-dialog, .rr-ti-dialog *')].filter(el => el.scrollWidth > el.clientWidth + 1 && !['visible', 'hidden', 'clip'].includes(getComputedStyle(el).overflowX)).map(el => el.className));
  const pickNext = archive => page.evaluate(a => import('/src/api').then(m => { m.api.pickArchive = async () => a; }), archive);
  const boot = async (theme = 'light') => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await nav('Русификатор'); await screen().locator('.rr-summary').waitFor();
    const bar = screen().locator('.rr-tr-searchbar');
    await bar.getByRole('button', { name: 'Найти переводы (6)' }).click();
    await bar.getByRole('button', { name: 'Проверить заново' }).waitFor({ timeout: 8000 });
    await bar.locator('.rr-tr-search-progress').waitFor({ state: 'detached', timeout: 8000 });
  };
  const openInstall = async (mod, title) => {
    const r = row(mod);
    if (await r.getByRole('button', { name: 'Подробнее' }).count()) await r.getByRole('button', { name: 'Подробнее' }).click();
    const card = r.locator('.rr-tr-candidate').filter({ hasText: title }).first();
    await card.getByRole('button', { name: 'Поставить перевод' }).click();
    await dialog().waitFor();
  };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // C1. No Nexus account: the file list, the hint, a local archive → plan: same version + ESL flag → install.
      await openInstall('Northern Lanterns Expanded', 'Northern Lanterns Expanded - RU');
      const d = dialog();
      assert.match(await d.innerText(), /1\. Файл перевода[\s\S]*Northern Lanterns Expanded RU[\s\S]*Основной[\s\S]*Nexus не подключён/);
      assert.equal(await d.getByRole('radio', { name: /Northern Lanterns Expanded RU.*2\.3\.0/s }).first().isChecked(), true, 'default file = the version the page translates');
      assert.equal(await d.getByRole('button', { name: /Старые файлы \(1\)/ }).getAttribute('aria-expanded'), 'false');
      await shot(`01-choose-${theme}`);
      await pickNext('C:\\Demo\\Northern Lanterns Expanded RU-200101-2-3-0.7z');
      await d.getByRole('button', { name: 'Выбрать архив на диске…' }).click();
      await d.getByRole('heading', { name: '4. План установки' }).waitFor();
      const planText = await d.innerText();
      assert.match(planText, /NorthernLanterns\.esp[\s\S]*Перевод той же версии[\s\S]*Флаг ESL как у оригинала/);
      assert.match(planText, /northernlanterns[\s\S]*Ключей 34 · нет перевода для 0/);
      assert.equal(await d.getByLabel('Имя мода').inputValue(), 'Northern Lanterns Expanded - RU');
      assert.equal(await d.getByRole('button', { name: 'Поставить перевод' }).isEnabled(), true);
      assert.deepEqual(await overflow(), []);
      await shot(`02-plan-${theme}`);
      await d.getByRole('button', { name: 'Поставить перевод' }).click();
      await d.getByText('Перевод установлен: Northern Lanterns Expanded - RU').waitFor();
      assert.match(await d.innerText(), /Расположение: Сразу после «Northern Lanterns Expanded»[\s\S]*Резервная копия списков: demo/);
      await d.getByRole('button', { name: 'Готово' }).click();
      await dialog().waitFor({ state: 'detached' });
      const installed = screen().locator('.rr-ti-installed');
      assert.match(await installed.innerText(), /Переводы, поставленные DXMod[\s\S]*Northern Lanterns Expanded - RU[\s\S]*→[\s\S]*Northern Lanterns Expanded/);
      checks.push(`${theme}: no account → «Выбрать архив на диске…» → plan (same version, ESL flag, MCM 34/0, name) → «Перевод установлен» → listed under «Переводы, поставленные DXMod»`);
      if (theme === 'dark') { await shot('03-installed-dark'); continue; }

      // C2. Consent: text-plus + other files + existing mod; the button waits for «Понимаю и всё равно ставлю».
      await screen().getByLabel('Показать скрытые').check();
      await openInstall('Hearth Tales', 'Hearth Tales - полный перевод (18+)');
      await pickNext('C:\\Demo\\Hearth Tales RU full.7z');
      await dialog().getByRole('button', { name: 'Выбрать архив на диске…' }).click();
      await dialog().getByRole('heading', { name: '4. План установки' }).waitFor();
      const ht = await dialog().innerText();
      assert.match(ht, /Есть отличия кроме текста: 12 записей \(INFO, NPC_\)[\s\S]*Мод «Hearth Tales - RU» уже есть/);
      assert.match(ht, /Перед установкой подтвердите[\s\S]*В архиве не только перевод/);
      assert.match(ht, /После установки пересоберите: Synthesis/);
      assert.equal(await dialog().getByRole('button', { name: 'Поставить перевод' }).isDisabled(), true, 'waits for consent');
      await dialog().getByLabel('Понимаю и всё равно ставлю').check();
      assert.equal(await dialog().getByRole('button', { name: 'Поставить перевод' }).isEnabled(), true);
      await shot('04-consent-light');
      // A typed name goes back to the core: another mod's name blocks, the own name brings the plan back.
      await dialog().getByLabel('Имя мода').fill('Better Saddlebags');
      await dialog().getByText('Мод «Better Saddlebags» уже есть и это не перевод «Hearth Tales» — выберите другое имя').waitFor({ timeout: 5000 });
      assert.equal(await dialog().getByRole('button', { name: 'Поставить перевод' }).isDisabled(), true, 'a foreign name is blocked');
      await dialog().getByLabel('Имя мода').fill('Hearth Tales - RU');
      await dialog().getByText(/уже есть и это не перевод/).waitFor({ state: 'detached', timeout: 5000 });
      await dialog().getByLabel('Понимаю и всё равно ставлю').check();
      assert.equal(await dialog().getByRole('button', { name: 'Поставить перевод' }).isEnabled(), true);
      checks.push('typed name: another mod\'s name → blocked «уже есть и это не перевод», install off; own name → plan back');
      await dialog().getByRole('button', { name: 'Назад' }).last().click();
      await dialog().getByRole('heading', { name: '1. Файл перевода' }).waitFor();
      await page.keyboard.press('Escape');
      if (await dialog().count()) await page.locator('.modal-close, [aria-label="Закрыть"]').first().click();
      await dialog().waitFor({ state: 'detached' });
      checks.push('consent: text-plus 12 (INFO, NPC_), other files, existing mod, Synthesis → button waits for «Понимаю и всё равно ставлю»; «Назад» returns to the files');

      // C3. Blocked: another version of the mod; FOMOD → the normal installer.
      await openInstall('Better Saddlebags', 'Saddlebags and Pouches RU');
      assert.match(await dialog().innerText(), /Файлы не загружены/);
      await pickNext('C:\\Demo\\Saddlebags RU.zip');
      await dialog().getByRole('button', { name: 'Выбрать архив на диске…' }).click();
      await dialog().getByRole('heading', { name: '4. План установки' }).waitFor();
      assert.match(await dialog().innerText(), /Перевод от другой версии мода: другой набор записей[\s\S]*strings: BetterSaddlebags\.esp/);
      assert.equal(await dialog().getByRole('button', { name: 'Поставить перевод' }).isDisabled(), true, 'blocked');
      await shot('05-blocked-light');
      await dialog().getByRole('button', { name: 'Назад' }).last().click();
      await pickNext('C:\\Demo\\Saddlebags RU FOMOD.7z');
      await dialog().getByRole('button', { name: 'Выбрать архив на диске…' }).click();
      // C+: a FOMOD translation opens the installer's steps inside the dialog, then the plan is made for the choice.
      const wizard = dialog().locator('.rr-tf-root');
      await wizard.waitFor({ timeout: 8000 });
      assert.match(await wizard.innerText(), /Установщик перевода:[\s\S]*Шаг 1:/);
      await shot('07-fomod-light');
      for (let i = 0; i < 8; i++) {
        const done = wizard.getByRole('button', { name: 'Готово — проверить перевод' });
        if (await done.count()) { await done.click(); break; }
        await wizard.getByRole('button', { name: 'Далее' }).click();
        await page.waitForTimeout(400);
      }
      await dialog().getByRole('heading', { name: '4. План установки' }).waitFor({ timeout: 8000 });
      assert.match(await dialog().innerText(), /Перевод от другой версии мода/);
      checks.push('blocked «другой версии» (install off); FOMOD → steps of the installer inside the dialog → «Готово — проверить перевод» → the plan for the chosen files');
      await page.keyboard.press('Escape');
      if (await dialog().count()) await page.locator('.modal-close, [aria-label="Закрыть"]').first().click();
      await page.reload(); await page.locator('.workspace-heading h1').waitFor();
      await nav('Русификатор'); await screen().locator('.rr-summary').waitFor();

      // C4. Premium: «Скачать и проверить» → the download job → plan; «выше копии» checkbox for a hidden plugin.
      await page.evaluate(() => import('/src/api').then(m => m.api.setNexusApiKey('demo-premium')));
      const bar = screen().locator('.rr-tr-searchbar');
      await bar.getByRole('button', { name: /Найти переводы/ }).click();
      await bar.locator('.rr-tr-search-progress').waitFor({ state: 'detached', timeout: 8000 });
      await openInstall('Quiet Roads', 'Quiet Roads RUS');
      // The demo Nexus knows only its own mod ids: hand the dialog a finished Premium job for this page.
      await page.evaluate(() => import('/src/api').then(m => {
        m.api.downloadNexusFile = async (modId, fileId) => ({ id: 'qa-job', fileName: 'Quiet Roads RUS-200301-3-0-1.7z', modName: 'Quiet Roads RUS', modId, fileId,
          version: '3.0.1', sizeBytes: 64000, doneBytes: 64000, speedBps: null, state: 'done', error: null, path: 'C:\\Demo\\Quiet Roads RUS-200301-3-0-1.7z',
          source: 'premium', startedAt: new Date().toISOString(), resumable: true, installed: false });
      }));
      await dialog().getByRole('button', { name: 'Скачать и проверить' }).click();
      await dialog().getByRole('heading', { name: /2\. Ожидание загрузки|4\. План установки/ }).waitFor();
      await dialog().getByRole('heading', { name: '4. План установки' }).waitFor({ timeout: 20000 });
      assert.match(await dialog().innerText(), /Перевод будет скрыт копией в «Patch Hub Output» — можно поставить его выше копии/);
      assert.equal(await dialog().getByLabel('Поставить перевод выше копии «Patch Hub Output»').isChecked(), true);
      checks.push('Premium: «Скачать и проверить» → download job → plan; hidden by «Patch Hub Output» → «Поставить перевод выше копии» on by default');
      await page.keyboard.press('Escape');
      if (await dialog().count()) await page.locator('.modal-close, [aria-label="Закрыть"]').first().click();
      await dialog().waitFor({ state: 'detached' });

      // C5. A FOMOD translation all the way: steps → plan with the session → install (the mock refuses an install
      // of a FOMOD archive without the session) → «Убрать перевод» with the inline confirm.
      await openInstall('Northern Lanterns Expanded', 'Northern Lanterns Expanded - RU');
      await pickNext('C:\\Demo\\NL RU FOMOD.7z');
      await dialog().getByRole('button', { name: 'Выбрать архив на диске…' }).click();
      const wiz = dialog().locator('.rr-tf-root');
      await wiz.waitFor({ timeout: 8000 });
      for (let i = 0; i < 8; i++) {
        const done = wiz.getByRole('button', { name: 'Готово — проверить перевод' });
        if (await done.count()) { await done.click(); break; }
        await wiz.getByRole('button', { name: 'Далее' }).click();
        await page.waitForTimeout(400);
      }
      await dialog().getByRole('heading', { name: '4. План установки' }).waitFor({ timeout: 8000 });
      assert.match(await dialog().innerText(), /NorthernLanterns\.esp[\s\S]*Перевод той же версии/);
      assert.equal(await dialog().getByRole('button', { name: 'Открыть обычную установку' }).count(), 0, 'a plan with a finished session is a normal plan');
      assert.equal(await dialog().getByRole('button', { name: 'Поставить перевод' }).isEnabled(), true, 'install allowed after the FOMOD steps');
      await dialog().getByRole('button', { name: 'Поставить перевод' }).click();
      await dialog().getByText('Перевод установлен: Northern Lanterns Expanded - RU').waitFor();
      await dialog().getByRole('button', { name: 'Готово' }).click();
      checks.push('FOMOD translation: steps → plan with the session (no «обычная установка») → «Поставить перевод» enabled → installed');
      const inst = screen().locator('.rr-ti-installed__row').filter({ hasText: 'Northern Lanterns Expanded - RU' });
      await inst.getByRole('button', { name: 'Убрать перевод' }).click();
      assert.match(await inst.innerText(), /Убрать\? Мод уйдёт в dxmod\\replaced/);
      await inst.getByRole('button', { name: 'Да, убрать' }).click();
      await screen().locator('.rr-ti-installed').waitFor({ state: 'detached' });
      checks.push('«Убрать перевод» → «Да, убрать» → the list is empty and gone');

      // C6. Narrow window: the dialog fits.
      await page.setViewportSize({ width: 760, height: 900 });
      await openInstall('Hearth Tales', 'Hearth Tales - полный перевод (18+)');
      await pickNext('C:\\Demo\\HT.7z');
      await dialog().getByRole('button', { name: 'Выбрать архив на диске…' }).click();
      await dialog().getByRole('heading', { name: '4. План установки' }).waitFor();
      assert.deepEqual(await overflow(), []);
      const box = await dialog().boundingBox();
      assert.ok(box && box.x >= 0 && box.x + box.width <= 760, `dialog box ${JSON.stringify(box)}`);
      await shot('06-narrow-light');
      checks.push('760 px: the plan fits, no overflow');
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
    await page.screenshot({ path: path.join(require('node:os').tmpdir(), 'dxmod-qa-v40-failure.png') }).catch(() => {});
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
