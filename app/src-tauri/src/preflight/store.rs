//! `<instance>\dxmod\preflight.json`: the preflight mode and the ignored issues of an
//! instance. An ignore keeps the issue id and the hash of its items (see
//! [`super::Check::items`]): when the items change, the issue shows again.
//!
//! ```json
//! { "mode": "warn", "ignored": { "animations-empty": "3f2a…" } }
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;

use doryx_core::Instance;
use serde::{Deserialize, Serialize};

use crate::api::PreflightMode;
use crate::error::{AppError, AppResult};
use crate::recovery::instance_data_dir;

/// File name inside `<instance>\dxmod`.
pub const FILE: &str = "preflight.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub mode: PreflightMode,
    /// Issue id -> hash of its items (hex).
    pub ignored: BTreeMap<String, String>,
}

/// Where the store of an instance lives.
pub fn path(inst: &Instance) -> PathBuf {
    instance_data_dir(inst).join(FILE)
}

impl Store {
    /// Reads the store (defaults when it is missing or damaged). Never writes.
    pub fn load(inst: &Instance) -> Store {
        let mut s: Store = std::fs::read(path(inst))
            .ok()
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default();
        s.migrate();
        s
    }

    /// Ignores of the old check 10 (`generator-outdated:<tool>`) are ignores of
    /// `regen:<tool>` («Автоперегенерация»); like every ignore they show again when the items
    /// change.
    pub fn migrate(&mut self) {
        let old: Vec<String> = self
            .ignored
            .keys()
            .filter(|k| k.starts_with("generator-outdated:"))
            .cloned()
            .collect();
        for k in old {
            if let Some(h) = self.ignored.remove(&k) {
                let tool = k.trim_start_matches("generator-outdated:");
                self.ignored.entry(format!("regen:{tool}")).or_insert(h);
            }
        }
    }

    /// Writes the store (creates `<instance>\dxmod`).
    pub fn save(&self, inst: &Instance) -> AppResult<()> {
        let p = path(inst);
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| {
                AppError::new(format!("Не удалось создать папку {}: {e}", dir.display()))
            })?;
        }
        let data = serde_json::to_vec_pretty(self).unwrap_or_default();
        doryx_core::fsutil::atomic_write(&p, &data)
            .map_err(|e| AppError::new(format!("Не удалось сохранить {}: {e}", p.display())))
    }

    /// The issue is ignored with exactly these items.
    pub fn is_ignored(&self, id: &str, hash: u64) -> bool {
        self.ignored
            .get(id)
            .is_some_and(|h| *h == format!("{hash:016x}"))
    }

    pub fn ignore(&mut self, id: &str, hash: u64) {
        self.ignored.insert(id.to_string(), format!("{hash:016x}"));
    }

    pub fn unignore(&mut self, id: &str) {
        self.ignored.remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_follow_the_hash() {
        let mut s = Store::default();
        assert_eq!(s.mode, PreflightMode::Warn);
        s.ignore("animations-empty", 0xABC);
        assert!(s.is_ignored("animations-empty", 0xABC));
        assert!(!s.is_ignored("animations-empty", 0xABD), "items changed");
        assert!(!s.is_ignored("other", 0xABC));
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(json["mode"], "warn");
        assert_eq!(json["ignored"]["animations-empty"], "0000000000000abc");
        let back: Store = serde_json::from_value(json).unwrap();
        assert_eq!(back, s);
        s.unignore("animations-empty");
        assert!(!s.is_ignored("animations-empty", 0xABC));
        let partial: Store = serde_json::from_str(r#"{"mode":"block"}"#).unwrap();
        assert_eq!(partial.mode, PreflightMode::Block);
        assert!(partial.ignored.is_empty());
    }
}
