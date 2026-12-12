// Mock only: npm.cmd --prefix app run dev -- --host 127.0.0.1 --port 1421 --strictPort
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const runtime = path.join(process.env.USERPROFILE || '', '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
const { chromium } = require(process.env.DXMOD_PLAYWRIGHT_MODULE || (fs.existsSync(runtime) ? runtime : 'playwright'));
const chrome = process.env.DXMOD_CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const output = path.resolve(__dirname, '../design/screenshots/ui-v35');
fs.mkdirSync(output, { recursive: true });
const errors = [], checks = [], layouts = [];
(async () => {
  const browser = await chromium.launch({ headless: true, args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'], ...(fs.existsSync(chrome) ? { executablePath: chrome } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  page.setDefaultTimeout(15000);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', e => { if (e.type() === 'error') errors.push(e.text()); });
  const screen = () => page.getByTestId('keymap-screen'), dialog = () => page.getByRole('dialog');
  const call = (method, ...args) => page.evaluate(async ({ method, args }) => (await import('/src/api')).api[method](...args), { method, args });
  const tab = async name => { await page.getByRole('combobox', { name: 'Ещё', exact: true }).click(); await page.getByRole('option', { name, exact: true }).click(); };
  const shot = async name => { await page.evaluate(() => document.fonts.ready); await page.mouse.move(1, 1); await page.screenshot({ path: path.join(output, `${name}.png`) }); };
  const boot = async (scenario = '', theme = 'light') => {
    await page.goto(`http://127.0.0.1:1421/${scenario ? '?keymap=' + scenario : ''}`);
    await page.evaluate(theme => { localStorage.clear(); localStorage.setItem('dx-theme', theme); localStorage.setItem('dx-effects', 'off'); localStorage.setItem('dx-ui-scale', '100'); }, theme);
    await page.reload(); await page.locator('.workspace-heading h1').waitFor();
    assert.equal(await page.evaluate(async () => (await import('/src/api')).apiMode), 'mock');
    await tab('Карта клавиш');
    if (scenario === 'legacy') await page.getByTestId('keymap-legacy').waitFor();
    else await page.waitForFunction(() => document.querySelector('.km-summary')?.textContent.includes('Видно'));
  };
  const drawer = async name => { await screen().getByRole('tab', { name: new RegExp('^' + name + ' ·') }).click(); };
  const key = code => screen().getByTestId('keymap-keyboard').locator(`[data-code="${code}"]`);
  const binding = id => screen().locator(`[data-binding-id="${id}"]`);
  const selectBinding = async id => { await page.evaluate(async id => { const {openKeyMap} = await import('/src/state/keymapNavigation'); openKeyMap(id); }, id); await binding(id).waitFor(); };
  const rebind = async id => { await selectBinding(id); await binding(id).getByRole('button', { name: 'Переназначить', exact: true }).click(); await dialog().getByTestId('keymap-plan').waitFor(); };
  const capture = async keyCode => { await dialog().locator('.km-capture').focus(); await page.keyboard.press(keyCode); await dialog().getByTestId('keymap-plan').waitFor(); };
  const save = async () => { await dialog().getByRole('button', { name: 'Сохранить', exact: true }).click(); await screen().locator('.km-toast').waitFor(); };
  const undo = async () => { await screen().locator('.km-toast').getByRole('button', { name: 'Отменить', exact: true }).click(); await page.waitForFunction(() => document.querySelector('.km-toast')?.textContent.includes('возвращена')); };
  const measure = async label => {
    const result = await page.evaluate(() => {
      const root = document.querySelector('.km-screen'), rect = root.getBoundingClientRect();
      const small = [...root.querySelectorAll('*')].filter(el => el.getClientRects().length && [...el.childNodes].some(n => n.nodeType === 3 && n.textContent.trim())).filter(el => parseFloat(getComputedStyle(el).fontSize) < 12).map(el => ({ text: el.textContent.slice(0, 60), px: getComputedStyle(el).fontSize }));
      return { width: rect.width, height: rect.height, overflow: document.documentElement.scrollWidth > innerWidth, minFontFailures: small, board: document.querySelector('.km-board').getBoundingClientRect().toJSON(), drawer: document.querySelector('.km-drawer-content').clientHeight, details: document.querySelector('.km-details').clientHeight };
    });
    assert(!result.overflow, label); assert.deepEqual(result.minFontFailures, [], label); assert(result.drawer > 80 && result.details > 200, label); layouts.push({ label, ...result });
  };
  try {
    await boot();
    const map = await call('getKeyMap');
    assert.equal(map.game.source, 'Skyrim - Interface.bsa'); assert.equal(map.game.custom, false);
    const game = map.bindings.filter(b => b.source === 'game'); assert.equal(game.length, 169); assert.equal(new Set(game.map(b => b.note)).size, 18);
    const mcm = map.bindings.filter(b => b.source === 'mcm-helper' || b.source === 'mcm-keybind'); assert.equal(mcm.length, 55); assert.equal(new Set(mcm.map(b => b.owner)).size, 10); assert.equal(mcm.filter(b => b.chords.length).length, 35);
    assert.equal(map.bindings.filter(b => b.file?.id === 'keymap-wheeler').length, 62);
    const curated = map.bindings.filter(b => b.source !== 'game' && b.chords.some(c => c.device !== 'gamepad'));
    assert.equal(curated.length + map.invisible[0].defaults.length, 79);
    assert.equal(await screen().getByTestId('keymap-keyboard').locator('.km-key').count(), 104);
    assert.equal(map.stats.conflicts, 2); assert.equal(map.stats.overlaps, 5); assert.equal(map.stats.invisibleMods, 34); assert.equal(map.stats.numpad, 8);
    assert.deepEqual(map.conflicts.filter(c => c.severity === 'conflict').map(c => [c.chord.code, c.bindings.length]), [[59,3],[60,2]]);
    assert(map.missingKeys.some(k => k.label === 'F16' && k.chord.code === 0x67)); assert.equal(map.possible.length, 3);
    assert(map.bindings.some(b => b.chords.some(c => c.mods.includes('ctrl') && c.mods.includes('shift') && c.code === 88)));
    const occupiedPlan = await call('planRebind','risa',{device:'keyboard',code:34,mods:[]});assert(occupiedPlan.newConflicts.some(c=>c.chord.code===34));assert(occupiedPlan.resolved.length>0);
    const freeTkl = await call('suggestFreeKeys','clutter',{tkl:true,limit:6});assert(freeTkl.every(c=>![69,71,72,73,74,75,76,77,78,79,80,81,82,83,156,181,55].includes(c.code)));
    assert(!JSON.stringify(map).includes('TrueAE')); assert(!process.env.USERNAME || !JSON.stringify(map).toLowerCase().includes(process.env.USERNAME.toLowerCase()));
    checks.push('fixture: 169 game events / 18 contexts, 10 MCM mods / 55 controls / 35 assigned, Wheeler 62 settings, 2 conflicts with 3/2 owners, 5 game overlaps, 34 invisible mods, 8 numpad bindings, F16, possible and modifier cases; synthetic paths');
    assert.equal(await key(59).getAttribute('data-state'), 'conflict'); assert.equal(await key(60).getAttribute('data-state'), 'conflict'); assert.equal(await key(5).getAttribute('data-state'), 'overlap'); assert.equal(await key(17).getAttribute('data-state'), 'game'); assert.equal(await key(34).getAttribute('data-state'), 'mod'); assert.equal(await key(78).getAttribute('data-state'), 'uncertain'); assert.equal(await key(64).getAttribute('data-state'), 'free');
    await key(59).hover(); await page.getByRole('tooltip').waitFor(); assert.match(await page.getByRole('tooltip').innerText(), /Risa.*SKSE Menu Framework.*SkyUI/s);
    await measure('light-full-1280'); await shot('01-light-full-1280');
    await key(18).click(); assert(await screen().locator('.km-context-group').count() >= 3); assert.match(await screen().locator('.km-details').innerText(), /в мире.*в колесе Wheeler.*в фоторежиме/s);
    await screen().getByRole('group', { name: 'Контекст', exact: true }).getByRole('button', { name: 'в колесе', exact: true }).click(); assert.equal(await key(18).getAttribute('data-state'), 'mod'); assert.doesNotMatch(await screen().locator('.km-details').innerText(), /Настройки → Управление/);
    await screen().getByRole('group', { name: 'Контекст', exact: true }).getByRole('button', { name: 'везде', exact: true }).click();
    await key(17).focus(); await page.keyboard.press('ArrowRight'); assert.equal(await page.locator(':focus').getAttribute('data-code'), '18'); await page.keyboard.press('Enter'); assert.equal(await key(18).getAttribute('aria-pressed'), 'true'); await page.keyboard.press('ArrowDown'); assert.equal(await page.locator(':focus').getAttribute('data-code'), '32');
    checks.push('tile states and complete hover tooltip; E shared by separate contexts without red; context filters; physical arrow navigation and Enter selection');
    // 39b: overlaps are not all «с игрой»; the header splits them; F13–F23 = 100–110 and F24 = 118.
    assert.match(await screen().locator('.km-summary').innerText(), /\(из тех, что DXMod видит\).*пересечений \d+ \(из них с игрой — \d+\)/s);
    assert.equal(await screen().locator('.km-color-legend').getByText('Пересечение', { exact: true }).count(), 1);
    assert.deepEqual(await page.evaluate(async () => { const k = await import('/src/components/keymapKeys.ts'); return [k.keyName(100), k.keyName(110), k.keyName(118), k.keyName(111)]; }), ['F13', 'F23', 'F24', 'Код 111']);
    await drawer('Пересечения'); assert.equal(await screen().locator('.km-drawer-row').count(), 5); assert.ok(await screen().locator('.km-overlap-chips em', { hasText: 'с игрой' }).count() >= 1);
    checks.push('39b: header «пересечений N (из них с игрой — M)» and «из тех, что DXMod видит»; legend «Пересечение»; tab «Пересечения» with «с игрой» chips; F13–F23 / F24 labels'); await screen().locator('.km-drawer-row').filter({hasText:'Wheeler'}).getByRole('button').first().click(); assert.equal(await key(5).getAttribute('aria-pressed'), 'true'); await shot('02-overlaps');
    await drawer('Нет на этой клавиатуре'); await screen().locator('.km-drawer-row').filter({hasText:'F16'}).getByRole('button').click(); assert.match(await binding('ied').innerText(), /F16.*0x67.*такой клавиши на обычной/s);
    const beforeTkl = await key(17).boundingBox(); await screen().getByRole('checkbox', { name: 'Без нумпада', exact: true }).check(); assert.equal(await key(82).count(), 0); const afterTkl = await key(17).boundingBox(); assert.deepEqual(beforeTkl, afterTkl); assert.equal(await screen().locator('.km-drawer-row').count(), map.missingKeys.length + 8);
    await screen().getByRole('group',{name:'Легенда клавиш'}).getByRole('button',{name:'RU',exact:true}).click(); assert.equal(await key(16).locator('span').innerText(),'Й'); assert.equal(await key(17).locator('span').innerText(),'Ц'); await shot('03-light-tkl-ru-1280');
    await page.reload(); await page.locator('.workspace-heading h1').waitFor(); await tab('Карта клавиш'); await screen().locator('.km-summary').getByText(/Видно/).waitFor(); assert(await screen().getByRole('checkbox',{name:'Без нумпада'}).isChecked()); assert.equal(await key(16).locator('span').innerText(),'Й');
    await screen().getByRole('checkbox',{name:'Без нумпада'}).uncheck(); await screen().getByRole('group',{name:'Легенда клавиш'}).getByRole('button',{name:'обе',exact:true}).click();
    checks.push('five overlap rows select keys; F16 detail; TKL lists exactly eight additional bindings, keeps W bounds identical, RU physical legends and preferences survive reload');
    await drawer('В сейвах'); assert.equal(await screen().locator('.km-save-row').count(), 34); assert.match(await screen().locator('.km-drawer-content').innerText(), /OStim Standalone.*MCM → OStim Standalone.*Fill Her Up.*MCM → Fill Her Up/s); await screen().locator('.km-save-row').filter({has:page.locator('strong',{hasText:'OStim Standalone'})}).getByRole('button').filter({hasText:'Ускорить'}).click(); assert.match(await binding('save-ostim-1').innerText(), /в сейве.*по умолчанию.*MCM → OStim Standalone/s); assert.equal(await binding('save-ostim-1').getByRole('button',{name:'Переназначить',exact:true}).count(),0); await shot('04-save-held');
    await selectBinding('json-0'); assert.match(await binding('json-0').innerText(), /в файле JSON/); await selectBinding('skse-14'); assert.match(await binding('skse-14').innerText(), /выключена.*bManualEnabled/s); await selectBinding('framework'); assert.match(await binding('framework').innerText(), /переписывается игрой/);
    await screen().getByRole('textbox',{name:'клавиша, мод или действие'}).fill('Wheeler'); assert((await screen().locator('.km-search-results button').count())>10); await screen().getByRole('textbox',{name:'клавиша, мод или действие'}).fill('несуществующее-действие'); assert.match(await screen().locator('.km-search-results').innerText(), /не найдено/); await screen().getByRole('textbox',{name:'клавиша, мод или действие'}).fill('');
    checks.push('34 named save-held mods and in-game MCM guidance, dashed defaults read-only; JSON refusal, inactive reason and rewritten badge; search and empty state');
    await drawer('Конфликты'); await screen().locator('.km-drawer-row').first().getByRole('button',{name:'Это задумано',exact:true}).click(); await page.waitForFunction(()=>document.querySelector('.km-summary')?.textContent.includes('конфликтов 1')); assert.notEqual(await key(59).getAttribute('data-state'),'conflict'); await screen().locator('.km-drawer-row').first().getByRole('button',{name:'Снова показывать',exact:true}).click();
    await drawer('Возможно, клавиши'); assert.equal(await key(256).count(),0); const clock=screen().locator('.km-possible-row').filter({hasText:'By Time A Clock HUD'}); await clock.getByRole('button',{name:'Это клавиша (DirectX)',exact:true}).click(); await page.waitForFunction(async()=>{const {api}=await import('/src/api');return(await api.getKeyMap()).possible.length===2;});
    const camera=screen().locator('.km-possible-row').filter({hasText:'Improved Camera'}); await camera.getByRole('button',{name:'Это клавиша (Windows)',exact:true}).click(); await page.waitForFunction(async()=>{const {api}=await import('/src/api');return(await api.getKeyMap()).bindings.some(b=>b.id==='possible-camera'&&b.chords[0]?.code===68);}); assert.equal(await key(68).getAttribute('data-state'),'mod');
    await screen().locator('.km-possible-row').getByRole('button',{name:'Это не клавиша',exact:true}).click(); await screen().getByRole('tab',{name:'Возможно, клавиши · 0',exact:true}).waitFor();
    checks.push('ignore and restore conflict via API; candidates excluded until confirmed; DirectX mouse 256, Windows F10, reject non-key and zero-candidate state');
    await screen().getByRole('tab',{name:'Мышь',exact:true}).click(); assert.equal(await screen().getByTestId('keymap-mouse').locator('.km-key').count(),10); await screen().getByTestId('keymap-mouse').locator('[data-code="256"]').click(); assert.match(await screen().locator('.km-details').innerText(),/By Time A Clock HUD/); await shot('05-mouse');
    await screen().getByRole('tab',{name:'Геймпад',exact:true}).click(); assert.equal(await screen().getByTestId('keymap-gamepad').locator('.km-key').count(),16); await screen().getByTestId('keymap-gamepad').locator('[data-code="274"]').click(); assert.match(await screen().locator('.km-details').innerText(),/Dynamic Activation Key/); await shot('06-gamepad');
    checks.push('mouse silhouette with all ten SKSE codes and confirmed LMB binding; Xbox silhouette with all sixteen SKSE codes and DAK LB');
    await boot(); const original = (await call('getKeyMap')).bindings.find(b=>b.id==='risa'), originalIni=await call('getIniFile',original.file.id);
    await rebind('risa'); await capture('F6'); assert.match(await dialog().getByTestId('keymap-plan').innerText(),/F1 → F6.*59 → 64/s); assert.match(await dialog().innerText(),/Вступит в силу при следующем запуске игры/); assert((await dialog().locator('.km-suggestions button').count())>0); await shot('07-rebind-plan-light'); await save(); assert.equal((await call('getKeyMap')).bindings.find(b=>b.id==='risa').chords[0].code,64); assert.match(await screen().locator('.km-toast').innerText(),/Машина времени.*Отменить.*Открыть в «INI»/s);
    const events = await call('listTimeline',{limit:30,before:null}); assert(events.some(e=>e.kind==='ini'&&e.title.includes('Клавиша')&&e.fileEdits.some(f=>f.path===original.file.path)));
    await undo(); assert.equal((await call('getIniFile',original.file.id)).sha256,originalIni.sha256);
    await rebind('risa'); await dialog().locator('.km-capture').focus(); await page.evaluate(()=>{document.querySelector('.km-capture').dispatchEvent(new KeyboardEvent('keydown',{bubbles:true,code:'KeyQ',key:'й'}));}); await page.waitForFunction(()=>document.querySelector('.km-plan h3')?.textContent==='F1 → Q');
    await dialog().getByRole('checkbox',{name:'Ctrl',exact:true}).check(); await dialog().getByRole('checkbox',{name:'Shift',exact:true}).check(); await page.waitForFunction(()=>document.querySelector('.km-plan h3')?.textContent.includes('Ctrl+Shift+Q')); await save(); assert.deepEqual((await call('getKeyMap')).bindings.find(b=>b.id==='risa').chords[0],{device:'keyboard',code:16,mods:['ctrl','shift']}); await undo(); assert.equal((await call('getIniFile',original.file.id)).sha256,originalIni.sha256);
    checks.push('capture F6; file/line/raw plan, conflict resolution, free suggestions, save as INI event, toast links and byte-exact undo; Russian event.key with KeyQ captures physical Q; supported modifiers persist and undo');
    await rebind('risa'); await dialog().getByTestId('keymap-picker').locator('[data-code="183"]').click(); await page.waitForFunction(()=>document.querySelector('.km-plan h3')?.textContent.endsWith('PrtSc')); await dialog().getByTestId('keymap-picker').locator('[data-code="197"]').click(); await page.waitForFunction(()=>document.querySelector('.km-plan h3')?.textContent.endsWith('Pause')); await dialog().getByTestId('keymap-picker').locator('[data-code="219"]').click(); await page.waitForFunction(()=>document.querySelector('.km-plan h3')?.textContent.endsWith('Win')); await page.keyboard.press('Escape'); await dialog().waitFor({state:'hidden'});
    await selectBinding('risa'); await binding('risa').getByRole('button',{name:'Снять',exact:true}).click(); await dialog().getByTestId('keymap-plan').waitFor(); assert.match(await dialog().getByTestId('keymap-plan').innerText(),/не назначена/); await save(); assert.equal((await call('getKeyMap')).bindings.find(b=>b.id==='risa').chords.length,0); await undo();
    await rebind('framework'); assert.equal(await dialog().getByRole('checkbox',{name:'Ctrl',exact:true}).count(),0); await capture('F7'); await save(); assert.equal((await call('getIniFile','keymap-framework')).entries[0].value,'F7'); await undo();
    await rebind('ied');await capture('F6');await save();assert.equal((await call('getIniFile','keymap-ied')).entries[0].value,'0x40');await undo();assert.equal((await call('getIniFile','keymap-ied')).entries[0].value,'0x67');
    await rebind('crashlogger');await capture('Control+Shift+F6');await save();assert.equal((await call('getIniFile','keymap-crashlogger')).entries[0].value,'17, 16, 117');await undo();
    checks.push('PrintScreen, Pause and Win via clicks; Escape closes; unbind plan and undo; unsupported modifier toggles absent; name, hex and Windows VK-list notation preserved across save/undo');
    await selectBinding('risa'); await binding('risa').getByRole('button',{name:'Открыть в «INI»',exact:true}).click(); await page.locator('.ini-key[data-key="HotkeyDIK"]').waitFor(); await page.locator('.ini-key[data-key="HotkeyDIK"]').getByRole('button',{name:'Открыть на карте клавиш',exact:true}).click(); await binding('risa').waitFor();
    await binding('risa').getByRole('button',{name:'Показать файл',exact:true}).click(); await page.locator('.vdata-screen').waitFor(); await tab('Карта клавиш'); await screen().waitFor();
    await page.getByRole('button',{name:'Фишки DXMod',exact:true}).click(); const card=page.locator('.feature-card').filter({hasText:'Карта клавиш'}); assert.equal(await card.locator('.soon-mark').innerText(),'v1 · демо'); assert.match(await card.innerText(),/Все клавиши, которые DXMod видит/); await card.getByRole('button',{name:/Открыть карту клавиш/}).click(); await screen().waitFor();
    checks.push('exact INI file/key navigation in both directions, show file in Data, feature card opens map and retains soon badge, More entry');
    await boot('changed'); await rebind('risa'); await capture('F6'); await dialog().getByRole('button',{name:'Сохранить',exact:true}).click(); await dialog().getByRole('alert').getByText(/INI_CHANGED/).waitFor(); assert(await dialog().getByRole('button',{name:'Сохранить',exact:true}).isDisabled()); assert.equal((await call('getKeyMap')).bindings.find(b=>b.id==='risa').chords[0].code,65); await shot('08-ini-changed'); await dialog().getByRole('button',{name:'Проверить новый план',exact:true}).click(); await dialog().getByTestId('keymap-plan').waitFor(); assert.match(await dialog().getByTestId('keymap-plan').innerText(),/F7 → F6.*65 → 64/s); await save(); assert.equal((await call('getKeyMap')).bindings.find(b=>b.id==='risa').chords[0].code,64); await undo(); assert.equal((await call('getKeyMap')).bindings.find(b=>b.id==='risa').chords[0].code,65);
    checks.push('INI_CHANGED preserves intervening edit, disables save until explicit fresh plan, fresh hash saves and undo returns intervening value');
    await boot();
    const adapter=await page.evaluate(async()=>{
      const {tauri}=await import('/src/api/tauri'); const original=window.__TAURI_INTERNALS__,events=window.__TAURI_EVENT_PLUGIN_INTERNALS__; const calls=[],callbacks=new Map();let n=0;
      window.__TAURI_INTERNALS__={transformCallback:cb=>{callbacks.set(++n,cb);return n;},invoke:async(cmd,args)=>{calls.push({cmd,args});return cmd==='get_key_map'?{generation:7,bindings:[]}:cmd==='plugin:event|listen'?1:{};}};
      window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
      try{
        const c={device:'keyboard',code:64,mods:[]};await tauri.getKeyMap();await tauri.planRebind('b',c);await tauri.rebindKey('b',c,'sha');await tauri.suggestFreeKeys('b',{tkl:true,limit:5});await tauri.setKeyConflictIgnored('c',true);await tauri.confirmPossibleKey('b','vk');
        const snapshots=[];const off=tauri.onKeyMap(m=>snapshots.push(m.generation));await new Promise(r=>setTimeout(r,10));[...callbacks.values()][0]({payload:{generation:8}});off();await new Promise(r=>setTimeout(r,10));
        window.__TAURI_INTERNALS__.invoke=async cmd=>{throw `Command ${cmd} not found`;};const legacy=await tauri.getKeyMap();const messages=[];for(const f of[()=>tauri.planRebind('b',null),()=>tauri.rebindKey('b',null,'sha'),()=>tauri.suggestFreeKeys('b',{tkl:true,limit:5}),()=>tauri.setKeyConflictIgnored('c',true),()=>tauri.confirmPossibleKey('b',null)])try{await f();}catch(e){messages.push(e.message);}
        window.__TAURI_INTERNALS__.invoke=async()=>{throw 'INI_CHANGED: test';};let changed='';try{await tauri.rebindKey('b',c,'sha');}catch(e){changed=e.message;}
        window.__TAURI_INTERNALS__.invoke=async()=>{throw 'Доступ запрещён';};let real='';try{await tauri.getKeyMap();}catch(e){real=e.message;}
        return {calls,snapshots,legacy,messages,changed,real};
      }finally{if(original)window.__TAURI_INTERNALS__=original;else delete window.__TAURI_INTERNALS__;if(events)window.__TAURI_EVENT_PLUGIN_INTERNALS__=events;else delete window.__TAURI_EVENT_PLUGIN_INTERNALS__;}
    });
    assert.deepEqual(adapter.calls.slice(0,6).map(c=>c.cmd),['get_key_map','plan_rebind','rebind_key','suggest_free_keys','set_key_conflict_ignored','confirm_possible_key']); assert.deepEqual(adapter.calls[1].args,{bindingId:'b',chord:{device:'keyboard',code:64,mods:[]}});assert.deepEqual(adapter.calls[2].args,{bindingId:'b',chord:{device:'keyboard',code:64,mods:[]},sha256:'sha'});assert.deepEqual(adapter.calls[3].args,{bindingId:'b',opts:{tkl:true,limit:5}});assert.deepEqual(adapter.calls[4].args,{conflictId:'c',ignored:true});assert.deepEqual(adapter.calls[5].args,{bindingId:'b',codeSystem:'vk'});assert.deepEqual(adapter.snapshots,[7,8]);assert.equal(adapter.calls.filter(c=>c.cmd==='get_key_map').length,2);assert.equal(adapter.calls.find(c=>c.cmd==='plugin:event|listen').args.event,'keymap');assert(adapter.calls.some(c=>c.cmd==='plugin:event|unlisten'));assert.equal(adapter.legacy.generation,-1);assert.equal(adapter.messages.length,5);assert(adapter.messages.every(m=>m.startsWith('Старое ядро:')));assert.equal(adapter.changed,'INI_CHANGED: test');assert.equal(adapter.real,'Доступ запрещён');
    await boot('legacy'); assert.match(await page.getByTestId('keymap-legacy').innerText(),/Старое ядро.*Файлы не изменялись/s); await shot('09-old-core');
    checks.push('all six Tauri commands / exact arguments; keymap event initial get once, pushed event and unsubscribe; missing-command fallback for every method, genuine errors and INI_CHANGED preserved; legacy UI');
    await boot();
    await page.getByRole('button',{name:'Моды',exact:true}).click();
    await page.evaluate(()=>{localStorage.setItem('dx-keymap-layout','invalid');localStorage.setItem('dx-keymap-legend','invalid');});
    await tab('Карта клавиш');await screen().waitFor();assert(!(await screen().getByRole('checkbox',{name:'Без нумпада'}).isChecked()));assert.equal(await screen().getByRole('group',{name:'Легенда клавиш'}).getByRole('button',{name:'обе',exact:true}).getAttribute('aria-pressed'),'true');
    await page.getByRole('button',{name:'Моды',exact:true}).click();
    await page.evaluate(()=>{window.qaStorageGet=Storage.prototype.getItem;window.qaStorageSet=Storage.prototype.setItem;Storage.prototype.getItem=function(k){if(k.startsWith('dx-keymap-'))throw new DOMException('blocked','SecurityError');return window.qaStorageGet.call(this,k);};Storage.prototype.setItem=function(k,v){if(k.startsWith('dx-keymap-'))throw new DOMException('blocked','SecurityError');return window.qaStorageSet.call(this,k,v);};});
    await tab('Карта клавиш');await screen().waitFor();await screen().getByRole('checkbox',{name:'Без нумпада'}).check();assert.equal(await key(82).count(),0);await screen().getByRole('group',{name:'Легенда клавиш'}).getByRole('button',{name:'RU',exact:true}).click();assert.equal(await key(16).locator('span').innerText(),'Й');
    await page.evaluate(()=>{Storage.prototype.getItem=window.qaStorageGet;Storage.prototype.setItem=window.qaStorageSet;delete window.qaStorageGet;delete window.qaStorageSet;});
    checks.push('invalid local preferences use full/both defaults; blocked localStorage reads/writes do not break the map or preference toggles');
    for(const theme of ['light','dark']) {
      await boot('',theme); await measure(`${theme}-1280`); await shot(`10-${theme}-full-1280`);
      await screen().getByRole('checkbox',{name:'Без нумпада'}).check(); await screen().getByRole('group',{name:'Легенда клавиш'}).getByRole('button',{name:'RU',exact:true}).click(); await drawer('Нет на этой клавиатуре'); await shot(`11-${theme}-tkl-ru-1280`);
      await rebind('risa'); await capture('F6'); await shot(`12-${theme}-rebind-1280`); await dialog().getByRole('button',{name:'Отмена',exact:true}).click();
    }
    await screen().getByRole('checkbox',{name:'Без нумпада'}).uncheck();
    const timing=await page.evaluate(async()=>{const times=[];let last=performance.now();const keys=[...document.querySelectorAll('.km-board .km-key')];for(let i=0;i<120;i++)await new Promise(resolve=>requestAnimationFrame(now=>{times.push(now-last);last=now;keys[i%keys.length].focus();resolve();}));return{meanMs:times.reduce((a,b)=>a+b,0)/times.length,p95Ms:times.sort((a,b)=>a-b)[114],tiles:keys.length};});layouts.push({label:'keyboard-frame-timing',...timing});assert.equal(timing.tiles,104);assert(timing.meanMs<18,JSON.stringify(timing));assert(timing.p95Ms<20,JSON.stringify(timing));
    assert.deepEqual(errors,[]);checks.push('1280 light/dark full/TKL/RU/dialog screenshots, all text >=12px, no horizontal overflow, fixed keyboard positions and useful scroll areas; near-60fps keyboard navigation with all tiles; zero console/page errors');
    if(fs.existsSync(path.join(output,'FAILURE.png'))) fs.unlinkSync(path.join(output,'FAILURE.png'));
    fs.writeFileSync(path.join(output,'report.json'),JSON.stringify({ok:true,checks,layouts,consoleErrors:errors},null,2));console.log(JSON.stringify({ok:true,checks:checks.length,consoleErrors:errors,output},null,2));
  }catch(e){await shot('FAILURE');fs.writeFileSync(path.join(output,'report.json'),JSON.stringify({ok:false,error:e.stack,checks,layouts,consoleErrors:errors},null,2));throw e;}
  finally{await browser.close();}
})().catch(e=>{console.error(e);process.exitCode=1;});
