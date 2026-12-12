//! DXMod's own records keyed by a profile's name follow `renameProfile` (the folder already has
//! the new name): the DXMod settings (the build's active profile, the sort mode and mod locks of
//! the profile), «Машина времени» (its events, a restore of an older snapshot), the open update
//! batch of «Безопасное обновление», «Примерочная»'s and «Охотник»'s journals (`realProfile`),
//! the smart sort's undo record and its known names, «Автоперегенерация»'s last builds
//! (`regen\records\<profile>`) and undo copies, «Доктор сейвов»'s copies
//! (`saves-backup\<profile>`), the rows hidden in «Советы LOOT» and «Русификатор-радар». A record
//! that cannot be updated is logged: the rename itself is done.

use std::path::Path;

use doryx_core::Instance;
use doryx_core::text::{eq_fold, fold_case};
use serde_json::Value;

use crate::recovery::instance_data_dir;
use crate::state::Core;
use crate::timeline::store::write_durable;

/// Applies `f` to the JSON of `path` and writes it back (crash-safely) when `f` says it changed.
/// A missing file is nothing to do.
fn json_follow(core: &Core, path: &Path, f: impl FnOnce(&mut Value) -> bool) {
    let Ok(data) = std::fs::read(path) else { return };
    let mut v: Value = match serde_json::from_slice(&data) {
        Ok(v) => v,
        Err(e) => {
            core.log(&format!("profiles: {} not read to follow a rename: {e}", path.display()));
            return;
        }
    };
    if !f(&mut v) {
        return;
    }
    let out = serde_json::to_vec_pretty(&v).unwrap_or_default();
    if let Err(e) = write_durable(path, &out) {
        core.log(&format!("profiles: {} not updated after a rename: {e}", path.display()));
    }
}

/// Sets the string `key` of `v` to `to` when it names `from` (ignoring case).
fn follow_key(v: &mut Value, key: &str, from: &str, to: &str) -> bool {
    match v.get_mut(key) {
        Some(slot) if slot.as_str().is_some_and(|s| eq_fold(s, from)) => {
            *slot = Value::String(to.to_string());
            true
        }
        _ => false,
    }
}

/// Renames folder `from` to `to` (a change of case too) when it exists and `to` is free.
fn move_dir(core: &Core, from: &Path, to: &Path) {
    if !from.is_dir() || from == to {
        return;
    }
    let same = eq_fold(&from.to_string_lossy(), &to.to_string_lossy());
    if to.exists() && !same {
        core.log(&format!("profiles: {} kept: {} already exists", from.display(), to.display()));
        return;
    }
    if let Err(e) = crate::listedit::rename_folder(from, to) {
        core.log(&format!("profiles: {} not renamed to {}: {e}", from.display(), to.display()));
    }
}

impl Core {
    /// See the module docs. `active`: the renamed profile is the open one.
    pub(crate) fn pf_follow_rename(&self, inst: &Instance, from: &str, to: &str, active: bool) {
        let dxmod = instance_data_dir(inst);
        let key = crate::settings::instance_key(&inst.dir);
        if let Err(e) = self.settings.update(|st| {
            if let Some(i) = st.instances.get_mut(&key) {
                if i.active_profile.as_deref().is_some_and(|a| eq_fold(a, from)) {
                    i.active_profile = Some(to.to_string());
                }
                let old = i.profiles.keys().find(|k| eq_fold(k, from)).cloned();
                if let Some(old) = old
                    && let Some(state) = i.profiles.remove(&old)
                {
                    i.profiles.insert(to.to_string(), state);
                }
            }
        }) {
            self.log(&format!("profiles: DXMod settings of «{from}» not renamed: {e}"));
        }
        self.timeline_profile_renamed(inst, from, to, active);
        json_follow(self, &crate::update_batch::path(&dxmod), |v| {
            let mut any = false;
            if let Some(list) = v.get_mut("batches").and_then(Value::as_array_mut) {
                for b in list {
                    any |= follow_key(b, "profile", from, to);
                }
            }
            any
        });
        {
            // One try-on step at a time (another DXMod window may hold it: then logged).
            let _lock = crate::tryon::file_lock(&dxmod);
            let path = crate::tryon::tryon_dir(&dxmod).join(crate::tryon::FILE);
            json_follow(self, &path, |v| follow_key(v, "realProfile", from, to));
        }
        json_follow(self, &crate::hunt::hunt_paths(&dxmod).0, |v| follow_key(v, "realProfile", from, to));
        json_follow(self, &crate::sort::undo_path(inst), |v| follow_key(v, "profile", from, to));
        let old_known = crate::sort::known_path(&self.paths.data_dir, &inst.dir, from);
        let new_known = crate::sort::known_path(&self.paths.data_dir, &inst.dir, to);
        if old_known.is_file() {
            if old_known != new_known
                && !new_known.exists()
                && let Err(e) = std::fs::rename(&old_known, &new_known)
            {
                self.log(&format!("profiles: sort names of «{from}» not moved: {e}"));
            }
            json_follow(self, &new_known, |v| follow_key(v, "profile", from, to));
        }
        let regen = crate::regen::store::dir(&dxmod);
        let records = regen.join(crate::regen::store::RECORDS);
        move_dir(
            self,
            &records.join(crate::regen::store::safe_name(from)),
            &records.join(crate::regen::store::safe_name(to)),
        );
        // A rebuild's undo copy belongs to its profile.
        for e in std::fs::read_dir(regen.join(crate::regen::store::BACKUPS)).into_iter().flatten().flatten() {
            json_follow(self, &e.path().join(crate::regen::store::MANIFEST), |v| follow_key(v, "profile", from, to));
        }
        // Hidden «Советы LOOT» and «Русификатор-радар» rows: «instance|profile» (folded) keys.
        let key = |p: &str| format!("{}|{}", fold_case(&inst.dir.to_string_lossy()), fold_case(p));
        for file in [
            self.paths.data_dir.join("loot-advice").join("hidden.json"),
            self.paths.data_dir.join("ru-radar").join("hidden.json"),
        ] {
            json_follow(self, &file, |v| {
                let Some(map) = v.as_object_mut() else { return false };
                let (old, new) = (key(from), key(to));
                if old == new || map.contains_key(&new) {
                    return false;
                }
                match map.remove(&old) {
                    Some(x) => {
                        map.insert(new, x);
                        true
                    }
                    None => false,
                }
            });
        }
        let saves = dxmod.join(crate::saves::BACKUP_DIR);
        move_dir(self, &saves.join(crate::saves::folder_name(from)), &saves.join(crate::saves::folder_name(to)));
        self.tryon_session_changed();
        self.hunt_session_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_follow_ignoring_case_only_when_they_name_the_profile() {
        let mut v = serde_json::json!({"realProfile": "v5.4 lore", "other": "V5.4 LORE"});
        assert!(follow_key(&mut v, "realProfile", "V5.4 LORE", "Новый"));
        assert_eq!(v["realProfile"], "Новый");
        assert_eq!(v["other"], "V5.4 LORE");
        assert!(!follow_key(&mut v, "realProfile", "Другой", "X"));
        assert!(!follow_key(&mut v, "missing", "Новый", "X"));
    }
}
