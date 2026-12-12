// MO2 parity part 1 «Основное в списке модов» in the mock (lead QA, 30.11.2026): the right-click menu of mods and
// sections (mouse and keyboard), rename (checks, a taken name, F2), notes and the note badge, «Сведения», ignore an update,
// a copy of a mod (can't be switched on) and the return from it, sections (new with colour, colour, rename, remove),
// «Ещё ▾» → empty mod and «Экспорт списка» (text / CSV / only enabled, copy, save); a narrow window; both themes.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v53');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: 'http://127.0.0.1:1421' });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async theme => {
    await page.goto('http://127.0.0.1:1421/');
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    await page.locator('.mod-row').first().waitFor();
  };
  const search = async text => { const box = page.getByLabel('Поиск по модам'); await box.fill(text); await page.waitForTimeout(250); };
  const modRow = name => page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: name }) }).first();
  const section = name => page.locator('.chapter-card').filter({ has: page.locator('h3', { hasText: new RegExp(`^${name}$`) }) }).first();
  const menu = () => page.getByRole('menu');
  const item = name => page.getByRole('menuitem', { name, exact: true });
  const dialog = title => page.getByRole('dialog', { name: title });
  const toast = async pattern => { await page.locator('.toast[role=status]').filter({ hasText: pattern }).waitFor(); };
  const closeToast = async () => { const close = page.getByRole('button', { name: 'Скрыть уведомление' }); if (await close.count()) await close.click(); };
  try {
    for (const theme of ['light', 'dark']) {
      await boot(theme);

      // A1. Right-click a mod: the menu at the cursor; Escape closes it and focus goes back.
      await search('SkyUI 6.11');
      const sky = modRow('SkyUI 6.11');
      const box = await sky.boundingBox();
      await sky.click({ button: 'right', position: { x: 200, y: 20 } });
      await menu().waitFor();
      const labels = await page.getByRole('menuitem').allInnerTexts();
      assert.deepEqual(labels, ['Переименовать…', 'Заметка…', 'Сведения…', 'Категории…', 'Скрытые файлы…', 'Плагины мода…', 'Цвет…', 'Одобрить на Nexus', 'Не буду одобрять', 'Отслеживать на Nexus', 'Сделать копию…', 'Создать раздел выше…', 'Создать пустой мод выше…', 'Открыть папку', 'Удалить…']);
      const menuBox = await menu().boundingBox();
      assert.ok(Math.abs(menuBox.x - (box.x + 200)) < 4 && Math.abs(menuBox.y - (box.y + 20)) < 4, `menu at the cursor: ${JSON.stringify(menuBox)}`);
      assert.equal(await page.evaluate(() => document.activeElement?.textContent), 'Переименовать…');
      if (theme === 'light') await shot('01-mod-menu-light');
      await page.keyboard.press('ArrowDown');
      assert.equal(await page.evaluate(() => document.activeElement?.textContent), 'Заметка…');
      await page.keyboard.press('Escape');
      await menu().waitFor({ state: 'detached' });
      checks.push(`${theme}: right-click → menu of 15 items at the cursor, focus on the first, ↓ moves, Esc closes`);

      // A2. Rename: checks before sending, a taken name refused by the core inside the dialog, then a new name.
      await sky.click({ button: 'right' });
      await item('Переименовать…').click();
      const rename = dialog('Переименовать мод');
      await rename.waitFor();
      const input = rename.getByLabel('Название');
      await page.waitForFunction(() => document.activeElement?.tagName === 'INPUT' && document.activeElement.selectionEnd - document.activeElement.selectionStart === 'SkyUI 6.11'.length);
      await input.fill('Sky:UI');
      assert.match(await rename.innerText(), /нельзя использовать символы/);
      assert.equal(await rename.getByRole('button', { name: 'Переименовать' }).isDisabled(), true);
      await input.fill('Prisma UI');
      await rename.getByRole('button', { name: 'Переименовать' }).click();
      await rename.getByRole('alert').filter({ hasText: 'Мод «Prisma UI» уже есть' }).waitFor();
      const alertBox = await rename.getByRole('alert').boundingBox(), buttonBox = await rename.getByRole('button', { name: 'Переименовать' }).boundingBox();
      assert.ok(alertBox.y < buttonBox.y, 'the reason sits above the buttons');
      await input.fill('SkyUI — мой');
      await input.press('Enter');
      await toast('Переименован: «SkyUI 6.11» → «SkyUI — мой»');
      await rename.waitFor({ state: 'detached' });
      assert.equal(await page.getByLabel('Поиск по модам').inputValue(), '');
      await modRow('SkyUI — мой').waitFor();
      assert.match(await modRow('SkyUI — мой').getAttribute('class'), /selected/);
      await closeToast();
      checks.push(`${theme}: rename — «:» blocked before sending, a taken name refused in the dialog, Enter saves, toast, the list shows and selects the row`);

      // A3. F2 on a focused row opens rename; Shift+F10 opens the menu from the keyboard.
      await search('SkyUI — мой');
      await modRow('SkyUI — мой').focus();
      await page.keyboard.press('F2');
      await dialog('Переименовать мод').waitFor();
      await page.keyboard.press('Escape');
      await dialog('Переименовать мод').waitFor({ state: 'detached' });
      await modRow('SkyUI — мой').focus();
      await page.keyboard.press('Shift+F10');
      await menu().waitFor();
      await page.keyboard.press('Escape');
      await menu().waitFor({ state: 'detached' });
      checks.push(`${theme}: F2 → rename, Shift+F10 → menu`);

      // A4. Notes: short note → a badge in the row; long note kept.
      await modRow('SkyUI — мой').click({ button: 'right' });
      await item('Заметка…').click();
      const notes = dialog('Заметка');
      await notes.getByLabel('Коротко — видно в списке').fill('Своя правка шрифтов');
      await notes.getByLabel('Подробно').fill('Строка 1\nСтрока 2');
      await notes.getByRole('button', { name: 'Сохранить' }).click();
      await toast('Заметка сохранена');
      await modRow('SkyUI — мой').locator('.ma-badge', { hasText: 'Своя правка шрифтов' }).waitFor();
      await modRow('SkyUI — мой').click({ button: 'right' });
      await item('Заметка…').click();
      assert.equal(await dialog('Заметка').getByLabel('Подробно').inputValue(), 'Строка 1\nСтрока 2');
      await dialog('Заметка').getByRole('button', { name: 'Отмена' }).click();
      await closeToast();
      checks.push(`${theme}: notes — short note badge in the row, the long note comes back in the dialog`);

      // A5. «Сведения»: a bad link and a zero Nexus number blocked, then saved.
      await modRow('SkyUI — мой').click({ button: 'right' });
      await item('Сведения…').click();
      const info = dialog('Сведения о моде');
      await info.getByLabel('Ссылка').fill('ftp://x');
      assert.equal(await info.getByRole('button', { name: 'Сохранить' }).isDisabled(), true);
      await info.getByLabel('Ссылка').fill('https://example.com/skyui');
      await info.getByLabel('Номер на Nexus').fill('0');
      assert.equal(await info.getByRole('button', { name: 'Сохранить' }).isDisabled(), true);
      await info.getByLabel('Номер на Nexus').fill('12604');
      await info.getByLabel('Версия').fill('6.2');
      await info.getByRole('button', { name: 'Сохранить' }).click();
      await toast('Сведения сохранены');
      await closeToast();
      checks.push(`${theme}: «Сведения» — ftp link and Nexus 0 blocked, saved with version / link / number`);

      // A6. A copy of the mod: below it, «копия», can't be switched on; the return from it.
      await modRow('SkyUI — мой').click({ button: 'right' });
      await item('Сделать копию…').click();
      const backup = dialog('Сделать копию');
      assert.match(await backup.innerText(), /Займёт ещё .+ в конец списка выключенной — так MO2 хранит копии модов/s);
      await backup.getByRole('button', { name: 'Сделать копию' }).click();
      await toast('Копия: «SkyUI — мой_backup1»');
      const copy = modRow('SkyUI — мой_backup1');
      await copy.waitFor();
      assert.equal(await copy.locator('.ma-badge--copy').count(), 1);
      assert.equal(await copy.getByRole('checkbox').isDisabled(), true);
      // MO2 keeps copies out of modlist.txt: the copy is the last row of the list, off, shown and scrolled to.
      const last = await page.evaluate(async () => { const rows = await (await import('/src/api')).api.listMods(); const r = rows[rows.length - 1]; return { name: r.name, enabled: r.enabled, backupOf: r.backupOf }; });
      assert.deepEqual(last, { name: 'SkyUI — мой_backup1', enabled: false, backupOf: 'SkyUI — мой' });
      assert.equal(await copy.evaluate(el => { const r = el.getBoundingClientRect(), v = document.querySelector('[data-testid="mods-viewport"]').getBoundingClientRect(); return r.top >= v.top && r.bottom <= v.bottom; }), true);
      await closeToast();
      await copy.click({ button: 'right' });
      // A copy: only «Вернуть» / «Открыть папку» / «Удалить» (as MO2); «Переименовать» off with the reason.
      assert.deepEqual(await page.getByRole('menuitem').allInnerTexts(), ['Вернуть из копии…', 'Переименовать…', 'Открыть папку', 'Удалить…']);
      assert.equal(await item('Переименовать…').isDisabled(), true);
      assert.match(await item('Переименовать…').getAttribute('title'), /нельзя|не переименовать/);
      await item('Вернуть из копии…').click();
      const restore = dialog('Вернуть из копии');
      assert.match(await restore.innerText(), /Вернуть «SkyUI — мой» из копии «SkyUI — мой_backup1»\?/);
      assert.match(await restore.innerText(), /Нынешняя папка мода переедет/);
      await restore.getByRole('button', { name: 'Вернуть из копии' }).click();
      await toast('возвращён из копии');
      await closeToast();
      checks.push(`${theme}: copy «…_backup1» as the last row (off) and scrolled to, «копия» badge, its checkbox disabled, the copy's menu is «Вернуть / Переименовать (off) / Открыть папку / Удалить», return from the copy`);

      // A7. Ignore an update: the dot goes, an «обновление скрыто» badge, the «Обновления» filter leaves it out.
      await search('');
      if (!(await page.locator('.filters-panel').count())) await page.locator('.filter-toggle').click();
      const filterButton = page.locator('.filters-panel button', { hasText: 'Обновления' });
      await filterButton.click();
      const before = await page.locator('.mod-row').count();
      assert.ok(before >= 2, `updates: ${before}`);
      const target = page.locator('.mod-row').filter({ has: page.locator('.update-dot') }).first();
      const targetName = (await target.locator('.mod-name').innerText()).trim();
      await target.click({ button: 'right' });
      await item('Игнорировать обновление').click();
      await toast('скрыто');
      await modRow(targetName).waitFor({ state: 'detached' });
      await page.locator('.filters-panel button', { hasText: 'Все' }).first().click();
      await search(targetName);
      await modRow(targetName).locator('.ma-badge--muted').waitFor();
      assert.equal(await modRow(targetName).locator('.update-dot').count(), 0);
      await modRow(targetName).click({ button: 'right' });
      assert.equal(await item('Снова показывать обновление').count(), 1);
      await page.keyboard.press('Escape');
      await search('');
      await closeToast();
      checks.push(`${theme}: ignore update — the mod leaves the «Обновления» filter, the dot replaced by the «скрыто» badge, the item flips to «Снова показывать»`);

      // A8. Sections: menu, colour, new section with colour, rename, remove.
      const boosty = section('BOOSTY');
      await boosty.click({ button: 'right', position: { x: 300, y: 20 } });
      assert.deepEqual(await page.getByRole('menuitem').allInnerTexts(), ['Переименовать раздел…', 'Цвет раздела…', 'Заметка…', 'Создать раздел выше…', 'Создать пустой мод в разделе…', 'Удалить раздел…']);
      await item('Цвет раздела…').click();
      const colour = dialog('Цвет раздела');
      await colour.getByRole('button', { name: 'Зелёный' }).click();
      if (theme === 'light') await shot('02-section-colour-light');
      await colour.getByRole('button', { name: 'Применить' }).click();
      await toast('Цвет раздела изменён');
      await page.waitForFunction(() => [...document.querySelectorAll('.chapter-card.ma-colored')].some(c => c.querySelector('h3')?.textContent === 'BOOSTY' && c.style.getPropertyValue('--section-color') === '#79ad70'));
      await closeToast();
      await boosty.click({ button: 'right' });
      await item('Создать раздел выше…').click();
      const fresh = dialog('Новый раздел');
      assert.match(await fresh.innerText(), /Встанет над «BOOSTY»/);
      await fresh.getByLabel('Название раздела').fill('QA Раздел');
      await fresh.getByRole('button', { name: 'Голубой' }).click();
      await fresh.getByRole('button', { name: 'Создать раздел' }).click();
      await toast('Создан раздел «QA Раздел»');
      await section('QA Раздел').waitFor();
      const titles = await page.locator('.chapter-card h3').allInnerTexts();
      assert.equal(titles[titles.indexOf('QA Раздел') + 1], 'BOOSTY');
      await closeToast();
      await section('QA Раздел').click({ button: 'right' });
      await item('Переименовать раздел…').click();
      await dialog('Переименовать раздел').getByLabel('Название').fill('QA Раздел 2');
      await dialog('Переименовать раздел').getByRole('button', { name: 'Переименовать' }).click();
      await toast('Раздел переименован');
      await section('QA Раздел 2').waitFor();
      await closeToast();
      await section('QA Раздел 2').click({ button: 'right' });
      await item('Удалить раздел…').click();
      assert.match(await dialog('Удалить раздел').innerText(), /Моды раздела останутся на месте/);
      await dialog('Удалить раздел').getByRole('button', { name: 'Удалить раздел' }).click();
      await toast('Раздел «QA Раздел 2» удалён');
      await section('QA Раздел 2').waitFor({ state: 'detached' });
      await closeToast();
      checks.push(`${theme}: sections — menu of 6, colour → .ma-colored #79ad70, new section above «BOOSTY» with colour, rename, remove`);

      // A9. «Ещё ▾» → empty mod at the end of the list: shown, selected, scrolled into view.
      await page.getByRole('button', { name: 'Ещё ▾' }).click();
      assert.deepEqual(await page.getByRole('menuitem').allInnerTexts(), ['Создать раздел…', 'Создать пустой мод…', 'Экспорт списка…', 'Overwrite…', 'Сверить с Nexus']);
      await page.getByRole('button', { name: 'Ещё ▾' }).click();
      await menu().waitFor({ state: 'detached' });
      await page.getByRole('button', { name: 'Ещё ▾' }).click();
      await item('Создать пустой мод…').click();
      const empty = dialog('Создать пустой мод');
      assert.match(await empty.innerText(), /Встанет в конец списка/);
      await empty.getByLabel('Имя мода').fill('QA Пустой мод');
      await empty.getByRole('button', { name: 'Создать мод' }).click();
      await toast('Создан пустой мод «QA Пустой мод»');
      await modRow('QA Пустой мод').waitFor();
      const seen = await modRow('QA Пустой мод').evaluate(el => { const r = el.getBoundingClientRect(), v = document.querySelector('[data-testid="mods-viewport"]').getBoundingClientRect(); return r.top >= v.top && r.bottom <= v.bottom; });
      assert.equal(seen, true);
      await closeToast();
      checks.push(`${theme}: «Ещё ▾» toggles; empty mod at the end of the list — shown, scrolled into view`);

      // A10. Export: text with sections, CSV header, only enabled, copy, save.
      await page.getByRole('button', { name: 'Ещё ▾' }).click();
      await item('Экспорт списка…').click();
      const exp = dialog('Экспорт списка модов');
      const preview = exp.getByLabel('Предпросмотр списка');
      await page.waitForFunction(() => /== .+ ==/.test(document.querySelector('[aria-label="Предпросмотр списка"]')?.value || ''));
      assert.match(await preview.inputValue(), /\[x\] |\[ \] /);
      assert.match(await exp.innerText(), /и ещё [\d\s]+ строк/);
      if (theme === 'light') await shot('03-export-light');
      await exp.getByText('Таблица CSV').click();
      await page.waitForFunction(() => (document.querySelector('[aria-label="Предпросмотр списка"]')?.value || '').startsWith('Приоритет;Раздел;Мод;Включён;Версия;Автор;Nexus ID;Ссылка;Заметка'));
      await exp.getByText('Текст', { exact: true }).click();
      await exp.getByLabel('Только включённые').check();
      await page.waitForFunction(() => { const v = document.querySelector('[aria-label="Предпросмотр списка"]')?.value || ''; return /== .+ ==/.test(v) && !/\[x\]|\[ \]/.test(v); });
      await exp.getByRole('button', { name: 'Скопировать' }).click();
      await toast('Список скопирован');
      const clip = await page.evaluate(() => navigator.clipboard.readText());
      assert.match(clip, /^.+ · профиль «.+» · /);
      await exp.getByRole('button', { name: 'Сохранить файл…' }).click();
      await toast(/Сохранено: D:\\Сборки\\.+\.txt/);
      await exp.waitFor({ state: 'detached' });
      await closeToast();
      checks.push(`${theme}: export — text with sections and [x]/[ ], «и ещё N строк», CSV header, only enabled, copy to the clipboard, save → path`);

      // A11. A narrow window: the menu stays inside, dialogs don't overflow, no text under 12 px in the menu or dialog.
      await page.setViewportSize({ width: 1060, height: 760 });
      await search('S.L.A.C.K.');
      const slack = modRow('S.L.A.C.K.');
      // A click near the window's corner (dispatched: the row itself ends before the right panel) must keep the menu inside.
      await slack.evaluate(el => el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 1055, clientY: 755 })));
      await menu().waitFor();
      const mb = await menu().boundingBox();
      assert.ok(mb.x + mb.width <= 1060 && mb.y + mb.height <= 760, `menu inside: ${JSON.stringify(mb)}`);
      await item('Сведения…').click();
      const narrow = await page.evaluate(() => {
        const d = document.querySelector('[role="dialog"]'); const r = d.getBoundingClientRect();
        const all = [...d.querySelectorAll('*')];
        return { out: all.filter(e => e.getBoundingClientRect().right > r.right + 1).length, small: all.filter(e => e.children.length === 0 && e.textContent.trim() && parseFloat(getComputedStyle(e).fontSize) < 12).length, fits: r.right <= innerWidth && r.bottom <= innerHeight };
      });
      assert.deepEqual(narrow, { out: 0, small: 0, fits: true });
      await shot(`04-narrow-info-${theme}`);
      await page.keyboard.press('Escape');
      await page.setViewportSize({ width: 1600, height: 1000 });
      checks.push(`${theme}: 1060×760 — menu clamped inside, «Сведения» fits, nothing sideways, no text under 12 px`);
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
