// Run against Vite mock only on port 1421: node tools/dxmod-qa-ui-v12.cjs
// Set DXMOD_PLAYWRIGHT_MODULE when Playwright is installed outside this workspace.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const out = path.resolve(__dirname, '../design/screenshots/ui-v12');
const checks = [];
const errors = [];
fs.mkdirSync(out, { recursive: true });

(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  try {
    const page = await browser.newPage({ viewport: { width: 1600, height: 900 }, deviceScaleFactor: 1 });
    page.on('pageerror', error => errors.push(error.message));
    page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
    const shot = name => page.screenshot({ path: path.join(out, `${name}.png`) });
    const wait = ms => page.waitForTimeout(ms);
    const starter = async () => {
      await page.getByRole('combobox', { name: 'Ещё', exact: true }).click();
      await page.getByRole('option', { name: 'Стартовый пакет', exact: true }).click();
      await page.locator('.starter-screen').waitFor();
    };
    const demo = async name => {
      const details = page.locator('.starter-demo');
      if ((await details.getAttribute('open')) === null) await details.locator('summary').click();
      await page.getByRole('button', { name, exact: true }).click();
      if (name === 'Premium') await page.waitForFunction(() => document.querySelector('.starter-account')?.textContent.includes('Premium'));
      await wait(450);
    };
    const top = async () => { await page.locator('.starter-scroll').evaluate(el => el.scrollTo({ top: 0 })); await wait(200); };
    const mockTasks = tasks => page.evaluate(async next => {
      // Follow Vite's actual import URL: HMR can append a timestamp to the shared mock module.
      const source = await (await fetch('/src/api/index.ts')).text();
      const url = source.match(/from "([^"]*\/mock\.ts[^"]*)"/)[1];
      (await import(url)).taskMockControls.set(next);
    }, tasks);
    const task = (id, title, progress = .42, detail = '42 / 100 МБ · 8 МБ/с', outcome = null) => ({ id, title, progress, detail, outcome });
    const footerTask = id => page.locator(`.status-tasks [data-task-id="${id}"]`);
    const latestTask = id => page.evaluate(id => window.__taskSnapshots.at(-1).find(task => task.id === id), id);
    const cancelledFooter = async () => {
      await footerTask('starter-pack').and(page.locator('.task-cancelled')).waitFor();
      assert.equal((await latestTask('starter-pack')).outcome, 'cancelled');
      assert.equal(await footerTask('starter-pack').locator('b').innerText(), 'Стоп');
      assert.doesNotMatch(await footerTask('starter-pack').getAttribute('title'), /Готово/i);
      assert.equal(await page.locator('.status-tasks .task-done').count(), 0);
    };
    const layout = async () => {
      const values = await page.locator('.status-tasks .task-chip').evaluateAll(elements => elements.map(el => ({ width: el.getBoundingClientRect().width, title: el.querySelector('.task-title').getBoundingClientRect().width, tooltip: el.title, font: getComputedStyle(el).fontSize, right: el.getBoundingClientRect().right, containerRight: el.parentElement.getBoundingClientRect().right })));
      for (const value of values) {
        assert.ok(value.width >= 159, JSON.stringify(value));
        assert.ok(value.title >= 79, JSON.stringify(value));
        assert.ok(value.right <= value.containerRight + 1, JSON.stringify(value));
        assert.ok(value.tooltip.length > 8);
        assert.ok(parseFloat(value.font) >= 12);
      }
      return values;
    };

    await page.goto('http://localhost:1421');
    await page.locator('.mod-row').first().waitFor();
    assert.equal(await page.evaluate(() => '__TAURI_INTERNALS__' in window), false);
    await page.evaluate(async () => {
      const { api } = await import('/src/api');
      window.__taskSnapshots = [];
      api.onTasks(tasks => window.__taskSnapshots.push(tasks));
    });
    await starter();
    await page.locator('.starter-item').first().waitFor();
    await demo('Premium');
    await top();
    const caption = await page.getByTestId('starter-required-count').innerText();
    assert.match(caption, /4 из 6 нужных установлено/);
    assert.match(caption, /ещё 1 не нужен для 1\.6\.1170/);
    assert.equal(await page.locator('.starter-tier-nav button').first().locator('span').innerText(), '6');
    assert.match(await page.locator('#starter-tier-required .starter-group-title small').innerText(), /4 из 6 подходящих установлено · ещё 1 не нужен для 1\.6\.1170/);
    await shot('01-tier-counts-light');
    checks.push('Tier nav, caption and group exclude unavailable BEES and explain it separately');

    await demo('Риски зависимостей');
    await top();
    const dependencyWarning = await page.locator('.starter-dependency-warning').innerText();
    assert.match(dependencyWarning, /SkyUI.*выключен/);
    assert.match(dependencyWarning, /MCM Helper/);
    assert.match(dependencyWarning, /XP32 Maximum Skeleton.*не проверен и не выбран/);
    assert.match(dependencyWarning, /Dyn FNIS AA functions/);
    assert.equal(await page.getByRole('button', { name: 'Установить выбранное', exact: true }).isEnabled(), true);
    await shot('02-dependency-warning-light');
    // Selecting the unverified requirement removes only that warning. Disabled providers stay visible.
    await page.locator('#starter-xpmsse').check();
    assert.doesNotMatch(await page.locator('.starter-dependency-warning').innerText(), /XP32 Maximum Skeleton/);
    assert.match(await page.locator('.starter-dependency-warning').innerText(), /SkyUI/);
    checks.push('Disabled and unselected unverified dependencies are named; install remains enabled');

    await demo('Сбросить план');
    await top();
    await page.getByRole('button', { name: 'Установить выбранное', exact: true }).click();
    await page.locator('.step-done').first().waitFor({ timeout: 12000 });
    await page.getByRole('button', { name: 'Остановить', exact: true }).click();
    await page.locator('.starter-run.is-cancelled').waitFor();
    await cancelledFooter();
    const cancelled = await page.evaluate(async () => (await import('/src/api')).api.getStarterProgress());
    assert.equal(cancelled.cancelled, true);
    assert.equal(cancelled.running, false);
    assert.ok(cancelled.items.some(item => item.state === 'done'));
    assert.ok(cancelled.items.some(item => item.state === 'skipped'));
    assert.ok(cancelled.items.every(item => ['done', 'skipped', 'failed'].includes(item.state)));
    assert.match(await page.locator('.starter-result-stats').innerText(), /пропущено/);
    assert.equal(await page.locator('.starter-finale, .starter-result.success, .starter-run-heading.success').count(), 0);
    assert.doesNotMatch(await page.locator('.starter-run-heading').innerText(), /УСТАНОВКА ЗАВЕРШЕНА|Готово, есть что проверить/);
    await top();
    await shot('03-cancelled-light');

    await page.getByRole('button', { name: 'Настройки', exact: true }).first().click();
    await page.getByRole('button', { name: 'Тёмная', exact: true }).click();
    await starter();
    await page.locator('.starter-run.is-cancelled').waitFor();
    await top();
    await shot('04-cancelled-dark');
    checks.push('Cancel reports installed/skipped/failed and outcome cancelled; footer has Stop and no Done');

    // Observe the real API calls, while leaving their implementation intact.
    await page.evaluate(async () => {
      const { api } = await import('/src/api');
      window.__resumeCalls = [];
      const plan = api.planStarterPack.bind(api), run = api.runStarterPack.bind(api);
      api.planStarterPack = async () => { window.__resumeCalls.push(['plan']); return plan(); };
      api.runStarterPack = async ids => { window.__resumeCalls.push(['run', ids]); return run(ids); };
    });
    await page.getByRole('button', { name: 'Продолжить установку', exact: true }).click();
    await page.getByRole('button', { name: 'Остановить', exact: true }).waitFor();
    const calls = await page.evaluate(() => window.__resumeCalls);
    assert.equal(calls[0][0], 'plan');
    assert.equal(calls[1][0], 'run');
    const completedIds = cancelled.items.filter(item => item.state === 'done').map(item => item.id);
    assert.ok(calls[1][1].every(id => !completedIds.includes(id)));
    assert.ok(calls[1][1].length > 0);
    await page.getByRole('button', { name: 'Остановить', exact: true }).click();
    await page.locator('.starter-run.is-cancelled').waitFor();
    checks.push('Resume obtains a fresh plan before running only remaining install/update items');

    await page.getByRole('button', { name: 'Настройки', exact: true }).first().click();
    await page.getByRole('button', { name: 'Светлая', exact: true }).click();
    await starter();
    await page.getByRole('button', { name: 'Вернуться к плану', exact: true }).click();
    await page.locator('.starter-tier-nav').waitFor();
    await mockTasks([task('qa-1', 'Загрузка Northern Roads')]);
    await wait(4800); // Let notices from the previous real mock run expire.
    await top();
    assert.equal(await page.locator('.task-chip').count(), 1);
    await layout(); await shot('05-footer-1-task');
    const tasks = ['Загрузка Northern Roads', 'Распаковка Skyland AIO', 'Установка Address Library', 'Проверка обновлений Nexus', 'Построение карты VFS', 'Сортировка плагинов LOOT', 'Сканирование файлов сборки', 'Подготовка Open Animation Replacer'].map((title, i) => task(`qa-${i + 1}`, title, i === 2 ? null : .12 + i * .08));
    await mockTasks(tasks.slice(0, 3)); await wait(150);
    await layout(); await shot('06-footer-3-tasks');
    await mockTasks(tasks); await wait(150);
    await layout();
    const visibleTasks = await page.locator('.task-chip').count();
    assert.equal(await page.locator('.task-overflow').innerText(), `+${8 - visibleTasks}`);
    assert.match(await page.locator('.task-overflow').getAttribute('title'), /Open Animation Replacer/);
    await shot('07-footer-8-tasks');
    await page.setViewportSize({ width: 1180, height: 800 }); await wait(250);
    await layout(); await shot('08-footer-8-tasks-narrow');
    await page.setViewportSize({ width: 1600, height: 900 });
    checks.push('Footer handles 1/3/8 tasks, 160px chips, 80px labels, full tooltips and +N overflow');

    await mockTasks(tasks.slice(0, 1)); await wait(4800);
    const finished = [task('qa-1', 'Northern Roads установлен', 1, 'Файлы установлены, ошибок: 0.', 'done')];
    await mockTasks(finished);
    await page.locator('.task-done').waitFor();
    await wait(4100);
    assert.equal(await page.locator('.task-fading').count(), 1);
    await shot('09-footer-fading-finished');
    await wait(550);
    assert.equal(await page.locator('[data-task-id="qa-1"]').count(), 0);
    await mockTasks(finished); await wait(120);
    assert.equal(await page.locator('[data-task-id="qa-1"]').count(), 0, 'Repeated terminal snapshots do not resurrect completed tasks');
    checks.push('Completed task fades after 4s, disappears and stays hidden on repeated snapshots');

    const failedTasks = [task('qa-failed', 'Установка Skyland · ошибка', .35, 'Не удалось распаковать архив: недостаточно места на диске.', 'failed')];
    await mockTasks(failedTasks);
    await page.locator('.task-failed').waitFor();
    assert.match(await page.locator('.task-failed').getAttribute('title'), /недостаточно места/);
    await wait(4700);
    assert.equal(await page.locator('.task-failed').count(), 1);
    await shot('10-footer-failed');
    await page.locator('.task-failed').click();
    assert.equal(await page.locator('[data-task-id="qa-failed"]').count(), 0);
    await mockTasks(failedTasks); await wait(100);
    assert.equal(await page.locator('[data-task-id="qa-failed"]').count(), 0);
    await mockTasks([task('qa-failed-auto', 'Ошибка загрузки архива', null, 'Соединение с CDN прервано.', 'failed')]);
    await wait(12700);
    assert.equal(await page.locator('[data-task-id="qa-failed-auto"]').count(), 0);
    await mockTasks([task('qa-cancelled', 'Загрузка остановлена', .4, 'Остановлено пользователем', 'cancelled')]);
    await page.locator('.task-cancelled').waitFor();
    await wait(4700);
    assert.equal(await page.locator('[data-task-id="qa-cancelled"]').count(), 0);
    checks.push('Failed task retains error tooltip for 12s or until clicked; cancellation also expires');

    await mockTasks([task('qa-vanished', 'Проверка файлов сборки', .42, 'Проверка продолжается')]);
    await footerTask('qa-vanished').waitFor();
    assert.equal(await footerTask('qa-vanished').getAttribute('class').then(value => value.includes('task-finished')), false);
    await mockTasks([]);
    assert.equal(await footerTask('qa-vanished').count(), 0);
    assert.equal(await page.locator('.status-tasks .task-done').count(), 0);
    await shot('16-vanished-task-no-done');
    checks.push('Unfinished vanished task drops immediately without a Done notice');

    // Explicit null is authoritative even at 100% and with terminal-looking Russian text.
    await mockTasks([task('qa-null', 'Ошибка · отменено · готово', 1, 'Не удалось, остановлено пользователем', null)]);
    await footerTask('qa-null').waitFor();
    assert.equal(await footerTask('qa-null').getAttribute('class').then(value => value.includes('task-finished')), false);
    assert.doesNotMatch(await footerTask('qa-null').getAttribute('class'), /task-(done|failed|cancelled)/);
    await mockTasks([task('qa-explicit', 'Ошибка · отменено', .2, 'Исход получен из ядра', 'done')]);
    await footerTask('qa-explicit').and(page.locator('.task-done')).waitFor();
    await mockTasks([task('qa-explicit', 'Проверка завершена', 1, 'Исход получен из ядра', 'failed')]);
    await footerTask('qa-explicit').and(page.locator('.task-failed')).waitFor();
    await mockTasks([task('qa-explicit', 'Проверка завершена', 1, 'Исход получен из ядра', 'cancelled')]);
    await footerTask('qa-explicit').and(page.locator('.task-cancelled')).waitFor();
    checks.push('Explicit outcome and null override Russian wording and progress');

    // Only a truly missing field enables the older-core compatibility fallback.
    const legacy = [task('qa-old-done', 'Проверка завершена', 1, null), task('qa-old-failed', 'Ошибка проверки', null, 'Нет соединения'), task('qa-old-cancelled', 'Загрузка отменена', .2, null)];
    legacy.forEach(task => delete task.outcome);
    await page.locator('.status-tasks .task-finished').evaluateAll(elements => elements.forEach(el => el.click()));
    for (const [index, outcome] of ['done', 'failed', 'cancelled'].entries()) {
      await mockTasks([legacy[index]]);
      const chip = footerTask(legacy[index].id);
      await chip.and(page.locator(`.task-${outcome}`)).waitFor();
      await chip.click();
    }
    await mockTasks([]);
    checks.push('Missing outcome retains legacy success/failure/cancel text fallback');

    await page.getByRole('button', { name: 'Загрузки', exact: true }).first().click();
    const nexusDemo = page.locator('.nexus-download-dev .nexus-dev');
    await nexusDemo.locator('summary').click();
    await nexusDemo.getByRole('button', { name: 'Rate limit', exact: true }).click();
    await nexusDemo.getByRole('button', { name: 'Rate limit', exact: true }).waitFor({ state: 'visible' });
    await page.waitForFunction(() => !document.querySelector('.nexus-download-dev button')?.disabled);
    await page.getByRole('button', { name: 'Проверить обновления', exact: true }).click();
    await footerTask('nexus-updates').waitFor();
    assert.equal((await latestTask('nexus-updates')).outcome, null);
    await footerTask('nexus-updates').and(page.locator('.task-failed')).waitFor();
    assert.equal((await latestTask('nexus-updates')).outcome, 'failed');
    assert.equal(await footerTask('nexus-updates').locator('b').innerText(), 'Ошибка');
    assert.match(await footerTask('nexus-updates').getAttribute('title'), /Лимит запросов Nexus/);
    assert.doesNotMatch(await footerTask('nexus-updates').getAttribute('title'), /Готово/);
    await page.locator('.nexus-updates').scrollIntoViewIfNeeded();
    await shot('17-failed-nexus-update-check-light');
    await wait(4700);
    assert.equal(await footerTask('nexus-updates').count(), 1);
    checks.push('Actual failed Nexus update check emits failed and keeps its error chip beyond 4s');
    await nexusDemo.getByRole('button', { name: 'Premium', exact: true }).click();
    await page.waitForFunction(() => !document.querySelector('.nexus-download-dev button')?.disabled);
    await page.getByRole('button', { name: 'Проверить обновления', exact: true }).click();
    await page.locator('.nexus-update-warning').waitFor();
    assert.equal((await latestTask('nexus-updates')).outcome, 'done');
    await footerTask('nexus-updates').and(page.locator('.task-done')).waitFor();
    await page.locator('.nexus-updates').scrollIntoViewIfNeeded();
    const warning = page.locator('.nexus-update-row').filter({ hasText: 'Northern Roads' });
    assert.match(await warning.innerText(), /1\.4\.0[\s\S]*2\.0\.0[\s\S]*только для Skyrim 1\.7 — у вас 1\.6\.1170/);
    assert.equal(await warning.getByRole('button', { name: 'Проверить совместимость' }).count(), 1);
    assert.equal(await page.locator('.nexus-update-warning').count(), 1);
    await shot('11-update-warning-downloads-light');
    await page.getByRole('button', { name: 'Моды', exact: true }).first().click();
    await page.getByRole('textbox', { name: 'Поиск по модам', exact: true }).fill('Northern Roads');
    await page.locator('.mod-update-warning').first().waitFor();
    assert.match(await page.locator('.mod-update-warning').first().getAttribute('title'), /только для Skyrim 1\.7/);
    assert.equal(await page.locator('.mod-update-warning').first().locator('svg').count(), 1);
    await shot('12-update-warning-mods-light');
    await page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: /^Northern RoadsПроверьте/ }) }).dblclick();
    await page.locator('.inspector-update-warning').waitFor();
    assert.match(await page.locator('.inspector-update-warning').innerText(), /только для Skyrim 1\.7/);
    await page.getByRole('dialog').getByRole('button', { name: 'Закрыть окно', exact: true }).click();
    checks.push('Risky update has an amber warning and compatibility CTA in downloads and a warning badge in mods');

    await page.getByRole('button', { name: 'Настройки', exact: true }).first().click();
    await page.getByRole('button', { name: 'Тёмная', exact: true }).click();
    await starter();
    await page.getByRole('button', { name: 'Вернуться к плану', exact: true }).click();
    await demo('Риски зависимостей'); await top();
    await shot('13-dependency-warning-dark');
    await page.getByRole('button', { name: 'Загрузки', exact: true }).first().click();
    await page.locator('.nexus-updates').scrollIntoViewIfNeeded();
    await shot('14-update-warning-downloads-dark');

    await page.emulateMedia({ reducedMotion: 'reduce' });
    await mockTasks([task('qa-reduced', 'Задача завершена', 1, null, 'done')]);
    assert.equal(await page.locator('[data-task-id="qa-reduced"]').evaluate(el => getComputedStyle(el).transitionDuration), '0s');
    await wait(4700);
    assert.equal(await page.locator('[data-task-id="qa-reduced"]').count(), 0);
    checks.push('Reduced motion disables the transition without breaking task expiry');

    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.getByRole('button', { name: 'Настройки', exact: true }).first().click();
    await page.getByRole('button', { name: 'Выключены', exact: true }).click();
    await mockTasks([task('qa-effects-off', 'Готово без анимации', 1, null, 'done')]);
    assert.equal(await page.locator('[data-task-id="qa-effects-off"]').evaluate(el => getComputedStyle(el).transitionDuration), '0s');
    await wait(4700);
    assert.equal(await page.locator('[data-task-id="qa-effects-off"]').count(), 0);
    await mockTasks([task('qa-active-check', 'Проверка ошибок плагинов', .3, 'Поиск ошибок продолжается')]);
    await wait(4700);
    assert.equal(await page.locator('[data-task-id="qa-active-check"]').count(), 1);
    assert.equal(await page.locator('[data-task-id="qa-active-check"]').getAttribute('class').then(value => value.includes('task-finished')), false);
    checks.push('Effects toggle keeps expiry working; an active error scan is not treated as failed');

    await starter();
    await page.getByRole('button', { name: 'Вернуться к плану', exact: true }).click();
    await demo('Сбросить план');
    const selectedBoxes = page.locator('.starter-item input:checked:not(:disabled)');
    while (await selectedBoxes.count()) await selectedBoxes.first().uncheck();
    await page.locator('#starter-usccc-patch').check();
    await page.locator('#starter-mcm-helper').check();
    await page.getByRole('button', { name: 'Установить выбранное', exact: true }).click();
    await page.locator('.step-failed').first().waitFor({ timeout: 10000 });
    await page.getByRole('button', { name: 'Остановить', exact: true }).click();
    await page.locator('.starter-run.is-cancelled').waitFor();
    await cancelledFooter();
    assert.match(await page.locator('.starter-result-stats').innerText(), /1\s+не удалось установить/);
    assert.equal(await page.locator('.starter-result').getByRole('button', { name: 'Открыть в Загрузках', exact: true }).count(), 1);
    assert.equal(await page.locator('.starter-finale').count(), 0);
    await top(); await shot('15-cancelled-with-failure-dark');
    await page.locator('.starter-result').getByRole('button', { name: 'Открыть в Загрузках', exact: true }).click();
    await page.locator('.downloads-screen').waitFor();
    assert.equal(await page.getByRole('textbox', { name: 'Поиск по загрузкам', exact: true }).inputValue(), 'usccc-patch-8.5-AE.7z');
    checks.push('Cancelled run with a failed item keeps its Downloads action and archive filter');
    assert.deepEqual(errors, []);
    checks.push('No browser errors; no Tauri window used');
    const report = { passed: checks.length, checks, screenshots: out, errors };
    fs.writeFileSync(path.join(out, 'report.json'), JSON.stringify(report, null, 2) + '\n');
    console.log(JSON.stringify(report, null, 2));
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
