import type { DxApi, IniEdit, KeyBinding, KeyChord, KeyConflict, KeyContext, KeyMap, KeyModifier } from './contract';
import { chordName, contextsOverlap, keyboard, keysFor, keyName, numpadCodes, sameChord, vkToDik } from '../components/keymapKeys';
import { keymapUnavailable, unavailableKeyMap } from './keymapCompat';

const copy = <T,>(v:T):T => structuredClone(v);
const chord = (code:number, mods:KeyModifier[]=[]):KeyChord => ({ device:code<256?'keyboard':code<266?'mouse':'gamepad',code,mods });
const file = (id:string, owner:string, name:string, mcm=false) => ({id:`keymap-${id}`,path:`D:\\DXMod-Demo\\mods\\${owner}\\${mcm?'MCM\\Settings':'SKSE\\Plugins'}\\${name}`,relPath:`${mcm?'MCM\\Settings':'SKSE\\Plugins'}\\${name}`,line:2,sha256:'fixture'});
const binding = (id:string,owner:string,action:string,code:number|null,extra:Partial<KeyBinding>={}):KeyBinding => ({ id,owner,modId:42,action,setting:`[General] ${id}`,source:'skse-ini',reliability:'schema',file:file(id,owner,`${owner.replace(/[^\w-]/g,'')}.ini`),raw:code===null?'0':String(code),codeSystem:'dik',chords:code===null?[]:[chord(code)],trigger:'press',contexts:['gameplay'],active:true,inactiveReason:null,editable:true,readOnlyReason:null,rewrittenByGame:false,overriddenCopies:[],ignoresConflicts:false,note:null,...extra });

