// MO2 parity part 3, stage 4 in the mock (lead QA, 03.12.2026): «Новая сборка». From «Открыть другую сборку» → «Создать
// новую сборку…»: the found games (Steam first, chosen), the folder suggested from the name, the check (problems block
// «Создать сборку», warnings do not), a GOG game on another drive → warning and no SKSE in the programs, the folder inside the
// game → problem; create → «Готово», the new empty build is open (its name on the stage, profile «Основной», no mods), «Стартовый
// пакет» opens; the first screen (?firstRun) offers it too; dark theme and a narrow window.
// Mock only:  npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v61');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const root = () => page.getByTestId('ni-root');
  const settled = async () => { await page.waitForTimeout(500); await page.waitForFunction(() => !document.querySelector('[data-testid="ni-check"] .ni-spin')); };
  const boot = async (theme, query = '') => {
    await page.goto(`http://127.0.0.1:1421/${query}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
  };
  try {
    // N1. From «Открыть другую сборку».
    await boot('light');
    await page.locator('.mod-row').first().waitFor();
    await page.getByRole('button', { name: 'Открыть другую сборку…' }).click();
    await page.getByTestId('ni-open').click();
    await root().waitFor();
    await page.getByTestId('ni-game').nth(1).waitFor();
    assert.equal(await page.getByTestId('ni-game').count(), 2);
    assert.equal(await page.getByTestId('ni-game').first().getAttribute('aria-pressed'), 'true');
    assert.match(await page.getByTestId('ni-game').first().innerText(), /Steam[\s\S]*1\.6\.1170\.0[\s\S]*библиотека Steam[\s\S]*SKSE есть/);
    await page.waitForFunction(() => document.querySelector('[data-testid="ni-folder"]')?.value === 'D:\\DXMod Сборки\\Моя сборка');
    await settled();
    assert.equal(await page.getByTestId('ni-problem').count(), 0);
    assert.match(await page.getByTestId('ni-check').innerText(), /В списке программ будут: SKSE, Skyrim Special Edition, Skyrim Special Edition Launcher/);
    assert.equal(await page.getByTestId('ni-create').isDisabled(), false);
    await shot('01-new-build-light');
    checks.push('from «Открыть другую сборку» → «Создать новую сборку…»: 2 games (Steam chosen), folder suggested, check clean, SKSE in the programs');

    // N2. The name drives the folder; GOG on another drive → warning, no SKSE; folder inside the game → problem.
    await page.getByTestId('ni-name').fill('Тестовая');
    await page.waitForFunction(() => document.querySelector('[data-testid="ni-folder"]')?.value === 'D:\\DXMod Сборки\\Тестовая');
    await page.getByTestId('ni-game').nth(1).click();
    await settled();
    assert.match(await page.getByTestId('ni-warning').first().innerText(), /другом диске/);
    assert.match(await page.getByTestId('ni-check').innerText(), /будут: SKSE[\s\S]*SKSE в папке игры пока нет — кнопка «Играть» заработает с ним после «Стартового пакета»/);
    assert.equal(await page.getByTestId('ni-create').isDisabled(), false);
    await page.getByTestId('ni-folder').fill('E:\\GOG Games\\Skyrim Anniversary Edition\\Сборка');
    await settled();
    assert.match(await page.getByTestId('ni-check').innerText(), /внутри папки игры/);
    assert.equal(await page.getByTestId('ni-create').isDisabled(), true);
    await page.getByTestId('ni-name').fill('');
    await page.getByTestId('ni-problem').filter({ hasText: 'Укажите название сборки' }).waitFor();
    checks.push('name → folder suggestion; GOG on E: → «другом диске» warning, SKSE first with «после «Стартового пакета»»; folder inside the game and an empty name block «Создать сборку»');

    // N3. Back to Steam, a folder of its own, create → «Готово»; the new build is open and empty.
    await page.getByTestId('ni-name').fill('Тестовая');
    await page.getByTestId('ni-game').first().click();
    await page.getByTestId('ni-pick').click();
    await page.waitForFunction(() => /Моя новая сборка$/.test(document.querySelector('[data-testid="ni-folder"]')?.value || ''));
    await page.getByTestId('ni-more').locator('summary').click();
    assert.equal(await page.getByTestId('ni-more').getByLabel(/Свои сейвы/).isChecked(), true);
    await settled();
    await page.getByTestId('ni-create').click();
    await page.getByTestId('ni-done').waitFor({ timeout: 20000 });
    assert.match(await page.getByTestId('ni-done').innerText(), /Сборка «Тестовая» создана и открыта/);
    const inst = await call('getInstance');
    assert.equal(inst.buildTitle, 'Тестовая');
    assert.equal(inst.activeProfile, 'Основной');
    assert.match(inst.path, /Моя новая сборка$/);
    assert.equal((await call('listMods')).length, 0);
    await shot('02-new-build-done-light');
    await page.getByTestId('ni-starter').click();
    await root().waitFor({ state: 'detached' });
    await page.getByRole('heading', { name: 'Основа Skyrim' }).waitFor();
    await page.locator('.stage-title-row h2').filter({ hasText: 'Тестовая' }).waitFor();
    checks.push('create → «Готово», the new build open (title «Тестовая», profile «Основной», 0 mods), «Стартовый пакет» opens');

    // N3b. Live check 08.12: the empty build's mod list says so (not «Ничего не найдено»), no «0000 / -1», and leads on.
    await page.getByRole('button', { name: 'Моды', exact: true }).first().click();
    await page.getByTestId('mods-empty-build').waitFor();
    assert.match(await page.getByTestId('mods-empty-build').innerText(), /В сборке пока нет модов[\s\S]*Стартовый пакет/);
    assert.equal(await page.getByText('Ничего не найдено').count(), 0);
    assert.equal(await page.getByText(/Cannot read properties|undefined/).count(), 0, 'an error toast after creating the build');
    assert.doesNotMatch(await page.locator('.scroll-foot').innerText(), /-1/);
    await shot('02b-empty-build-mods-light');
    await page.getByTestId('mods-empty-build').getByRole('button', { name: 'Стартовый пакет' }).click();
    await page.getByRole('heading', { name: 'Основа Skyrim' }).waitFor();
    checks.push('empty build: «В сборке пока нет модов» with «Установить мод…» / «Стартовый пакет» (opens), no «Ничего не найдено», no «/ -1»');

    // N4. The first screen offers it; dark theme; a narrow window without horizontal scroll.
    await boot('dark', '?firstRun=1');
    await page.getByTestId('ni-open').click();
    await root().waitFor();
    await page.getByTestId('ni-game').first().waitFor();
    await settled();
    await shot('03-new-build-dark');
    await page.setViewportSize({ width: 520, height: 900 });
    await page.waitForTimeout(300);
    const over = await page.evaluate(() => [...document.querySelectorAll('[role="dialog"] *')].filter(n => n.scrollWidth > n.clientWidth + 1 && !['INPUT'].includes(n.tagName) && getComputedStyle(n).overflowX !== 'hidden' && !n.closest('.ni-game-path, .ni-done-path')).map(n => n.className).slice(0, 3));
    assert.deepEqual(over, []);
    await shot('04-new-build-narrow');
    checks.push('first screen (?firstRun) → «Создать новую сборку…»; dark theme; 520px without horizontal scroll');

    const ignorable = errors.filter(e => !/favicon|ResizeObserver loop/.test(e));
    assert.deepEqual(ignorable, []);
    console.log(JSON.stringify({ ok: true, checks, errors: ignorable }, null, 1));
  } catch (e) {
    await shot('failed').catch(() => {});
    console.log(JSON.stringify({ ok: false, checks, errors, failure: String(e && e.stack || e) }, null, 1));
    process.exitCode = 1;
  } finally { await browser.close(); }
})();
