//! Rebinding (design note §3.4): `planRebind` / `rebindKey` build the INI edits of a binding
//! (its value in the file's own notation, the modifier fields the schema names, the other
//! settings of the same action) and hand them to the INI tab's writer: `plan_ini_edits` for the
//! plan (refusals, `INI_CHANGED` re-plan, undo text), `save_ini_edits_as` for the write (same
//! lock, hash check, blobs, «Машина времени» `ini` event titled «Клавиша «…» (…): F1 → F6»,
//! undo). There is no other write path.

use std::sync::Arc;

use doryx_insight::keymap::EBinding;
use doryx_insight::keymap_schema::{ModRole, Setting};
use doryx_insight::keys::{self, Chord, CodeSystem, Device, Parsed, ValueOpts};

use super::collect::{self, Built, Slot, WriteSpec};
use super::model::*;
use super::{EV_KEYMAP, store};
use crate::error::{AppError, AppResult};
use crate::ini::model::IniEdit;
use crate::state::Core;

/// The binding is not on the map any more.
pub(crate) fn stale() -> AppError {
    AppError::new("Клавиша не найдена — карта обновилась. Откройте её заново.")
}

/// «не назначена».
const UNBOUND: &str = "не назначена";

/// What a rebind writes.
struct Planned {
    file_id: String,
    sha: String,
    edits: Vec<IniEdit>,
    changes: Vec<KeyFileChange>,
    from: String,
    to: String,
    title: String,
    detail: String,
    /// The binding's chords after the change.
    chords: Vec<Chord>,
    mcm: bool,
}

fn opts<'a>(s: &'a Setting, unbound: &'a [String], device: Option<Device>) -> ValueOpts<'a> {
    ValueOpts { unbound, names: &s.names, table: &s.table, device, items: s.items, numeric_vk: s.numeric_vk() }
}

fn label_of(c: Option<Chord>) -> String {
    c.map_or_else(|| UNBOUND.to_string(), |c| c.label())
}

fn mods_label(m: u8) -> String {
    let mut v = Vec::new();
    for (bit, n) in [(keys::CTRL, "Ctrl"), (keys::SHIFT, "Shift"), (keys::ALT, "Alt")] {
        if m & bit != 0 {
            v.push(n);
        }
    }
    v.join(" / ")
}

/// One setting written: the edit and the plan's change line.
fn put(slot: &Slot, new: String, spec: &WriteSpec, edits: &mut Vec<IniEdit>, changes: &mut Vec<KeyFileChange>, detail: &mut Vec<String>) {
    let Some(key) = slot.setting.key.clone() else { return };
    if new == slot.raw && slot.present {
        return;
    }
    edits.push(IniEdit::Set { section: slot.setting.section.clone().unwrap_or_default(), key: key.clone(), value: new.clone() });
    let before = if slot.present { slot.raw.clone() } else { String::new() };
    changes.push(KeyFileChange { file: spec.file_name.clone(), line: slot.line, before: before.clone(), after: new.clone() });
    let shown = match &slot.setting.section {
        Some(s) => format!("[{s}] {key}"),
        None => key,
    };
    detail.push(format!("{shown} {} → {new}", if before.is_empty() { "(нет)".to_string() } else { before }));
}

/// The device in Russian, as what a mod reads (accusative) and as what cannot be put there.
fn device_words(d: Device) -> (&'static str, &'static str) {
    match d {
        Device::Keyboard => ("клавиатуру", "клавишу клавиатуры"),
        Device::Mouse => ("мышь", "кнопку мыши"),
        Device::Gamepad => ("геймпад", "кнопку геймпада"),
    }
}

/// The devices a mod reads from a setting (the schema's `devices`; absent = keyboard only), as
/// a Russian list: «клавиатуру и мышь».
fn reads_list(s: &Setting) -> String {
    let reads: Vec<&str> = if s.devices.is_empty() { vec!["клавиатуру"] } else { s.devices.iter().map(|x| device_words(*x).0).collect() };
    match reads.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} и {last}", rest.join(", ")),
        _ => reads.join(""),
    }
}