/** Synthetic values with the design note's real cases. No paths from the owner's build. */
export function keymapFixture(profile='Демо'):KeyMap {
  const bindings:KeyBinding[]=[];
  const add=(id:string,owner:string,action:string,code:number|null,extra:Partial<KeyBinding>={}) => {const b=binding(id,owner,action,code,extra);bindings.push(b);return b;};
  const gameMain:[string,string,number|null][]=[['Forward','Вперёд',17],['Back','Назад',31],['Strafe Left','Влево',30],['Strafe Right','Вправо',32],['Activate','Действие',18],['Ready Weapon','Достать оружие',19],['Tween Menu','Меню персонажа',15],['Toggle POV','Вид от первого / третьего лица',33],['Jump','Прыжок',57],['Sprint','Рывок',56],['Shout','Крик',44],['Sneak','Скрытность',29],['Run','Бег',42],['Always Run','Всегда бежать',58],['Auto-Move','Автобег',46],['Favorites','Избранное',16],...Array.from({length:8},(_,i):[string,string,number]=>[`Hotkey${i+1}`,`Горячая клавиша ${i+1}`,i+2]),['Quicksave','Быстрое сохранение',63],['Quickload','Быстрая загрузка',67],['Wait','Ожидание',20],['Journal','Журнал',36],['Pause','Пауза',1],['Screenshot','Снимок экрана',183],['Console','Консоль',41],['CameraPath','Путь камеры',88],['Inventory','Предметы',23],['Magic','Магия',25],['Stats','Навыки',53],['Map','Карта',50],['Right Attack/Block','Правая атака / блок',256],['Left Attack/Block','Левая атака / блок',257],['Zoom In','Приблизить камеру',264],['Zoom Out','Отдалить камеру',265],['Toggle Walk','Переключить ходьбу',null],['Grab','Удерживать предмет',null],['Kinect','Голосовое управление',null]];
  const gameContexts:[string,KeyContext,string[]][]=[
    ['Main Gameplay','gameplay',gameMain.map(e=>e[0])],
    ['Menu Mode','menu',['Accept','Cancel','Up','Down','Left','Right']],
    ['Console','console',['PickPrevious','PickNext','PageUp','PageDown','PreviousFocus','NextFocus','HistoryUp','HistoryDown']],
    ['Item Menus','menu',['Accept','Cancel','Equip','Unequip','Charge','Search']],
    ['Inventory','inventory',['Favorite','Drop','Sort']],['Debug Text','other',['Debug Text']],
    ['Favorites menu','favorites',['Accept','Cancel','Up','Down','ToggleFavorite']],
    ['Map Menu','map',['Forward','Back','Left','Right','Zoom In','Zoom Out','Local Map','World Map','Place Marker','Remove Marker','Fast Travel','Journal','Current Location','Mouse Move','Accept','Cancel']],
    ['Stats','menu',['Up','Down','Cancel']],['Cursor','menu',['Click','Move','Cancel']],['Book','menu',['Next Page','Previous Page']],
    ['Debug overlay','other',['Toggle','Accept','Cancel','Up','Down','Left','Right','PageUp','PageDown','Home','End','Insert','Delete','Previous','Next','Select','Deselect','Focus','PreviousFocus','ToggleMenu','ToggleText','ToggleGraph','ToggleCamera','Freeze','Step','Reset','Copy','Paste']],
    ['Journal','menu',['Accept','Cancel','PreviousTab','NextTab']],['TFC mode','photo',['Forward','Back']],['Debug Map Menu','other',['Up','Down','Cancel']],['Lockpicking','menu',['RotatePick','RotateLock','Cancel']],
    ['Creations Menu','menu',['Accept','Cancel','Up','Down','Left','Right','Search','Download','Delete','Enable','Disable','LoadOrder','Details','Favorite','Report','Back','Next','Previous','Home','End','Refresh','Account']],
    ['Favor','dialogue',['Accept','Cancel','Up','Down','Left','Right','Command','Exit','Activate','Wait','Follow']],
  ];
  gameContexts.forEach(([label,context,events],ci)=>events.forEach((event,i)=>{
    const main=ci===0?gameMain[i]:null;
    const code=main?.[2]??(ci===0?null:([28,1,200,208,203,205][i%6]));
    const b=add(`g|${label}|${event}`,'Игра',`${main?.[1]??event} (${event})`,code,{source:'game',reliability:'exact',codeSystem:'game',setting:event,editable:false,readOnlyReason:'Меняется в игре: Настройки → Управление',file:{id:null,path:'Skyrim - Interface.bsa',relPath:'Interface\\Controls\\PC\\controlmap.txt',line:i+1,sha256:''},contexts:[context],modId:null,note:`Контекст игры: ${label}`});
    if(ci===0 && event.startsWith('Hotkey')) b.chords.push(chord([79,80,81,75,76,77,71,72][Number(event.slice(6))-1]));
    if(ci===0 && event==='Jump') b.chords.push(chord(276));
    if(ci===0 && event==='Activate') b.chords.push(chord(278));
    if(ci===0 && event==='Console') b.chords.push(chord(148));
    if(event==='PreviousFocus') b.chords=[chord(15,['shift'])];
  }));
  add('risa','Risa’s All In One Menu','Открыть меню',59,{setting:'[General] HotkeyDIK',file:file('risa','Risa Menu','RisaAllInOneMenu.ini')});
  add('framework','SKSE Menu Framework','Открыть меню',59,{setting:'[General] ToggleKey',raw:'F1',codeSystem:'name',rewrittenByGame:true});
  add('flicker','Native Mesh Light Flicker Fix','Переключить освещение',60,{raw:'F2',codeSystem:'name',setting:'[General] ToggleKey'});
  const wheeler=file('wheeler','Wheeler','Controls.ini');
  const wheelActions:[string,string,number,KeyContext][]=[['toggleWheel','Открыть колесо',34,'gameplay'],['activatePrimary','Основное действие',256,'wheel'],['activateSecondary','Второе действие',257,'wheel'],['nextWheel','Следующее колесо',264,'wheel'],['previousWheel','Предыдущее колесо',265,'wheel'],['addWheel','Добавить колесо',18,'wheel'],['deleteWheel','Удалить колесо',16,'wheel'],['nextItem','Следующий предмет',32,'wheel'],['previousItem','Предыдущий предмет',30,'wheel'],['editWheel','Изменить колесо',19,'wheel'],['closeWheel','Закрыть колесо',15,'wheel'],['moveUp','Переместить вверх',200,'wheel'],['moveDown','Переместить вниз',208,'wheel'],['duplicateWheel','Дублировать колесо',35,'wheel']];
  wheelActions.forEach(([id,title,code,context])=>add(`wheeler-${id}`,'Wheeler',title,code,{file:wheeler,setting:`[InputBindings.MKB] ${id}`,contexts:[context],overriddenCopies:['Wheeler - Refined'],note:'62 настройки в Controls.ini: клавиши, модификаторы и геймпад.'}));
  add('ammo','Wheeler','Открыть колесо боеприпасов',5,{file:{...file('ammo','Wheeler','AmmoWheel.ini'),path:'D:\\DXMod-Demo\\overwrite\\SKSE\\Plugins\\Wheeler\\AmmoWheel.ini'},setting:'[General] ToggleKeyMKB',note:'Действующая копия: Overwrite.'});
  add('clutter','Clutter Settler','Уложить предметы',79,{setting:'[General] SettleKey'});
  add('dodge','TK Dodge RE','Уворот',56,{setting:'[General] DodgeHotkey'});
  add('oii','Oblivion Interaction Icons','Удерживать для действия с предметом',42,{trigger:'modifier'});
  add('ied','Immersive Equipment Displays','Открыть меню IED',103,{raw:'0x67',codeSystem:'combo',setting:'[UI] ToggleKeys',note:'F16 — такой клавиши на обычной клавиатуре нет: мод открывается только через другое меню (или клавиша выключена так нарочно).'});
  add('crashlogger','Crash Logger','Дамп потоков',88,{raw:'17, 16, 123',codeSystem:'list',chords:[chord(88,['ctrl','shift'])],contexts:['global'],rewrittenByGame:true,setting:'[Debug] Thread Dump Hotkey'});
  const skseExtras:[string,string,number,KeyContext][]=[['Open Animation Replacer','Открыть меню OAR',39,'gameplay'],['Simple Dual Sheath','Переключить щит',47,'gameplay'],['SSE Display Tweaks','Переключить экран',210,'gameplay'],['dMenu','Открыть dMenu',201,'gameplay'],['MCM Unlocked','Переименовать',257,'mcm'],['Console++','Дополнить команду',15,'console'],['Torch NG','Бросить факел',22,'gameplay'],['Unsearched Corpses Indicator','Показать непроверенные тела',38,'gameplay'],['Sleep In Bed','Спать',20,'furniture'],['Recoiling Buns','Тест физики',197,'gameplay'],['Portal Lights','Показать источники света',66,'gameplay'],['RaZkolbaS','Открыть оверлей',207,'gameplay'],['Vel’dun Widgets','Открыть виджеты',211,'gameplay'],['Skyrim Souls RE','Предыдущая вкладка',274,'menu'],['FP Camera Settle','Наклон влево',18,'gameplay'],['Faster Objects','Отладка объектов',14,'console'],['Accurate Penetration','Отладка в консоли',60,'console'],['Accurate Penetration','Сброс отладки',63,'console'],['Accurate Penetration','Назад',14,'console'],['Skyrim Souls RE','Следующая вкладка',275,'menu'],['SSE Display Tweaks','Показать OSD',68,'gameplay']];
  skseExtras.forEach(([owner,action,code,ctx],i)=>add(`skse-${i}`,owner,action,code,{contexts:[ctx],chords:[chord(i===15?211:code,i===0||i===1?['shift']:[])],active:i!==14&&i!==20,inactiveReason:i===14?'[Lean] bManualEnabled = false':i===20?'[OSD] Enable = false':null,...(i===1?{codeSystem:'combo',raw:'0x2A+0x2F'}:{}),...(i===15?{raw:'211'}:{}),...(i===16||i===17||i===18?{source:'toml',editable:false,readOnlyReason:'DXMod показывает эту клавишу, но не меняет: мод хранит её в файле TOML. Переназначьте её в настройках мода.',file:file('accurate','Accurate Penetration','accurate-penetration.toml')}:{}),...(i===8?{raw:'-1',note:'Используется клавиша «Ожидание» из управления игры.'}:{}),...(i===4?{raw:'1',codeSystem:'mouse-index'}:{})}));
  const jsonKeys:[string,string,number,KeyContext][]=[['SmoothCam','Сменить плечо',48,'gameplay'],['SmoothCam','Группа смещения',82,'gameplay'],['OUninvited','Открыть меню',24,'gameplay'],['OUninvited','Включить приглашения',49,'gameplay'],['OUninvited','Скрыть приглашение',21,'gameplay'],['Improved Camera','Свободная камера',45,'photo']];
  jsonKeys.forEach(([owner,action,code,ctx],i)=>add(`json-${i}`,owner,action,code,{source:'json',file:file(`json-${i}`,owner,`${owner}.json`),contexts:[ctx],editable:false,readOnlyReason:'DXMod показывает эту клавишу, но не меняет: мод хранит её в файле JSON. Переназначьте её в настройках мода.'}));
  const mcmOwners=['SkyUI','PhotoMode','Better Third Person Selection','Valhalla Combat','True Directional Movement','Dynamic Activation Key','Helmet Toggle 2','QuickLoot RE','TrueHUD','Precision'];
  const mcmBound:[number,string,number,KeyContext][]=[
    [0,'Группа избранного 1',59,'gameplay'],[0,'Группа избранного 2',60,'gameplay'],[0,'Группа избранного 3',61,'gameplay'],[0,'Группа избранного 4',62,'gameplay'],[0,'Поиск',33,'inventory'],[0,'Добавить в группу',19,'favorites'],[0,'Сменить группу',15,'favorites'],[0,'Следующее избранное',32,'favorites'],
    [1,'Движение вверх',18,'photo'],[1,'Движение вниз',16,'photo'],[1,'Поворот камеры',19,'photo'],[1,'Время суток',20,'photo'],[1,'Фокус',33,'photo'],[1,'Скрыть интерфейс',35,'photo'],
    [2,'Удерживать для выбора',42,'gameplay'],[3,'Блок',47,'gameplay'],[4,'Захват цели',258,'gameplay'],[5,'Альтернативное действие',273,'gameplay'],[6,'Снять / надеть шлем',35,'gameplay'],[7,'Взять предмет',18,'inventory'],[8,'Открыть настройки',199,'mcm'],[9,'Настройки попаданий',209,'mcm'],[0,'Избранное: вверх',200,'favorites'],[0,'Избранное: вниз',208,'favorites'],[1,'Снимок',183,'photo']];
  // DAK's active value is LB (274); use its keyboard alternative as a separate control.
  mcmBound[17]=[5,'Альтернативное действие',22,'menu'];
  mcmBound[22][3]='mcm'; mcmBound[23][3]='mcm';
  mcmBound.forEach(([oi,action,code,ctx],i)=>add(`mcm-${i}`,mcmOwners[oi],action,code,{file:file(`mcm-${oi}`,mcmOwners[oi],`${mcmOwners[oi].replace(/ /g,'')}.ini`,true),source:i===18?'mcm-keybind':'mcm-helper',reliability:'exact',setting:i<4?`[Controls] iFavoriteGroupUseHotkey${i+1}`:i===15?'[General] iAltBlockKey':i===16?'[Controls] uTargetLockKey':`[Controls] iKey${i}`,contexts:[ctx],trigger:i===14?'modifier':'press',ignoresConflicts:i<20,note:i===18?'Горячие клавиши MCM Helper всех модов хранятся в одном файле, и его копию привёз мод «Helmet Toggle 2». Обновление этого мода сбросит ваши горячие клавиши MCM Helper.':i===0?'Срабатывает, только когда в группе есть предметы.':null,...(i===18?{file:file('keybinds','Helmet Toggle 2','keybinds.json',true),editable:false,readOnlyReason:'Горячие клавиши MCM Helper (keybinds.json) DXMod показывает, но не меняет — переназначьте их в MCM мода.'}:{})}));
  for(let i=0;i<10;i++) add(`mcm-pad-${i}`,mcmOwners[i],i===5?'Альтернативное действие (геймпад)':'Геймпад: действие',266+i,{source:'mcm-helper',reliability:'exact',file:file(`mcm-${i}`,mcmOwners[i],`${mcmOwners[i].replace(/ /g,'')}.ini`,true),setting:i===5?'[General] iHotkey':`[Controls] iPadKey${i}`,contexts:[i===5?'gameplay':i>=8?'favorites':'menu'],ignoresConflicts:true,...(i===5?{chords:[chord(274)],raw:'274'}:{})});
  for(let i=0;i<20;i++) add(`mcm-unbound-${i}`,mcmOwners[i%10],`Дополнительное действие ${i+1}`,null,{source:'mcm-helper',reliability:'exact',file:file(`mcm-${i%10}`,mcmOwners[i%10],`${mcmOwners[i%10].replace(/ /g,'')}.ini`,true),setting:`[Controls] iExtraKey${i}`,raw:'-1'});
  for(let i=0;i<20;i++) add(`skse-pad-${i}`,i<16?'Wheeler':['dMenu','TKDA','PhotoMode','SKSE Menu Framework'][i-16],'Геймпад: '+(i<16?['Открыть колесо','Выбрать предмет','Следующее колесо','Предыдущее колесо'][i%4]:'Открыть меню'),266+i%16,{file:i<16?wheeler:file(`pad-${i}`,'SKSE Plugin',`Pad${i}.ini`),setting:`[InputBindings.Gamepad] action${i}`,contexts:[i<16?'wheel':'photo']});
  // Wheeler's 62 settings include unused actions and modifier slots, not 62 active shortcuts.
  for(let i=0;i<32;i++) add(`wheeler-unused-${i}`,'Wheeler',`Неназначенное действие ${i+1}`,null,{file:wheeler,setting:`[InputBindings.MKB] optional${i}`,contexts:['wheel'],note:'Не назначена; одна из 62 настроек Controls.ini.'});
  const ostim=[['Открыть сцену',200],['Ускорить',78],['Замедлить',74],['Отстраниться',79],['Управление сценой',82],['Свободная камера',181]] as const;
  const defaults=ostim.map(([a,c],i)=>binding(`save-ostim-${i}`,'OStim Standalone',a,c,{source:'copy',reliability:'save-default',contexts:['scene'],editable:false,file:{...file('ostim','OStim Standalone','DefaultOstimMCMSettings.json'),relPath:'Interface\\OStim\\DefaultOstimMCMSettings.json'},readOnlyReason:'В сейве — поменять можно только в игре: MCM → OStim Standalone.'}));
  const mods=['OStim Standalone','Fill Her Up','SmoothCam','QuickLoot IE',"Nether’s Follower Framework",'SunHelm','Campfire','Bathing in Skyrim','BaboDialogue','Baka Defeat','Estrus','OCum','ORomance','OVirginity','SLO Aroused','IWE','Kaidan','The New Gentleman','VIGILANT','Unslaad','moreHUD Legacy Settings Loader','OBody NG Settings Loader','SexLab','SexLab Aroused','Devious Devices','Immersive Interactions','iNeed','Wet and Cold','Frostfall','Hunterborn','Convenient Horses','Amazing Follower Tweaks','Dirt and Blood','Take Notes'];
  const invisible=mods.map((mod,i)=>({mod,modId:100+i,kind:'classic-mcm' as const,text:`Мод хранит клавиши в сохранении. DXMod их не видит — поменять можно только в игре: MCM → ${mod}. Ниже — значения по умолчанию.`,defaults:i===0?defaults:[]}));
  // An exported PapyrusUtil copy is not the live value (and contributes to the eight numpad bindings).
  const fhu=binding('save-fhu','Fill Her Up','Клавиша из экспортированной копии',83,{source:'copy',reliability:'save-default',contexts:['scene'],editable:false,file:file('fhu','Fill Her Up','FillHerUpConfig.json'),readOnlyReason:'В сейве — поменять можно только в игре: MCM → Fill Her Up.',note:'Это копия настроек (по умолчанию или экспорт), игра берёт значение не отсюда.'});
  invisible[1].defaults=[fhu];
  const possible=[binding('possible-clock','By Time A Clock HUD','Показать часы',null,{source:'possible',reliability:'possible',setting:'[Hotkeys] Hotkey',raw:'256',rewrittenByGame:true}),binding('possible-camera','Improved Camera','Снимок экрана',null,{source:'possible',reliability:'possible',setting:'[General] iCaptureKey',raw:'121'}),binding('possible-scale','Risa Menu','VirtualKeyArrowScale',null,{source:'possible',reliability:'possible',raw:'17'})];
  const map:KeyMap={generation:1,profile,game:{source:'Skyrim - Interface.bsa',custom:false},bindings,possible,invisible,conflicts:[],missingKeys:[],stats:{bindings:0,mods:0,conflicts:0,overlaps:0,invisibleMods:34,numpad:8},building:false};
  return recalculate(map);
}

