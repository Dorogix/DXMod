// Run against the separate mock server: cd app && npx vite --port 1421 --strictPort
// node tools/dxmod-qa-ui-v25.cjs. Never starts Tauri or touches the REAL window on 1420.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v28');
fs.mkdirSync(output, { recursive: true });
const checks = [], errors = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const context = await browser.newContext({ viewport: { width: 1600, height: 1200 }, reducedMotion: 'reduce', timezoneId: 'Europe/Kyiv' });
  const page = await context.newPage(); page.setDefaultTimeout(12000);
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', entry => { if (entry.type() === 'error') errors.push(entry.text()); });
  const screen = page.getByRole('region', { name: 'Сейвы', exact: true });
  const editor = page.getByTestId('save-level-editor'), plan = page.getByTestId('save-level-plan');
  const target = editor.getByRole('spinbutton', { name: 'Желаемый уровень', exact: true });
  const apply = editor.getByRole('button', { name: 'Создать сейв с повышением', exact: true });
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const assertBlocked = (result, reason) => {
    assert.equal(typeof result.blocked, 'string'); assert(result.blocked.length > 0);
    if (reason !== undefined) assert.equal(result.blocked, reason);
    assert.deepEqual({ xpToAdd: result.xpToAdd, levelUps: result.levelUps, newXp: result.newXp, newFile: result.newFile, warnings: result.warnings },
      { xpToAdd: 0, levelUps: 0, newXp: result.currentXp, newFile: '', warnings: [] });
  };
  const countCalls = method => page.evaluate(method => window.__levelCalls.filter(row => row.method === method).length, method);
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const measure = async label => {
    const result = await page.evaluate(() => {
      const roots = [...document.querySelectorAll('.sv-screen,.sv-level-editor,.sv-level-success')];
      const text = roots.flatMap(root => [...root.querySelectorAll('p,b,small,code,button,span,label,h3,h4,input')]).filter(el => el.getClientRects().length && (el.textContent.trim() || el.tagName === 'INPUT'));
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, minFont: Math.min(...text.map(el => parseFloat(getComputedStyle(el).fontSize))), overflow: roots.filter(root => root.scrollWidth > root.clientWidth + 2).map(root => root.className) };
    });
    layouts.push({ label, ...result }); assert(result.documentWidth <= result.width, `${label}: document overflow`); assert(result.minFont >= 12, `${label}: font ${result.minFont}`); assert.deepEqual(result.overflow, [], `${label}: overflow`);
  };
  const boot = async (query = '', theme = 'light', waitForScan = true, fixture = null) => {
    await page.goto(`http://127.0.0.1:1421/${query}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.mod-row').first().waitFor();
    await page.evaluate(async fixture => {
      const { api, apiMode } = await import('/src/api'); if (apiMode !== 'mock') throw new Error('QA requires mock mode'); window.__levelCalls = [];
      for (const method of ['planLevelUp', 'applyLevelUp', 'openFolder', 'listSaveInfos']) {
        const original = api[method]; api[method] = async (...args) => { const call = { method, args }; window.__levelCalls.push(call); const result = await original(...args); call.result = result; return result; };
      }
      if (fixture) {
        const transform = rows => rows.map(row => row.name !== fixture.name ? row : { ...row, ...(fixture.level === undefined ? {} : { level: fixture.level }), ...(fixture.unknownNumber ? { number: null } : {}), ...fixture.save });
        const list = api.listSaveInfos, listen = api.onSaves, plan = api.planLevelUp, apply = api.applyLevelUp;
        api.listSaveInfos = async () => transform(await list());
        api.onSaves = cb => listen(rows => cb(transform(rows)));
        if (fixture.level !== undefined) api.planLevelUp = async (...args) => ({ ...await plan(...args), currentLevel: fixture.level, blocked: fixture.blocked ?? null });
        // A different result-header number must never leak into the source-menu guidance.
        if (fixture.unknownNumber) api.applyLevelUp = async (...args) => ({ ...await apply(...args), number: 999 });
      }
    }, fixture);
    await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name: 'Сейвы', exact: true }).click();
    await page.locator('.sv-card').first().waitFor();
    if (waitForScan) await page.waitForFunction(() => document.querySelectorAll('.sv-card[data-health="unknown"]').length === 0);
  };
  const open = async (number = 41) => { await screen.getByRole('button', { name: `Диагностика Save${number}`, exact: true }).click(); await editor.waitFor(); };
  const setTarget = async (value, xp) => { await target.fill(String(value)); await page.waitForFunction(xp => document.querySelector('.sv-level-xp strong')?.textContent === `+${xp.toLocaleString('ru-RU')} опыта`, xp); };
  try {
    await boot(); const originalRows = await call('listSaveInfos'), source = originalRows.find(row => row.name === 'Save41');
    const legacy = originalRows.find(row => /_DXModLv5$/i.test(row.name));
    assert.equal(originalRows.filter(row => /_DXModLv\d+$/i.test(row.name)).length, 1);
    assert.equal(legacy.levelUp, undefined);
    const legacyCard = page.locator('.sv-card').filter({ has: page.getByRole('button', { name: `Диагностика ${legacy.name}`, exact: true }) });
    assert.equal(await legacyCard.locator('.sv-level-tag').innerText(), 'DXMod: опыт до ур. 5');
    assert.match(await legacyCard.locator('.sv-level-tag').getAttribute('title'), /до 5 в меню навыков/);
    await legacyCard.locator('button').click(); await page.locator('.sv-counts').waitFor();
    assert.equal(await page.locator('.sv-detail-head .sv-level-tag').innerText(), 'DXMod: опыт до ур. 5');
    assert.match(await page.locator('.sv-detail-head').innerText(), /до 5 в меню навыков/);
    await shot('11-legacy-save42-details');
    await page.getByRole('button', { name: 'Все сейвы', exact: true }).click();
    checks.push('one legacy Save42 row without levelUp metadata keeps its level-5 tag and hint in cards and details');
    const beforeDiagnosis = await call('diagnoseSave', source.file);
    await open(); await plan.waitFor(); assert.equal(await target.inputValue(), '3');
    assert.equal(await editor.getByRole('button', { name: 'Уменьшить уровень', exact: true }).isDisabled(), true);
    await setTarget(5, 450);
    assert.equal(await page.getByTestId('save-level-current').innerText(), 'ур. 2 · опыт 103 из 125');
    assert.match(await plan.innerText(), /553 опыта/); assert.match(await plan.innerText(), /3 повышения: 3 выбора характеристики.*3 очка перков/s);
    assert.match(await editor.locator('.sv-level-controls').innerText(), /От 3 до 81/);
    for (const text of ['DXMod не меняет ваш сейв.', 'Tab → Навыки', 'Потом сохранитесь в новую ячейку.', 'В меню загрузки игры новый сейв выглядит точно как исходный (тот же номер, уровень, место и время). Узнать его просто: после загрузки игра сразу предложит повысить уровень в меню навыков.']) assert((await editor.innerText()).includes(text));
    assert.equal(await apply.isEnabled(), true); assert.equal(await countCalls('applyLevelUp'), 0);
    await measure('plan light'); await editor.scrollIntoViewIfNeeded(); await shot('01-editor-plan');
    const preview = await call('planLevelUp', source.file, 5);
    assert.deepEqual({ currentLevel: preview.currentLevel, currentXp: preview.currentXp, threshold: preview.threshold, targetLevel: preview.targetLevel, xpToAdd: preview.xpToAdd, newXp: preview.newXp, levelUps: preview.levelUps, blocked: preview.blocked }, { currentLevel: 2, currentXp: 103, threshold: 125, targetLevel: 5, xpToAdd: 450, newXp: 553, levelUps: 3, blocked: null });
    assert.equal(preview.newFile, 'Save43_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000141_20261113235104_2_1.ess');
    assert.match(preview.newFile, /^Save\d+_2ABE283C_0_[A-Za-z0-9_]+_2_1\.ess$/); assert(!/[^\x00-\x7F]/.test(preview.newFile));
    assert(!preview.newFile.includes('DXModLv'));
    assert.equal(await plan.locator('.sv-level-filename code').innerText(), preview.newFile);
    assert.deepEqual(preview.warnings, [
      `Ваш сейв не меняется: DXMod создаст рядом новый — ${preview.newFile} (с копией его .skse).`,
      'Уровни поднимаются в меню навыков по одному: загрузите новый сейв, откройте меню навыков (Tab → Навыки), и игра предложит повысить уровень 3 раз(а) — каждый раз выбор здоровья, магии или запаса сил и очко перка, как при обычной игре.',
      'После повышений сохранитесь в новую ячейку.',
      'В меню загрузки игры новый сейв выглядит точно как исходный: «Сохранение 41», тот же уровень, место и время. Узнать его можно так: после загрузки откройте меню навыков — у нового сейва игра сразу предложит повысить уровень.',
    ]);
    assert.deepEqual(await plan.locator('.sv-warning').allTextContents(), preview.warnings);
    for (const value of [82, 1000]) assertBlocked(await call('planLevelUp', source.file, value), 'Самый высокий уровень, который поднимает DXMod, — 81 (все навыки на 100).');
    for (const value of [2, 4.5, 0]) assertBlocked(await call('planLevelUp', source.file, value), 'Выберите целый уровень выше текущего, до 81.');
    const overCap = await page.evaluate(async file => { try { await (await import('/src/api')).api.applyLevelUp(file, 82); return ''; } catch (error) { return error.message; } }, source.file);
    assert.equal(overCap, 'Самый высокий уровень, который поднимает DXMod, — 81 (все навыки на 100).');
    // Count UI writes independently of the deliberate direct API rejection above.
    await page.evaluate(() => { window.__levelCalls = window.__levelCalls.filter(row => row.method !== 'applyLevelUp'); });
    checks.push('Save41 exact 2/103/125 → target 5, +450, XP 553; range to 81; exact ASCII core-format filename and four ordered core warnings; cap rejects target 82/1000 and direct apply');

    await editor.getByRole('button', { name: 'Увеличить уровень', exact: true }).click(); await page.waitForFunction(() => document.querySelector('.sv-level-xp strong')?.textContent === '+650 опыта');
    await editor.getByRole('button', { name: 'Уменьшить уровень', exact: true }).click(); await plan.waitFor();
    for (const invalid of ['2', '82', '4.5', '']) { await target.fill(invalid); assert.equal(await apply.isDisabled(), true); assert.match(await editor.getByRole('alert').innerText(), /Выберите целый уровень/); }
    await setTarget(81, 86900); assert.equal(await editor.getByRole('button', { name: 'Увеличить уровень', exact: true }).isDisabled(), true);
    await setTarget(5, 450);
    await apply.dblclick(); const success = page.getByTestId('save-level-success'); await success.waitFor();
    assert.equal(await countCalls('applyLevelUp'), 1);
    const applied = await page.evaluate(() => window.__levelCalls.find(row => row.method === 'applyLevelUp').args); assert.deepEqual(applied, [source.file, 5]);
    const returned = await page.evaluate(() => window.__levelCalls.find(row => row.method === 'applyLevelUp').result);
    const afterRows = await call('listSaveInfos'), created = afterRows.find(row => row.file === returned.file);
    assert.equal(afterRows.length, 43); assert(created); assert.deepEqual(created, returned); assert.equal(created.level, 2); assert.equal(created.hasBackup, false);
    assert.equal(created.file, source.file.replace(/[^\\/]+$/, preview.newFile));
    assert.equal(created.name, preview.newFile.replace(/\.ess$/i, ''));
    assert.deepEqual(created.levelUp, { source: source.file.split(/[\\/]/).pop(), targetLevel: 5 });
    assert.equal(await success.locator('code').innerText(), created.file.split(/[\\/]/).pop());
    assert.equal(created.number, source.number); assert.equal(created.gameDate, source.gameDate); assert.equal(created.location, source.location);
    assert.equal(created.coSaveBytes, source.coSaveBytes); assert.equal(created.sizeBytes, source.sizeBytes);
    assert.deepEqual(afterRows.find(row => row.file === source.file), source); assert.deepEqual(await call('diagnoseSave', source.file), beforeDiagnosis);
    const bankedReason = 'В этом сейве уже есть неиспользованное повышение уровня (опыт 553 из 125): игра предложит его сама. Загрузите сейв, поднимите уровень в меню навыков, сохранитесь и выберите для редактора уже новый сейв.';
    for (const value of [3, 5, 81]) {
      const banked = await call('planLevelUp', created.file, value);
      assertBlocked(banked, bankedReason);
      assert.deepEqual({ currentLevel: banked.currentLevel, currentXp: banked.currentXp, threshold: banked.threshold, targetLevel: banked.targetLevel }, { currentLevel: 2, currentXp: 553, threshold: 125, targetLevel: value });
    }
    const bankedRejected = await page.evaluate(async file => { try { await (await import('/src/api')).api.applyLevelUp(file, 3); return ''; } catch (error) { return error.message; } }, created.file);
    assert.equal(bankedRejected, bankedReason);
    assert.deepEqual(await call('listSaveInfos'), afterRows);
    assert.equal((await call('planLevelUp', source.file, 3)).currentXp, 103);
    assert.match((await call('planLevelUp', source.file, 5)).newFile, /^Save44_/);
    assert((await success.innerText()).includes('В меню загрузки он выглядит как «Сохранение 41»: тот же уровень, место и время, что у исходного. Узнать его можно по предложению повысить уровень в меню навыков.'));
    assert(!(await success.innerText()).includes('«Сохранение 43»'));
    const selected = page.locator('.sv-card[data-selected="true"]'); assert.equal(await selected.count(), 1); assert.equal(await selected.getAttribute('data-save'), created.name);
    assert.equal(await selected.locator('button').getAttribute('aria-current'), 'true'); assert.equal(await page.locator('.sv-card').first().getAttribute('data-save'), created.name);
    await success.getByRole('button', { name: 'Открыть папку сейвов', exact: true }).click(); assert.deepEqual(await page.evaluate(() => window.__levelCalls.find(row => row.method === 'openFolder').args), ['saves']);
    await page.getByRole('button', { name: 'Скрыть уведомление', exact: true }).click();
    await measure('success light'); await shot('03-success-new-save');
    checks.push('stepper/min/max/invalid input; one write on double click; new save found by applyLevelUp result.file, selected and shown in success; game-format filename without suffix plus levelUp source/target; source unchanged; copied header metadata; next filename Save44 despite copied header 41; folder action');

    const newTitle = 'Save43 · Лунарис · ур. 2';
    const tagText = 'DXMod: опыт до ур. 5';
    const editorNote = 'Создан редактором уровня: игра предложит повысить уровень до 5 в меню навыков. В меню загрузки игры выглядит как «Сохранение 41» — по номеру из сейва.';
    assert(!created.name.includes('DXModLv'));
    assert.equal(await selected.locator('h4').innerText(), newTitle);
    assert(!(await selected.locator('h4').innerText()).includes('→'));
    assert.equal(await selected.locator('.sv-level-tag').count(), 1);
    assert.equal(await selected.locator('.sv-level-tag').innerText(), tagText);
    assert.equal(await selected.locator('.sv-level-tag').getAttribute('title'), editorNote);
    const sourceCard = page.locator('.sv-card[data-save="Save41"]');
    assert.equal(await sourceCard.locator('h4').innerText(), 'Save41 · Лунарис · ур. 2');
    assert.equal(await sourceCard.locator('.sv-level-tag').count(), 0);
    assert.equal(await page.locator('.sv-character>header>div>span').first().innerText(), '43 сейва · Норд');
    assert(!(await screen.innerText()).includes('$сейв'));
    await page.locator('.sv-character').first().evaluate(el => el.scrollIntoView({ block: 'start' }));
    await shot('09-save43-and-save41-grid');
    await selected.locator('button').click(); await page.locator('.sv-counts').waitFor();
    await page.waitForFunction(() => document.querySelector('.sv-level-editor')?.getAttribute('aria-busy') === 'false');
    const detailHead = page.locator('.sv-detail-head');
    assert.equal(await detailHead.locator('h3').innerText(), newTitle);
    assert(!(await detailHead.locator('h3').innerText()).includes('→'));
    assert.equal(await detailHead.locator('.sv-level-tag').count(), 1);
    assert.equal(await detailHead.locator('.sv-level-tag').innerText(), tagText);
    assert.equal(await detailHead.locator('.sv-level-tag').getAttribute('title'), editorNote);
    assert((await detailHead.innerText()).includes(editorNote));
    assert(!(await detailHead.innerText()).includes('Сохранение 43'));
    assert.equal(await page.getByTestId('save-level-current').innerText(), 'ур. 2 · опыт 553 из 125');
    const bankedNotice = page.getByTestId('save-level-blocked');
    assert.equal(await bankedNotice.innerText(), bankedReason); assert.equal(await bankedNotice.getAttribute('role'), 'status');
    assert.equal(await target.count(), 0); assert.equal(await plan.count(), 0); assert.equal(await editor.locator('.sv-level-filename').count(), 0);
    assert.equal(await apply.isDisabled(), true);
    assert.equal(await countCalls('applyLevelUp'), 2); // One UI creation and the deliberate rejected API call.
    await measure('level-up details light'); await shot('10-save43-details');
    await page.setViewportSize({ width: 1280, height: 800 }); await measure('level-up details compact');
    await page.getByRole('button', { name: 'Все сейвы', exact: true }).click();
    await measure('level-up grid compact');
    await page.setViewportSize({ width: 1600, height: 1200 });
    checks.push('Save43 filename title differs from Save41 despite shared header 41/level 2; suffix-free card/details show exactly one DXMod tag and hint from levelUp; 43 сейва without stray dollar; grid/details screenshots');
    checks.push('Save43 banked XP 553/125 refuses targets 3/5/81 with the exact core reason, zero XP/levels, unchanged XP, empty filename/warnings; direct apply refuses without changing saves; UI shows reason with no stepper/plan/filename and disabled creation; screenshot 10 refreshed');

    // The refusal uses each save's own XP and threshold, not the copy's name/header.
    const lowSource = originalRows.find(row => row.number === 1);
    const lowCopy = await call('applyLevelUp', lowSource.file, 2);
    const lowPlan = await call('planLevelUp', lowCopy.file, 3);
    assert.equal(lowPlan.currentLevel, 1); assert.equal(lowPlan.currentXp, 122); assert.equal(lowPlan.threshold, 100);
    assertBlocked(lowPlan, 'В этом сейве уже есть неиспользованное повышение уровня (опыт 122 из 100): игра предложит его сама. Загрузите сейв, поднимите уровень в меню навыков, сохранитесь и выберите для редактора уже новый сейв.');
    checks.push('banked-level refusal also covers a different level-1 copy with its own XP 122/100');

    for (const [name, number, expectedTitle, levelUp, taggedTarget] of [
      ['sAvE43_sample_dxmodlv5', 41, newTitle, undefined, 5],
      ['Save43_sample_DXModLv5_backup', 41, newTitle, undefined, null],
      ['Quicksave', 7, 'Save7 · Лунарис · ур. 2', undefined, null],
      ['Quicksave', null, 'Quicksave · Лунарис · ур. 2', undefined, null],
      ['Save43_sample_DXModLv5', null, newTitle, undefined, 5],
      ['Save43_sample', 41, newTitle, { source: 'Save41_sample', targetLevel: 5 }, 5],
      ['Save43_sample_DXModLv5', 41, newTitle, { source: 'Save41_sample', targetLevel: 7 }, 7],
      ['Save43_sample_DXModLv5', 41, newTitle, null, 5],
      ['Save43_sample', 41, newTitle, null, null],
      ['Save43_sample', 41, newTitle, undefined, null],
    ]) {
      await boot('', 'light', true, { name: 'Save41', save: { name, number, levelUp } });
      const card = page.locator('.sv-card').filter({ has: page.locator('h4', { hasText: expectedTitle }) });
      assert.equal(await card.count(), 1); assert.equal(await card.locator('h4').innerText(), expectedTitle);
      assert.equal(await card.locator('.sv-level-tag').count(), taggedTarget ? 1 : 0);
      if (taggedTarget) {
        assert(!(await card.locator('h4').innerText()).includes('→'));
        assert.equal(await card.locator('.sv-level-tag').innerText(), `DXMod: опыт до ур. ${taggedTarget}`);
        assert.equal(await card.locator('.sv-level-tag').getAttribute('title'), number === null
          ? 'Создан редактором уровня: игра предложит повысить уровень до 5 в меню навыков. В меню загрузки игры выглядит как исходный сейв.'
          : editorNote.replace('до 5 ', `до ${taggedTarget} `));
        await card.locator('button').click(); await page.locator('.sv-counts').waitFor();
        assert.equal(await detailHead.locator('.sv-level-tag').innerText(), `DXMod: опыт до ур. ${taggedTarget}`);
        assert.match(await detailHead.innerText(), new RegExp(`до ${taggedTarget} в меню навыков`));
      }
    }
    checks.push('levelUp metadata takes priority over conflicting suffix in tag and card/detail hints; absent/null metadata uses final case-insensitive legacy suffix; non-final marker and ordinary saves stay untagged; title/header fallbacks');

    await boot(); const capped = (await call('listSaveInfos')).find(row => row.level === 81); assert(capped);
    await open(capped.number); await page.waitForFunction(() => document.querySelector('.sv-level-editor')?.getAttribute('aria-busy') === 'false');
    const refusal = page.getByTestId('save-level-blocked');
    const capText = 'Персонаж уже на уровне 81. DXMod поднимает уровень только до 81 — это все навыки на 100.';
    assert.equal(await refusal.innerText(), capText); assert.equal(await refusal.getAttribute('role'), 'status');
    assert.equal(await target.count(), 0); assert.equal(await plan.count(), 0); assert.equal(await apply.count(), 0);
    assert(!/От 82|до 82/.test(await editor.innerText())); assert.equal(await countCalls('applyLevelUp'), 0);
    for (const value of [81, 82]) assertBlocked(await call('planLevelUp', capped.file, value), capText);
    const capRejected = await page.evaluate(async file => { try { await (await import('/src/api')).api.applyLevelUp(file, 82); return ''; } catch (error) { return error.message; } }, capped.file);
    assert.equal(capRejected, capText); assert.equal((await call('listSaveInfos')).length, 42);
    await measure('level 81 refusal'); await editor.scrollIntoViewIfNeeded(); await shot('02-level-81-refusal');
    for (const blocked of ['Отказ ядра для персонажа уровня 85.', null]) {
      await boot('', 'light', true, { name: 'Save39', level: 85, blocked }); await open(39);
      await page.waitForFunction(() => document.querySelector('.sv-level-editor')?.getAttribute('aria-busy') === 'false');
      assert.equal(await refusal.innerText(), blocked ?? 'Персонаж уже на уровне 85. DXMod поднимает уровень только до 81 — это все навыки на 100.');
      assert.equal(await target.count(), 0); assert.equal(await plan.count(), 0); assert.equal(await apply.count(), 0); assert(!/От 86/.test(await editor.innerText()));
    }
    await boot('?saveMissing=plan_level_up'); await open(39);
    await page.waitForFunction(() => document.querySelector('.sv-level-editor')?.getAttribute('aria-busy') === 'false');
    assert.equal(await refusal.innerText(), capText); assert.equal(await apply.count(), 0);
    checks.push('level 81/85 calm refusal hides stepper, plan and creation; no range starting at 82; core blocked reason takes priority, fallback works with no reason or old core; direct capped apply refuses');

    await boot('', 'light', true, { name: 'Save41', unknownNumber: true }); await open(); await setTarget(5, 450); await apply.click(); await success.waitFor();
    assert((await success.innerText()).includes('В меню загрузки он выглядит как исходный сейв: тот же уровень, место и время, что у исходного. Узнать его можно по предложению повысить уровень в меню навыков.'));
    assert(!/Сохранение 999|Сохранение 42/.test(await success.innerText()));
    checks.push('unknown source-header number uses «как исходный сейв» even when result header has a known number');

    await boot(); await open(40); await page.getByTestId('save-level-blocked').waitFor();
    assert.match(await page.getByTestId('save-level-blocked').innerText(), /сжат/); assert.equal(await apply.isDisabled(), true); assert.equal(await countCalls('applyLevelUp'), 0);
    await measure('compressed save'); await editor.scrollIntoViewIfNeeded(); await shot('04-blocked-compressed');
    const compressed = (await call('listSaveInfos')).find(row => row.number === 40);
    assertBlocked(await call('planLevelUp', compressed.file, 5), await page.getByTestId('save-level-blocked').innerText());
    assert.equal(await target.count(), 0); assert.equal(await plan.count(), 0);
    const rejected = await page.evaluate(async file => { try { await (await import('/src/api')).api.applyLevelUp(file, 5); return ''; } catch (error) { return error.message; } }, compressed.file);
    assert.match(rejected, /сжат/); assert.equal((await call('listSaveInfos')).length, 42);
    checks.push('compressed Save40 explains refusal and disables creation; mock apply also refuses without adding a save');

    await boot('?levelUpBlocked');
    assertBlocked(await call('planLevelUp', source.file, 5), 'Этот сейв сжат. Добавление опыта в сжатые сейвы пока не поддерживается.');
    const running = await page.evaluate(async () => {
      const { createSavesMock } = await import('/src/api/savesMock');
      const mock = createSavesMock({ path: () => 'D:\\QA', key: () => 'running', blocked: () => true });
      const source = (await mock.listSaveInfos()).find(row => row.name === 'Save41');
      return mock.planLevelUp(source.file, 5);
    });
    assertBlocked(running, 'Игра запущена. Закройте Skyrim перед созданием сейва.');
    checks.push('every blocked mock plan has empty filename/warnings and no XP/levels: banked, level cap, invalid target, compressed save/query and running game');

    await boot('', 'dark'); await open(); await setTarget(5, 450); await measure('plan dark'); await editor.scrollIntoViewIfNeeded(); await shot('05-editor-dark');
    await page.setViewportSize({ width: 1280, height: 800 }); await measure('compact editor'); await editor.scrollIntoViewIfNeeded(); await shot('06-editor-compact');
    await apply.click(); await page.getByTestId('save-level-success').waitFor(); await measure('compact success'); await shot('07-success-compact');
    await page.setViewportSize({ width: 1600, height: 1200 });
    checks.push('light/dark and 1280×800 layouts, 12px minimum, no document/editor overflow');

    for (const command of ['plan_level_up', 'apply_level_up']) {
      await boot(`?saveMissing=${command}`); await open();
      if (command === 'apply_level_up') { await setTarget(5, 450); await apply.click(); }
      await page.getByTestId('save-level-unavailable').waitFor(); assert.match(await editor.innerText(), /окно и ядро DXMod разных версий/); assert.equal(await apply.isDisabled(), true);
      assert.equal((await call('listSaveInfos')).length, 42); assert.equal(await page.getByTestId('save-level-success').count(), 0);
      await page.locator('.sv-counts').waitFor(); // The save doctor remains usable.
      if (command === 'plan_level_up') await shot('08-old-core-fallback');
    }
    for (const command of ['plan_level_up', 'apply_level_up']) {
      await boot(`?saveError=${command}`); await open();
      if (command === 'apply_level_up') { await setTarget(5, 450); await apply.click(); }
      await editor.getByRole('alert').waitFor(); assert.match(await editor.getByRole('alert').innerText(), /доступ к файлу закрыт/); assert.equal(await apply.isDisabled(), true);
      assert.equal(await page.getByTestId('save-level-unavailable').count(), 0); assert.equal((await call('listSaveInfos')).length, 42);
    }
    checks.push('plan/apply missing-command fallback leaves doctor usable and writes no save; operational errors remain errors with a retry');

    await boot(); await open(); await setTarget(4, 275);
    await page.evaluate(async () => {
      const { api } = await import('/src/api'); const original = api.planLevelUp;
      api.planLevelUp = async (...args) => { const result = await original(...args); if (args[1] === 5) { await new Promise(resolve => setTimeout(resolve, 750)); window.__staleReturned = true; } return result; };
    });
    await target.fill('5'); await page.waitForFunction(() => window.__levelCalls.some(row => row.method === 'planLevelUp' && row.args[1] === 5));
    await target.fill('6'); assert.equal(await apply.isDisabled(), true); await page.waitForFunction(() => document.querySelector('.sv-level-xp strong')?.textContent === '+650 опыта');
    await page.waitForFunction(() => window.__staleReturned === true); assert.match(await plan.innerText(), /\+650 опыта/); assert.equal(await target.inputValue(), '6');
    // The preview is checked again before writing; a new blocker must stop creation.
    await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.planLevelUp; api.planLevelUp = async (...args) => ({ ...await original(...args), blocked: 'Игра запущена. Закройте Skyrim.' }); });
    await apply.click(); await page.getByTestId('save-level-blocked').waitFor(); assert.equal(await countCalls('applyLevelUp'), 0); assert.equal(await apply.isDisabled(), true);
    checks.push('late stale plans ignored, changing target disables write immediately; fresh plan detects a game-start blocker before apply');

    await boot(); await open(); await setTarget(5, 450);
    await page.evaluate(async () => { const { api } = await import('/src/api'); const original = api.planLevelUp; api.planLevelUp = async (...args) => { const result = await original(...args); return { ...result, warnings: [...result.warnings, 'Сейв изменился после проверки.'] }; }; });
    await apply.click(); await editor.getByRole('alert').waitFor(); assert.match(await editor.getByRole('alert').innerText(), /План изменился/); assert.equal(await countCalls('applyLevelUp'), 0);
    await editor.getByRole('button', { name: 'Пересчитать план', exact: true }).click(); await page.waitForFunction(() => !document.querySelector('.sv-level-editor .sv-error') && document.querySelector('.sv-level-plan'));
    await apply.click(); await page.getByTestId('save-level-success').waitFor(); assert.equal(await countCalls('applyLevelUp'), 1);
    checks.push('changed plan/warnings require a visible refreshed preview before creation');

    await boot('?saveScan=slow', 'light', false); await open(); await setTarget(5, 450); await apply.click(); await page.getByTestId('save-level-success').waitFor();
    assert.equal(await page.locator('.sv-card').count(), 43);
    await page.waitForFunction(() => document.querySelectorAll('.sv-card[data-health="unknown"]').length === 0);
    checks.push('creating a copy during the background scan still scans every one of the 43 saves');

    const adapter = await page.evaluate(async () => {
      const { tauri } = await import('/src/api/tauri'); const calls = [];
      window.__TAURI_INTERNALS__ = { invoke: async (cmd, args) => { calls.push({ cmd, args }); return {}; } };
      try { await tauri.planLevelUp('sample.ess', 5); await tauri.applyLevelUp('sample.ess', 5); } finally { delete window.__TAURI_INTERNALS__; }
      return calls;
    });
    assert.deepEqual(adapter, [{ cmd: 'plan_level_up', args: { file: 'sample.ess', targetLevel: 5 } }, { cmd: 'apply_level_up', args: { file: 'sample.ess', targetLevel: 5 } }]);
    checks.push('Tauri exact plan_level_up/apply_level_up names and {file, targetLevel} payloads');
    assert.deepEqual(errors, []);
    fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: true, checks, layouts, errors, adapter }, null, 2));
    console.log(JSON.stringify({ passed: true, checks, screenshots: output }, null, 2));
  } catch (error) {
    await shot('FAILED').catch(() => {}); fs.writeFileSync(path.join(output, 'qa-results.json'), JSON.stringify({ passed: false, checks, layouts, errors, failure: String(error) }, null, 2)); throw error;
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