/// Why a code of `d` cannot be written into this setting: the mod does not read that device
/// there. Russian.
fn device_refusal(owner: &str, s: &Setting, d: Device) -> Option<String> {
    if s.accepts(d) {
        return None;
    }
    Some(format!("Мод «{owner}» читает здесь только {} — {} сюда назначить нельзя.", reads_list(s), device_words(d).1))
}

/// [`device_refusal`] for an `also` setting (the action's key kept in one more setting, which the
/// panel does not show): names it.
fn also_refusal(owner: &str, s: &Setting, d: Device) -> Option<String> {
    if s.accepts(d) {
        return None;
    }
    Some(format!(
        "Мод «{owner}» хранит эту клавишу ещё и в {}, а там читает только {} — {} назначить нельзя.",
        s.label(),
        reads_list(s),
        device_words(d).1
    ))
}

/// The «no key» values a field is unbound with: its own; for the value field the binding's
/// (the schema documents them there); for the gamepad field the binding's too when it is written
/// in the value's code system; an `also` field only its own (another notation may not take the
/// value's «no key»).
fn field_unbound(spec: &WriteSpec, slot: &Slot, kind: Field) -> Vec<String> {
    if !slot.setting.unbound.is_empty() {
        return slot.setting.unbound.clone();
    }
    match kind {
        Field::Value => spec.unbound.clone(),
        Field::Gamepad if slot.setting.codes == spec.value.setting.codes => spec.unbound.clone(),
        _ => Vec::new(),
    }
}

/// Which field of a binding.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Value,
    Also,
    Gamepad,
}

/// The edits, the plan's change lines and the timeline detail parts of a rebind.
type Edits = (Vec<IniEdit>, Vec<KeyFileChange>, Vec<String>);

/// «Снять»: every field of the binding that holds a key gets its own documented «no key»
/// (`planRebind(id, null)` unbinds the binding, the gamepad field too); a field that holds a key
/// without one refuses the whole plan.
fn unbind(spec: &WriteSpec, kb: &KeyBinding) -> Result<Edits, String> {
    let mut fields: Vec<(&Slot, Field)> = vec![(&spec.value, Field::Value)];
    fields.extend(spec.also.iter().map(|a| (a, Field::Also)));
    if let Some(g) = &spec.gamepad {
        fields.push((g, Field::Gamepad));
    }
    let mut edits = Vec::new();
    let mut changes = Vec::new();
    let mut detail = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for (slot, kind) in fields {
        let s = &slot.setting;
        let own = field_unbound(spec, slot, kind);
        // Already «no key» by what the map read (the binding's list included), or nothing to
        // write (a fixed key has no setting).
        let mut read_as: Vec<String> = own.clone();
        read_as.extend(spec.unbound.iter().cloned());
        let device = (kind == Field::Gamepad).then_some(Device::Gamepad);
        let holds = match keys::parse_value(&slot.raw, s.codes, &opts(s, &read_as, device)) {
            Parsed::Unbound => false,
            Parsed::Chord(c) => c.code != 0 || c.mods != 0,
            Parsed::GameEvent(_) => true,
            Parsed::Bad => {
                let t = slot.raw.trim().trim_matches('"').trim();
                !(t.is_empty() || keys::parse_int(t) == Some(0))
            }
        };
        if !holds || s.key.is_none() {
            continue;
        }
        if own.is_empty() {
            missing.push(s.label());
            continue;
        }
        let v = keys::print_value(None, s.codes, &slot.raw, &opts(s, &own, device))?;
        put(slot, v, spec, &mut edits, &mut changes, &mut detail);
    }
    if !missing.is_empty() {
        return Err(format!(
            "DXMod не знает, какое значение у мода «{}» значит «не назначена» ({}) — снять клавишу нельзя.",
            kb.owner,
            missing.join(", ")
        ));
    }
    Ok((edits, changes, detail))
}