export function recalculate(map:KeyMap):KeyMap {
  const ignored=new Set(map.conflicts.filter(c=>c.ignored).map(c=>c.id));
  const live=map.bindings.filter(b=>b.active&&b.reliability!=='possible'&&b.reliability!=='save-default');
  const groups=new Map<string,KeyConflict>();
  for(let i=0;i<live.length;i++) for(let j=i+1;j<live.length;j++) {
    const a=live[i],b=live[j]; if(a.source==='game'&&b.source==='game'||!contextsOverlap(a.contexts,b.contexts)) continue;
    for(const c of a.chords) if(b.chords.some(d=>sameChord(c,d))) {
      const game=a.source==='game'||b.source==='game';
      if(!game&&(a.trigger==='modifier'||b.trigger==='modifier')) continue;
      const severity=game?'overlap':'conflict', context=a.contexts.find(x=>b.contexts.includes(x))??a.contexts[0];
      // Game modifier overlaps stay separate: two held modifiers on LShift.
      const id=`${severity}:${c.device}:${c.code}:${[...c.mods].sort()}:${context}${game?':'+(a.source==='game'?b.id:a.id):''}`;
      const prev=groups.get(id); if(prev) prev.bindings=[...new Set([...prev.bindings,a.id,b.id])];
      else groups.set(id,{id,chord:copy(c),contexts:[context],severity,bindings:[a.id,b.id],ignored:false,text:game?`Игра тоже использует ${chordName(c)}: «${a.source==='game'?a.action:b.action}». Если мод задуман так (уворот на клавише рывка), всё в порядке.`:`Конфликт: ${chordName(c)} в мире назначена сразу нескольким модам — при нажатии может сработать каждый из них. Переназначьте лишние.`});
    }
  }
  map.conflicts=[...groups.values()].map(c=>({...c,id:`${c.id}:${[...c.bindings].sort().join('|')}`,ignored:false})).map(c=>({...c,ignored:ignored.has(c.id)}));
  const visible=[...map.bindings,...map.invisible.flatMap(m=>m.defaults)];
  const missing=new Map<number,KeyMap['missingKeys'][number]>();
  visible.forEach(b=>b.chords.filter(c=>c.device==='keyboard'&&!keyboard.some(k=>k.code===c.code)).forEach(c=>{const entry=missing.get(c.code)??{chord:c,label:keyName(c.code),bindings:[]};entry.bindings.push(b.id);missing.set(c.code,entry);}));
  map.missingKeys=[...missing.values()];
  const mods=map.bindings.filter(b=>b.source!=='game');
  map.stats={bindings:mods.filter(b=>b.chords.length).length,mods:new Set(mods.map(b=>b.owner)).size,conflicts:map.conflicts.filter(c=>c.severity==='conflict'&&!c.ignored).length,overlaps:map.conflicts.filter(c=>c.severity==='overlap'&&!c.ignored).length,invisibleMods:map.invisible.length,numpad:visible.filter(b=>b.source!=='game'&&b.chords.some(c=>numpadCodes.has(c.code))).length};
  return map;
}

