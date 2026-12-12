import { memo, useMemo, useState, type CSSProperties, type KeyboardEvent } from 'react';
import type { KeyBinding, KeyChord, KeyConflict, KeyDevice } from '../api/contract';
import { chordName, contextNames, isoKey, keysFor, keyName, type PhysicalKey } from './keymapKeys';

export type KeyLegend = 'en'|'ru'|'both';
export const DeviceTabs = ({device,onChange}:{device:KeyDevice;onChange:(device:KeyDevice)=>void}) => <div className="km-segments" role="tablist" aria-label="Устройство">{(['keyboard','mouse','gamepad'] as const).map((d,i)=><button key={d} role="tab" aria-selected={device===d} onClick={()=>onChange(d)}>{['Клавиатура','Мышь','Геймпад'][i]}</button>)}</div>;

/** Static physical coordinates keep the main block in place when the numpad is hidden. */
export const KeyMapBoard = memo(function KeyMapBoard({device,tkl,legend,bindings,conflicts,selected,onSelect,query='',allBindings=bindings,picker=false}:{device:KeyDevice;tkl:boolean;legend:KeyLegend;bindings:KeyBinding[];allBindings?:KeyBinding[];conflicts:KeyConflict[];selected:KeyChord|null;onSelect:(chord:KeyChord)=>void;query?:string;picker?:boolean}) {
  const [focused,setFocused]=useState<number|null>(null),[hover,setHover]=useState<number|null>(null);
  const keys=useMemo(()=>{
    const list=keysFor(device);
    if(device!=='keyboard')return list;
    const iso=allBindings.some(b=>b.chords.some(c=>c.code===86));
    return [...list.filter(k=>!tkl||!k.numpad).map(k=>iso&&k.code===42?{...k,w:1.25}:k),...(iso?[isoKey]:[])];
  },[device,tkl,allBindings]);
  const byCode=useMemo(()=>{const map=new Map<number,KeyBinding[]>();bindings.forEach(b=>b.chords.filter(c=>c.device===device).forEach(c=>{const a=map.get(c.code)??[];if(!a.includes(b))a.push(b);map.set(c.code,a);}));return map;},[bindings,device]);
  const allByCode=useMemo(()=>{const map=new Map<number,KeyBinding[]>();allBindings.forEach(b=>b.chords.filter(c=>c.device===device).forEach(c=>{const a=map.get(c.code)??[];if(!a.includes(b))a.push(b);map.set(c.code,a);}));return map;},[allBindings,device]);
  const focusCode=keys.some(k=>k.code===focused)?focused:keys.some(k=>k.code===selected?.code)?selected?.code:keys[0]?.code;
  const navigate=(e:KeyboardEvent<HTMLButtonElement>,key:PhysicalKey)=>{
    const dir={ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]}[e.key]??[0,0];
    if(!dir.some(Boolean)&&e.key!=='Home'&&e.key!=='End')return;
    e.preventDefault();
    const next=e.key==='Home'?keys[0]:e.key==='End'?keys[keys.length-1]:keys.filter(k=>dir[0]?(k.x+ k.w/2-(key.x+key.w/2))*dir[0]>.1:(k.y-key.y)*dir[1]>.1).sort((a,b)=>{
      const score=(k:PhysicalKey)=>dir[0]?Math.abs(k.x+k.w/2-key.x-key.w/2)+Math.abs(k.y-key.y)*6:Math.abs(k.y-key.y)+Math.abs(k.x+k.w/2-key.x-key.w/2)*2;
      return score(a)-score(b);
    })[0];
    if(next){setFocused(next.code);e.currentTarget.parentElement?.querySelector<HTMLButtonElement>(`[data-code="${next.code}"]`)?.focus();}
  };
  const tooltip=(code:number)=>`${keyName(code,device)}: ${(allByCode.get(code)??[]).map(b=>`«${b.action}» — ${b.owner} · ${b.contexts.map(c=>contextNames[c]).join(', ')}${b.active?'':' · выключена'}${b.reliability==='save-default'?' · в сейве (по умолчанию)':''}`).join('\n')||'Свободна из тех, что DXMod видит'}`;
  return <div className={`km-board-wrap km-${device}`} data-testid={picker?'keymap-picker':`keymap-${device}`}>
    <div className="km-board" role="group" aria-label={device==='keyboard'?'Физическая клавиатура':device==='mouse'?'Кнопки мыши':'Кнопки Xbox'}>
      {device==='mouse'&&<div className="km-mouse-body" aria-hidden="true"><i/></div>}
      {device==='gamepad'&&<div className="km-pad-body" aria-hidden="true"><i>Xbox</i></div>}
      {device==='keyboard'&&tkl&&<div className="km-numpad-placeholder">Без нумпада<span>Основные клавиши остаются на месте</span></div>}
      {keys.map(k=>{
        const list=byCode.get(k.code)??[],active=list.filter(b=>b.active),known=active.filter(b=>b.reliability!=='save-default'&&b.reliability!=='possible');
        const collisions=conflicts.filter(c=>!c.ignored&&c.chord.device===device&&c.chord.code===k.code&&c.bindings.some(id=>known.some(b=>b.id===id)));
        const red=collisions.some(c=>c.severity==='conflict'),amber=collisions.some(c=>c.severity==='overlap');
        const state=red?'conflict':amber?'overlap':known.some(b=>b.source!=='game')?'mod':known.length?'game':list.length?'uncertain':'free';
        const matched=!query||list.length>0||`${keyName(k.code)} ${k.ru}`.toLowerCase().includes(query.toLowerCase());
        const style={left:`${k.x/(device==='keyboard'?23:14)*100}%`,top:`${(k.y+(device==='gamepad'?1:0))/(device==='keyboard'?6.4:7)*100}%`,width:`${k.w/(device==='keyboard'?23:14)*100}%`,height:`${k.h/(device==='keyboard'?6.4:7)*100}%`} as CSSProperties;
        return <button key={k.code} className={`km-key km-${state}${selected?.device===device&&selected.code===k.code?' selected':''}${matched?'':' dimmed'}`} data-code={k.code} data-state={state} style={style} title={tooltip(k.code)} aria-label={keyName(k.code,device)} aria-pressed={selected?.device===device&&selected.code===k.code} tabIndex={focusCode===k.code?0:-1} onFocus={()=>setFocused(k.code)} onMouseEnter={()=>setHover(k.code)} onMouseLeave={()=>setHover(null)} onKeyDown={e=>navigate(e,k)} onClick={()=>onSelect({device,code:k.code,mods:[]})}>
          <span>{legend==='ru'?k.ru:k.en}</span>{legend==='both'&&k.en!==k.ru&&<small>{k.ru}</small>}
          {list.length>1&&<b className="km-key-count" aria-label={`${list.length} назначений`}>{red?new Set(collisions.filter(c=>c.severity==='conflict').flatMap(c=>c.bindings)).size:list.length}</b>}
        </button>;
      })}
    </div>
    <div className="km-board-caption"><span>{device==='keyboard'?'Коды — по физическим клавишам · EN / ЙЦУКЕН':device==='mouse'?'SKSE: 256–265 · колесо и дополнительные кнопки': 'Xbox · SKSE: 266–281'}</span><span>Tab · стрелки · Enter</span></div>
    {hover!==null&&<div className="km-hover" role="tooltip"><strong>{keyName(hover,device)}</strong><div>{(allByCode.get(hover)??[]).map(b=><p key={b.id}>{chordName(b.chords.find(c=>c.code===hover))}: «{b.action}» — {b.owner} · {b.contexts.map(c=>contextNames[c]).join(', ')}</p>)}</div>{!allByCode.get(hover)?.length&&<p>Свободна из тех, что DXMod видит.</p>}</div>}
  </div>;
});