/// The edits of a rebind (`Err`: why it cannot be done, Russian).
fn plan(b: &Built, kb: &KeyBinding, chord: Option<&KeyChord>) -> Result<Planned, String> {
    let spec = b.specs.get(&kb.id).ok_or_else(|| kb.read_only_reason.clone().unwrap_or_else(|| "Эту клавишу DXMod только показывает.".into()))?;
    let file = kb.file.as_ref().ok_or("Файл клавиши неизвестен.")?;
    let new = match chord {
        Some(c) => Some(c.to_chord().ok_or("Такой клавиши нет.")?),
        None => None,
    };
    let current: Vec<Chord> = kb.chords.iter().filter_map(KeyChord::to_chord).collect();
    let Some(c) = new else {
        let (edits, changes, detail) = unbind(spec, kb)?;
        let from = if current.is_empty() { UNBOUND.to_string() } else { current.iter().map(Chord::label).collect::<Vec<_>>().join(", ") };
        let title = format!("Клавиша «{}» ({}): {from} → {UNBOUND}", kb.action, kb.owner);
        let detail = format!("{}: {}", spec.file_name, if detail.is_empty() { "без изменений".to_string() } else { detail.join("; ") });
        return Ok(Planned {
            file_id: spec.file_id.clone(),
            sha: file.sha256.clone(),
            edits,
            changes,
            from,
            to: UNBOUND.into(),
            title,
            detail,
            chords: Vec::new(),
            mcm: spec.mcm,
        });
    };
    let dev = c.device().ok_or("Такой клавиши нет.")?;
    let pad = dev == Device::Gamepad;
    // Which value is written: the gamepad field for a gamepad key when the mod has one; which
    // of the binding's chords that value holds (`Some(true)`: gamepad ones, `Some(false)`: the
    // others, `None`: all).
    let (slot, side): (&Slot, Option<bool>) = match (&spec.gamepad, pad) {
        (Some(g), true) => (g, Some(true)),
        (Some(_), false) => (&spec.value, Some(false)),
        (None, _) => (&spec.value, None),
    };
    // The mod must read that device there (a keyboard-only field given a mouse button would
    // silently stop working).
    if let Some(r) = device_refusal(&kb.owner, &slot.setting, dev) {
        return Err(r);
    }
    // The action's other settings (`also`) follow the value field, never the gamepad field: each
    // must read the device too and is written with the same key, so none keeps an old key the
    // map would no longer show — a pad button put into the value field of a mod without a
    // gamepad field included (second review, finding 3). One that cannot take it refuses the
    // plan before anything is written.
    let with_also = side != Some(true);
    if with_also && let Some(r) = spec.also.iter().find_map(|a| also_refusal(&kb.owner, &a.setting, dev)) {
        return Err(r);
    }
    let in_slot = |c: &Chord| side.is_none_or(|p| (c.device() == Some(Device::Gamepad)) == p);
    let from = label_of(current.iter().copied().find(|c| in_slot(c)));
    let to = label_of(new);
    let mut edits = Vec::new();
    let mut changes = Vec::new();
    let mut detail = Vec::new();
    let s = &slot.setting;
    let device = Some(dev).filter(|d| *d == Device::Gamepad);
    let embedded = matches!(s.codes, CodeSystem::List | CodeSystem::Combo | CodeSystem::Enum);
    let main = if embedded || pad { c } else { Chord::key(c.code) };
    if pad && c.mods != 0 {
        return Err("У кнопок геймпада не бывает Ctrl / Shift / Alt.".into());
    }
    let v = keys::print_value(Some(main), s.codes, &slot.raw, &opts(s, &spec.unbound, device))?;
    put(slot, v, spec, &mut edits, &mut changes, &mut detail);
    if with_also {
        for a in spec.also.iter() {
            let av = keys::print_value(Some(main), a.setting.codes, &a.raw, &opts(&a.setting, &spec.unbound, device))?;
            put(a, av, spec, &mut edits, &mut changes, &mut detail);
        }
    }
    if !embedded && !pad {
        let mut left = c.mods;
        for (role, bit, ms) in &spec.modifiers {
            match role {
                ModRole::Fixed => {
                    let bit = bit.unwrap_or(0);
                    if c.mods & bit == 0 {
                        return Err(format!("Мод всегда требует {} у этой клавиши.", mods_label(bit)));
                    }
                    left &= !bit;
                }
                ModRole::Flag => {
                    let bit = bit.unwrap_or(0);
                    let on = c.mods & bit != 0;
                    match ms {
                        Some(m) => {
                            if m.setting.codes != CodeSystem::Flag {
                                // Not a flag: leave it unless it must change.
                                if on {
                                    return Err(format!("{} у этого мода задаётся не флагом — DXMod его не меняет.", mods_label(bit)));
                                }
                            } else {
                                put(m, keys::print_flag(on, &m.raw), spec, &mut edits, &mut changes, &mut detail);
                            }
                        }
                        None if on => {
                            return Err(format!(
                                "Настройки {} нет в файле — DXMod не добавляет её сам.",
                                mods_label(bit)
                            ));
                        }
                        None => {}
                    }
                    left &= !bit;
                }
                ModRole::Key | ModRole::Combo => {
                    let Some(m) = ms else { continue };
                    let mo = opts(&m.setting, &m.setting.unbound, None);
                    let cur = keys::parse_value(&m.raw, m.setting.codes, &mo);
                    let pick = [keys::CTRL, keys::SHIFT, keys::ALT].into_iter().find(|b| left & b != 0);
                    match pick {
                        Some(bit) => {
                            let code = match bit {
                                keys::CTRL => keys::DIK_LCTRL,
                                keys::SHIFT => keys::DIK_LSHIFT,
                                _ => keys::DIK_LALT,
                            };
                            let already = matches!(cur, Parsed::Chord(x) if keys::modifier_bit(x.code) == bit);
                            if !already {
                                let v = keys::print_value(Some(Chord::key(code)), m.setting.codes, &m.raw, &mo)?;
                                put(m, v, spec, &mut edits, &mut changes, &mut detail);
                            }
                            left &= !bit;
                        }
                        None => {
                            // No modifier wanted: unbind a modifier key, keep a held
                            // non-modifier key (the owner did not choose it here).
                            if let Parsed::Chord(x) = cur
                                && keys::modifier_bit(x.code) != 0
                            {
                                let v = keys::print_value(None, m.setting.codes, &m.raw, &mo)
                                    .map_err(|_| "Модификатор этой клавиши DXMod снять не может: мод не описывает «без модификатора».".to_string())?;
                                put(m, v, spec, &mut edits, &mut changes, &mut detail);
                            }
                        }
                    }
                }
            }
        }
        if left != 0 {
            return Err(format!("Этот мод не поддерживает {} у этой клавиши.", mods_label(left)));
        }
    }
    // The binding's chords after the change.
    let mut chords: Vec<Chord> = current.iter().copied().filter(|c| !in_slot(c)).collect();
    chords.insert(0, c);
    let title = format!("Клавиша «{}» ({}): {from} → {to}", kb.action, kb.owner);
    let detail = format!("{}: {}", spec.file_name, if detail.is_empty() { "без изменений".to_string() } else { detail.join("; ") });
    Ok(Planned {
        file_id: spec.file_id.clone(),
        sha: file.sha256.clone(),
        edits,
        changes,
        from,
        to,
        title,
        detail,
        chords,
        mcm: spec.mcm,
    })
}

