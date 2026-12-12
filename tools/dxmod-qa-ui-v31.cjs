// Mock only. Start: npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, process.env.DXMOD_QA_OUTPUT || '../design/screenshots/ui-v31');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1706, height: 960 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(20000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const screen = () => page.locator('.dedup-screen');
  const dialog = () => page.getByRole('dialog');
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const more = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async (scenario = '', theme = 'light', width = 1706) => {
    await page.setViewportSize({ width, height: width < 1400 ? 1000 : 960 });
    await page.goto(`http://127.0.0.1:1421/${scenario ? '?dedup=' + scenario : ''}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); localStorage.setItem('dx-effects', 'off'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    await more('Склад'); await screen().waitFor();
    if (scenario === 'all-linked') await screen().getByRole('heading', { name: /^Освобождено / }).waitFor();
    else if (scenario === 'nothing-found') await screen().getByRole('heading', { name: 'Одинаковых файлов не найдено', exact: true }).waitFor();
    else if (scenario !== 'legacy' && scenario !== 'unscanned') await screen().locator('.ds-group').first().waitFor();
    await page.evaluate(async () => {
      const { api } = await import('/src/api'); window.__dedupCalls = [];
      for (const method of ['applyDedup', 'splitLinks', 'setDedupSettings', 'resolveDedupChange', 'getDedupPlan', 'getDedupGroup', 'checkLinks']) {
        const original = api[method]; api[method] = (...args) => { window.__dedupCalls.push({ method, args }); return original(...args); };
      }
    });
  };
  const top = () => screen().evaluate(e => e.scrollTo(0, 0));
  const result = () => page.getByTestId('dedup-result');
  const measure = async label => {
    const layout = await page.evaluate(() => {
      const root = document.querySelector('.dedup-screen');
      const text = [...root.querySelectorAll('button,p,span,small,strong,b,code,summary,select,label,h3')].filter(e => e.getClientRects().length && getComputedStyle(e).display !== 'none');
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, screenWidth: root.clientWidth, screenScrollWidth: root.scrollWidth, minFont: Math.min(...text.map(e => parseFloat(getComputedStyle(e).fontSize))), modsHeight: document.querySelector('.ds-mods').clientHeight };
    });
    layouts.push({ label, ...layout }); assert(layout.documentWidth <= layout.width); assert(layout.screenScrollWidth <= layout.screenWidth + 1); assert(layout.minFont >= 12); assert(layout.modsHeight >= 180);
  };
  try {
    await boot();
    const amounts = [0, 1024, 65536, 1048063, 1048064, 1048575, 1048576, 99405005, 1073689395, 1073689396, 1073741823, 1073741824, 2147483648];
    assert.deepEqual(await page.evaluate(async amounts => {
      const { dedupGB } = await import('/src/api/dedupCompat');
      return amounts.map(bytes => dedupGB(bytes).replaceAll('\u00a0', ' '));
    }, amounts), ['0 КБ', '1 КБ', '64 КБ', '1 023 КБ', '1,0 МБ', '1,0 МБ', '1,0 МБ', '94,8 МБ', '1 023,9 МБ', '1,0 ГБ', '1,0 ГБ', '1,0 ГБ', '2,0 ГБ']);
    checks.push('binary size units chosen after rounding: KB/MB and MB/GB promotion edges, including one byte below 1 MiB and 1 GiB');
    const plan = await call('getDedupPlan');
    assert.equal(plan.groups, 9593); assert.equal(plan.files, 24259); assert(Math.abs(plan.savingBytes / 1073741824 - 20.21) < .001);
    assert.match((await screen().getByTestId('dedup-summary').innerText()).replaceAll('\u00a0', ' '), /24 259 файлов · 9 593 группы/);
    assert.match(await screen().locator('.ds-top').innerText(), /20,2 ГБ/);
    assert.equal(await screen().locator('.ds-top h2').innerText(), 'Можно освободить 20,2 ГБ');
    assert.equal(await screen().locator('.ds-saved').count(), 0);
    assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).isDisabled(), false);
    assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).getAttribute('title'), null);
    assert.match(await screen().locator('.ds-warning').innerText(), /BodySlide\/Outfit Studio.*Cathedral Assets Optimizer.*texconv/);
    assert.equal(await screen().getByRole('switch').isChecked(), true);
    assert.equal(await page.locator('.ds-mod').count() < plan.byMod.length, true);
    await measure('light-1706'); await shot('00-store-light');
    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    const card = page.locator('.feature-card').filter({ hasText: 'Склад без дублей' }); assert.equal(await card.locator('.soon-mark').innerText(), 'v1 · демо'); assert.match(await card.innerText(), /20,2 ГБ/);
    assert.equal(await card.locator('p').innerText(), 'Одинаковые файлы займут место только один раз.');
    assert.equal(await card.getByRole('button').innerText(), '20,2 ГБ можно освободить\nОткрыть');
    await card.scrollIntoViewIfNeeded();
    await shot('20-features-light');
    await card.getByRole('button').click(); await screen().waitFor();
    checks.push('card v1 · демо + More navigation, unchanged description and Open button; measured 9,593 groups / 24,259 files / 20.2 GiB; virtual mod list; warning and protection');

    await screen().getByRole('button', { name: 'Найти одинаковые', exact: true }).click();
    await screen().getByRole('progressbar', { name: 'Ход поиска' }).waitFor();
    assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).isDisabled(), true);
    assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).getAttribute('title'), 'Дождитесь завершения работы склада.');
    await shot('01-scan-progress-light');
    await screen().getByRole('button', { name: 'Остановить', exact: true }).click();
    await page.waitForFunction(async () => (await (await import('/src/api')).api.getDedupStatus()).scan.state === 'idle');
    await screen().getByRole('button', { name: 'Найти одинаковые', exact: true }).click();
    await page.waitForFunction(async () => (await (await import('/src/api')).api.getDedupStatus()).scan.state === 'ready');
    checks.push('read-only scan progress, cancellation, rescan completion');

    await screen().getByRole('combobox', { name: 'Тип файлов' }).selectOption('animations');
    await page.waitForFunction(() => [...document.querySelectorAll('.ds-group')].every(e => e.innerText.includes('Анимации')) && document.querySelectorAll('.ds-group').length > 0);
    const animationPlan = await call('getDedupPlan', { kinds: ['animations'] }); assert(animationPlan.groups < plan.groups);
    await screen().getByRole('combobox', { name: 'Пути групп' }).selectOption('different');
    assert((await screen().locator('.ds-group summary').allTextContents()).every(t => t.includes('Разные пути')));
    await screen().getByRole('combobox', { name: 'Пути групп' }).selectOption('all');
    await screen().getByRole('combobox', { name: 'Тип файлов' }).selectOption('all');
    await screen().getByRole('combobox', { name: 'Минимальный размер' }).selectOption('16777216');
    await page.waitForFunction(() => document.querySelectorAll('.ds-group').length > 0 && document.querySelectorAll('.ds-group').length < 200);
    await screen().getByRole('combobox', { name: 'Минимальный размер' }).selectOption('65536');
    await page.waitForFunction(() => document.querySelectorAll('.ds-group').length === 200);
    await screen().getByRole('checkbox', { name: 'С отключёнными модами' }).uncheck();
    await page.waitForFunction(() => document.querySelector('[data-testid="dedup-summary"]')?.textContent.includes('поиск'));
    await screen().getByRole('checkbox', { name: 'С отключёнными модами' }).check();
    await page.waitForFunction(() => document.querySelector('[data-testid="dedup-summary"]')?.textContent.includes('24\u00a0259'));
    await screen().locator('.ds-mod').first().click(); await screen().getByRole('button', { name: 'Все моды ×' }).waitFor();
    await screen().getByRole('button', { name: 'Все моды ×' }).click();
    await screen().locator('.ds-group').first().locator('summary').click(); await screen().locator('.ds-members').first().waitFor();
    assert.match(await screen().locator('.ds-members').first().innerText(), /хранитель/);
    assert.match(await screen().locator('.ds-members').first().innerText(), /побеждает/);
    const face = screen().locator('.ds-group').filter({ hasText: 'facegendata' }).first(); await face.locator('summary').click();
    await face.locator('.ds-disabled-mod').waitFor(); assert.match(await face.locator('.ds-risk').innerText(), /FaceGen/);
    await screen().locator('.ds-groups').scrollIntoViewIfNeeded(); await shot('02-plan-groups-filters-light');
    const leftOut = screen().locator('.ds-leftout'); await leftOut.scrollIntoViewIfNeeded(); assert.match(await leftOut.innerText(), /24,1 ГБ.*BodySlide/); await shot('03-left-out-light');
    checks.push('kind/size/path/disabled/mod filters; full members incl winner/keeper/disabled and risk; honest 24.1 GiB generator exclusion');

    await top(); const before = await call('getDedupStatus');
    await screen().getByRole('button', { name: 'Связать всё', exact: true }).click();
    assert.match(await dialog().innerText(), /24\s259 файлов/); assert.match(await dialog().innerText(), /только чтение/); assert.match(await dialog().innerText(), /Разделить.*отменяет/); assert.match(await dialog().innerText(), /игра, MO2 или инструмент/);
    assert.equal((await call('getDedupStatus')).savedBytes, before.savedBytes);
    assert.equal(await page.evaluate(() => window.__dedupCalls.filter(c => c.method === 'applyDedup').length), 0);
    await shot('04-apply-confirm-light'); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    assert.equal((await call('getDedupStatus')).savedBytes, 0);
    await screen().getByRole('button', { name: 'Связать всё', exact: true }).click(); await dialog().getByRole('button', { name: 'Связать файлы', exact: true }).click();
    await dialog().getByRole('progressbar').waitFor(); await shot('05-apply-progress-light');
    await result().waitFor(); assert.match(await result().innerText(), /Связано.*освобождено 20,2 ГБ/); assert.match(await result().innerText(), /Пропущено: 0/);
    assert.equal((await call('getDedupStatus')).linkedGroups, 9593); await result().scrollIntoViewIfNeeded(); await shot('06-apply-result-light');
    await more('Машина времени'); await page.locator('[data-event-id]').filter({ hasText: 'Склад: копии связаны' }).first().waitFor();
    assert.equal(await page.locator('[data-event-id]').filter({ hasText: 'Склад: копии связаны' }).locator('svg.lucide-boxes').count() > 0, true);
    await shot('07-timeline-hook-light');
    assert.equal((await call('listTimeline', { limit: 12, before: null })).find(e => e.kind === 'dedup').snapshotId, null);
    await more('Склад'); await screen().locator('.ds-group').first().getByRole('button', { name: 'Разделить', exact: true }).click();
    await dialog().getByRole('button', { name: 'Разделить файлы', exact: true }).click(); await result().waitFor(); assert.equal((await call('getDedupStatus')).linkedGroups, 9592);
    await screen().locator('.ds-group').first().getByRole('button', { name: 'Связать', exact: true }).click();
    await dialog().getByRole('button', { name: 'Связать файлы', exact: true }).click(); await result().waitFor(); assert.equal((await call('getDedupStatus')).linkedGroups, 9593);
    await screen().getByRole('button', { name: 'Разделить всё', exact: true }).click();
    assert.match(await dialog().innerText(), /снова занято 20,2 ГБ/); await shot('08-split-confirm-light');
    await dialog().getByRole('button', { name: 'Разделить файлы', exact: true }).click(); await result().waitFor(); assert.match(await result().innerText(), /Разделено/); assert.equal((await call('getDedupStatus')).linkedFiles, 0);
    await result().scrollIntoViewIfNeeded(); await shot('09-split-result-light');
    checks.push('apply requires owner click, cancel is inert, exact plan + protection, progress + result, split cost + result, timeline dedup icon');

    await boot(); const first = screen().locator('.ds-group').first(); await first.getByRole('button', { name: 'Связать', exact: true }).click(); await dialog().getByRole('button', { name: 'Связать файлы', exact: true }).click(); await result().waitFor(); assert.equal((await call('getDedupStatus')).linkedGroups, 1);
    await screen().getByRole('switch').click(); await dialog().getByRole('button', { name: 'Выключить защиту', exact: true }).click(); await page.waitForFunction(async () => !(await (await import('/src/api')).api.getDedupStatus()).protect);
    await screen().getByRole('switch').check(); await page.waitForFunction(async () => (await (await import('/src/api')).api.getDedupStatus()).protect);
    checks.push('per-group apply and explicit protection-off confirmation');

    await boot('linked');
    assert.match(await screen().locator('.ds-top h2').innerText(), /^Можно освободить /);
    assert.match(await screen().locator('.ds-saved').innerText(), /^Уже освобождено /);
    assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).isDisabled(), false);
    assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).getAttribute('title'), null);
    checks.push('remaining candidates keep the potential-savings headline, green saved line and enabled apply button');
    const sharedMod = (await call('listMods')).find(m => m.sharedBytes > 0); assert(sharedMod);
    await page.getByRole('button', { name: 'Моды', exact: true }).click(); await page.getByRole('textbox', { name: 'Поиск по модам' }).fill(sharedMod.displayName);
    await page.locator('.mod-row').filter({ has: page.locator('.mod-name', { hasText: sharedMod.displayName }) }).first().dblclick();
    await page.getByTestId('dedup-inspector').waitFor(); assert.match(await page.getByTestId('dedup-inspector').innerText(), /Общих файлов: 21,3 МБ/);
    await page.getByTestId('dedup-inspector').locator('summary').click(); assert.match(await page.getByTestId('dedup-inspector').innerText(), /освободится.*общие файлы останутся/); await shot('10-mod-inspector-delete-space-light'); await dialog().getByRole('button', { name: 'Закрыть окно', exact: true }).click();
    await page.getByRole('button', { name: 'Данные', exact: true }).click(); await page.getByRole('textbox', { name: 'Поиск в Data' }).fill('smim_upperchest.dds');
    await page.locator('.vd-row').filter({ hasText: 'smim_upperchest.dds' }).first().click();
    await page.getByTestId('dedup-file-hint').waitFor(); assert.match(await page.getByTestId('dedup-file-hint').innerText(), /Один и тот же файл на диске/); await shot('11-data-linked-hook-light');
    checks.push('mod sharedBytes + actual unshared deletion estimate; Data annotation only for recorded links');

    await boot(); const dataGroup = screen().locator('.ds-group').first(); const dataPath = (await call('getDedupPlan')).top[0].members.find(m => m.wins).path;
    await dataGroup.getByRole('button', { name: 'Показать в «Данных»' }).click(); await page.getByTestId('vdata-details').waitFor(); assert.match(await page.getByTestId('vdata-details').innerText(), new RegExp(dataPath.split('\\').pop().replaceAll('.', '\\.')));
    assert.equal(await page.getByTestId('dedup-file-hint').count(), 0);
    checks.push('per-group Data jump resolves the selected asset; equal candidate content is not labelled as a hard link');

    await boot('partial'); const partial = (await call('getDedupPlan')).top.find(g => g.state === 'partial'); assert(partial);
    const fullPartial = await call('getDedupGroup', partial.id), expectedCost = Math.max(0, fullPartial.members.filter(m => m.linked).length - 1) * fullPartial.sizeBytes;
    await screen().locator(`[data-group="${partial.id}"]`).getByRole('button', { name: 'Разделить', exact: true }).click();
    assert.equal(await dialog().locator('.ds-confirm-amount strong').innerText(), await page.evaluate(async bytes => (await import('/src/api/dedupCompat')).dedupGB(bytes), expectedCost)); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    await boot('low-space'); await screen().getByRole('button', { name: 'Разделить всё', exact: true }).click(); assert.match(await dialog().innerText(), /Недостаточно места/); assert.equal(await dialog().getByRole('button', { name: 'Разделить файлы', exact: true }).isDisabled(), true); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    checks.push('partial-group split quotes only linked copies; insufficient free space blocks split confirmation');

    await boot('linked'); await page.evaluate(async () => {
      const { api } = await import('/src/api'); const list = api.listExecutables;
      api.listExecutables = async () => [...await list(), { title: 'Cathedral Assets Optimizer', binary: 'D:\\Tools\\CAO.exe', arguments: '', icon: 'tool', isPrimary: false, missing: false, iconUrl: null }];
      window.__writerLaunches = []; api.launch = async title => { window.__writerLaunches.push({ title, linkedFiles: (await api.getDedupStatus()).linkedFiles }); };
    });
    await page.getByRole('combobox', { name: 'Профиль', exact: true }).click(); await page.getByRole('option', { name: 'V5.4 LORE', exact: true }).click();
    await page.getByRole('button', { name: 'Моды', exact: true }).click();
    const openWriter = async () => { await page.getByRole('combobox', { name: 'Быстрые инструменты', exact: true }).click(); await page.getByRole('option', { name: /^Cathedral Assets Optimizer/ }).click(); await dialog().getByRole('heading', { name: 'Перед запуском инструмента' }).waitFor(); };
    await openWriter(); assert.equal(await page.evaluate(() => window.__writerLaunches.length), 0); await shot('19-tool-writer-guard-light'); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    await openWriter(); await dialog().getByRole('button', { name: 'Запустить как есть', exact: true }).click(); await page.waitForFunction(() => window.__writerLaunches.length === 1); assert((await page.evaluate(() => window.__writerLaunches[0])).linkedFiles > 0);
    await openWriter(); await dialog().getByRole('button', { name: 'Разделить и запустить', exact: true }).click(); await page.waitForFunction(() => window.__writerLaunches.length === 2); assert.equal((await page.evaluate(() => window.__writerLaunches[1])).linkedFiles, 0);
    checks.push('known in-place tool guard: cancel launches nothing; owner can run as is or split all before launch');

    for (const [action, button] of [['restore-from-archive', 'Вернуть из архива'], ['keep-new', 'Оставить новый'], ['split', 'Разделить']]) {
      await boot('changes'); const change = screen().locator('.ds-change').first(); await change.waitFor(); assert.match(await change.innerText(), /Cathedral Assets Optimizer/);
      if (action === 'restore-from-archive') { assert.equal(await screen().locator('.ds-change').nth(1).getByRole('button', { name: 'Вернуть из архива' }).count(), 0); await change.scrollIntoViewIfNeeded(); await shot('12-changes-light'); }
      await change.getByRole('button', { name: button, exact: true }).click();
      await dialog().getByRole('button', { name: action === 'restore-from-archive' ? 'Вернуть из архива' : action === 'keep-new' ? 'Оставить новый и разделить' : 'Разделить файлы', exact: true }).click();
      await result().waitFor(); assert.equal((await call('getDedupChanges')).length, 1);
      assert.equal(await page.evaluate(action => window.__dedupCalls.some(c => c.method === 'resolveDedupChange' && c.args[1] === action), action), true);
    }
    checks.push('in-place changes show writer or unknown; archive action only when restorable; all three resolutions confirm and execute');

    await boot('skipped'); await screen().getByRole('button', { name: 'Связать всё', exact: true }).click(); await dialog().getByRole('button', { name: 'Связать файлы', exact: true }).click(); await result().waitFor(); assert.match(await result().innerText(), /Пропущено: 1.*Изменился после поиска/s); await result().scrollIntoViewIfNeeded(); await shot('13-result-skipped-light');
    await boot('recovering'); assert.match(await screen().locator('.ds-banner').innerText(), /Восстановление.*журнал/s); assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).isDisabled(), true); await shot('14-recovery-light');
    await page.getByRole('button', { name: 'Моды', exact: true }).click(); await page.locator('.ds-global').waitFor(); assert.equal(await page.locator('.instance-content').getAttribute('inert'), ''); await page.locator('.ds-global').getByRole('button', { name: 'Открыть склад' }).click(); await screen().waitFor();
    await boot('blocked'); assert.match(await screen().locator('.ds-banner').innerText(), /MO2/); assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).isDisabled(), true);
    await screen().getByRole('combobox', { name: 'Тип файлов' }).selectOption('scripts');
    await screen().getByRole('heading', { name: 'В выбранном фильтре нечего связывать', exact: true }).waitFor();
    assert.match(await screen().getByRole('button', { name: 'Связать всё', exact: true }).getAttribute('title'), /MO2/);
    await boot('unscanned'); assert.match(await screen().locator('.ds-top').innerText(), /Найдите одинаковые/); assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).isDisabled(), true);
    await boot('legacy'); assert.equal(await screen().locator('.ds-top h2').innerText(), 'Нужна новая версия ядра'); assert.match(await screen().innerText(), /Старое ядро/); assert.equal(await screen().locator('.ds-group').count(), 0); assert.equal(await screen().getByRole('button', { name: 'Связать всё', exact: true }).isDisabled(), true); await shot('15-old-core-light');
    await page.getByRole('button', { name: 'Моды', exact: true }).click(); await page.locator('.mod-row').first().waitFor();
    checks.push('skips with reason; recovery locks edits across navigation; MO2 blocked; no-scan empty state; old-core fallback leaves other screens usable');

    for (const [theme, width] of [['light', 1706], ['dark', 1706], ['light', 1280], ['dark', 1280]]) {
      await boot('', theme, width); await measure(`${theme}-${width}`); await shot(`16-store-${theme}-${width}`);
      await screen().locator('.ds-group').first().locator('summary').click(); await screen().locator('.ds-groups').scrollIntoViewIfNeeded(); await shot(`17-groups-${theme}-${width}`);
      await top(); await screen().getByRole('button', { name: 'Связать всё', exact: true }).click(); await shot(`18-confirm-${theme}-${width}`); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    }
    checks.push('light/dark at 1706 and compact 1280; screen, groups, confirmation; text >=12px and no horizontal overflow');

    for (const theme of ['light', 'dark']) {
      await boot('all-linked', theme);
      const status = await call('getDedupStatus'), completed = await call('getDedupPlan');
      assert.equal(status.linkedFiles, 24257); assert(Math.abs(status.savedBytes / 1073741824 - 20.2) < .05);
      assert.equal(status.availableBytes, 0); assert.equal(completed.groups, 0); assert.equal(completed.files, 0); assert.equal(completed.savingBytes, 0); assert.deepEqual(completed.top, []);
      assert.equal(await screen().locator('.ds-top h2').innerText(), 'Освобождено 20,2 ГБ');
      assert.equal(await screen().locator('.ds-top h2 strong').innerText(), '20,2 ГБ');
      const scannedAt = await page.evaluate(s => new Date(s).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' }), completed.scannedAt);
      assert.equal((await screen().getByTestId('dedup-summary').innerText()).replaceAll('\u00a0', ' '), `Все найденные одинаковые файлы связаны · общих файлов 24 257 · поиск ${scannedAt}`);
      assert.equal(await screen().locator('.ds-saved').count(), 0); assert.equal(await screen().locator('.ds-group').count(), 0);
      const apply = screen().getByRole('button', { name: 'Связать всё', exact: true });
      assert.equal(await apply.isDisabled(), true); assert.equal(await apply.getAttribute('title'), 'Нечего связывать: всё уже связано');
      await measure(`all-linked-${theme}-1706`); await shot(`21-all-linked-${theme}`);
      // Keep the status-based result even while a filtered plan is loading.
      await page.evaluate(async () => {
        const { api } = await import('/src/api'); const original = api.getDedupPlan;
        api.getDedupPlan = async opts => { await new Promise(resolve => { window.__releaseDedupPlan = resolve; }); api.getDedupPlan = original; return original(opts); };
      });
      await screen().getByRole('combobox', { name: 'Тип файлов' }).selectOption('animations');
      await page.waitForFunction(() => !!window.__releaseDedupPlan);
      assert.equal(await screen().locator('.ds-top h2').innerText(), 'Освобождено 20,2 ГБ');
      assert.match(await screen().getByTestId('dedup-summary').innerText(), /^Все найденные одинаковые файлы связаны /);
      assert.equal(await screen().locator('.ds-saved').count(), 0);
      assert.equal(await apply.isDisabled(), true); assert.equal(await apply.getAttribute('title'), 'Нечего связывать: всё уже связано');
      await page.evaluate(() => { window.__releaseDedupPlan(); delete window.__releaseDedupPlan; });
      await screen().locator('.ds-columns').waitFor();
      assert.equal(await screen().locator('.ds-top h2').innerText(), 'Освобождено 20,2 ГБ');
      assert.equal(await screen().locator('.ds-saved').count(), 0);
      assert.equal(await apply.isDisabled(), true); assert.equal(await apply.getAttribute('title'), 'Нечего связывать: всё уже связано');
      await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
      const completedCard = page.locator('.feature-card').filter({ hasText: 'Склад без дублей' });
      assert.equal(await completedCard.getByRole('button').innerText(), 'Освобождено 20,2 ГБ\nОткрыть');
      await completedCard.getByRole('button').click(); await screen().getByRole('heading', { name: 'Освобождено 20,2 ГБ', exact: true }).waitFor();
    }
    checks.push('all-linked mock: 20.2 GiB saved, 24,257 linked files, empty plan; status-based headline + dated summary, no green line, matching disabled tooltip even with active/loading filter; saved result on feature card; light/dark screenshots');

    await boot('filter-linked');
    const partialStatus = await call('getDedupStatus'); assert(partialStatus.savedBytes > 0); assert(partialStatus.availableBytes > 0);
    assert.match(await screen().locator('.ds-top h2').innerText(), /^Можно освободить /);
    assert.match(await screen().locator('.ds-saved').innerText(), /^Уже освобождено /);
    await screen().getByRole('combobox', { name: 'Тип файлов' }).selectOption('animations');
    await screen().getByRole('heading', { name: 'В выбранном фильтре нечего связывать', exact: true }).waitFor();
    const filtered = await call('getDedupPlan', { kinds: ['animations'] }); assert.equal(filtered.savingBytes, 0); assert(filtered.groups > 0); assert(filtered.files > 0);
    const filteredSummary = await page.evaluate(p => { const pl = (n, one, few, many) => { const v = n % 100, d = n % 10; return v >= 11 && v <= 14 ? many : d === 1 ? one : d >= 2 && d <= 4 ? few : many; }; return `${p.files.toLocaleString('ru-RU')} ${pl(p.files, 'файл', 'файла', 'файлов')} · ${p.groups.toLocaleString('ru-RU')} ${pl(p.groups, 'группа', 'группы', 'групп')} · поиск ${new Date(p.scannedAt).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' })}`; }, filtered);
    assert.equal(await screen().getByTestId('dedup-summary').innerText(), filteredSummary);
    const savedLine = await screen().locator('.ds-saved').innerText(); assert.match(savedLine, /^Уже освобождено /);
    const filteredApply = screen().getByRole('button', { name: 'Связать всё', exact: true });
    assert.equal(await filteredApply.isDisabled(), true); assert.equal(await filteredApply.getAttribute('title'), 'В выбранном фильтре нечего связывать');
    assert.equal((await call('getDedupStatus')).availableBytes, partialStatus.availableBytes);
    await measure('filter-nothing-light-1706'); await shot('22-filter-nothing-light');
    await screen().getByRole('combobox', { name: 'Тип файлов' }).selectOption('scripts');
    await page.waitForFunction(() => document.querySelector('[data-testid="dedup-summary"]')?.textContent.startsWith('0 файлов · 0 групп'));
    assert.equal(await screen().locator('.ds-top h2').innerText(), 'В выбранном фильтре нечего связывать');
    assert.equal(await screen().locator('.ds-saved').innerText(), savedLine);
    assert.equal(await filteredApply.getAttribute('title'), 'В выбранном фильтре нечего связывать');
    await screen().getByRole('combobox', { name: 'Тип файлов' }).selectOption('all');
    await screen().getByRole('heading', { name: /^Можно освободить / }).waitFor();
    assert.equal(await filteredApply.isDisabled(), false); assert.equal(await filteredApply.getAttribute('title'), null);
    checks.push('partially linked build: fully linked kind and empty kind show filter headline, counts/date, retained green savings and matching disabled tooltip; reset restores candidates; global availability unchanged');

    await boot('nothing-found'); await screen().locator('.ds-columns').waitFor();
    const emptyStatus = await call('getDedupStatus'), empty = await call('getDedupPlan');
    assert.equal(emptyStatus.availableBytes, 0); assert.equal(emptyStatus.savedBytes, 0); assert.equal(empty.savingBytes, 0); assert.equal(empty.groups, 0); assert.equal(empty.files, 0);
    assert.equal(await screen().locator('.ds-top h2').innerText(), 'Одинаковых файлов не найдено');
    const emptyDate = await page.evaluate(s => new Date(s).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' }), empty.scannedAt);
    assert.equal(await screen().getByTestId('dedup-summary').innerText(), `Поиск ${emptyDate} · 0 групп`);
    assert.equal(await screen().locator('.ds-saved').count(), 0); assert.equal(await screen().locator('.ds-group').count(), 0);
    const emptyApply = screen().getByRole('button', { name: 'Связать всё', exact: true });
    assert.equal(await emptyApply.isDisabled(), true); assert.equal(await emptyApply.getAttribute('title'), 'Одинаковых файлов не найдено');
    await measure('nothing-found-light-1706'); await shot('23-nothing-found-light');
    await screen().getByRole('combobox', { name: 'Тип файлов' }).selectOption('textures');
    await screen().getByRole('heading', { name: 'В выбранном фильтре нечего связывать', exact: true }).waitFor();
    assert.equal(await screen().locator('.ds-saved').count(), 0); assert.equal(await emptyApply.getAttribute('title'), 'В выбранном фильтре нечего связывать');
    await screen().getByRole('combobox', { name: 'Тип файлов' }).selectOption('all');
    await screen().getByRole('heading', { name: 'Одинаковых файлов не найдено', exact: true }).waitFor();
    checks.push('nothing-found mock: no filter, zero availability/savings/groups; distinct headline + search date, no green savings, disabled apply with matching tooltip; active filter remains a separate empty state');

    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); const calls = [], callbacks = new Map(); let id = 0, delivered = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = { transformCallback: fn => { callbacks.set(++id, fn); return id; }, unregisterCallback: id => callbacks.delete(id), invoke: async (cmd, args) => { calls.push({ cmd, args }); return cmd === 'plugin:event|listen' ? 1 : { state: 'idle' }; } };
      try {
        await tauri.getDedupStatus(); await tauri.scanDuplicates(); await tauri.cancelDedupScan(); await tauri.getDedupPlan({ kinds: ['textures'] }); await tauri.getDedupGroup('abc'); await tauri.applyDedup(['abc'], { mods: [7] }); await tauri.splitLinks({ modId: 7 }); await tauri.checkLinks({ content: true }); await tauri.getDedupChanges(); await tauri.resolveDedupChange('abc', 'keep-new'); await tauri.setDedupSettings({ protect: false });
        const off = tauri.onDedup(() => delivered++); await new Promise(r => setTimeout(r, 20)); const handler = callbacks.get(calls.find(c => c.cmd === 'plugin:event|listen').args.handler); handler({ payload: { state: 'checking' } }); off(); handler({ payload: { state: 'idle' } }); return { calls, delivered };
      } finally { delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__; }
    });
    assert.deepEqual(adapter.calls.filter(c => !c.cmd.startsWith('plugin:')).slice(0, 11), [
      { cmd: 'get_dedup_status', args: {} }, { cmd: 'scan_duplicates', args: {} }, { cmd: 'cancel_dedup_scan', args: {} }, { cmd: 'get_dedup_plan', args: { opts: { kinds: ['textures'] } } }, { cmd: 'get_dedup_group', args: { id: 'abc' } }, { cmd: 'apply_dedup', args: { target: ['abc'], opts: { mods: [7] } } }, { cmd: 'split_links', args: { target: { modId: 7 } } }, { cmd: 'check_links', args: { opts: { content: true } } }, { cmd: 'get_dedup_changes', args: {} }, { cmd: 'resolve_dedup_change', args: { groupId: 'abc', action: 'keep-new' } }, { cmd: 'set_dedup_settings', args: { s: { protect: false } } },
    ]);
    assert.equal(adapter.calls.filter(c => c.cmd === 'get_dedup_status').length, 2); assert.equal(adapter.calls.find(c => c.cmd === 'plugin:event|listen').args.event, 'dedup'); assert.equal(adapter.delivered, 2);
    const fallback = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async cmd => { throw `Command ${cmd} not found`; } };
      try { const status = await tauri.getDedupStatus(); let mutationRejected = false; try { await tauri.applyDedup('all'); } catch { mutationRejected = true; } return { status, mutationRejected }; } finally { delete window.__TAURI_INTERNALS__; }
    });
    assert.equal(fallback.status.state, 'blocked'); assert.match(fallback.status.blockedReason, /Старое ядро/); assert.equal(fallback.mutationRejected, true);
    const realError = await page.evaluate(async () => { const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async () => { throw 'Журнал повреждён'; } }; try { await tauri.getDedupStatus(); return ''; } catch (e) { return e.message; } finally { delete window.__TAURI_INTERNALS__; } }); assert.equal(realError, 'Журнал повреждён');
    checks.push('all 11 Tauri commands/payloads, dedup event + exactly one initial status, unsubscribe; missing-only fallback; mutations refuse; real errors preserved');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, layouts, errors, adapter }, null, 2));
    if (fs.existsSync(path.join(output, 'FAILED.png'))) fs.unlinkSync(path.join(output, 'FAILED.png'));
    console.log(JSON.stringify({ passed: true, checks, screenshots: output }, null, 2));
  } catch (e) { await shot('FAILED').catch(() => {}); fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, layouts, errors, failure: String(e) }, null, 2)); throw e; }
  finally { await browser.close(); }
})().catch(e => { console.error(e); process.exitCode = 1; });
