// Mock only: npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v34');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1706, height: 1060 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const screen = () => page.locator('.ini-screen'), dialog = () => page.getByRole('dialog');
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const tab = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); const option = page.getByRole('option', { name, exact: true }); if (name === 'INI') assert.equal(await option.innerText(), 'INI'); await option.click(); };
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async (scenario = '', theme = 'light', width = 1706) => {
    await page.setViewportSize({ width, height: width === 1280 ? 1000 : 1060 });
    await page.goto(`http://127.0.0.1:1421/${scenario ? '?ini=' + scenario : ''}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-ui-scale', '100'); localStorage.setItem('dx-effects', 'off'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    await tab('INI');
    if (scenario === 'legacy') await page.getByTestId('ini-legacy').waitFor(); else await screen().locator('.ini-document h3').waitFor();
    assert.doesNotMatch(await screen().getByRole('heading', { level: 2 }).innerText(), /скоро/);
    if (scenario !== 'legacy') assert.equal(await screen().locator('.ini-version').innerText(), 'v1 · демо');
  };
  const pick = async (kind, name) => {
    await screen().getByRole('navigation', { name: 'Группы INI' }).getByRole('button').filter({ hasText: kind }).click();
    const search = screen().locator('.ini-sidebar input'); await search.fill(name);
    await screen().locator('.ini-file').filter({ hasText: name }).first().click();
    await page.waitForFunction(name => document.querySelector('.ini-document h3')?.textContent === name, name);
  };
  const key = name => screen().locator('.ini-key').filter({ has: page.locator(`[data-key="${name}"]`) });
  const selectKey = async name => {
    const input = screen().getByRole('textbox', { name: 'Поиск по ключам всех INI профиля', exact: true });
    await input.fill(name); await screen().getByTestId('ini-search-results').getByRole('button').first().waitFor();
    await screen().getByTestId('ini-search-results').getByRole('button').first().click();
    await screen().locator(`.ini-key[data-key="${name}"]`).waitFor();
  };
  const prepare = async () => { await screen().locator('.ini-bottom').getByRole('button', { name: /^Сохранить/ }).click(); await dialog().getByRole('heading', { name: 'План сохранения INI', exact: true }).waitFor(); };
  const save = async () => { await prepare(); await dialog().getByRole('button', { name: 'Сохранить', exact: true }).click(); await screen().locator('.ini-toast').waitFor(); };
  const measure = async label => {
    const data = await page.evaluate(() => {
      const root = document.querySelector('.ini-screen'), modal = document.querySelector('.ini-dialog');
      const elements = [...root.querySelectorAll('button,p,span,strong,h2,h3,h4,input,code,i'), ...(modal ? modal.querySelectorAll('button,p,span,strong,h2,h3,th,td,input,code') : [])].filter(e => e.getClientRects().length);
      return { width: innerWidth, documentWidth: document.documentElement.scrollWidth, screenWidth: root.clientWidth, screenScrollWidth: root.scrollWidth, minFont: Math.min(...elements.map(e => parseFloat(getComputedStyle(e).fontSize))), keysHeight: document.querySelector('.ini-key-list')?.clientHeight, filesHeight: document.querySelector('.ini-file-list')?.clientHeight, hintVisible: !!document.querySelector('.ini-hint')?.getClientRects().length };
    }); layouts.push({ label, ...data }); assert(data.documentWidth <= data.width, JSON.stringify(data)); assert(data.screenScrollWidth <= data.screenWidth + 1, JSON.stringify(data)); assert(data.minFont >= 12, JSON.stringify(data)); assert(data.hintVisible); if (data.keysHeight) assert(data.keysHeight >= 150); if (data.filesHeight) assert(data.filesHeight >= 150);
  };
  try {
    await boot();
    const valueCases = [
      ['12288', '12288.0000', true], ['10.00', '10', true], [' 1 ', '1.0', true],
      ['1e2', '100', true], ['0x10', '16', true], ['" 10.00 "', '10', true],
      ['0.30000000000000004', '0.3', true], [' TRUE ', 'true', true], [' Русский ', 'РУССКИЙ', true],
      ['', ' ', true], ['', '0', false], [' ', '0.0', false], ['0b10', '2', false],
      ['Infinity', ' infinity ', true], ['Infinity', '1', false], ['NaN', 'nan', true],
      ['10px', '10', false], ['96.42', '100', false], ['1.00001', '1', false], ['foo', 'bar', false],
    ];
    const valueResults = await page.evaluate(async cases => {
      const { sameIniValue } = await import('/src/api/iniCompat');
      return cases.map(([a,b]) => [sameIniValue(a,b), sameIniValue(b,a)]);
    }, valueCases);
    valueCases.forEach(([a,b,expected], i) => assert.deepEqual(valueResults[i], [expected,expected], `sameIniValue(${JSON.stringify(a)}, ${JSON.stringify(b)})`));
    checks.push(`${valueCases.length} sameIniValue cases: numbers, core precision, hex, quoted values, case, whitespace, non-finite and differing values; symmetric results`);
    const groups = await call('listIniFiles'); const counts = groups.groups.map(g => g.files.length);
    assert.deepEqual(counts, [3, 24, 918, 38, 576, 12, 904]); assert.equal(counts.slice(1).reduce((a,b) => a+b, 0), 2472); assert(groups.localSettings); assert.equal(groups.profile, 'V5.4 NO-LORE');
    const game = await call('getIniFile', 'game'), custom = await call('getIniFile', 'custom'), prefs = await call('getIniFile', 'prefs');
    const clashes = await page.evaluate(async ({game,custom}) => {
      const { sameIniValue } = await import('/src/api/iniCompat');
      return game.entries.filter(e => custom.entries.some(c => c.section === e.section && c.key === e.key && !sameIniValue(c.value,e.value))).length;
    }, {game,custom});
    assert.equal(clashes, 20);
    const pluginDocs = await Promise.all(groups.groups[1].files.map(f => call('getIniFile', f.id)));
    assert.equal(pluginDocs.reduce((n,d)=>n+d.entries.length,0),49); assert.equal(pluginDocs.flatMap(d=>d.entries).filter(e=>e.effective.chain.some(c=>c.uncertain)).length,13);
    assert.equal(prefs.entries.filter(e=>e.occurrences===2).length,13); assert(prefs.sections.find(s=>s.name==='NavMesh').duplicate);
    assert.match(await screen().locator('.ini-hint').innerText(), /Угол обзора мира.*проверено 18.11.2026/s); assert.equal(await screen().locator('.ini-hint a').count(),1);
    assert.match(await screen().locator('.ini-key').first().innerText(), /Действует: 96.42 · решает SkyrimCustom.ini профиля\./);
    await measure('light'); await shot('01-profile-light'); checks.push('LocalSettings, 2472 mod INIs, all seven groups; 20 clashes, 49 plugin values, 13 uncertain Prefs keys, 13 duplicate NavMesh keys; checked hint and source');

    const pluginDecider = 'мод «NAT-ENB» (NAT-ENB.ini)';
    for (const [name, here, effective, decider, screenshot] of [
      ['fShadowLODMaxStartFade', '12288', '12288.0000', 'SkyrimCustom.ini профиля', '19-equivalent-numbers'],
      ['fMouseWheelZoomSpeed', '10.00', '10', 'SkyrimCustom.ini профиля', '20-equivalent-decimals'],
      ['sIntroSequence', 'BGS_LOGO.BIK', 'BGS_LOGO.BIK', 'SkyrimCustom.ini профиля', '21-same-value-null-default'],
      ['fPluginSameValue', '2.00', '2', pluginDecider, '22-plugin-same-value'],
    ]) {
      const fixture = game.entries.find(e => e.key === name);
      assert.equal(fixture.value, here); assert.equal(fixture.effective.value, effective); assert.equal(fixture.effective.decidedBy, decider);
      // The core may still supply a source-wins issue: the screen must avoid a false alarm in both panels.
      assert(fixture.issues.some(issue => issue.kind === (name === 'fPluginSameValue' ? 'plugin-overrides' : 'custom-wins')));
      await selectKey(name);
      const row = screen().locator(`.ini-key[data-key="${name}"]`);
      assert.equal(await row.locator('.ini-effective').innerText(), `Действует то же значение · решает ${decider}.`);
      assert.equal(await screen().locator('.ini-hint .ini-effective').innerText(), `Действует то же значение · решает ${decider}.`);
      assert.doesNotMatch(await row.innerText(), /игра не использует|перекрыто/);
      assert.doesNotMatch(await screen().locator('.ini-hint').innerText(), /игра не использует|Правка здесь ничего не изменит/);
      assert.equal(await row.locator('.ini-effective').evaluate(el => getComputedStyle(el).color === getComputedStyle(el.closest('.ini-screen')).color), true);
      if (name === 'sIntroSequence' || name === 'fPluginSameValue') assert.equal(await row.locator('.ini-default').innerText(), 'стандарт неизвестен');
      else assert.match(await row.locator('.ini-default').innerText(), /^стандарт: .+ · Skyrim_Default.ini$/);
      await measure(name); await shot(screenshot);
    }
    await pick('Профиль', 'SkyrimCustom.ini');
    assert.equal(await screen().locator('.ini-key[data-key="fDefaultWorldFOV"] .ini-effective').innerText(), 'Действует: 96.42 · решает SkyrimCustom.ini профиля.');
    const ownPlan = await call('planIniEdits', 'custom', custom.sha256, [{op:'set',section:'Display',key:'fDefaultWorldFOV',value:'97'}]);
    assert.equal(ownPlan.changes[0].effectiveAfter, null); assert.deepEqual(ownPlan.noEffect, []);
    await screen().getByRole('button',{name:'Перекрыто',exact:true}).click();
    assert.equal(await screen().getByTestId('ini-keys').getAttribute('data-count'), '0');
    await screen().getByRole('button',{name:'Перекрыто',exact:true}).click();
    await pick('Профиль', 'Skyrim.ini');
    for (const [filter, expected] of [['Перекрыто',55], ['Отличается от стандартного',2], ['С замечаниями',56]]) {
      await screen().getByRole('button',{name:filter,exact:true}).click();
      assert.equal(await screen().getByTestId('ini-keys').getAttribute('data-count'), String(expected));
      for (const name of ['fShadowLODMaxStartFade','fMouseWheelZoomSpeed','sIntroSequence','fPluginSameValue']) assert.equal(await screen().locator(`[data-key="${name}"]`).count(), 0);
      await screen().getByRole('button',{name:filter,exact:true}).click();
    }
    checks.push('equivalent numbers, identical SkyrimCustom value and mod plugin INI decider: neutral text and color in both panels, no false issues, exact filter counts; nominative source differs from file name without false own-file overrides or save warnings; default provenance; screenshots');

    await screen().getByRole('button', { name: 'С подсказкой', exact: true }).click(); assert.equal(await screen().getByTestId('ini-keys').getAttribute('data-count'),'1');
    await screen().getByRole('button', { name: 'С подсказкой', exact: true }).click();
    for (const filter of ['Отличается от стандартного','Перекрыто','С замечаниями']) { await screen().getByRole('button',{name:filter,exact:true}).click(); assert(Number(await screen().getByTestId('ini-keys').getAttribute('data-count')) > 0); await screen().getByRole('button',{name:filter,exact:true}).click(); }
    await screen().getByRole('button',{name:'[Display]',exact:true}).click(); assert.equal(await screen().locator('[data-key=fDefaultWorldFOV]').count(),0); await screen().getByRole('button',{name:'[Display]',exact:true}).click();
    await selectKey('fUpdateBudgetMS'); assert.match(await screen().locator('.ini-hint').innerText(),/Описания нет: DXMod показывает только проверенные подсказки/);
    const pluginText = `Действует: 0.45 · решает ${pluginDecider}. Значение здесь (1.2) игра не использует.`;
    const pluginRow = screen().locator('.ini-key[data-key="fUpdateBudgetMS"]');
    assert.equal(await pluginRow.locator('.ini-effective').innerText(), pluginText);
    assert.equal(await pluginRow.locator('.ini-issues span').getAttribute('title'), pluginText);
    assert.equal(await screen().locator('.ini-hint .ini-effective').innerText(), pluginText);
    assert.match(await screen().locator('.ini-chain .wins').innerText(),/NAT-ENB.ini.*0.45.*мод «NAT-ENB»/s);
    assert.doesNotMatch(await screen().innerText(), /из мод|— из/);
    await measure('plugin-decider'); await shot('02-plugin-override');
    await screen().getByRole('spinbutton',{name:'fUpdateBudgetMS',exact:true}).fill('1.3'); await prepare();
    assert.equal(await dialog().locator('.ini-notice').innerText(), `fUpdateBudgetMS — не повлияет: в игре 0.45 · решает ${pluginDecider}.`);
    await measure('plugin-decider-plan'); await shot('23-plugin-save-plan');
    await dialog().getByRole('button',{name:'Назад к правкам',exact:true}).click();
    await screen().getByRole('spinbutton',{name:'fUpdateBudgetMS',exact:true}).fill('1.2');
    checks.push('nominative mod plugin INI decider: effective line, chain card, issue tooltip and no-effect save plan use natural grammar');
    await selectKey('bSAOEnable'); assert.match(await screen().locator('.ini-hint').innerText(),/по описанию STEP, не проверено/); await shot('03-prefs-uncertain');
    await selectKey('fPointSize'); assert.match(await screen().locator('.ini-hint').innerText(),/Ключ записан дважды.*меняет оба/s); await screen().getByRole('spinbutton',{name:'fPointSize',exact:true}).fill('3'); await save();
    const duplicate = await call('getIniFile','prefs'); assert.equal(duplicate.text.match(/fPointSize=3/g).length,2);
    await screen().locator('.ini-toast').getByRole('button',{name:'Отменить',exact:true}).click(); assert.equal((await call('getIniFile','prefs')).sha256,prefs.sha256); checks.push('four filters, collapsible sections, global profile search, plugin winner, uncertain Prefs, duplicate edit in both blocks and byte-exact undo');

    await selectKey('bEnableFileSelection'); assert(await screen().getByRole('switch',{name:'bEnableFileSelection',exact:true}).isDisabled()); assert.match(await screen().locator('.ini-hint').innerText(),/Этот ключ нужен для запуска/); await shot('04-protected');
    const protectedResult = await page.evaluate(async () => {const {api}=await import('/src/api');const d=await api.getIniFile('game');try{await api.saveIniEdits('game',d.sha256,[{op:'set',section:'Launcher',key:'bEnableFileSelection',value:'0'}]);return '';}catch(e){return e.message;}}); assert.match(protectedResult,/нужен для запуска/);
    await pick('Профиль','Skyrim.ini'); await screen().getByRole('spinbutton',{name:'fDefaultWorldFOV',exact:true}).fill('102'); await prepare(); assert.match(await dialog().innerText(),/100.*102.*не повлияет: в игре 96.42 · решает SkyrimCustom.ini профиля\./s); await shot('05-save-plan-no-effect');
    await dialog().getByRole('button',{name:'Сохранить',exact:true}).click(); await screen().locator('.ini-toast').waitFor(); assert.equal((await call('getIniFile','game')).entries[0].value,'102');
    await screen().locator('.ini-toast').getByRole('button',{name:'Открыть в «Машине времени»',exact:true}).click(); await page.locator('.ini-timeline-edits').getByRole('button',{name:'Вернуть',exact:true}).waitFor(); await shot('06-profile-timeline'); await page.locator('.ini-timeline-edits').getByRole('button',{name:'Вернуть',exact:true}).click(); await page.waitForFunction(async()=>{const{api}=await import('/src/api');return(await api.getIniFile('game')).entries[0].value==='100';}); await tab('INI');
    await screen().getByRole('button',{name:'Сбросить к стандартному',exact:true}).click(); assert.equal(await screen().getByRole('spinbutton',{name:'fDefaultWorldFOV',exact:true}).inputValue(),'65');
    await screen().locator('.ini-bottom').getByRole('button',{name:'Отменить правки',exact:true}).click(); await dialog().getByRole('button',{name:'Отменить правки',exact:true}).click(); assert.equal(await screen().getByRole('spinbutton',{name:'fDefaultWorldFOV',exact:true}).inputValue(),'100');
    await screen().getByRole('button',{name:'Показать файл целиком',exact:true}).click(); assert.match(await page.getByTestId('ini-full').innerText(),/1\s+\[Display\]/); assert.equal(await dialog().locator('textarea').count(),0); await shot('07-full-file'); await dialog().getByRole('button',{name:'Закрыть окно',exact:true}).click();
    await screen().getByRole('button',{name:'Сравнить с пресетом игры',exact:true}).click(); await dialog().getByRole('combobox',{name:'Пресет игры'}).selectOption('low'); await page.waitForFunction(()=>document.querySelector('.ini-dialog>p')?.textContent.includes('low')); await shot('08-preset'); await dialog().getByRole('button',{name:'Закрыть окно',exact:true}).click(); checks.push('protected key refusal, no-effect save plan, save with toast, profile undo from timeline, reset/cancel, full text with line numbers, read-only preset comparison');

    await pick('INI плагинов','NAT-ENB.ini'); assert.match(await page.getByTestId('ini-readonly').innerText(),/только для чтения/); assert(await screen().getByRole('spinbutton',{name:'fUpdateBudgetMS',exact:true}).isDisabled());
    await pick('Настройки SKSE','SSEDisplayTweaks.ini'); assert.match(await screen().locator('.ini-hint').innerText(),/Комментарий автора мода.*Enable borderless/s); assert.match(await screen().innerText(),/Мод переписывает этот файл при запуске игры/); assert.equal(await screen().getByTestId('ini-keys').getAttribute('data-count'),'300'); assert((await screen().locator('.ini-key').count())<25);
    const skseBefore = await call('getIniFile','skse-0'); await screen().getByRole('switch',{name:'bBorderless',exact:true}).click();
    await pick('Профиль','SkyrimCustom.ini'); await pick('Настройки SKSE','SSEDisplayTweaks.ini'); assert.equal(await screen().getByRole('switch',{name:'bBorderless',exact:true}).getAttribute('aria-checked'),'false');
    await save(); const skseAfter = await call('getIniFile','skse-0'); assert.equal(skseAfter.text,skseBefore.text.replace('bBorderless=1','bBorderless=0')); await screen().locator('.ini-toast').getByRole('button',{name:'Открыть в «Машине времени»',exact:true}).click(); await page.locator('.ini-timeline-edits').getByText('SSEDisplayTweaks.ini',{exact:true}).waitFor(); assert.match(await page.locator('.ini-timeline-edits').innerText(),/SKSE\\Plugins\\SSEDisplayTweaks.ini/); await shot('09-mod-timeline'); await page.locator('.ini-timeline-edits').getByRole('button',{name:'Вернуть',exact:true}).click(); await page.waitForFunction(async()=>{const{api}=await import('/src/api');return(await api.getIniFile('skse-0')).entries[0].value==='1';}); await tab('INI');
    await pick('Настройки SKSE','wheeler-controls.ini'); assert.match(await page.getByTestId('ini-readonly').innerText(),/перекрыт модом/); assert(await screen().getByRole('switch').isDisabled());
    await screen().getByRole('button',{name:'Открыть действующую копию',exact:true}).click(); await page.waitForFunction(()=>document.querySelector('.ini-document p')?.textContent.includes('Codex - Wheeler')); assert(await screen().getByRole('switch').isEnabled());
    await pick('Настройки SKSE','UTF16.ini'); assert.match(await page.getByTestId('ini-readonly').innerText(),/UTF-16/); await screen().getByRole('button',{name:'Открыть в Проводнике',exact:true}).click(); await shot('10-utf16');
    for (const [kind,name] of [['MCM','MCM-0.ini'],['Раздачи SPID','Outfits_DISTR-0.ini'],['ENB и ReShade','enbseries-0.ini'],['Другое','Seasons-0.ini']]) {await pick(kind,name);assert.equal(await page.getByTestId('ini-readonly').count(),kind==='MCM'?0:1);}
    await pick('MCM','MCM-0.ini'); await screen().getByRole('textbox',{name:'sValue',exact:true}).fill('Custom'); await save(); assert.equal((await call('getIniFile','mcm-0')).entries[0].value,'Custom'); await screen().locator('.ini-toast').getByRole('button',{name:'Отменить',exact:true}).click(); await page.waitForFunction(async()=>{const{api}=await import('/src/api');return(await api.getIniFile('mcm-0')).entries[0].value==='Default';});
    checks.push('plugin/distributor/ENB/other read-only reasons; mod author comments, rewritten flag, preserved comments and CRLF, drafts across files; mod undo + fileEdits in timeline; shadowed and UTF16 refusal, Explorer command; MCM editable');

    await pick('Настройки SKSE','SSEDisplayTweaks.ini'); await screen().locator('.ini-sidebar input').fill(''); await screen().getByTestId('ini-files').focus(); await page.keyboard.press('End'); await screen().locator('.ini-file').filter({hasText:'SKSE-Plugin-917.ini'}).waitFor(); assert((await screen().locator('.ini-file').count())<25);
    const fileTiming = await page.evaluate(async()=>{const el=document.querySelector('[data-testid=ini-files]');const times=[];let last=performance.now();for(let i=0;i<60;i++)await new Promise(resolve=>requestAnimationFrame(now=>{times.push(now-last);last=now;el.scrollTop-=300;resolve();}));return{meanMs:times.reduce((a,b)=>a+b,0)/times.length,p95Ms:times.sort((a,b)=>a-b)[57]};});layouts.push({label:'918-file-scroll',...fileTiming});assert(fileTiming.meanMs<30,JSON.stringify(fileTiming));
    await screen().getByTestId('ini-keys').focus(); await page.keyboard.press('End'); await screen().locator('[data-key=iSetting299]').waitFor(); assert((await screen().locator('.ini-key').count())<25);
    const timing = await page.evaluate(async()=>{const el=document.querySelector('[data-testid=ini-keys]');const times=[];let last=performance.now();for(let i=0;i<60;i++)await new Promise(resolve=>requestAnimationFrame(now=>{times.push(now-last);last=now;el.scrollTop-=150;resolve();}));return{meanMs:times.reduce((a,b)=>a+b,0)/times.length,p95Ms:times.sort((a,b)=>a-b)[57]};});layouts.push({label:'300-key-scroll',...timing});assert(timing.meanMs<30,JSON.stringify(timing)); await shot('11-virtualized'); checks.push('918 files and 300 keys: <25 mounted rows, Home/End, scroll frame timing');

    await boot('conflict'); await screen().getByRole('spinbutton',{name:'fDefaultWorldFOV',exact:true}).fill('101'); await prepare(); await dialog().getByRole('button',{name:'Сохранить',exact:true}).click(); await dialog().getByRole('heading',{name:'Файл изменился на диске',exact:true}).waitFor(); assert.match(await dialog().innerText(),/На диске \(theirs\).*Ваше \(yours\).*88.*101/s); await shot('12-conflict'); await dialog().getByRole('button',{name:'Проверить наложенные правки',exact:true}).click(); assert.equal(await screen().getByRole('spinbutton',{name:'fDefaultWorldFOV',exact:true}).inputValue(),'101'); await save(); assert.equal((await call('getIniFile','game')).entries[0].value,'101'); checks.push('INI_CHANGED uses old SHA, rebased theirs/yours, explicit review, fresh plan and successful second save');
    for(const scenario of ['game','mo2']){await boot(scenario);await screen().getByRole('spinbutton',{name:'fDefaultWorldFOV',exact:true}).fill('101');await prepare();assert(await dialog().getByRole('button',{name:'Сохранить',exact:true}).isDisabled());assert.match(await dialog().innerText(),scenario==='game'?/Игра запущена/:/Mod Organizer 2 запущен/);await shot(`13-refusal-${scenario}`);const refusal=await page.evaluate(async()=>{const{api}=await import('/src/api');const d=await api.getIniFile('game');try{await api.saveIniEdits('game',d.sha256,[{op:'set',section:'Display',key:'fDefaultWorldFOV',value:'101'}]);return '';}catch(e){return e.message;}});assert(refusal.length>10);}
    await boot('undo-changed'); await pick('Настройки SKSE','SSEDisplayTweaks.ini'); await screen().getByRole('switch',{name:'bBorderless',exact:true}).click(); await save(); await screen().locator('.ini-toast').getByRole('button',{name:'Отменить',exact:true}).click(); await dialog().getByRole('heading',{name:'Файл менялся после этой правки',exact:true}).waitFor(); assert.match(await dialog().innerText(),/До правки.*Сейчас на диске/s); await shot('14-undo-changed'); checks.push('game/MO2 refusals at plan and write; changed-after-edit undo shows comparison and preserves file');

    await boot();
    const integrity = await page.evaluate(async () => {
      const { api } = await import('/src/api');
      const d = await api.getIniFile('custom'); const change = value => [{ op: 'set', section: 'Display', key: 'fDefaultWorldFOV', value }];
      await api.saveIniEdits('custom', d.sha256, change('95')); const first = (await api.listTimeline({limit: 30,before:null})).find(e=>e.kind==='ini');
      const after = await api.getIniFile('custom'); await api.saveIniEdits('custom',after.sha256,change('94')); const second=(await api.listTimeline({limit:30,before:null})).find(e=>e.kind==='ini');
      let undoRefused='',stale='';try{await api.undoIniEdit(first.id);}catch(e){undoRefused=e.message;}
      try{await api.saveIniEdits('custom',d.sha256,change('90'));}catch(e){stale=e.message;}
      const plan=await api.planIniEdits('custom',d.sha256,change('90'));
      await api.undoIniEdit(second.id); const restored=await api.undoIniEdit(first.id);
      const refusals=[];for(const id of ['plugin-0','skse-1','skse-2','distributor-0','enb-0','other-0']){const file=await api.getIniFile(id);try{await api.saveIniEdits(id,file.sha256,[{op:'set',section:file.entries[0].section,key:file.entries[0].key,value:'1'}]);refusals.push('');}catch(e){refusals.push(e.message);}}
      let range='';try{await api.planIniEdits('custom',restored.sha256,change('999'));}catch(e){range=e.message;}
      return{undoRefused,stale,plan,refusals,range,sha:restored.sha256,original:d.sha256};
    });
    assert.match(integrity.undoRefused,/менялся после/);assert.match(integrity.stale,/^INI_CHANGED: /);assert(integrity.plan.changedOnDisk);assert.deepEqual(integrity.plan.rebased[0],{section:'Display',key:'fDefaultWorldFOV',theirs:'94',yours:'90'});assert.equal(integrity.sha,integrity.original);assert(integrity.refusals.every(Boolean));assert.match(integrity.range,/вне диапазона/);
    checks.push('real stale SHA and rebase; older profile undo blocked after second edit, reverse-order undo byte exact; all read-only kinds reject writes; numeric range rejection');
    const adapter = await page.evaluate(async()=>{
      const{tauri}=await import('/src/api/tauri');const original=window.__TAURI_INTERNALS__;const calls=[];
      window.__TAURI_INTERNALS__={invoke:async(cmd,args)=>{calls.push({cmd,args});return cmd==='list_ini_files'?{generation:7,groups:[]}:{};}};
      try{
        await tauri.listIniFiles();await tauri.getIniFile('f');await tauri.searchIni('q',{limit:5});await tauri.planIniEdits('f','sha',[]);await tauri.saveIniEdits('f','sha',[]);await tauri.undoIniEdit('e','p');await tauri.compareIniPreset('ultra');await tauri.openIniExternally('f');
        window.__TAURI_INTERNALS__.invoke=async cmd=>{throw `Command ${cmd} not found`;};const unavailable=await tauri.listIniFiles();const messages=[];for(const f of[()=>tauri.getIniFile('x'),()=>tauri.searchIni('',{limit:5}),()=>tauri.planIniEdits('x','sha',[]),()=>tauri.saveIniEdits('x','sha',[]),()=>tauri.undoIniEdit('e'),()=>tauri.compareIniPreset('ultra'),()=>tauri.openIniExternally('x')])try{await f();}catch(e){messages.push(e.message);}
        window.__TAURI_INTERNALS__.invoke=async()=>{throw 'INI_CHANGED: тест';};let changed='';try{await tauri.saveIniEdits('x','sha',[]);}catch(e){changed=e.message;}
        window.__TAURI_INTERNALS__.invoke=async()=>{throw 'Доступ запрещён';};let real='';try{await tauri.listIniFiles();}catch(e){real=e.message;}
        return{calls,unavailable,messages,changed,real};
      }finally{if(original)window.__TAURI_INTERNALS__=original;else delete window.__TAURI_INTERNALS__;}
    });
    assert.deepEqual(adapter.calls.map(c=>c.cmd),['list_ini_files','get_ini_file','search_ini','plan_ini_edits','save_ini_edits','undo_ini_edit','compare_ini_preset','open_ini_externally']);assert.deepEqual(adapter.calls[3].args,{fileId:'f',sha256:'sha',edits:[]});assert.deepEqual(adapter.calls[5].args,{eventId:'e',file:'p'});assert.equal(adapter.unavailable.generation,-1);assert.equal(adapter.messages.length,7);assert(adapter.messages.every(m=>m.startsWith('Старое ядро:')));assert.equal(adapter.changed,'INI_CHANGED: тест');assert.equal(adapter.real,'Доступ запрещён');
    await boot('legacy'); assert.match(await page.getByTestId('ini-legacy').innerText(),/Старое ядро.*Файлы не изменялись/s); await shot('15-old-core'); checks.push('all eight Tauri command names and args; every missing command fallback; INI_CHANGED and real errors preserved; old-core UI');

    await boot(); await page.getByRole('button', { name: 'Фишки DXMod', exact: true }).click();
    assert.equal(await page.locator('.feature-card').filter({hasText:/\bINI\b/i}).filter({hasText:/скоро/}).count(),0);
    checks.push('INI has no soon mark in the header, More menu, old-core screen or showcase; mock header says v1 · демо');
    await page.locator('button[title="Открыть проверку сборки"]').click(); const issue=page.locator('[data-issue-id="ini:archives"]'); await issue.getByRole('button',{name:/объект/}).click(); await issue.getByRole('button',{name:'Открыть ключ в INI',exact:true}).click(); await screen().locator('[data-key=bInvalidateOlderFiles]').waitFor(); assert.match(await screen().locator('.ini-hint').innerText(),/bInvalidateOlderFiles/); await shot('16-preflight-link'); checks.push('Preflight category ini opens its exact section/key');
    for(const theme of ['light','dark']) for(const width of [1706,1280]) { await boot('',theme,width); await measure(`${theme}-${width}`); await shot(`17-${theme}-${width}`); await screen().getByRole('spinbutton',{name:'fDefaultWorldFOV',exact:true}).fill('103');await prepare();await measure(`${theme}-${width}-plan`);await shot(`18-${theme}-${width}-plan`); }
    assert.deepEqual(errors,[]); checks.push('light/dark at desktop and 1280, min 12px, no horizontal overflow, all three panels and useful scroll heights; zero browser console/page errors');
    if(fs.existsSync(path.join(output,'FAILURE.png')))fs.unlinkSync(path.join(output,'FAILURE.png'));
    fs.writeFileSync(path.join(output,'report.json'),JSON.stringify({ok:true,checks,layouts,consoleErrors:errors},null,2));
    console.log(JSON.stringify({ok:true,checks:checks.length,consoleErrors:errors,output},null,2));
  } catch(e) { await shot('FAILURE'); fs.writeFileSync(path.join(output,'report.json'),JSON.stringify({ok:false,error:e.stack,checks,layouts,consoleErrors:errors},null,2));throw e; }
  finally { await browser.close(); }
})().catch(e=>{console.error(e);process.exitCode=1;});