/// The engine input with this binding's chords replaced.
fn simulate(b: &Built, kb: &KeyBinding, chords: &[Chord]) -> Vec<EBinding> {
    let mut v = b.engine.clone();
    match v.iter_mut().find(|x| x.id == kb.id) {
        Some(x) => x.chords = chords.to_vec(),
        None => {
            {
                v.push(EBinding {
                    id: kb.id.clone(),
                    owner: kb.owner.clone(),
                    action: kb.action.clone(),
                    game: false,
                    chords: chords.to_vec(),
                    trigger: match kb.trigger {
                        KeyTrigger::Press => doryx_insight::keymap_schema::Trigger::Press,
                        KeyTrigger::Hold => doryx_insight::keymap_schema::Trigger::Hold,
                        KeyTrigger::Double => doryx_insight::keymap_schema::Trigger::Double,
                        KeyTrigger::Modifier => doryx_insight::keymap_schema::Trigger::Modifier,
                    },
                    contexts: kb.contexts.clone(),
                    active: kb.active,
                    inactive_reason: kb.inactive_reason.clone(),
                    reliability: match kb.reliability {
                        KeyReliability::Exact => doryx_insight::keymap::Reliability::Exact,
                        KeyReliability::Schema => doryx_insight::keymap::Reliability::Schema,
                        KeyReliability::Possible => doryx_insight::keymap::Reliability::Possible,
                        KeyReliability::SaveDefault => doryx_insight::keymap::Reliability::SaveDefault,
                    },
                    event: None,
                    held: None,
                    follows: None,
                });
            }
        }
    }
    v
}

