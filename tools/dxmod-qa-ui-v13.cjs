// Run against Vite mock only: npx vite --port 1421 --strictPort (from app/).
// Then node tools/dxmod-qa-ui-v13.cjs. Never starts Tauri.
// Set DXMOD_PLAYWRIGHT_MODULE and DXMOD_CHROME when installed outside the workspace.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || 'playwright');
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const out = path.resolve(__dirname, '../design/screenshots/ui-v13');
const checks = [];
const errors = [];
const layouts = [];
fs.mkdirSync(out, { recursive: true });

(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  try {
    const page = await browser.newPage({ viewport: { width: 1600, height: 900 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
    page.on('pageerror', error => errors.push(error.message));
    page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
    const shot = name => page.screenshot({ path: path.join(out, `${name}.png`) });
    const tab = name => page.getByRole('button', { name, exact: true }).first().click();
    // Follow Vite's actual import URLs, including any HMR timestamp.
    const control = (which, method, ...args) => page.evaluate(async ({ which, method, args }) => {
      const index = await (await fetch('/src/api/index.ts')).text();
      const mockUrl = index.match(/from "([^"]*\/mock\.ts[^"]*)"/)[1];
      if (which === 'tasks') return (await import(mockUrl)).taskMockControls[method](...args);
      const mock = await (await fetch(mockUrl)).text();
      const nexusUrl = mock.match(/from ['"]([^'"]*\/nexusMock\.ts[^'"]*)['"]/)[1];
      return (await import(nexusUrl)).nexusMockControls[method](...args);
    }, { which, method, args });
    const clearTasks = async () => {
      await control('tasks', 'set', []);
      while (await page.locator('.status-tasks .task-finished').count()) await page.locator('.status-tasks .task-finished').first().click();
    };
    const theme = async name => {
      await tab('Настройки');
      await page.getByRole('button', { name, exact: true }).click();
      await tab('Загрузки');
    };
    const job = id => page.locator(`[data-job-id="${id}"]`);
    const chip = id => page.locator(`.status-tasks [data-task-id="${id}"]`);
    const starterTitle = 'Стартовый набор установлен';
    const task = (id, title, done = false) => ({ id, title, progress: done ? 1 : .42, detail: done ? 'Установлено: 2 · ошибок: 0' : '42 / 100 МБ · 8 МБ/с', outcome: done ? 'done' : null });
    const measure = async label => {
      const value = await page.locator('.status-tasks').evaluate(el => ({
        container: el.clientWidth,
        scroll: el.scrollWidth,
        chips: [...el.querySelectorAll('.task-chip')].map(button => {
          const title = button.querySelector('.task-title');
          return { id: button.dataset.taskId, width: button.getBoundingClientRect().width, titleWidth: title.clientWidth, titleScroll: title.scrollWidth, tooltip: button.title, right: button.getBoundingClientRect().right, containerRight: el.getBoundingClientRect().right };
        }),
      }));
      assert.ok(value.scroll <= value.container + 1, JSON.stringify(value));
      for (const item of value.chips) {
        assert.ok(item.width >= 159 && item.width <= 361, JSON.stringify(item));
        assert.ok(item.titleWidth >= 79, JSON.stringify(item));
        assert.ok(item.right <= item.containerRight + 1, JSON.stringify(item));
        assert.ok(item.tooltip.length > 8);
      }
      layouts.push({ label, ...value });
      return value;
    };

    await page.goto('http://localhost:1421');
    await page.locator('.mod-row').first().waitFor();
    await page.evaluate(() => document.fonts.ready);
    assert.equal(await page.evaluate(() => '__TAURI_INTERNALS__' in window), false);
    const initial = await page.evaluate(async () => (await import('/src/api')).api.listDownloadJobs());
    assert.ok(initial.every(item => typeof item.installed === 'boolean'));
    assert.ok(initial.some(item => item.state === 'done' && item.installed));
    assert.ok(initial.some(item => item.state === 'done' && !item.installed));
    checks.push('Every initial mock job has installed; both completed archive states are present');

    await tab('Загрузки');
    await control('nexus', 'allStates');
    await job('demo-7').waitFor();
    assert.equal(await job('demo-7').locator('.nexus-badge').innerText(), 'Установлено ✓');
    assert.equal(await job('demo-7').getByRole('button', { name: 'Установить ещё раз', exact: true }).count(), 1);
    assert.equal(await job('demo-7').locator('.primary').count(), 0);
    assert.doesNotMatch(await job('demo-7').innerText(), /Готов к установке/);
    assert.equal(await job('demo-5').getByRole('button', { name: 'Установить', exact: true }).getAttribute('class').then(value => value.includes('primary')), true);
    assert.match(await job('demo-5').innerText(), /Готов к установке/);
    assert.equal(await job('demo-1').getByRole('button', { name: /Приостановить/ }).count(), 1);
    assert.equal(await job('demo-3').getByRole('button', { name: 'Продолжить', exact: true }).count(), 1);
    assert.equal(await job('demo-2').getByRole('button', { name: 'Повторить', exact: true }).count(), 1);
    assert.equal(await page.locator('.nexus-job-actions [title="Убрать из списка"]').count(), 7);
    checks.push('Installed card is calm with secondary reinstall; ready card keeps its primary install; other queue actions remain');

    // Keep the two completed cards visible together, like the real Premium test.
    await page.evaluate(async () => {
      const { api } = await import('/src/api');
      for (const item of await api.listDownloadJobs()) if (item.state !== 'done') await api.removeDownloadJob(item.id, false);
    });
    await page.waitForFunction(() => document.querySelectorAll('.nexus-job').length === 2);
    await clearTasks();
    await theme('Светлая');
    await shot('01-installed-download-light');
    await job('demo-5').screenshot({ path: path.join(out, '03-ready-download-light.png') });
    await theme('Тёмная');
    assert.equal(await job('demo-7').locator('.primary').count(), 0);
    await shot('02-installed-download-dark');
    checks.push('Installed and not-installed done cards verified in light and dark themes');

    // Both actions enter the existing installer with exactly the matching archive path.
    await page.evaluate(async () => {
      const { api } = await import('/src/api');
      const inspect = api.analyzeArchive.bind(api);
      window.__inspectedArchives = [];
      api.analyzeArchive = async path => { window.__inspectedArchives.push(path); return inspect(path); };
    });
    for (const [id, name] of [['demo-7', 'Установить ещё раз'], ['demo-5', 'Установить']]) {
      await job(id).getByRole('button', { name, exact: true }).click();
      await page.getByRole('dialog').waitFor();
      await page.locator('.installer-scroll[aria-busy="false"]').waitFor();
      const latest = await page.evaluate(() => window.__inspectedArchives.at(-1));
      const matching = await page.evaluate(async id => (await (await import('/src/api')).api.listDownloadJobs()).find(item => item.id === id).path, id);
      assert.equal(latest, matching);
      await page.getByRole('dialog').getByRole('button', { name: 'Закрыть окно', exact: true }).click();
      await page.getByRole('dialog').waitFor({ state: 'hidden' });
    }
    checks.push('Install and reinstall open the existing installer with the correct archive');

    await control('nexus', 'freeze', false);
    await page.evaluate(async () => {
      const { api } = await import('/src/api');
      const pending = (await api.listDownloadJobs()).find(item => item.id === 'demo-5');
      await api.installMod({ archive: pending.path, name: 'QA Northern Roads Patches', mode: 'new', fomodSession: null, enable: true, section: '' });
    });
    await job('demo-5').getByText('Установлено ✓', { exact: true }).waitFor();
    assert.equal(await job('demo-5').locator('.primary').count(), 0);
    const installedArchive = await page.evaluate(async () => {
      const { api } = await import('/src/api');
      const current = (await api.listDownloadJobs()).find(item => item.id === 'demo-5');
      return { installed: current.installed, archive: (await api.listDownloads()).find(item => item.path === current.path)?.installed };
    });
    assert.deepEqual(installedArchive, { installed: true, archive: true });
    await control('nexus', 'freeze', true);
    checks.push('Mock install updates the archive metadata, job snapshot and live card to installed');

    await theme('Светлая');
    const titles = [starterTitle, 'Загрузка SkyUI', 'Установка USSEP', 'Проверка обновлений Nexus', 'Построение карты VFS', 'Сортировка плагинов LOOT', 'Сканирование файлов сборки', 'Подготовка Open Animation Replacer'];
    for (const count of [1, 3, 8]) {
      await clearTasks();
      const tasks = titles.slice(0, count).map((title, i) => task(`qa-${count}-${i}`, title, i === 0));
      await control('tasks', 'set', tasks);
      await chip(tasks[0].id).waitFor();
      const layout = await measure(`${count} tasks, 1600px`);
      if (count === 1 || count === 3) {
        assert.equal(layout.chips.length, count);
        const starter = layout.chips[0];
        assert.equal(starter.titleWidth, starter.titleScroll, JSON.stringify(starter));
        assert.ok(starter.width > 210, JSON.stringify(starter));
        assert.match(starter.tooltip, /Стартовый набор установлен.*ошибок: 0/);
      } else {
        assert.ok(layout.chips.length < count);
        assert.equal(await page.locator('.task-overflow').innerText(), `+${count - layout.chips.length}`);
        assert.match(await page.locator('.task-overflow').getAttribute('title'), /Open Animation Replacer/);
      }
      await shot(`${String(count === 1 ? 4 : count === 3 ? 5 : 6).padStart(2, '0')}-footer-${count}-tasks`);
    }
    checks.push('Footer with 1/3/8 tasks: full starter notice when room allows, text-based widths and correct +N');

    for (const width of [1180, 2560]) {
      await page.setViewportSize({ width, height: 900 });
      await page.waitForTimeout(150);
      const layout = await measure(`8 tasks, ${width}px`);
      assert.equal(await page.locator('.task-overflow').innerText(), `+${8 - layout.chips.length}`);
      if (width === 1180) await shot('07-footer-8-tasks-narrow');
    }
    checks.push('Footer resize preserves readable minimums and +N at 1180px and 2560px');

    await page.setViewportSize({ width: 1600, height: 900 });
    await clearTasks();
    const longTitle = 'Стартовый набор установлен: Unofficial Skyrim Special Edition Patch, SkyUI, Address Library и другие моды';
    await control('tasks', 'set', [task('qa-capped', longTitle, true)]);
    await chip('qa-capped').waitFor();
    const capped = (await measure('One title beyond 360px cap')).chips[0];
    assert.ok(capped.width >= 359 && capped.width <= 361);
    assert.ok(capped.titleScroll > capped.titleWidth);
    assert.ok(capped.tooltip.startsWith(longTitle));
    assert.equal(await chip('qa-capped').locator('.task-title').evaluate(el => getComputedStyle(el).textOverflow), 'ellipsis');
    await shot('08-footer-title-at-limit');
    checks.push('Very long notice caps at 360px, ellipsizes and retains its full tooltip');

    await clearTasks();
    await theme('Тёмная');
    await control('tasks', 'set', [task('qa-long-dark', starterTitle, true)]);
    await chip('qa-long-dark').waitFor();
    const dark = (await measure('One starter notice, dark')).chips[0];
    assert.equal(dark.titleWidth, dark.titleScroll);
    await shot('09-footer-long-starter-dark');
    await page.waitForTimeout(4700);
    assert.equal(await chip('qa-long-dark').count(), 0);
    checks.push('Long starter notice is readable in dark theme; completed notices still expire');

    assert.deepEqual(errors, []);
    checks.push('No browser errors; mock mode only; no Tauri window used');
    const report = { passed: checks.length, checks, layouts, screenshots: out, errors };
    fs.writeFileSync(path.join(out, 'report.json'), JSON.stringify(report, null, 2) + '\n');
    console.log(JSON.stringify(report, null, 2));
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