export const bindingSetting = (b:KeyBinding) => {const match=b.setting.match(/^\[([^\]]*)\]\s*(.*)$/);return {section:match?.[1]??'General',key:match?.[2]??b.setting};};
export function supportsModifiers(b:KeyBinding) { return b.codeSystem==='combo'||b.codeSystem==='list'||b.id==='risa'||b.owner==='Open Animation Replacer'; }
export function readMockChord(b:KeyBinding,raw:string):KeyChord[] {
  if(raw===''||raw==='0'||raw==='-1') return b.id==='skse-8'?[chord(20)]:[];
  if(b.codeSystem==='name') {const key=keyboard.find(k=>k.en.toLowerCase()===raw.toLowerCase()||keyName(k.code).toLowerCase()===raw.toLowerCase());return key?[chord(key.code)]:[];}
  if(b.codeSystem==='combo') {const parts=raw.split('+').map(Number);return [chord(parts[parts.length-1]??0,parts.slice(0,-1).map(c=>c===29?'ctrl':c===42?'shift':'alt'))];}
  if(b.codeSystem==='list') {const parts=raw.split(',').map(Number),vk=parts[parts.length-1]??0;return vkToDik[vk]?[chord(vkToDik[vk],parts.slice(0,-1).map(c=>c===17?'ctrl':c===16?'shift':'alt'))]:[];}
  if(b.codeSystem==='mouse-index') return [chord(Number(raw)+256)];
  if(b.codeSystem==='vk') return vkToDik[Number(raw)]?[chord(vkToDik[Number(raw)])]:[];
  return Number.isFinite(Number(raw))?[chord(Number(raw),b.chords[0]?.mods??[])]:[];
}
function printChord(b:KeyBinding,c:KeyChord|null) {
  if(!c) return b.source==='mcm-helper'?'-1':b.codeSystem==='combo'?'':'0';
  if(b.codeSystem==='name') return keyName(c.code,c.device);
  const hex=(n:number)=>`0x${n.toString(16).padStart(2,'0')}`;
  if(b.codeSystem==='combo') return [...c.mods.map(m=>({ctrl:29,shift:42,alt:56})[m]),c.code].map(hex).join('+');
  const vk=Object.entries(vkToDik).find(([,dik])=>dik===c.code)?.[0];
  if(b.codeSystem==='vk'||b.codeSystem==='list') {if(!vk)throw new Error('Для этой клавиши нет кода Windows.');return b.codeSystem==='vk'?vk:[...c.mods.map(m=>({ctrl:17,shift:16,alt:18})[m]),vk].join(', ');}
  if(b.codeSystem==='mouse-index') return String(c.code-256);
  return b.raw.startsWith('0x')?hex(c.code):String(c.code);
}