const TAKES_EFFECT: &str = "Вступит в силу при следующем запуске игры.";
const TAKES_EFFECT_MCM: &str = "Вступит в силу при следующем запуске игры. Если клавиша не сменилась, переназначьте её в MCM мода — некоторые моды запоминают клавишу в сохранении.";
const REWRITTEN: &str = "Мод переписывает этот файл при запуске игры. DXMod меняет его, пока игра закрыта, — плагин сохранит ваше значение.";

impl Core {
    /// A binding of the map, or the refusal of a save-held default.
    fn keymap_binding<'b>(&self, b: &'b Built, id: &str) -> AppResult<Result<&'b KeyBinding, String>> {
        if let Some(kb) = b.binding(id) {
            return Ok(Ok(kb));
        }
        for m in &b.map.invisible {
            if m.defaults.iter().any(|d| d.id == id) {
                return Ok(Err(m.text.clone()));
            }
        }
        Err(stale())
    }

    /// `planRebind` (read-only): what a rebind would write, new conflicts, refusals.
    pub fn plan_rebind(&self, binding_id: &str, chord: Option<&KeyChord>) -> AppResult<KeyRebindPlan> {
        self.wait_ready();
        let b = self.keymap_built(false)?;
        let kb = match self.keymap_binding(&b, binding_id)? {
            Ok(kb) => kb,
            Err(text) => {
                return Ok(KeyRebindPlan {
                    binding_id: binding_id.to_string(),
                    from: String::new(),
                    to: label_of(chord.and_then(KeyChord::to_chord)),
                    file_changes: Vec::new(),
                    new_conflicts: Vec::new(),
                    resolved: Vec::new(),
                    takes_effect: String::new(),
                    undo: String::new(),
                    blocked: Some(text),
                    warnings: Vec::new(),
                });
            }
        };
        let from_now = label_of(kb.chords.first().and_then(KeyChord::to_chord));
        let to_now = label_of(chord.and_then(KeyChord::to_chord));
        let mut out = KeyRebindPlan {
            binding_id: binding_id.to_string(),
            from: from_now,
            to: to_now,
            file_changes: Vec::new(),
            new_conflicts: Vec::new(),
            resolved: Vec::new(),
            takes_effect: TAKES_EFFECT.into(),
            undo: String::new(),
            blocked: None,
            warnings: Vec::new(),
        };
        if !kb.editable && !b.specs.contains_key(&kb.id) {
            out.blocked = kb.read_only_reason.clone().or_else(|| Some("Эту клавишу DXMod только показывает.".into()));
            return Ok(out);
        }
        let p = match plan(&b, kb, chord) {
            Ok(p) => p,
            Err(e) => {
                out.blocked = Some(e);
                return Ok(out);
            }
        };
        out.from = p.from.clone();
        out.to = p.to.clone();
        out.file_changes = p.changes.clone();
        if p.mcm {
            out.takes_effect = TAKES_EFFECT_MCM.into();
        }
        if !p.edits.is_empty() {
            let ini = self.plan_ini_edits(&p.file_id, &p.sha, &p.edits)?;
            out.blocked = ini.blocked.clone();
            out.undo = ini.undo.clone();
            out.warnings.extend(ini.warnings.iter().filter(|w| !w.starts_with("Мод переписывает этот файл")).cloned());
        } else {
            out.warnings.push("Клавиша уже такая — менять нечего.".into());
        }
        if !kb.editable && out.blocked.is_none() {
            out.blocked = kb.read_only_reason.clone();
        }
        if kb.rewritten_by_game {
            out.warnings.push(REWRITTEN.into());
        }
        if let Some(c) = chord.and_then(KeyChord::to_chord) {
            if c.device() == Some(Device::Keyboard) && !keys::on_keyboard(c.code) {
                out.warnings.push(format!("{} — такой клавиши на обычной клавиатуре нет.", c.label()));
            } else if keys::is_numpad(c.code) {
                out.warnings.push(format!("{} — клавиша нумпада: на клавиатуре без нумпада её нет.", c.label()));
            }
        }
        // Conflicts after the change.
        let store = store::load(&self.ini_ctx()?.dxmod).unwrap_or_default();
        let after = collect::conflicts_of(&simulate(&b, kb, &p.chords), &store);
        let before_ids: std::collections::HashSet<&str> = b.map.conflicts.iter().map(|c| c.id.as_str()).collect();
        let after_ids: std::collections::HashSet<String> = after.iter().map(|c| c.id.clone()).collect();
        out.new_conflicts = after
            .into_iter()
            .filter(|c| c.bindings.contains(&kb.id) && !before_ids.contains(c.id.as_str()) && c.severity != KeyConflictSeverity::Info)
            .collect();
        out.resolved = b
            .map
            .conflicts
            .iter()
            .filter(|c| c.bindings.contains(&kb.id) && !after_ids.contains(&c.id))
            .map(|c| c.id.clone())
            .collect();
        Ok(out)
    }

    /// `rebindKey`: the click is the consent. Writes through the INI tab's writer (rejects
    /// `INI_CHANGED: …` when the file changed since the map was read, or a Russian refusal);
    /// the new map.
    pub fn rebind_key(self: &Arc<Self>, binding_id: &str, chord: Option<&KeyChord>, sha256: &str) -> AppResult<KeyMap> {
        self.wait_ready();
        let b = self.keymap_built(false)?;
        let kb = match self.keymap_binding(&b, binding_id)? {
            Ok(kb) => kb,
            Err(text) => return Err(AppError::new(text)),
        };
        if !kb.editable && !b.specs.contains_key(&kb.id) {
            return Err(AppError::new(kb.read_only_reason.clone().unwrap_or_else(|| "Эту клавишу DXMod только показывает.".into())));
        }
        let p = plan(&b, kb, chord).map_err(AppError::new)?;
        if !kb.editable
            && let Some(r) = &kb.read_only_reason
        {
            return Err(AppError::new(r.clone()));
        }
        if !p.edits.is_empty() {
            self.save_ini_edits_as(&p.file_id, sha256, &p.edits, Some((p.title.clone(), p.detail.clone())))?;
            self.log(&format!("keymap: {} — {}", p.title, p.detail));
        }
        let b = self.keymap_built(true)?;
        let map = self.keymap_view(&b)?;
        self.events.emit(EV_KEYMAP, serde_json::to_value(&map).unwrap_or_default());
        Ok(map)
    }
}
