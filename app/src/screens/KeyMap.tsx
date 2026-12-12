import { useEffect, useMemo, useRef, useState } from 'react';
import { countText } from '../format';
import { Keyboard, RefreshCw, Search } from 'lucide-react';
import { api, apiMode, demoMarks } from '../api';
import type { KeyBinding, KeyChord, KeyConflict, KeyContext, KeyDevice, KeyMap } from '../api/contract';
import { keymapUnavailable } from '../api/keymapCompat';
import { useApp } from '../state/store';
import { openIniKey } from '../state/iniNavigation';
import type { KeyMapTarget } from '../state/keymapNavigation';
import { KeyMapBoard, DeviceTabs, type KeyLegend } from '../components/KeyMapBoard';
import { bindingSetting, chordName, contextNames, keyboard, keyName, numpadCodes, reliabilityNames } from '../components/keymapKeys';
import { KeyRebindDialog, type KeySaveResult } from '../components/KeyRebindDialog';
import { IniUndoButton } from '../components/IniUndo';
import '../KeyMap.css';

const message=(e:unknown)=>e instanceof Error?e.message:String(e);
function preference<T extends string>(key:string,choices:readonly T[],fallback:T):T {try{const v=localStorage.getItem(key);return choices.includes(v as T)?v as T:fallback;}catch{return fallback;}}
const store=(key:string,value:string)=>{try{localStorage.setItem(key,value);}catch{/* Preferences remain usable for this window. */}};
const openBindingIni=(b:KeyBinding)=>{if(b.file?.id)openIniKey({file:b.file.id,...bindingSetting(b)});};
const contextMatches=(b:KeyBinding,context:KeyContext|null)=>!context||b.contexts.includes(context)||b.contexts.includes('global')||(context==='menu'&&b.contexts.some(c=>['inventory','favorites','magic','map','console','mcm','dialogue'].includes(c)));
type Drawer='conflicts'|'overlaps'|'missing'|'saves'|'possible';

