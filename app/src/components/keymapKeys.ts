import type { KeyBinding, KeyChord, KeyContext, KeyDevice, KeyModifier } from '../api/contract';

export interface PhysicalKey { code: number; en: string; ru: string; event?: string; x: number; y: number; w: number; h: number; numpad?: boolean }
export const keyboard: PhysicalKey[] = [];
const add = (code: number, en: string, event: string, x: number, y: number, w = 1, h = 1, ru = en, numpad = false) => keyboard.push({ code, en, ru, event, x, y, w, h, numpad });
add(1, 'Esc', 'Escape', 0, 0);
for (let i = 0; i < 12; i++) add(i < 10 ? 59 + i : 87 + i - 10, `F${i + 1}`, `F${i + 1}`, 2 + i + Math.floor(i / 4) * .5, 0);
add(183, 'PrtSc', 'PrintScreen', 15.5, 0); add(70, 'ScrLk', 'ScrollLock', 16.5, 0); add(197, 'Pause', 'Pause', 17.5, 0);
add(41, '`', 'Backquote', 0, 1.4, 1, 1, 'Ё');
'1234567890'.split('').forEach((n, i) => add(i + 2, n, `Digit${n}`, i + 1, 1.4));
add(12, '−', 'Minus', 11, 1.4); add(13, '=', 'Equal', 12, 1.4); add(14, '⌫', 'Backspace', 13, 1.4, 2);
add(15, 'Tab', 'Tab', 0, 2.4, 1.5);
'QWERTYUIOP'.split('').forEach((n, i) => add(16 + i, n, `Key${n}`, 1.5 + i, 2.4, 1, 1, 'ЙЦУКЕНГШЩЗ'[i]));
add(26, '[', 'BracketLeft', 11.5, 2.4, 1, 1, 'Х'); add(27, ']', 'BracketRight', 12.5, 2.4, 1, 1, 'Ъ'); add(43, '\\', 'Backslash', 13.5, 2.4, 1.5);
add(58, 'Caps', 'CapsLock', 0, 3.4, 1.75);
'ASDFGHJKL'.split('').forEach((n, i) => add(30 + i, n, `Key${n}`, 1.75 + i, 3.4, 1, 1, 'ФЫВАПРОЛД'[i]));
add(39, ';', 'Semicolon', 10.75, 3.4, 1, 1, 'Ж'); add(40, "'", 'Quote', 11.75, 3.4, 1, 1, 'Э'); add(28, 'Enter', 'Enter', 12.75, 3.4, 2.25);
add(42, 'Shift', 'ShiftLeft', 0, 4.4, 2.25);
'ZXCVBNM'.split('').forEach((n, i) => add(44 + i, n, `Key${n}`, 2.25 + i, 4.4, 1, 1, 'ЯЧСМИТЬ'[i]));
add(51, ',', 'Comma', 9.25, 4.4, 1, 1, 'Б'); add(52, '.', 'Period', 10.25, 4.4, 1, 1, 'Ю'); add(53, '/', 'Slash', 11.25, 4.4, 1, 1, '.'); add(54, 'Shift', 'ShiftRight', 12.25, 4.4, 2.75);
[[29,'Ctrl','ControlLeft'],[219,'Win','MetaLeft'],[56,'Alt','AltLeft']].forEach(([c,n,e],i) => add(Number(c), String(n), String(e), i*1.25, 5.4, 1.25));
add(57, 'Space', 'Space', 3.75, 5.4, 6.25);
[[184,'Alt','AltRight'],[220,'Win','MetaRight'],[221,'Menu','ContextMenu'],[157,'Ctrl','ControlRight']].forEach(([c,n,e],i) => add(Number(c), String(n), String(e), 10+i*1.25, 5.4, 1.25));
[[210,'Ins','Insert'],[199,'Home','Home'],[201,'PgUp','PageUp'],[211,'Del','Delete'],[207,'End','End'],[209,'PgDn','PageDown']].forEach(([c,n,e],i) => add(Number(c),String(n),String(e),15.5+i%3,1.4+Math.floor(i/3)));
add(200,'↑','ArrowUp',16.5,4.4); add(203,'←','ArrowLeft',15.5,5.4); add(208,'↓','ArrowDown',16.5,5.4); add(205,'→','ArrowRight',17.5,5.4);
[[69,'Num','NumLock'],[181,'/','NumpadDivide'],[55,'*','NumpadMultiply'],[74,'−','NumpadSubtract'],[71,'7','Numpad7'],[72,'8','Numpad8'],[73,'9','Numpad9'],[78,'+','NumpadAdd'],[75,'4','Numpad4'],[76,'5','Numpad5'],[77,'6','Numpad6'],[79,'1','Numpad1'],[80,'2','Numpad2'],[81,'3','Numpad3'],[156,'↵','NumpadEnter'],[82,'0','Numpad0'],[83,'.','NumpadDecimal']].forEach(([c,n,e],i) => {
  const positions = [[0,0],[1,0],[2,0],[3,0],[0,1],[1,1],[2,1],[3,1],[0,2],[1,2],[2,2],[0,3],[1,3],[2,3],[3,3],[0,4],[2,4]];
  const [x,y] = positions[i]; add(Number(c),String(n),String(e),19+x,1.4+y,c===82?2:1,c===78||c===156?2:1,String(n),true);
});
export const isoKey: PhysicalKey = { code: 86, en: '< >', ru: '\\', event: 'IntlBackslash', x: 1.25, y: 4.4, w: 1, h: 1 };
const controls = (labels: string[], start: number, positions: number[][]): PhysicalKey[] => labels.map((en,i) => ({code:start+i,en,ru:en,x:positions[i][0],y:positions[i][1],w:positions[i][2]??1,h:1}));
export const mouse = controls(['ЛКМ','ПКМ','СКМ','Бок. 1','Бок. 2','Доп. 3','Доп. 4','Доп. 5','↑ колесо','↓ колесо'],256,[[4,1,2],[7,1,2],[5.5,2.5,2],[2,3,2],[2,4.2,2],[10,2,2],[10,3.2,2],[10,4.4,2],[5.5,.1,2],[5.5,4,2]]);
export const gamepad = controls(['↑','↓','←','→','Start','Back','L3','R3','LB','RB','A','B','X','Y','LT','RT'],266,[[3,3],[3,5],[2,4],[4,4],[7,2.3,1.5],[5,2.3,1.5],[2.2,2,1.5],[7.5,4,1.5],[2,.3,2],[9,.3,2],[10,4.5],[11,3.5],[9,3.5],[10,2.5],[2,-.8,2],[9,-.8,2]]);
export const numpadCodes = new Set(keyboard.filter(k=>k.numpad).map(k=>k.code));
/** Physical position, never KeyboardEvent.key or the current OS language. */
export const codeToDik: Readonly<Record<string, number>> = Object.fromEntries([...keyboard,isoKey].filter(k => k.event && !['PrintScreen','Pause','MetaLeft','MetaRight'].includes(k.event)).map(k=>[k.event!,k.code]));
export function keysFor(device: KeyDevice) { return device==='keyboard'?keyboard:device==='mouse'?mouse:gamepad; }
export const keyName = (code: number, device: KeyDevice = 'keyboard') => {
  const explicit:Record<number,string>={29:'LCtrl',157:'RCtrl',42:'LShift',54:'RShift',56:'LAlt',184:'RAlt',219:'LWin',220:'RWin',69:'NumLock',156:'NumEnter'};
  if(explicit[code])return explicit[code];
  const k = [...keyboard,isoKey,...mouse,...gamepad].find(k=>k.code===code);
  if (k) return k.numpad ? `Num${k.en}` : k.en;
  // The core's scan-code set 1 extension: F13–F23 = 100–110 (0x64–0x6E), F24 = 118 (0x76); there is no 111.
  if (device==='keyboard' && code>=100 && code<=110) return `F${code-87}`;
  if (device==='keyboard' && code===118) return 'F24';
  return `Код ${code}`;
};
export const chordName = (c: KeyChord | null | undefined) => c ? [...(['ctrl','shift','alt'] as KeyModifier[]).filter(m=>c.mods.includes(m)).map(m=>({ctrl:'Ctrl',shift:'Shift',alt:'Alt'})[m]),keyName(c.code,c.device)].join('+') : 'не назначена';
export const contextNames: Record<KeyContext,string> = { gameplay:'в мире',global:'везде, даже в меню',menu:'в меню',inventory:'в инвентаре',favorites:'в избранном',magic:'в магии',map:'на карте',console:'в консоли',mcm:'в MCM',dialogue:'в диалоге',wheel:'в колесе Wheeler',photo:'в фоторежиме',scene:'в сцене OStim',furniture:'в кровати',other:'другой контекст',unknown:'где — неизвестно' };
export const reliabilityNames = { exact:'точно',schema:'по описанию мода',possible:'возможно — проверьте','save-default':'в сейве (показано значение по умолчанию)' };
export const sameChord = (a:KeyChord,b:KeyChord) => a.device===b.device && a.code===b.code && [...a.mods].sort().join() === [...b.mods].sort().join();
export const contextsOverlap = (a:KeyContext[],b:KeyContext[]) => a.some(c=>c==='global'||b.includes(c)||b.includes('global')||(c==='unknown'&&b.includes('gameplay'))||(c==='gameplay'&&b.includes('unknown')));
export const bindingSetting = (b:KeyBinding) => {const match=b.setting.match(/^\[([^\]]*)\]\s*(.*)$/);return {section:match?.[1]??'General',key:match?.[2]??b.setting};};
// Stage A knows these schema families; the contract has no separate capability field.
export function supportsModifiers(b:KeyBinding) { return b.codeSystem==='combo'||b.codeSystem==='list'||/Risa|Open Animation Replacer/i.test(b.owner); }
export const vkToDik:Readonly<Record<number,number>> = {
  ...Object.fromEntries('ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('').map(n=>[n.charCodeAt(0),codeToDik[`Key${n}`]])),
  ...Object.fromEntries('0123456789'.split('').map(n=>[n.charCodeAt(0),codeToDik[`Digit${n}`]])),
  ...Object.fromEntries(Array.from({length:12},(_,i)=>[112+i,i<10?59+i:87+i-10])),
  ...Object.fromEntries(Array.from({length:10},(_,i)=>[96+i,codeToDik[`Numpad${i}`]])),
  8:14,9:15,13:28,16:42,17:29,18:56,19:197,20:58,27:1,32:57,33:201,34:209,35:207,36:199,37:203,38:200,39:205,40:208,44:183,45:210,46:211,91:219,92:220,93:221,106:55,107:78,109:74,110:83,111:181,144:69,145:70,160:42,161:54,162:29,163:157,164:56,165:184,186:39,187:13,188:51,189:12,190:52,191:53,192:41,219:26,220:43,221:27,222:40,
};