type IniApi=Pick<DxApi,'getIniFile'|'planIniEdits'|'saveIniEdits'>;
type Methods=Pick<DxApi,'getKeyMap'|'onKeyMap'|'planRebind'|'rebindKey'|'suggestFreeKeys'|'setKeyConflictIgnored'|'confirmPossibleKey'>;
export function createKeymapMock(bridge:{key:()=>string;profile:()=>string;ini:IniApi}) {
  const maps=new Map<string,KeyMap>(),listeners=new Set<(map:KeyMap)=>void>();
  const scenario=new URLSearchParams(location.search).get('keymap'); let changedOnce=false;
  const current=()=>{const id=bridge.key();if(!maps.has(id))maps.set(id,keymapFixture(bridge.profile()));return maps.get(id)!;};
  const refresh=async()=>{const map=current();const files=new Map<string,Awaited<ReturnType<DxApi['getIniFile']>>>();for(const b of [...map.bindings,...map.possible]) if(b.file?.id&&b.file.relPath.endsWith('.ini')) {let doc=files.get(b.file.id);if(!doc){doc=await bridge.ini.getIniFile(b.file.id);files.set(b.file.id,doc);}const s=bindingSetting(b),e=doc.entries.find(e=>e.section===s.section&&e.key===s.key);if(e){b.raw=e.value;b.file.sha256=doc.sha256;b.file.line=e.line;if(b.source!=='possible'){b.chords=readMockChord(b,e.value);if(b.id==='risa'&&b.chords[0])b.chords[0].mods=(['ctrl','shift','alt'] as KeyModifier[]).filter(m=>doc!.entries.some(e=>e.key===`Hotkey${{ctrl:'Ctrl',shift:'Shift',alt:'Alt'}[m]}`&&e.value==='1'));}}}return recalculate(map);};
  const changed=async()=>{if(scenario==='legacy')return;const map=await refresh();map.generation++;listeners.forEach(cb=>cb(copy(map)));};
  const find=(id:string)=>{const b=current().bindings.find(b=>b.id===id);if(!b)throw new Error('Клавиша не найдена. Обновите карту.');return b;};
  const edits=(b:KeyBinding,c:KeyChord|null):IniEdit[]=>[{op:'set',...bindingSetting(b),value:printChord(b,c)},...(b.id==='risa'?(['ctrl','shift','alt'] as KeyModifier[]).map(m=>({op:'set' as const,section:'General',key:`Hotkey${{ctrl:'Ctrl',shift:'Shift',alt:'Alt'}[m]}`,value:c?.mods.includes(m)?'1':'0'})):[])];
  const assertEditable=(b:KeyBinding,c:KeyChord|null)=>{if(!b.editable||!b.file?.id)throw new Error(b.readOnlyReason??'Клавиша доступна только для чтения.');if(c&&(!Number.isInteger(c.code)||c.code<1||c.code>281))throw new Error('Неизвестная клавиша.');if(c?.mods.length&&!supportsModifiers(b))throw new Error('Мод не поддерживает модификаторы.');};
  const api:Methods={
    async getKeyMap(){return scenario==='legacy'?unavailableKeyMap():copy(await refresh());},
    onKeyMap(cb){let active=true;listeners.add(cb);void api.getKeyMap().then(map=>{if(active)cb(map);});return()=>{active=false;listeners.delete(cb);};},
    async planRebind(id,c){if(scenario==='legacy')throw new Error(keymapUnavailable);await refresh();const b=find(id);assertEditable(b,c);const plan=await bridge.ini.planIniEdits(b.file!.id!,b.file!.sha256,edits(b,c));const after=copy(current()),edited=after.bindings.find(b=>b.id===id)!;edited.chords=c?[c]:[];recalculate(after);return {bindingId:id,from:chordName(b.chords[0]),to:chordName(c),fileChanges:[{file:b.file!.relPath,line:b.file!.line,before:b.raw,after:printChord(b,c)},...plan.changes.slice(1).filter(e=>e.from!==e.to).map(e=>({file:b.file!.relPath,line:null,before:`${e.key} = ${e.from}`,after:`${e.key} = ${e.to}`}))],newConflicts:after.conflicts.filter(c=>c.bindings.includes(id)&&!current().conflicts.some(old=>old.id===c.id)),resolved:current().conflicts.filter(c=>!after.conflicts.some(next=>next.id===c.id)).map(c=>c.id),takesEffect:'Вступит в силу при следующем запуске игры.'+(b.source==='mcm-helper'?' Если клавиша не сменилась, переназначьте её в MCM мода — некоторые моды запоминают клавишу в сохранении.':''),undo:'«Машина времени» запишет правку — её можно отменить.',blocked:plan.blocked,warnings:b.rewrittenByGame?['Мод переписывает этот файл при запуске игры. DXMod меняет его, пока игра закрыта, — плагин сохранит ваше значение.']:[]};},
    async rebindKey(id,c,sha256){if(scenario==='legacy')throw new Error(keymapUnavailable);const b=find(id);assertEditable(b,c);if(scenario==='changed'&&!changedOnce){changedOnce=true;await bridge.ini.saveIniEdits(b.file!.id!,b.file!.sha256,edits(b,chord(65)));throw new Error('INI_CHANGED: Файл изменился после проверки. Проверьте новый план.');}await bridge.ini.saveIniEdits(b.file!.id!,sha256,edits(b,c));await changed();return copy(current());},
    async suggestFreeKeys(id,opts){
      const b=find(id),map=await refresh(),device=b.chords[0]?.device??'keyboard',keys=keysFor(device);
      const origin=keys.find(k=>k.code===b.chords[0]?.code)??keys[0];
      const block=(k:typeof origin)=>k.numpad?'num':/^F\d+$/.test(k.en)?'fn':k.x>=15.5?'nav':'main';
      return [...keys].sort((a,z)=>{
        const score=(k:typeof origin)=>(block(k)===block(origin)?0:100)+Math.hypot(k.x-origin.x,(k.y-origin.y)*2);
        return score(a)-score(z);
      }).filter(k=>!opts.tkl||!k.numpad).filter(k=>!map.bindings.some(other=>other.active&&other.id!==id&&contextsOverlap(b.contexts,other.contexts)&&other.chords.some(c=>c.device===device&&c.code===k.code&&c.mods.length===0))).slice(0,opts.limit).map(k=>chord(k.code));
    },
    async setKeyConflictIgnored(id,ignored){const c=current().conflicts.find(c=>c.id===id);if(!c)throw new Error('Конфликт изменился — обновите карту.');c.ignored=ignored;await changed();},
    async confirmPossibleKey(id,codeSystem){const map=current(),b=map.possible.find(b=>b.id===id);if(!b)throw new Error('Кандидат уже проверен.');map.possible=map.possible.filter(b=>b.id!==id);if(codeSystem){b.codeSystem=codeSystem;b.source='skse-ini';b.reliability='schema';b.note='Ваша пометка: это клавиша.';b.chords=readMockChord(b,b.raw);map.bindings.push(b);}await changed();return copy(current());},
  };
  return {api,changed};
}
