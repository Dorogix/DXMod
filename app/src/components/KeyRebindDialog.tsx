import { useEffect, useRef, useState } from 'react';
import { api } from '../api';
import type { IniDocument, KeyBinding, KeyChord, KeyDevice, KeyMap, KeyModifier, KeyRebindPlan, TimelineEvent } from '../api/contract';
import { Modal } from './Dialogs';
import { KeyMapBoard, DeviceTabs, type KeyLegend } from './KeyMapBoard';
import { chordName, codeToDik, supportsModifiers } from './keymapKeys';

const message=(e:unknown)=>e instanceof Error?e.message:String(e);
export interface KeySaveResult { binding:KeyBinding;plan:KeyRebindPlan;event:TimelineEvent|null;before?:IniDocument }
export function KeyRebindDialog({binding,unbind,map,tkl,legend,onClose,onSaved}:{binding:KeyBinding;unbind:boolean;map:KeyMap;tkl:boolean;legend:KeyLegend;onClose:()=>void;onSaved:(map:KeyMap,result:KeySaveResult)=>void}) {
  const [chord,setChord]=useState<KeyChord|null>(unbind?null:binding.chords[0]??null),[device,setDevice]=useState<KeyDevice>(binding.chords[0]?.device??'keyboard');
  const [plan,setPlan]=useState<KeyRebindPlan|null>(null),[sha,setSha]=useState(''),[suggestions,setSuggestions]=useState<KeyChord[]>([]);
  const [error,setError]=useState(''),[stale,setStale]=useState(false),[revision,setRevision]=useState(0),[busy,setBusy]=useState(false),[planning,setPlanning]=useState(false),[hint,setHint]=useState('');
  const capture=useRef<HTMLButtonElement>(null),lock=useRef(false),active=useRef(true);
  useEffect(()=>{active.current=true;const timer=setTimeout(()=>capture.current?.focus(),40);return()=>{active.current=false;clearTimeout(timer);};},[]);
  useEffect(()=>{let live=true;void api.suggestFreeKeys(binding.id,{tkl,limit:6}).then(v=>{if(live)setSuggestions(v);}).catch(e=>{if(live)setHint(message(e));});return()=>{live=false;};},[binding.id,tkl,revision]);
  useEffect(()=>{
    let live=true;setPlan(null);setSha('');setPlanning(true);setError('');
    void (async()=>{
      try {const current=await api.getKeyMap();const fresh=current.bindings.find(b=>b.id===binding.id);if(!fresh?.file)throw new Error('Назначение изменилось — откройте его заново.');const next=await api.planRebind(binding.id,chord);if(live){setPlan(next);setSha(fresh.file.sha256);setStale(false);}}
      catch(e){if(live)setError(message(e));}
      finally{if(live)setPlanning(false);}
    })();return()=>{live=false;};
  },[binding.id,chord,revision]);
  const choose=(c:KeyChord)=>{if(busy||stale)return;setHint('');setChord({...c,mods:supportsModifiers(binding)?chord?.mods??[]:[]});};
  const save=async()=>{
    if(lock.current||!plan||plan.blocked||!sha||stale)return;lock.current=true;setBusy(true);setError('');
    let off=()=>{};
    try {
      const before=binding.file?.id?await api.getIniFile(binding.file.id).catch(()=>undefined):undefined;
      const previous=new Set((await api.listTimeline({limit:200,before:null}).catch(()=>[])).map(e=>e.id));let recorded:TimelineEvent|null=null;
      const relevant=(e:TimelineEvent)=>e.kind==='ini'&&!previous.has(e.id)&&e.fileEdits?.some(f=>f.path.toLowerCase()===binding.file?.path.toLowerCase());
      off=api.onTimeline(e=>{if(relevant(e))recorded=e;});
      const next=await api.rebindKey(binding.id,chord,sha);
      if(!recorded) recorded=(await api.listTimeline({limit:200,before:null}).catch(()=>[])).find(relevant)??null;
      if(active.current)onSaved(next,{binding,plan,event:recorded,before});
    } catch(e) {if(active.current){setError(message(e));if(message(e).startsWith('INI_CHANGED:')){setStale(true);setPlan(null);setSha('');}}}
    finally{off();lock.current=false;if(active.current)setBusy(false);}
  };
  return <Modal title={unbind?'Снять клавишу':`Переназначить «${binding.action}»`} subtitle={binding.owner} onClose={()=>{if(!busy)onClose();}} wide className="km-dialog">
    <p>Нажмите клавишу или выберите её на клавиатуре. Esc — отмена.</p>
    <button className="km-capture" ref={capture} disabled={busy||stale} onKeyDown={e=>{
      if(e.code==='Escape'||e.code==='Tab')return;
      e.preventDefault();e.stopPropagation();
      if(['PrintScreen','Pause','MetaLeft','MetaRight'].includes(e.code)){setHint('PrintScreen / Pause / Win выбираются только щелчком на клавиатуре.');return;}
      const code=codeToDik[e.code];if(code===undefined){setHint('Эту клавишу выберите щелчком на карте.');return;}
      const modifierOnly=['ControlLeft','ControlRight','ShiftLeft','ShiftRight','AltLeft','AltRight'].includes(e.code);
      if(modifierOnly&&supportsModifiers(binding)){setHint('Модификатор удерживается — нажмите основную клавишу.');return;}
      setDevice('keyboard');setHint('');setChord({device:'keyboard',code,mods:supportsModifiers(binding)?[...(e.ctrlKey?['ctrl' as const]:[]),...(e.shiftKey?['shift' as const]:[]),...(e.altKey?['alt' as const]:[])]:[]});
    }}><span>Нажмите клавишу…</span><strong aria-live="polite">{chordName(chord)}</strong><small>{hint||'Раскладка Windows не влияет на захват клавиши.'}</small></button>
    {supportsModifiers(binding)&&<fieldset className="km-modifiers" disabled={busy||stale}><legend>С Ctrl / Shift / Alt</legend>{(['ctrl','shift','alt'] as KeyModifier[]).map(m=><label key={m}><input type="checkbox" checked={chord?.mods.includes(m)??false} onChange={e=>{if(chord)setChord({...chord,mods:e.target.checked?[...chord.mods,m]:chord.mods.filter(v=>v!==m)});}}/>{m==='ctrl'?'Ctrl':m==='shift'?'Shift':'Alt'}</label>)}</fieldset>}
    <div className="km-picker-tools"><DeviceTabs device={device} onChange={setDevice}/><button className="button small-button" disabled={busy||stale} onClick={()=>setChord(null)}>Снять</button></div>
    <KeyMapBoard device={device} tkl={tkl} legend={legend} bindings={map.bindings} conflicts={map.conflicts} selected={chord} onSelect={choose} picker/>
    <div className="km-suggestions"><span>Свободные рядом</span>{suggestions.map(c=><button key={`${c.device}:${c.code}`} className="button small-button" disabled={busy||stale} onClick={()=>{setDevice(c.device);choose(c);}}>{chordName(c)}</button>)}</div>
    <p className="km-muted">Свободные — из тех, что DXMod видит. Клавиши в сейве могут занимать их.</p>
    {planning&&<p role="status">Проверяем план…</p>}
    {error&&<div className="km-error" role="alert">{error}{stale&&<button className="button" onClick={()=>setRevision(r=>r+1)}>Проверить новый план</button>}</div>}
    {plan&&<div className="km-plan" data-testid="keymap-plan"><h3>{plan.from} → {plan.to}</h3>{plan.fileChanges.map((f,i)=><p key={i}><span>{f.file}{f.line!==null?`, строка ${f.line}`:''}</span><code>{f.before||'«пусто»'} → {f.after||'«пусто»'}</code></p>)}<p>{plan.newConflicts.length?`Новых конфликтов / пересечений: ${plan.newConflicts.length}`:'Новых конфликтов нет.'}</p>{plan.newConflicts.map(c=><p className={c.severity==='conflict'?'km-red':'km-amber'} key={c.id}>{c.text}</p>)}<p>Устранится конфликтов / пересечений: {plan.resolved.length}</p><p>{plan.takesEffect}</p><p>{plan.undo}</p>{plan.warnings.map(w=><p className="km-amber" key={w}>{w}</p>)}{plan.blocked&&<p className="km-error">{plan.blocked}</p>}</div>}
    <footer><button className="button" disabled={busy} onClick={onClose}>Отмена</button><button className="button primary" disabled={busy||planning||stale||!plan||!!plan.blocked||!sha} onClick={()=>void save()}>{busy?'Сохраняем…':'Сохранить'}</button></footer>
  </Modal>;
}