export function KeyMapScreen({target,onData}:{target:KeyMapTarget|null;onData:(path:string)=>void}) {
  const {instance}=useApp();
  const [map,setMap]=useState<KeyMap|null>(null),[error,setError]=useState(''),[loading,setLoading]=useState(true);
  const [device,setDevice]=useState<KeyDevice>('keyboard'),[context,setContext]=useState<KeyContext|null>(null),[query,setQuery]=useState('');
  const [layout,setLayout]=useState(()=>preference('dx-keymap-layout',['full','tkl'] as const,'full')),[legend,setLegend]=useState<KeyLegend>(()=>preference('dx-keymap-legend',['en','ru','both'] as const,'both'));
  const [selected,setSelected]=useState<KeyChord|null>({device:'keyboard',code:59,mods:[]}),[bindingId,setBindingId]=useState<string|null>(null);
  const [invisibleSelection,setInvisibleSelection]=useState<string|null>(null);
  const [drawer,setDrawer]=useState<Drawer>('conflicts'),[editing,setEditing]=useState<{binding:KeyBinding;unbind:boolean}|null>(null);
  const [saved,setSaved]=useState<KeySaveResult|null>(null),[notice,setNotice]=useState(''),[pending,setPending]=useState(false);
  const alive=useRef(true),operation=useRef(false),generation=useRef(-Infinity);
  const tkl=layout==='tkl';
  useEffect(()=>store('dx-keymap-layout',layout),[layout]);useEffect(()=>store('dx-keymap-legend',legend),[legend]);
  const accept=(next:KeyMap)=>{if(alive.current&&next.generation>=generation.current){generation.current=next.generation;setMap(next);setLoading(false);}};
  const refresh=async()=>{setLoading(true);setError('');try{accept(await api.getKeyMap());}catch(e){if(alive.current){setError(message(e));setLoading(false);}}};
  useEffect(()=>{alive.current=true;generation.current=-Infinity;void refresh();const off=api.onKeyMap(accept);return()=>{alive.current=false;off();};},[instance?.path,instance?.activeProfile]);
  const all=useMemo(()=>map?[...map.bindings,...map.invisible.flatMap(m=>m.defaults)]:[],[map]);
  const chooseBinding=(b:KeyBinding)=>{setInvisibleSelection(null);setBindingId(b.id);setContext(null);setQuery('');const c=b.chords[0];setSelected(c??null);if(c)setDevice(c.device);};
  const usedTarget=useRef('');
  useEffect(()=>{if(!target||!map)return;const id=`${target.nonce}:${target.bindingId}`;if(usedTarget.current===id)return;const b=all.find(b=>b.id===target.bindingId)??map.possible.find(b=>b.id===target.bindingId);if(b){usedTarget.current=id;chooseBinding(b);}},[target,map,all]);
  const q=query.trim().toLocaleLowerCase();
  const matches=(b:KeyBinding)=>`${b.owner} ${b.action} ${b.setting} ${b.raw} ${b.file?.relPath??''} ${b.chords.map(c=>`${chordName(c)} ${keyName(c.code)} ${keyboard.find(k=>k.code===c.code)?.ru??''}`).join(' ')}`.toLocaleLowerCase().includes(q);
  const visible=useMemo(()=>all.filter(b=>contextMatches(b,context)&&(!q||matches(b))),[all,context,q]);
  const selectedBindings=useMemo(()=>{
    if(bindingId){const b=all.find(b=>b.id===bindingId)??map?.possible.find(b=>b.id===bindingId);return b?[b]:[];}
    return selected?visible.filter(b=>b.chords.some(c=>c.device===selected.device&&c.code===selected.code)):[];
  },[bindingId,all,map,selected,visible]);
  const grouped=useMemo(()=>{const groups=new Map<KeyContext,KeyBinding[]>();selectedBindings.forEach(b=>{const ctx=b.contexts[0]??'unknown';groups.set(ctx,[...(groups.get(ctx)??[]),b]);});return [...groups];},[selectedBindings]);
  const missing=useMemo(()=>{
    if(!map)return[];
    const permanent=map.missingKeys.map(k=>({...k,id:`${k.chord.device}:${k.chord.code}`,text:`${k.label} — такой клавиши на обычной клавиатуре нет.`}));
    if(tkl)all.filter(b=>b.source!=='game').forEach(b=>b.chords.filter(c=>numpadCodes.has(c.code)).forEach(c=>permanent.push({chord:c,label:chordName(c),bindings:[b.id],id:b.id,text:`На клавиатуре без нумпада ${chordName(c)} нет — «${b.action}» (${b.owner}) нажать нельзя. Переназначьте.`})));
    return permanent;
  },[map,all,tkl]);
  const act=async(fn:()=>Promise<unknown>)=>{if(operation.current)return;operation.current=true;setPending(true);setError('');try{await fn();if(alive.current)accept(await api.getKeyMap());}catch(e){if(alive.current)setError(message(e));}finally{operation.current=false;if(alive.current)setPending(false);}};
  const selectKey=(c:KeyChord)=>{setInvisibleSelection(null);setSelected(c);setDevice(c.device);setBindingId(null);};
  const showFile=(b:KeyBinding)=>{if(b.file)onData(b.file.relPath);};
  const savedResult=(next:KeyMap,result:KeySaveResult)=>{accept(next);setSaved(result);setNotice(result.plan.to==='не назначена'?`Клавиша снята: мод записал ${result.plan.fileChanges[0]?.after||'пустое значение'} — «не назначена».`:`Клавиша «${result.binding.action}»: ${result.plan.from} → ${result.plan.to}. ${result.event?'«Машина времени» записала правку — её можно отменить.':'Правка сохранена; запись истории пока не получена.'}`);setEditing(null);setBindingId(result.binding.id);};
  // An overlap is not always with the game: F1 / F2 here are mod vs mod with an unknown context.
  const conflictHas=(c:KeyConflict,test:(b:KeyBinding)=>boolean)=>c.bindings.some(id=>{const b=all.find(x=>x.id===id);return !!b&&test(b);});
  const withGame=(c:KeyConflict)=>conflictHas(c,b=>b.source==='game');
  const unknownContext=(c:KeyConflict)=>c.contexts.includes('unknown')||conflictHas(c,b=>b.contexts.includes('unknown'));
  const gameOverlaps=map?map.conflicts.filter(c=>c.severity==='overlap'&&!c.ignored&&withGame(c)).length:0;
  if(map?.generation===-1)return <section className="km-screen km-unavailable" data-testid="keymap-legacy"><Keyboard size={32}/><h2>Карта клавиш</h2><p>{keymapUnavailable}</p><p>Карта показывает клавиши из тех, что DXMod видит. Сначала обновите ядро.</p><button className="button" onClick={()=>void refresh()}>Проверить снова</button></section>;
  return <section className="km-screen" data-testid="keymap-screen" aria-label="Карта клавиш">
    <header className="km-header"><div><Keyboard size={22}/><h2>Карта клавиш</h2>{demoMarks&&<span className="km-version">v1 · демо</span>}</div><button className="button small-button" aria-label="Обновить карту клавиш" disabled={loading} onClick={()=>void refresh()}><RefreshCw size={14}/>Обновить</button></header>
    <p className="km-summary">{map?`Видно ${countText(map.stats.bindings,'клавиша','клавиши','клавиш')} (из тех, что DXMod видит) из ${countText(map.stats.mods,'мода','модов','модов')} · конфликтов ${map.stats.conflicts} · пересечений ${map.stats.overlaps} (из них с игрой — ${gameOverlaps})${map.stats.invisibleMods>0?` · ${countText(map.stats.invisibleMods,'мод хранит','мода хранят','модов хранят')} клавиши в сейве — DXMod их не видит`:''}.`:'Читаем карту клавиш…'}</p>
    <p className="km-honesty">Из тех, что DXMod видит · игра, MCM Helper и настройки SKSE-плагинов{map&&` · управление игры: ${map.game.source}`}</p>
    <div className="km-toolbar"><DeviceTabs device={device} onChange={d=>{setDevice(d);setBindingId(null);setSelected(null);}}/><label className="km-tkl"><input type="checkbox" checked={tkl} onChange={e=>setLayout(e.target.checked?'tkl':'full')}/>Без нумпада</label><div className="km-segments" role="group" aria-label="Легенда клавиш">{(['en','ru','both'] as const).map(l=><button key={l} aria-pressed={legend===l} onClick={()=>setLegend(l)}>{l==='both'?'обе':l.toUpperCase()}</button>)}</div><label className="km-search"><Search size={15}/><input aria-label="клавиша, мод или действие" placeholder="клавиша, мод или действие" value={query} onChange={e=>setQuery(e.target.value)}/></label></div>
    <div className="km-contexts" role="group" aria-label="Контекст">{([['gameplay','в мире'],['menu','в меню'],['wheel','в колесе'],['photo','в фоторежиме'],['scene','в сцене OStim'],[null,'везде']] as const).map(([ctx,label])=><button key={ctx??'all'} aria-pressed={context===ctx} onClick={()=>{setContext(ctx);setBindingId(null);}}>{label}</button>)}</div>
    {error&&<div className="km-error" role="alert">{error}<button onClick={()=>setError('')} aria-label="Закрыть ошибку карты">×</button></div>}
    {notice&&<div className="km-toast" role="status"><span>{notice}</span>{saved?.event&&<IniUndoButton label="Отменить" eventId={saved.event.id} event={saved.event} file={saved.binding.file?.path} before={saved.before} onError={setError} onRestored={()=>{setNotice('Клавиша возвращена к значению до правки.');setSaved(null);void refresh();}}/>}{saved?.binding.file?.id&&<button onClick={()=>openBindingIni(saved.binding)}>Открыть в «INI»</button>}<button aria-label="Скрыть уведомление карты" onClick={()=>setNotice('')}>×</button></div>}
    <div className="km-workarea"><div className="km-map-area">
      <div className="km-map-title"><strong>{device==='keyboard'?(tkl?'Клавиатура без нумпада':'Полная клавиатура'):device==='mouse'?'Мышь':'Геймпад Xbox'}</strong><span>{countText(visible.filter(b=>b.chords.some(c=>c.device===device)).length,'назначение','назначения','назначений')}</span></div>
      <KeyMapBoard device={device} tkl={tkl} legend={legend} bindings={visible} allBindings={all} conflicts={map?.conflicts??[]} selected={selected} onSelect={selectKey} query={q}/>
      <div className="km-color-legend">{[['free','Свободна'],['game','Игра'],['mod','Мод'],['conflict','Конфликт'],['overlap','Пересечение'],['uncertain','По умолчанию / выключена']].map(([s,label])=><span key={s}><i className={`km-${s}`}/>{label}</span>)}</div>
      <p className="km-map-help">Свободна — из тех, что DXMod видит. PrintScreen / Pause / Win выбираются щелчком. VK-клавиши Windows расположены на тех же физических местах.</p>
      {q&&<div className="km-search-results" aria-label="Найденные назначения">{visible.length?visible.slice(0,60).map(b=><button key={b.id} onClick={()=>chooseBinding(b)}><b>{b.chords.map(chordName).join(' / ')||'не назначена'}</b><span>{b.owner} · {b.action}</span></button>):<p>Назначений не найдено.</p>}</div>}
    </div><aside className="km-details" aria-label="Назначения выбранной клавиши"><div className="km-details-heading"><span>ВЫБРАНО</span><h3>{invisibleSelection??(bindingId?selectedBindings[0]?.action??'Назначение':selected?chordName(selected):'Выберите клавишу')}</h3><p>{countText(selectedBindings.length,'назначение','назначения','назначений')} из тех, что DXMod видит</p>{bindingId&&selected&&<button onClick={()=>setBindingId(null)}>Все назначения на {chordName(selected)}</button>}</div>
      {!selectedBindings.length&&<p className="km-empty">{invisibleSelection?map?.invisible.find(m=>m.mod===invisibleSelection)?.text:selected?'Свободна из тех, что DXMod видит. Моды в сейвах могут занимать эту клавишу.':'Нажмите клавишу на карте или строку внизу.'}</p>}
      {grouped.map(([ctx,list])=><section className="km-context-group" key={ctx}><h4>{contextNames[ctx]}</h4>{list.map(b=><article key={b.id} data-binding-id={b.id} className={`km-binding ${!b.active?'inactive':''}`}><strong>{b.owner}</strong><p>{b.action}</p><div className="km-binding-badges"><span className={`km-reliability km-reliability-${b.reliability}`}>{reliabilityNames[b.reliability]}</span>{b.contexts.map(c=><span key={c}>{contextNames[c]}</span>)}{b.rewrittenByGame&&<span>переписывается игрой</span>}</div><p className="km-binding-value">{b.chords.map(chordName).join(' / ')||'не назначена'} <code>{b.raw}</code></p>{!b.active&&<p>Клавиша выключена в настройках мода: {b.inactiveReason}.</p>}{b.note&&<p className="km-muted">{b.note}</p>}{!b.editable&&<p className="km-readonly">{b.source==='game'?'Меняется в игре: Настройки → Управление':b.readOnlyReason}</p>}{b.file&&<p className="km-file">{b.file.relPath}{b.file.line!==null?` · строка ${b.file.line}`:''}</p>}{!!b.overriddenCopies.length&&<p className="km-muted">Перекрытые копии: {b.overriddenCopies.join(', ')}</p>}<div className="km-binding-actions">{b.editable&&b.source!=='possible'&&<><button disabled={pending} onClick={()=>setEditing({binding:b,unbind:false})}>Переназначить</button><button disabled={pending||!b.chords.length} onClick={()=>setEditing({binding:b,unbind:true})}>Снять</button></>}{b.file?.id&&b.file.relPath.endsWith('.ini')&&<button onClick={()=>openBindingIni(b)}>Открыть в «INI»</button>}{b.file&&<button onClick={()=>showFile(b)}>Показать файл</button>}</div></article>)}</section>)}
    </aside></div>
    {map&&<div className="km-drawer"><div className="km-drawer-tabs" role="tablist" aria-label="Сводка карты клавиш">{([['conflicts','Конфликты',map.conflicts.filter(c=>c.severity==='conflict'&&!c.ignored).length],['overlaps','Пересечения',map.conflicts.filter(c=>c.severity==='overlap'&&!c.ignored).length],['missing','Нет на этой клавиатуре',missing.length],['saves','В сейвах',countText(map.invisible.length,'мод','мода','модов')],['possible','Возможно, клавиши',map.possible.length]] as const).map(([id,label,count])=><button role="tab" key={id} aria-selected={drawer===id} aria-controls="km-drawer-content" onClick={()=>setDrawer(id)}>{label} · <b>{count}</b></button>)}</div>
      <div className="km-drawer-content" role="tabpanel" id="km-drawer-content" aria-label={{conflicts:'Конфликты',overlaps:'Пересечения',missing:'Нет на этой клавиатуре',saves:'В сейвах',possible:'Возможно, клавиши'}[drawer]}>
        {(drawer==='conflicts'||drawer==='overlaps')&&map.conflicts.filter(c=>c.severity===(drawer==='conflicts'?'conflict':'overlap')).map(c=><div className={`km-drawer-row ${c.ignored?'ignored':''}`} key={c.id} data-conflict-id={c.id}><button onClick={()=>{setContext(null);setQuery('');selectKey(c.chord);}}><kbd className={c.severity==='conflict'?'km-red':'km-amber'}>{chordName(c.chord)}</kbd><span><strong>{c.bindings.map(id=>all.find(b=>b.id===id)?.owner).filter(Boolean).join(' · ')}</strong><small>{c.text}</small>{c.severity==='overlap'&&(withGame(c)||unknownContext(c))&&<span className="km-overlap-chips">{withGame(c)&&<em>с игрой</em>}{unknownContext(c)&&<em>контекст неизвестен</em>}</span>}{c.ignored&&<small>Это задумано — пометка сохранена</small>}</span></button><button className="km-intended" aria-pressed={c.ignored} disabled={pending} onClick={()=>void act(()=>api.setKeyConflictIgnored(c.id,!c.ignored))}>{c.ignored?'Снова показывать':'Это задумано'}</button></div>)}
        {drawer==='missing'&&missing.map(k=><div className="km-drawer-row" key={k.id}><button onClick={()=>{const b=all.find(b=>k.bindings.includes(b.id));if(b)chooseBinding(b);else selectKey(k.chord);}}><kbd>{k.label}</kbd><span><strong>{k.bindings.map(id=>all.find(b=>b.id===id)?.owner).filter(Boolean).join(' · ')}</strong><small>{k.text}</small></span></button></div>)}
        {drawer==='saves'&&<><p className="km-drawer-intro">Моды хранят клавиши в сохранении. DXMod их не видит — поменять можно только в игре: MCM → название мода. Ниже — значения по умолчанию, если они известны.</p>{map.invisible.map(m=><div className="km-save-row" key={m.mod}><button className="km-save-mod" onClick={()=>{if(m.defaults[0])chooseBinding(m.defaults[0]);else{setInvisibleSelection(m.mod);setBindingId(null);setSelected(null);}}}><strong>{m.mod}</strong></button><p>{m.text}</p>{m.defaults.map(b=><button key={b.id} onClick={()=>chooseBinding(b)}><kbd>{b.chords.map(chordName).join(' / ')}</kbd>{b.action} · в сейве (по умолчанию)</button>)}</div>)}</>}
        {drawer==='possible'&&<><p className="km-drawer-intro">Похоже на клавишу, но DXMod не уверен. До подтверждения эти значения не попадают на клавиатуру и в конфликты.</p>{map.possible.map(b=><div className="km-possible-row" key={b.id}><button className="km-candidate" onClick={()=>chooseBinding(b)}><strong>{b.owner}</strong><span>{b.setting} = {b.raw}</span></button><p>Отметьте, если это клавиша, — DXMod покажет её на клавиатуре.</p><div><button disabled={pending} onClick={()=>void act(()=>api.confirmPossibleKey(b.id,'dik'))}>Это клавиша (DirectX)</button><button disabled={pending} onClick={()=>void act(()=>api.confirmPossibleKey(b.id,'vk'))}>Это клавиша (Windows)</button><button disabled={pending} onClick={()=>void act(()=>api.confirmPossibleKey(b.id,null))}>Это не клавиша</button></div></div>)}</>}
        {((drawer==='missing'&&!missing.length)||(drawer==='possible'&&!map.possible.length)||(drawer==='conflicts'&&!map.conflicts.some(c=>c.severity==='conflict'))||(drawer==='overlaps'&&!map.conflicts.some(c=>c.severity==='overlap')))&&<p className="km-empty">В этом списке пока ничего нет — из тех, что DXMod видит.</p>}
      </div></div>}
    {editing&&map&&<KeyRebindDialog binding={editing.binding} unbind={editing.unbind} map={map} tkl={tkl} legend={legend} onClose={()=>setEditing(null)} onSaved={savedResult}/>}
    {apiMode==='mock'&&<span className="km-demo-note">Демо · изменения только в памяти</span>}
  </section>;
}
