// DXMod-Setup.exe window in the browser demo (mock): every step of install, update and uninstall, the folder problems
// (a game build «TRUEAE», C:\Windows, a full Z:), a warning, «Закройте DXMod», cancel while copying, «Закрыть» during
// copying asks first, ?fail=1, the auto-launch countdown, keyboard (Enter / Esc / Tab focus ring), Russian plurals,
// reduced motion, and no console errors. Screenshots → design\screenshots\installer\.
// Server:  cd app && ..\tools\dev.cmd npx vite --config vite.installer.config.ts --port 1432 --strictPort
// Run:     node tools\dxmod-qa-installer.cjs           (DXMOD_QA_URL overrides http://127.0.0.1:1432/installer.html)
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'D:/DORYX-UI-QA/node_modules/playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const base = process.env.DXMOD_QA_URL || 'http://127.0.0.1:1432/installer.html';
const output = path.resolve(__dirname, '../design/screenshots/installer');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];

(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 920, height: 600 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(`pageerror: ${e.message}`));
  page.on('console', e => { if (e.type() === 'error') errors.push(`console: ${e.text()}`); });
  const id = s => page.getByTestId(s);
  const screen = kind => page.locator(`.ix-root[data-screen="${kind}"]`).waitFor({ timeout: 15000 });
  const settle = (ms = 1300) => page.waitForTimeout(ms);
  /** A screenshot, and the card content must fit the card (no clipped text, no horizontal scroll). */
  const shot = async name => {
    await page.evaluate(() => document.fonts.ready);
    await page.mouse.move(460, 590); await settle(250);
    await page.screenshot({ path: path.join(output, `${name}.png`) });
    // the button glow may reach 4 px past the content box; real overflow (a cut button, a long line) is far more
    const fit = await page.evaluate(() => {
      const s = document.querySelector('.ix-step'), face = document.querySelector('.ix-face'), foot = document.querySelector('.ix-step .ix-foot');
      if (!s || !face) return null;
      const f = face.getBoundingClientRect(), b = foot ? foot.getBoundingClientRect() : f;
      return { w: s.scrollWidth - s.clientWidth, h: s.scrollHeight - s.clientHeight, footGap: Math.round(f.bottom - b.bottom) };
    });
    assert.ok(fit && fit.w <= 6 && fit.h <= 6 && fit.footGap >= 10, `${name}: the card content overflows ${JSON.stringify(fit)}`);
  };
  /** Opens the window in a mode and replaces the window / launch calls of the demo with counters. */
  const boot = async (query = '') => {
    await page.goto(base + query);
    await page.locator('.ix-root[data-screen="welcome"], .ix-root[data-screen="un-confirm"]').waitFor();
    await page.evaluate(async () => {
      const m = await import('/src/installer/mock.ts');
      const w = window;
      w.__qa = { closed: 0, minimized: 0, launched: 0, opened: [] };
      m.setupMock.window.close = async () => { w.__qa.closed += 1; };
      m.setupMock.window.minimize = async () => { w.__qa.minimized += 1; };
      m.setupMock.launch = async () => { w.__qa.launched += 1; };
      m.setupMock.openFolder = async dir => { w.__qa.opened.push(dir); };
    });
    assert.equal(await page.evaluate(async () => (await import('/src/installer/api.ts')).setupMode), 'mock');
  };
  const qa = () => page.evaluate(() => window.__qa);
  const text = async sel => (await page.locator(sel).first().innerText()).replace(/\s+/g, ' ').trim();

  try {
    // ── 0. Russian numbers and plurals ───────────────────────────────────────────────────────────────────────────
    await boot();
    const fmt = await page.evaluate(async () => {
      const f = await import('/src/installer/format.ts');
      return { f1: f.files(1), f3: f.files(3), f5: f.files(5), f11: f.files(11), f21: f.files(21), f22: f.files(22), f112: f.files(112), f1234: f.files(1234),
        s1: f.size(62536131), s2: f.size(272254402), s3: f.size(327 * 1024 ** 3), s4: f.size(1.4 * 1024 ** 3), s5: f.size(20 * 1024 ** 2) };
    });
    assert.deepEqual([fmt.f1, fmt.f3, fmt.f5, fmt.f11, fmt.f21, fmt.f22, fmt.f112].map(s => s.replace(/\u00a0/g, ' ')),
      ['1 файл', '3 файла', '5 файлов', '11 файлов', '21 файл', '22 файла', '112 файлов']);
    assert.match(fmt.f1234, /^1\s234\sфайла$/);
    assert.deepEqual([fmt.s1, fmt.s2, fmt.s3, fmt.s4, fmt.s5].map(s => s.replace(/\u00a0/g, ' ')), ['59,6 МБ', '260 МБ', '327 ГБ', '1,4 ГБ', '20 МБ']);
    checks.push('plurals файл / файла / файлов (1, 3, 5, 11, 21, 22, 112, 1 234) and sizes «59,6 МБ», «260 МБ», «327 ГБ», «1,4 ГБ»');

    // ── 1. install: «Привет» ─────────────────────────────────────────────────────────────────────────────────────
    await settle(1800);
    assert.equal(await page.getByRole('heading', { level: 1, name: 'DXMod', exact: true }).count(), 1, 'one h1 «DXMod» for screen readers');
    assert.equal(await text('[data-testid="ix-version"]'), 'версия 0.1.0');
    assert.match(await text('.ix-step'), /Менеджер модов Skyrim нового поколения — ваш мир, ваш порядок\./);
    assert.equal(await text('[data-testid="ix-size"]'), '59,6 МБ');
    assert.equal(await text('[data-testid="ix-next"]'), 'Установить');
    assert.equal(await page.locator('[data-tauri-drag-region]').count() >= 1, true, 'a drag region');
    assert.equal(await page.getByRole('button', { name: 'Свернуть' }).count(), 1);
    await page.getByRole('button', { name: 'Свернуть' }).click();
    assert.equal((await qa()).minimized, 1);
    await shot('01-privet');
    checks.push('«Привет»: extruded DXMod, «версия 0.1.0», the tagline, «59,6 МБ», «Установить», drag region, «Свернуть» works');

    // keyboard: Enter → «Куда», Esc → back, Tab shows a focus ring
    await page.locator('h1').focus();                            // where the window puts focus on each step
    await page.keyboard.press('Enter');
    await screen('where');
    await page.keyboard.press('Escape');
    await screen('welcome');
    await page.waitForFunction(() => document.activeElement?.tagName === 'H1');   // the step puts focus on its title
    await page.keyboard.press('Tab');
    const ring = await page.evaluate(() => { const a = document.activeElement; const cs = a && getComputedStyle(a); return a ? { tag: a.tagName, outline: cs.outlineStyle, width: cs.outlineWidth } : null; });
    assert.ok(ring && ring.outline !== 'none' && parseFloat(ring.width) >= 2, `focus ring ${JSON.stringify(ring)}`);
    checks.push(`keyboard: Enter → «Куда», Esc → «Привет», Tab focus ring on ${ring.tag} (${ring.width} ${ring.outline})`);

    // ── 2. «Куда» ────────────────────────────────────────────────────────────────────────────────────────────────
    await id('ix-next').click();
    await screen('where');
    assert.equal(await id('ix-dir').inputValue(), 'D:\\Program Files\\DXMod');
    await id('ix-ok').waitFor();
    assert.match(await text('[data-testid="ix-disk"]'), /Диск D: Свободно 327 ГБ Нужно с запасом 260 МБ/i);
    assert.equal(await id('ix-next').isEnabled(), true);
    await settle(600);
    await shot('02-kuda');
    const problem = async (dir, re, name) => {
      await id('ix-dir').fill(dir);
      await page.locator('[data-testid="ix-problem"][role="alert"]').waitFor();
      assert.match(await text('[data-testid="ix-problem"]'), re);
      assert.equal(await id('ix-next').isEnabled(), false, `«Далее» is off for ${dir}`);
      if (name) { await settle(500); await shot(name); }
    };
    await problem('D:\\Games\\TRUEAE_V55\\DXMod', /внутри сборки игры/, '03-kuda-trueae');
    await page.keyboard.press('Enter');                          // Enter must not pass a bad folder
    await settle(500);
    assert.equal(await page.locator('.ix-root[data-screen="where"]').count(), 1);
    await problem('C:\\Windows\\DXMod', /системная папка Windows/);
    await problem('Z:\\DXMod', /не хватает места/);
    assert.equal(await page.locator('.ix-disk.lack').count(), 1, 'the space bar turns red on Z:');
    await id('ix-dir').fill('');
    await page.locator('[data-testid="ix-problem"]').filter({ hasText: 'Укажите папку' }).waitFor();
    assert.equal(await id('ix-next').isEnabled(), false);
    await id('ix-dir').fill('D:\\Games\\DXMod');
    await id('ix-warning').waitFor();
    assert.match(await text('[data-testid="ix-warning"]'), /Папка не пустая/);
    assert.equal(await id('ix-next').isEnabled(), true, 'a warning does not block');
    await settle(500);
    await shot('04-kuda-warning');
    await id('ix-dir').fill('D:\\Program Files\\DXMod');
    await id('ix-ok').waitFor();
    await id('ix-pick').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="ix-dir"]').value === 'D:\\Program Files\\Games\\DXMod');
    await id('ix-warning').waitFor();
    await id('ix-dir').fill('D:\\Program Files\\DXMod');
    await id('ix-ok').waitFor();
    checks.push('«Куда»: default D:\\Program Files\\DXMod, disk D: / 327 ГБ / 260 МБ; TRUEAE, C:\\Windows, Z: (red bar) and an empty field → red alert, «Далее» off, Enter blocked; «Папка не пустая» → amber, allowed; «Выбрать…» fills the folder');

    // «Закройте DXMod»: the core says DXMod runs from that folder
    await page.evaluate(async () => {
      const m = await import('/src/installer/mock.ts');
      const orig = m.setupMock.checkDir;
      window.__qaCheck = orig;
      m.setupMock.checkDir = async dir => ({ ...(await orig(dir)), running: true });
    });
    await id('ix-dir').fill('D:\\Program Files\\DXMod2');
    await id('ix-running').waitFor();
    assert.match(await text('[data-testid="ix-running"]'), /Закройте DXMod/);
    assert.equal(await id('ix-next').isEnabled(), false);
    await settle(500);
    await shot('05-kuda-running');
    await page.evaluate(async () => { const m = await import('/src/installer/mock.ts'); m.setupMock.checkDir = window.__qaCheck; });
    await page.getByRole('button', { name: 'Проверить снова' }).click();
    await id('ix-ok').waitFor();
    await id('ix-dir').fill('D:\\Program Files\\DXMod');
    await id('ix-ok').waitFor();
    checks.push('«Закройте DXMod» blocks «Далее»; «Проверить снова» clears it');

    // ── 3. «Что ещё» ─────────────────────────────────────────────────────────────────────────────────────────────
    await id('ix-dir').focus();
    await page.keyboard.press('Enter');
    await screen('extras');
    for (const t of ['ix-opt-desktop', 'ix-opt-start', 'ix-opt-launch']) assert.equal(await id(t).isChecked(), true, `${t} on by default`);
    await id('ix-opt-desktop').uncheck();
    assert.equal(await id('ix-opt-desktop').isChecked(), false);
    await id('ix-opt-desktop').check();
    assert.equal(await text('[data-testid="ix-install"]'), 'Установить');
    await page.keyboard.press('Escape');
    await screen('where');
    await id('ix-next').click();
    await screen('extras');
    await settle(900);
    await shot('06-chto-eshche');
    checks.push('«Что ещё»: three ticks on by default, they toggle, Esc → «Куда»');

    // ── 4. «Устанавливаем» → «Закрыть» asks → continue → «Готово» → countdown → launch + close ───────────────────
    await id('ix-install').click();
    await screen('progress');
    await id('ix-cancel').waitFor();
    const bar = page.getByRole('progressbar');
    assert.equal(await bar.getAttribute('aria-valuemin'), '0');
    assert.equal(await bar.getAttribute('aria-valuemax'), '100');
    await page.waitForFunction(() => /Файл [2-9] из 10/.test(document.querySelector('[data-testid="ix-stage-text"]')?.textContent || ''));
    const now = Number(await bar.getAttribute('aria-valuenow'));
    assert.ok(now > 0 && now < 100, `aria-valuenow ${now}`);
    assert.match(await bar.getAttribute('aria-valuetext'), /% \. Файл \d+ из 10|%\. Файл \d+ из 10/);
    assert.ok((await text('[data-testid="ix-current"]')).length > 0, 'the current file is shown');
    await shot('07-ustanavlivaem');
    await id('ix-win-close').click();
    await id('ix-confirm-close').waitFor();
    assert.equal(await page.getByRole('alertdialog').count(), 1);
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-testid')), 'ix-keep-going', 'focus on «Продолжить установку»');
    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-testid')), 'ix-abort', 'Tab stays in the dialog');
    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-testid')), 'ix-keep-going');
    await shot('08-zakryt-sprashivaet');
    await id('ix-keep-going').click();
    assert.equal(await id('ix-confirm-close').count(), 0);
    assert.equal((await qa()).closed, 0, 'not closed');
    await screen('done');
    assert.match(await text('[data-testid="ix-done-text"]'), /^DXMod установлен в D:\\Program Files\\DXMod$/);
    assert.match(await text('[data-testid="ix-countdown"]'), /DXMod откроется через [23] секунд[ыу]/);
    await settle(700);
    await shot('09-gotovo');
    await id('ix-open-folder').click();
    assert.deepEqual((await qa()).opened, ['D:\\Program Files\\DXMod']);
    await page.waitForFunction(() => window.__qa.launched === 1 && window.__qa.closed === 1, null, { timeout: 6000 });
    checks.push('«Устанавливаем»: progressbar 0…100 with aria-valuenow / valuetext «Файл N из 10», current file; «Закрыть» while copying → alertdialog (focus inside, Tab trapped) → «Продолжить установку» keeps going; «Готово»: «DXMod установлен в D:\\Program Files\\DXMod», «Открыть папку», the countdown launches DXMod and closes the window');

    // «Не запускать» stops the countdown; «Запустить DXMod» launches and closes
    await boot();
    await id('ix-next').click(); await id('ix-ok').waitFor(); await id('ix-next').click();
    await screen('extras');
    await id('ix-install').click();
    await screen('done');
    await id('ix-stop-countdown').click();
    await settle(3600);
    assert.deepEqual([(await qa()).launched, (await qa()).closed], [0, 0], '«Не запускать» stops the auto-launch');
    await id('ix-launch').click();
    await page.waitForFunction(() => window.__qa.launched === 1 && window.__qa.closed === 1);
    checks.push('«Не запускать» stops the countdown; «Запустить DXMod» launches and closes');

    // without «Запустить после» there is no countdown
    await boot();
    await id('ix-next').click(); await id('ix-ok').waitFor(); await id('ix-next').click();
    await id('ix-opt-launch').uncheck();
    await id('ix-install').click();
    await screen('done');
    await settle(3600);
    assert.equal(await id('ix-countdown').count(), 0);
    assert.deepEqual([(await qa()).launched, (await qa()).closed], [0, 0]);
    checks.push('«Запустить после» off → no countdown, nothing launched');

    // ── 5. cancel while copying → «Отменено» → «Попробовать снова» → «Куда» ─────────────────────────────────────
    await boot();
    await id('ix-next').click(); await id('ix-ok').waitFor(); await id('ix-next').click();
    await id('ix-install').click();
    await id('ix-cancel').waitFor();
    await id('ix-cancel').click();
    await screen('cancelled');
    assert.match(await text('[data-testid="ix-cancelled"]'), /Установка остановлена/);
    await settle(900);
    await shot('10-otmeneno');
    await id('ix-retry').click();
    await screen('where');
    checks.push('«Отменить» while copying → «Отменено», «Попробовать снова» → «Куда»');

    // Esc while copying asks; «Отменить и закрыть» cancels and closes
    await id('ix-ok').waitFor(); await id('ix-next').click();
    await id('ix-install').click();
    await id('ix-cancel').waitFor();
    await page.keyboard.press('Escape');
    await id('ix-confirm-close').waitFor();
    await page.keyboard.press('Escape');
    assert.equal(await id('ix-confirm-close').count(), 0, 'Esc closes the question');
    await id('ix-win-close').click();
    await id('ix-abort').click();
    await page.waitForFunction(() => window.__qa.closed === 1);
    assert.equal(await page.locator('.ix-root[data-screen="done"]').count(), 0);
    checks.push('Esc while copying asks, Esc again keeps going; «Отменить и закрыть» cancels and closes the window');

    // ── 6. ?fail=1 → «Ошибка» → «Попробовать снова» ─────────────────────────────────────────────────────────────
    await boot('?fail=1');
    await id('ix-next').click(); await id('ix-ok').waitFor(); await id('ix-next').click();
    await id('ix-install').click();
    await screen('failed');
    const err = page.locator('[data-testid="ix-error"][role="alert"]');
    assert.match(await err.innerText(), /Не удалось записать «usvfs\\usvfs_proxy_x86\.exe»: файл занят другой программой/);
    await settle(1200);
    await shot('11-oshibka');
    await page.keyboard.press('Enter');
    await screen('where');
    checks.push('?fail=1 → «Ошибка» with the core text in role=alert, Enter = «Попробовать снова» → «Куда»');

    // ── 7. update ────────────────────────────────────────────────────────────────────────────────────────────────
    await boot('?mode=update');
    await settle(1800);
    assert.match(await text('[data-testid="ix-version"]'), /^0\.0\.9 до 0\.1\.0$/);
    assert.match(await text('[data-testid="ix-found"]'), /Найден DXMod 0\.0\.9 в D:\\Program Files\\DXMod/);
    assert.equal(await text('[data-testid="ix-next"]'), 'Обновить до 0.1.0');
    assert.match(await text('.ix-title'), /Обновление DXMod/);
    await shot('12-obnovlenie-privet');
    await id('ix-next').click();
    await screen('where');
    assert.equal(await id('ix-dir').count(), 0, 'no folder field when updating');
    assert.match(await text('[data-testid="ix-dir-fixed"]'), /D:\\Program Files\\DXMod/);
    await id('ix-warning').waitFor();
    assert.match(await text('[data-testid="ix-warning"]'), /Здесь уже стоит DXMod 0\.0\.9/);
    await settle(500);
    await shot('13-obnovlenie-kuda');
    await id('ix-next').click();
    assert.equal(await text('[data-testid="ix-install"]'), 'Обновить');
    await id('ix-install').click();
    await screen('progress');
    assert.equal(await page.getByRole('heading', { level: 2, name: 'Обновляем', exact: true }).count(), 1);
    await screen('done');
    assert.match(await text('[data-testid="ix-done-text"]'), /^DXMod обновлён до 0\.1\.0 в D:\\Program Files\\DXMod$/);
    await settle(900);
    await shot('14-obnovlenie-gotovo');
    checks.push('update: «0.0.9 → 0.1.0», «Найден DXMod 0.0.9 в …», «Обновить до 0.1.0»; the folder is text only, the «уже стоит» warning; «Обновляем» → «DXMod обновлён до 0.1.0 в …»');

    // ── 8. uninstall ─────────────────────────────────────────────────────────────────────────────────────────────
    await boot('?mode=uninstall');
    await settle(1500);
    assert.match(await text('[data-testid="ix-un-question"]'), /^Удалить DXMod из D:\\Program Files\\DXMod\?$/);
    assert.match(await text('.ix-promise'), /Ваши сборки игры и моды не трогаются\./);
    assert.equal(await id('ix-keep-data').isChecked(), true, 'keep dxmod-data on by default');
    assert.match(await text('.ix-opt'), /Оставить настройки DXMod \(dxmod-data\)/);
    const danger = await page.evaluate(() => getComputedStyle(document.querySelector('[data-testid="ix-uninstall"] .ix-btn-face')).backgroundImage);
    assert.match(danger, /148, 45, 67|194, 74, 99/, 'the delete button is crimson');
    await shot('15-udalenie');
    await id('ix-uninstall').click();
    await screen('un-progress');
    assert.equal(await page.getByRole('progressbar').count(), 1);
    await settle(400);
    await shot('16-udalyaem');
    await screen('un-done');
    assert.match(await text('[data-testid="ix-un-result"]'), /^Удалено 10 файлов\. Настройки остались в папке dxmod-data\. Ссылки Nexus снова открывает прежняя программа\.$/);
    assert.match(await text('[data-testid="ix-un-nxm"]'), /прежняя программа/);
    await settle(1000);
    await shot('17-udaleno');
    await id('ix-close').click();
    assert.equal((await qa()).closed, 1);
    // without dxmod-data, and files that are busy now
    await boot('?mode=uninstall');
    await page.evaluate(async () => {
      const m = await import('/src/installer/mock.ts');
      m.setupMock.uninstall = async o => ({ removedFiles: 21, keptData: o.keepData, leftovers: ['usvfs\\usvfs_x64.dll', 'DXMod.exe'] });
    });
    await id('ix-keep-data').uncheck();
    await page.keyboard.press('Enter');
    await screen('un-done');
    assert.match(await text('[data-testid="ix-un-result"]'), /^Удалено 21 файл\. Настройки тоже удалены\.( Ссылки Nexus [^.]*\.)?$/);
    const left = await text('[data-testid="ix-leftovers"]');
    assert.match(left, /^Не удалось удалить сейчас \(заняты другой программой\): 2 файла — их можно удалить вручную, например после перезагрузки\. usvfs\\usvfs_x64\.dll DXMod\.exe$/);
    assert.doesNotMatch(left, /удалятся после перезагрузки/, 'no promise that Windows removes them by itself');
    await settle(900);
    await shot('18-udaleno-ostatki');
    // a failing uninstall
    await boot('?mode=uninstall');
    await page.evaluate(async () => { const m = await import('/src/installer/mock.ts'); m.setupMock.uninstall = async () => { throw new Error('Нет доступа к папке D:\\Program Files\\DXMod.'); }; });
    await id('ix-uninstall').click();
    await screen('un-failed');
    assert.match(await text('[data-testid="ix-error"]'), /Нет доступа к папке/);
    await id('ix-retry').click();
    await screen('un-confirm');
    checks.push('uninstall: «Удалить DXMod из …?», «Ваши сборки игры и моды не трогаются», dxmod-data kept by default, crimson «Удалить», progress, «Удалено 10 файлов»; without data + 2 busy files → «Удалено 21 файл», «Не удалось удалить сейчас (заняты другой программой): 2 файла — их можно удалить вручную…» with the paths; an error → «Попробовать снова»');

    // ── 9. reduced motion: effects off ───────────────────────────────────────────────────────────────────────────
    const calm = await browser.newContext({ viewport: { width: 920, height: 600 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
    const still = await calm.newPage();
    still.on('pageerror', e => errors.push(`pageerror (reduced): ${e.message}`));
    still.on('console', e => { if (e.type() === 'error') errors.push(`console (reduced): ${e.text()}`); });
    await still.goto(base);
    await still.locator('.ix-root.ix-reduced[data-screen="welcome"]').waitFor();
    const anim = await still.evaluate(() => [['.ix-camera'], ['.ix-moon-halo'], ['.ix-hero'], ['.ix-sigil-spin'], ['.ix-btn-primary', '::before'], ['.ix-x-shine .ix-x-l'], ['.ix-x-face .ix-x-l']].map(([s, p]) => getComputedStyle(document.querySelector(s), p).animationName));
    assert.deepEqual(anim, ['none', 'none', 'none', 'none', 'none', 'none', 'none']);
    const letter = await still.evaluate(() => getComputedStyle(document.querySelector('.ix-x-face .ix-x-l')).opacity);
    assert.equal(letter, '1', 'the title is fully visible without its fly-in');
    await still.screenshot({ path: path.join(output, '19-bez-animacii.png') });
    await calm.close();
    checks.push('prefers-reduced-motion: camera, moon, heroine, seal, button glow and shine stop; the title stays readable');

    const bad = errors.filter(e => !/favicon/i.test(e));
    assert.deepEqual(bad, [], bad.join('\n'));
    console.log(JSON.stringify({ ok: true, checks, screenshots: output }, null, 1));
  } catch (error) {
    await page.screenshot({ path: path.join(output, 'failed.png') }).catch(() => {});
    console.log(JSON.stringify({ ok: false, failure: String(error && error.stack || error), checks, errors }, null, 1));
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
