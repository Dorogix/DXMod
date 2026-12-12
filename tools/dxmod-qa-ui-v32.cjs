// Mock only: npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v32');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1706, height: 960 }, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const screen = () => page.locator('.tryon-screen');
  const dialog = () => page.getByRole('dialog');
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const waitPhase = async phase => { const deadline = Date.now() + 15000; while (Date.now() < deadline) { const state = await call('getTryOn'); if (state.phase === phase) return state; await new Promise(r => setTimeout(r, 80)); } throw new Error(`Phase ${phase} not reached`); };
  const more = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async (scenario = 'idle', theme = 'light', width = 1706, navigate = true) => {
    await page.setViewportSize({ width, height: 1000 });
    await page.goto(`http://127.0.0.1:1421/?tryon=${scenario}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); localStorage.setItem('dx-effects', 'off'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    if (navigate && !['deciding', 'crash', 'archive-decision'].includes(scenario)) { await more('Примерочная'); await screen().waitFor(); }
  };
  const pick = async name => { await screen().getByRole('textbox', { name: 'Найти мод для примерки' }).fill(name); await screen().locator('.to-candidate').filter({ hasText: name }).first().getByRole('button', { name: 'Примерить', exact: true }).click(); await dialog().getByRole('button', { name: 'Начать примерку', exact: true }).waitFor(); };
  const later = async () => { await dialog().getByRole('button', { name: 'Решить позже', exact: true }).click(); };
  // Hold the RPC before its first state event: this is the live double-click window.
  const hold = (method, response = 'pending') => page.evaluate(async ({ method, response }) => {
    const { api } = await import('/src/api'); const original = api[method]; window.__tryCallCount = 0;
    api[method] = (...args) => {
      window.__tryCallCount++;
      if (response !== 'pending') {
        window.__releaseTryOnCall = () => { api[method] = original; void original(...args).catch(e => { window.__releaseError = String(e); }); };
        return response === 'already' ? Promise.reject(new Error('Примерка уже запускается.')) : Promise.resolve();
      }
      return new Promise((resolve, reject) => {
        window.__releaseTryOnCall = () => { api[method] = original; resolve(original(...args)); };
        window.__rejectTryOnCall = () => { api[method] = original; reject(new Error('Не удалось запустить игру.')); };
      });
    };
  }, { method, response });
  const release = () => page.evaluate(() => { window.__releaseTryOnCall(); });
  const pending = async button => {
    await button.locator('.to-spinner').waitFor(); assert(await button.isDisabled()); assert.equal(await button.getAttribute('aria-busy'), 'true');
    await button.evaluate(b => { b.click(); b.click(); }); assert.equal(await page.evaluate(() => window.__tryCallCount), 1);
  };
  const measure = async label => {
    const data = await page.evaluate(() => {
      const root = document.querySelector('[role=dialog].to-modal') || document.querySelector('.tryon-screen');
      const elements = [...root.querySelectorAll('button,p,span,small,strong,b,code,summary,select,label,h3,h4')].filter(e => e.getClientRects().length);
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, rootWidth: root.clientWidth, rootScrollWidth: root.scrollWidth, minFont: Math.min(...elements.map(e => parseFloat(getComputedStyle(e).fontSize))) };
    }); layouts.push({ label, ...data }); assert(data.documentWidth <= data.width); assert(data.rootScrollWidth <= data.rootWidth + 1, JSON.stringify(data)); assert(data.minFont >= 12, JSON.stringify(data));
  };
  try {
    await boot('idle', 'light', 1706, false);
    await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    const card = dialog().locator('.feature-card').filter({ hasText: 'Примерочная' });
    assert.equal(await card.locator('.soon-mark').innerText(), 'v1 · демо');
    assert(await card.evaluate(e => e.classList.contains('available'))); await shot('00-feature-badge-light');
    await card.getByRole('button').click(); await screen().getByRole('heading', { name: 'Сейчас ничего не примеряется', exact: true }).waitFor();
    await screen().locator('.to-candidate').first().waitFor(); await shot('01-idle-light');
    assert.match(await screen().innerText(), /История примерок/);
    const outputMod = screen().locator('.to-candidate').filter({ hasText: 'Pandora_Output' }).first();
    assert(await outputMod.getByRole('button').isDisabled());
    const tool = screen().locator('.to-candidate').filter({ hasText: 'CREATION KIT' }); assert(await tool.getByRole('button').isDisabled());
    await screen().getByRole('combobox', { name: 'Тип мода для примерки' }).selectOption('variant'); assert.match(await screen().locator('.to-candidates').innerText(), /Vel'dun/);
    await screen().getByRole('combobox', { name: 'Тип мода для примерки' }).selectOption('all');
    checks.push('finished v1 · демо feature card opens screen; idle, candidates, excluded tools/outputs, filters, downloads and history');

    await pick('БЕСКОНЕЧНАЯ СТАМИНА');
    assert.match(await dialog().innerText(), /253 из 254/); assert.match(await dialog().innerText(), /ESL/);
    assert.equal(await dialog().getByRole('radio').count(), 44);
    await dialog().getByRole('radio', { name: /Новая игра/ }).check();
    await measure('plan-light-1706'); await shot('02-plan-light');
    await hold('startTryOn');
    await dialog().getByRole('button', { name: 'Начать примерку', exact: true }).click();
    await pending(dialog().getByRole('button', { name: 'Готовим примерку…', exact: true }));
    assert(await dialog().getByRole('button', { name: 'Отмена', exact: true }).isDisabled());
    assert.equal((await call('getTryOn')).phase, 'idle'); await shot('23-start-pending'); await release();
    await dialog().getByRole('progressbar', { name: 'Подготовка примерки' }).waitFor(); await shot('03-preparing-light');
    await waitPhase('ready');
    assert.equal((await call('getTryOn')).save, null);
    await page.locator('.to-stage').waitFor(); assert.match(await page.locator('.to-normal-hint').innerText(), /Обычная игра — без/); await shot('04-ready-light');
    await hold('tryOnLaunch');
    await screen().getByRole('button', { name: 'Играть в примерке', exact: true }).click();
    for (const button of await page.getByRole('button', { name: 'Играть в примерке', exact: true }).all()) await pending(button);
    assert.equal((await call('getTryOn')).phase, 'ready'); await shot('24-launch-pending'); await release();
    await waitPhase('running');
    for (const button of await page.getByRole('button', { name: 'Играть в примерке', exact: true }).all()) assert(await button.isDisabled());
    await page.locator('.to-stage').getByText(/Сохраняться можно/).waitFor(); await shot('05-running-light');
    await dialog().getByRole('button', { name: 'Решить позже', exact: true }).waitFor();
    assert.match(await dialog().innerText(), /Save43.*Save44/s);
    assert.equal(await dialog().locator('.to-keep h4').first().innerText(), 'Перенести сохранения примерки');
    assert.equal(await dialog().locator('.to-keep input[type=checkbox]:checked').count(), 1);
    assert.match(await dialog().innerText(), /Root\s*\\enblocal.ini.*перенос недоступен/s);
    await measure('decision-light-1706'); await shot('06-deciding-light');
    await later(); await screen().getByRole('button', { name: 'Оставить или выбросить…', exact: true }).click();
    await hold('tryOnLaunch'); await dialog().getByRole('button', { name: 'Сыграть ещё раз', exact: true }).click();
    await pending(dialog().getByRole('button', { name: 'Сыграть ещё раз', exact: true }));
    for (const name of ['Оставить', 'Выбросить', 'Решить позже']) assert(await dialog().getByRole('button', { name, exact: true }).isDisabled());
    await shot('25-replay-pending'); await release(); await waitPhase('running'); await dialog().getByRole('button', { name: 'Решить позже', exact: true }).waitFor();
    const repeated = await call('getTryOn'); assert.deepEqual(repeated.runs.map(r => r.n), [1, 2]); assert.equal(repeated.playedMs, 1448000);
    await hold('discardTryOn'); await dialog().getByRole('button', { name: 'Выбросить', exact: true }).click();
    await pending(dialog().getByRole('button', { name: 'Выбросить', exact: true }));
    for (const name of ['Оставить', 'Сыграть ещё раз', 'Решить позже']) assert(await dialog().getByRole('button', { name, exact: true }).isDisabled());
    await shot('26-discard-pending'); await release();
    await page.getByTestId('tryon-result').waitFor(); assert.match(await page.getByTestId('tryon-result').innerText(), /профиль не менялся/); await shot('07-discard-result-light');
    assert.equal((await call('getTryOn')).active, false);
    await dialog().getByRole('button', { name: 'Готово', exact: true }).click();
    assert.equal((await call('listTryOnHistory'))[0].decision, 'discarded');
    await screen().locator('.to-idle-message').waitFor(); assert.equal(await screen().getByRole('alert').count(), 0);
    assert.match(await screen().locator('.to-idle-message').innerText(), /Последняя примерка.*выброшена/);
    await screen().locator('.to-idle-message').getByRole('button', { name: 'Открыть папку', exact: true }).click(); await shot('27-discard-idle-info');
    const discardNote = (await call('listTimeline', { limit: 200, before: null })).find(e => e.kind === 'try-on'); assert(discardNote); assert.equal(discardNote.snapshotId, null);
    await more('Машина времени'); await page.getByText('Примерка: «БЕСКОНЕЧНАЯ СТАМИНА» выброшен', { exact: true }).waitFor();
    checks.push('ESL plan, 43 saves + new game, preparation progress, ready/banner/normal-play hint, running, auto decision, later, discard result and timeline');

    await boot(); await pick("Vel'dun UI 21X9");
    const instead = dialog().getByRole('checkbox', { name: /Вместо/ }); assert(await instead.isChecked());
    await instead.uncheck(); await instead.check(); await shot('08-variant-light'); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    await pick('ANIM - FlufyFox Animations for OStim Standalone'); await dialog().getByRole('checkbox', { name: /Собрать Pandora/ }).check();
    await shot('09-pandora-plan-light'); await dialog().getByRole('button', { name: 'Начать примерку', exact: true }).click();
    await waitPhase('ready');
    assert.equal((await call('getTryOn')).generators[0].built, true);
    checks.push('aspect-ratio replacement ticks; Pandora opt-in builds only try-on output during preparation');

    await boot('crash'); await dialog().getByRole('button', { name: 'Решить позже', exact: true }).waitFor();
    assert.match(await dialog().innerText(), /Среди подозреваемых есть мод из набора/); assert.match(await dialog().innerText(), /уже был без примерки/);
    assert(await dialog().locator('.to-decisions').evaluate(e => getComputedStyle(e.querySelector('.to-discard')).order === '-1'));
    await shot('10-crash-decision-light'); await dialog().getByRole('button', { name: 'Открыть во «Вылетах»', exact: true }).click();
    await page.locator('.ch-groups').waitFor();
    await page.getByRole('button', { name: 'Разобрать SkyrimSE.exe+01B29F0', exact: true }).click(); await page.locator('.ch-report').getByText('Во время примерки «БЕСКОНЕЧНАЯ СТАМИНА»', { exact: true }).waitFor(); await shot('10-crash-report-light');
    checks.push('crash suspects mapped to set, seen-before context, discard first and link to crashes');

    await boot('archive-decision'); await dialog().getByRole('textbox', { name: 'Имя мода', exact: true }).waitFor();
    await dialog().getByRole('textbox', { name: 'Имя мода', exact: true }).fill('Inari Tails — оставлен'); await dialog().getByRole('textbox', { name: 'Раздел', exact: true }).fill('Внешность');
    await dialog().getByRole('checkbox', { name: /Save43/ }).check(); await shot('11-archive-keep-light');
    await hold('keepTryOn'); await dialog().getByRole('button', { name: 'Оставить', exact: true }).click();
    await pending(dialog().getByRole('button', { name: 'Оставить', exact: true }));
    for (const name of ['Выбросить', 'Сыграть ещё раз', 'Решить позже']) assert(await dialog().getByRole('button', { name, exact: true }).isDisabled());
    await shot('28-keep-pending'); await release(); await page.getByTestId('tryon-result').waitFor();
    assert.match(await page.getByTestId('tryon-result').innerText(), /Перенесено сохранений: 1, файлов: 1/); await shot('12-keep-result-light');
    checks.push('keep archive name/section; saves opt-in and settings selection; keeping transition and result');

    checks.push('start, launch (screen + stage), replay, keep and discard: disabled + spinner before any core event; repeated clicks issue one RPC; launch stays disabled while running');

    await boot('ready'); await hold('tryOnLaunch', 'already');
    await screen().getByRole('button', { name: 'Играть в примерке', exact: true }).click();
    for (const button of await page.getByRole('button', { name: 'Играть в примерке', exact: true }).all()) await pending(button);
    assert.equal(await page.getByText('Примерка уже запускается.', { exact: true }).count(), 0);
    await shot('29-already-launching'); await release(); await waitPhase('launching');
    for (const button of await page.getByRole('button', { name: 'Играть в примерке', exact: true }).all()) assert(await button.isDisabled());
    await waitPhase('running'); await waitPhase('deciding');
    await dialog().getByRole('button', { name: 'Сыграть ещё раз', exact: true }).waitFor(); await later();
    assert(await screen().getByRole('button', { name: 'Играть в примерке', exact: true }).isEnabled());
    assert.equal(await page.getByText('Примерка уже запускается.', { exact: true }).count(), 0);
    assert.equal(await page.evaluate(() => window.__releaseError || ''), '');
    checks.push('already launching: no error toast before/during/after run, launch stays disabled and becomes enabled after deciding');

    await boot('ready'); await hold('tryOnLaunch', 'early-success');
    await screen().getByRole('button', { name: 'Играть в примерке', exact: true }).click();
    for (const button of await page.getByRole('button', { name: 'Играть в примерке', exact: true }).all()) await pending(button);
    assert.equal((await call('getTryOn')).phase, 'ready'); await shot('29b-awaiting-launch-event');
    await release(); await waitPhase('launching');
    for (const button of await page.getByRole('button', { name: 'Играть в примерке', exact: true }).all()) assert(await button.isDisabled());
    await waitPhase('deciding'); await later();
    assert(await screen().getByRole('button', { name: 'Играть в примерке', exact: true }).isEnabled());
    checks.push('RPC success before launch event: no re-enable gap; phase change takes over the lock through the end of the run');

    await boot('ready'); await hold('tryOnLaunch'); await screen().getByRole('button', { name: 'Играть в примерке', exact: true }).click();
    await pending(screen().getByRole('button', { name: 'Играть в примерке', exact: true })); await page.evaluate(() => { window.__rejectTryOnCall(); });
    await page.getByText('Не удалось запустить игру.', { exact: true }).waitFor();
    assert(await screen().getByRole('button', { name: 'Играть в примерке', exact: true }).isEnabled());
    checks.push('a genuine launch failure is still reported and releases the pending lock');

    for (const scenario of ['idle-message', 'idle-recovery', 'idle-both', 'idle-same', 'idle-sentence', 'idle-spaces', 'idle-prefixed', 'idle-plain']) {
      await boot(scenario); const info = screen().locator('.to-idle-message'), alerts = screen().getByRole('alert');
      const legacy = ['idle-recovery', 'idle-both'].includes(scenario), empty = ['idle-same', 'idle-sentence', 'idle-spaces'].includes(scenario);
      assert.equal(await info.count(), legacy || empty ? 0 : 1); assert.equal(await alerts.count(), legacy ? 1 : 0);
      assert.equal(await screen().getByRole('heading', { name: 'Сейчас ничего не примеряется', exact: true }).count(), 1);
      if (scenario === 'idle-prefixed') assert((await info.locator('p').innerText()).startsWith('Последняя примерка «'));
      if (!empty) {
        assert.equal(await screen().getByText(/Последняя примерка.*—/).count(), 1);
        const result = legacy ? alerts : info;
        assert.equal(await result.getByRole('button', { name: 'Открыть папку', exact: true }).count(), scenario === 'idle-plain' ? 0 : 1);
        if (scenario !== 'idle-plain') await result.getByRole('button', { name: 'Открыть папку', exact: true }).click();
      }
      await measure(scenario); await shot('30-' + scenario);
    }
    checks.push('idle message is calm status with archive action; legacy recovery remains warning; equal message/recovery and default idle text never duplicate; plain summary needs no folder');
    checks.push('message equals idle sentence: no info line, including trailing period/spaces; prefixed result shows only summary and keeps archive action');
    await boot('plurals');
    const pluralForms = [[1, 'запуск', 'вылет'], [2, 'запуска', 'вылета'], [5, 'запусков', 'вылетов'], [0, 'запусков', 'вылетов'], [11, 'запусков', 'вылетов'], [14, 'запусков', 'вылетов'], [21, 'запуск', 'вылет'], [22, 'запуска', 'вылета'], [25, 'запусков', 'вылетов'], [111, 'запусков', 'вылетов']];
    await screen().locator('.to-history article').first().waitFor();
    assert.equal(await screen().locator('.to-history article').count(), pluralForms.length);
    for (const [i, [n, runs, crashes]] of pluralForms.entries()) {
      const text = await screen().locator('.to-history article').nth(i).innerText();
      assert(text.includes(n + ' ' + runs + ' ·'), text); assert(text.includes(' · ' + n + ' ' + crashes), text); assert(!text.includes('(а)'));
    }
    await shot('31-history-plurals'); checks.push('history countText: runs/crashes at 0, 1, 2, 5, 11, 14, 21, 22, 25, 111');

    await boot('preparing'); await screen().getByRole('progressbar', { name: 'Подготовка примерки' }).waitFor(); await shot('13-preparing-scenario');
    await boot('running'); assert.match(await page.locator('.to-stage').innerText(), /Сохраняться можно/);
    for (const phase of ['keeping', 'discarding']) { await boot(phase); assert(await screen().getByRole('button', { name: 'Играть в примерке', exact: true }).isDisabled()); await shot(`14-${phase}`); }
    await boot('recovering', 'light', 1706, false); await page.locator('.to-global').waitFor(); assert.match(await page.locator('.to-global').innerText(), /отключение света/); await shot('15-recovery');
    await dialog().getByRole('button', { name: 'Решить позже', exact: true }).waitFor(); assert.match(await dialog().innerText(), /вернул файлы/);
    for (const scenario of ['blocked-mo2', 'blocked-hunt']) { await boot(scenario); await pick('БЕСКОНЕЧНАЯ СТАМИНА'); assert(await dialog().getByRole('button', { name: 'Начать примерку', exact: true }).isDisabled()); await shot(`16-${scenario}`); }
    await boot('legacy'); assert.match(await screen().innerText(), /Старое ядро/); assert(await screen().locator('.to-candidate').first().getByRole('button').isDisabled()); await shot('17-old-core');
    checks.push('preparing/running/keeping/discarding fixtures, power-cut recovery banner then decision; MO2/hunt blocked; old-core fallback');

    // Hooks in the virtual mod list and inspector.
    await boot('ready', 'light', 1706, false); await page.getByRole('textbox', { name: 'Поиск по модам', exact: true }).fill('БЕСКОНЕЧНАЯ СТАМИНА');
    const modRow = page.locator('.mod-row').filter({ hasText: 'БЕСКОНЕЧНАЯ СТАМИНА' }).first(); await modRow.waitFor(); assert.match(await modRow.innerText(), /примерка/);
    await modRow.dblclick(); await dialog().getByRole('button', { name: 'Примерить', exact: true }).waitFor(); assert.match(await dialog().innerText(), /примерка/); await shot('18-inspector');
    await page.keyboard.press('Escape');
    await page.getByRole('combobox', { name: 'Профиль', exact: true }).click(); assert.equal(await page.getByRole('option', { name: 'DXMod — Примерочная', exact: true }).count(), 0); await page.keyboard.press('Escape');
    checks.push('disabled-mod row and inspector actions/chips; test profiles hidden');

    await boot(); await page.getByRole('button', { name: 'Загрузки', exact: true }).click();
    await page.getByRole('button', { name: 'Примерить Inari Tails RaceMenu_FOMOD Installer', exact: true }).click();
    await dialog().getByRole('button', { name: /Далее|К итогу/ }).waitFor();
    for (let i = 0; i < 6 && await dialog().getByRole('button', { name: 'Примерить', exact: true }).count() === 0; i++) {
      for (const fieldset of await dialog().locator('fieldset').all()) { const inputs = fieldset.locator('input[type=radio]:enabled'); if (await inputs.count() && !await fieldset.locator('input:checked').count()) await inputs.first().check(); }
      await dialog().getByRole('button', { name: /Далее|К итогу/ }).click();
      await page.waitForFunction(() => [...document.querySelectorAll('[role=dialog] button')].some(b => !b.disabled && /^(Примерить|Далее|К итогу)$/.test(b.textContent.trim())));
    }
    await dialog().getByRole('button', { name: 'Примерить', exact: true }).waitFor(); assert.equal(await dialog().getByRole('button', { name: 'Установить', exact: true }).count(), 1); await shot('19-fomod-final');
    await dialog().getByRole('button', { name: 'Примерить', exact: true }).click(); await dialog().getByRole('button', { name: 'Начать примерку', exact: true }).waitFor();
    const handoff = await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.startTryOn; window.__tryStartCount = 0; api.startTryOn = opts => { window.__tryStartCount++; return original(opts); }; const plan = document.querySelector('[role=dialog] h2').textContent; return plan; });
    assert.match(handoff, /Inari/); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click(); assert.equal(await page.evaluate(() => window.__tryStartCount), 0); assert.equal((await call('getTryOn')).active, false);
    checks.push('downloads shirt action opens FOMOD; final step has Install + Try on and hands session to read-only plan');

    await boot(); const archiveRows = await call('listDownloads'); assert.equal(archiveRows.filter(d => !d.installedAs).length, 13); assert.equal(archiveRows.filter(d => d.installedAs).length, 27);
    await page.getByRole('button', { name: 'Загрузки', exact: true }).click(); await page.getByRole('button', { name: 'Примерить Lifecast - Prisma UI 1.6', exact: true }).click();
    // 01.12 «Безопасное обновление» part 4: an archive that replaces a mod is tried on as its update; «Другое имя» keeps the old banner
    // («уже установлен» → «Примерить установленный мод» / «Примерить как обновление»).
    await dialog().getByRole('button', { name: 'Примерить обновление', exact: true }).waitFor(); await dialog().getByRole('button', { name: 'Другое имя', exact: true }).click();
    await dialog().getByRole('button', { name: 'Примерить', exact: true }).click(); await dialog().getByTestId('tryon-as-update').waitFor(); await dialog().getByRole('button', { name: 'Примерить установленный мод', exact: true }).click();
    await dialog().getByRole('heading', { name: 'Примерить «Cinematic - Lifecast Prisma UI»', exact: true }).waitFor(); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    await more('Примерочная'); await pick('Cinematic - Lifecast Headpart Refresh');
    const requirement = dialog().getByRole('checkbox', { name: /Нужен для работы/ }); assert(await requirement.isChecked()); await requirement.uncheck(); assert(await dialog().getByRole('button', { name: 'Начать примерку', exact: true }).isDisabled()); await requirement.check();
    await dialog().getByRole('button', { name: 'Начать примерку', exact: true }).click(); await waitPhase('ready');
    assert((await call('getTryOn')).items.some(i => i.role === 'requirement' && i.name === 'Cinematic - Lifecast Prisma UI'));
    await page.getByRole('button', { name: 'Моды', exact: true }).click(); await page.getByRole('textbox', { name: 'Поиск по модам', exact: true }).fill('Cinematic - Lifecast Prisma UI'); await page.locator('.mod-row .to-role').getByText('на время примерки', { exact: true }).waitFor();
    checks.push('13 genuinely new archives and 27 installed sources; already-installed redirect; canceled FOMOD never starts a try-on; unchecked requirements block start, selected requirement chip');

    await boot(); await pick('СПУТНИК ДАГОТ УР'); assert.match(await dialog().innerText(), /255 из 254/); assert(await dialog().getByRole('button', { name: 'Начать примерку', exact: true }).isDisabled()); await dialog().getByRole('button', { name: 'Отмена', exact: true }).click();
    await pick('ANIM - FlufyFox Animations for OStim Standalone'); await dialog().getByRole('button', { name: 'Начать примерку', exact: true }).click(); await waitPhase('ready'); await screen().getByRole('button', { name: /Собрать Pandora для примерки/ }).click();
    await waitPhase('ready'); assert.equal((await call('getTryOn')).generators[0].built, true);
    checks.push('255/254 full-plugin limit refuses; Pandora can be built later in the active try-on');

    for (const [theme, width] of [['light', 1706], ['dark', 1706], ['light', 1280], ['dark', 1280]]) {
      await boot('idle', theme, width); await measure(`screen-${theme}-${width}`); await shot(`20-screen-${theme}-${width}`);
      await pick('БЕСКОНЕЧНАЯ СТАМИНА'); await measure(`plan-${theme}-${width}`); await shot(`21-plan-${theme}-${width}`);
      await boot('deciding', theme, width); await dialog().getByRole('button', { name: 'Оставить', exact: true }).waitFor(); await measure(`decision-${theme}-${width}`); await shot(`22-decision-${theme}-${width}`);
    }
    checks.push('light/dark, 1706 and compact 1280: screen + plan + decision, >=12px text, no horizontal overflow');
    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); const { idleTryOn } = await import('/src/api/tryOnCompat');
      const calls = [], callbacks = new Map(); let id = 0, delivered = 0;
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      window.__TAURI_INTERNALS__ = { transformCallback: fn => { callbacks.set(++id, fn); return id; }, unregisterCallback: id => callbacks.delete(id), invoke: async (cmd, args) => { calls.push({ cmd, args }); return cmd === 'plugin:event|listen' ? 1 : idleTryOn(); } };
      try {
        const source = { kind: 'mod', modId: 77 }, opts = { source, save: null, requirements: [4], instead: [9], pandora: true }, keep = { copySaves: ['Save43.ess'], carryFiles: ['MCM\\Settings\\X.ini'], name: 'X', section: 'Геймплей' };
        await tauri.planTryOn(source); await tauri.startTryOn(opts); await tauri.buildTryOnPandora(); await tauri.tryOnLaunch(); await tauri.getTryOn(); await tauri.planKeepTryOn(); await tauri.keepTryOn(keep); await tauri.discardTryOn(); await tauri.listTryOnHistory();
        const off = tauri.onTryOn(() => delivered++); await new Promise(r => setTimeout(r, 20)); const handler = callbacks.get(calls.find(c => c.cmd === 'plugin:event|listen').args.handler); handler({ payload: { ...idleTryOn(), phase: 'ready' } }); off(); handler({ payload: idleTryOn() });
        return { calls, delivered, source, opts, keep };
      } finally { delete window.__TAURI_INTERNALS__; delete window.__TAURI_EVENT_PLUGIN_INTERNALS__; }
    });
    assert.deepEqual(adapter.calls.filter(c => !c.cmd.startsWith('plugin:')).slice(0, 9), [
      { cmd: 'plan_try_on', args: { source: adapter.source } }, { cmd: 'start_try_on', args: { opts: adapter.opts } }, { cmd: 'build_try_on_pandora', args: {} }, { cmd: 'try_on_launch', args: {} }, { cmd: 'get_try_on', args: {} }, { cmd: 'plan_keep_try_on', args: {} }, { cmd: 'keep_try_on', args: { opts: adapter.keep } }, { cmd: 'discard_try_on', args: {} }, { cmd: 'list_try_on_history', args: {} },
    ]);
    assert.equal(adapter.calls.filter(c => c.cmd === 'get_try_on').length, 2); assert.equal(adapter.calls.find(c => c.cmd === 'plugin:event|listen').args.event, 'tryon'); assert.equal(adapter.delivered, 2);
    const fallback = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async cmd => { throw `Command ${cmd} not found`; } };
      try { const state = await tauri.getTryOn(), history = await tauri.listTryOnHistory(); let error = ''; try { await tauri.startTryOn({ source: { kind: 'mod', modId: 1 }, save: null, requirements: [], instead: [], pandora: false }); } catch (e) { error = e.message; } return { state, history, error }; } finally { delete window.__TAURI_INTERNALS__; }
    });
    assert.equal(fallback.state.active, false); assert.match(fallback.state.message, /Старое ядро/); assert.deepEqual(fallback.history, []); assert.match(fallback.error, /Старое ядро/);
    const realError = await page.evaluate(async () => { const { tauri } = await import('/src/api/tauri'); window.__TAURI_INTERNALS__ = { invoke: async () => { throw 'Журнал примерки повреждён'; } }; try { await tauri.getTryOn(); return ''; } catch (e) { return e.message; } finally { delete window.__TAURI_INTERNALS__; } }); assert.equal(realError, 'Журнал примерки повреждён');
    checks.push('all 9 Tauri commands and exact payloads; tryon event, one snapshot per subscribe and unsubscribe; missing-only old-core reads, mutations reject, genuine errors propagate');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, layouts, errors }, null, 2));
    if (fs.existsSync(path.join(output, 'FAILED.png'))) fs.unlinkSync(path.join(output, 'FAILED.png'));
    console.log(JSON.stringify({ passed: true, checks, screenshots: output }, null, 2));
  } catch (e) { await shot('FAILED').catch(() => {}); fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, layouts, errors, failure: String(e) }, null, 2)); throw e; }
  finally { await browser.close(); }
})().catch(e => { console.error(e); process.exitCode = 1; });
