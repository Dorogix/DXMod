//! DXMod's own settings and state, stored portable as JSON in `dxmod-data\settings.json`
//! next to the exe (never inside the MO2 instance, never in %APPDATA%): recent
//! instances, the profile DXMod uses per instance, the owner's own build name per
//! instance, the sort mode per profile and the mod locks (MO2 has no mod locks). Per-instance runtime data (Root deployment state,
//! profile backups) lives in `<instance>\dxmod` instead: see `recovery` and `backup`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::api::SortMode;
use crate::error::{AppError, AppResult};

const FILE_NAME: &str = "settings.json";
const MAX_RECENT: usize = 10;

/// Per-profile state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProfileState {
    pub sort_mode: SortMode,
    /// Mod folder names that smart sort must not move.
    pub locked_mods: Vec<String>,
}

/// The owner's own name of a build, shown on the dark stage. The modlist author's name
/// (the title of MO2's primary executable) is never used for it. Stored only here, never
/// in the MO2 instance. Values are normalised by [`BuildName::normalize`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildName {
    pub title: String,
    /// `None` = the stage shows the active profile name instead.
    #[serde(default)]
    pub subtitle: Option<String>,
}

impl BuildName {
    /// Longest title, in characters.
    pub const TITLE_MAX: usize = 48;
    /// Longest subtitle, in characters.
    pub const SUBTITLE_MAX: usize = 64;

    /// Normalises a `setBuildName` request: control characters are dropped, whitespace
    /// runs (line breaks and tabs too) become one space, both ends are trimmed. An empty
    /// title clears the name (`Ok(None)`); an empty subtitle becomes `None`. Too long
    /// values are refused with a Russian message (nothing is cut silently).
    pub fn normalize(title: Option<&str>, subtitle: Option<&str>) -> AppResult<Option<BuildName>> {
        let title = one_line(title.unwrap_or_default());
        if title.is_empty() {
            return Ok(None);
        }
        let subtitle = one_line(subtitle.unwrap_or_default());
        let (t, s) = (title.chars().count(), subtitle.chars().count());
        if t > Self::TITLE_MAX {
            return Err(AppError::new(format!(
                "Название сборки слишком длинное: {t} символов, можно не больше {}.",
                Self::TITLE_MAX
            )));
        }
        if s > Self::SUBTITLE_MAX {
            return Err(AppError::new(format!(
                "Подзаголовок сборки слишком длинный: {s} символов, можно не больше {}.",
                Self::SUBTITLE_MAX
            )));
        }
        Ok(Some(BuildName {
            title,
            subtitle: (!subtitle.is_empty()).then_some(subtitle),
        }))
    }
}

/// `s` as one line: control characters dropped, whitespace runs collapsed, ends trimmed.
fn one_line(s: &str) -> String {
    let visible: String = s
        .chars()
        .filter(|c| !c.is_control() || c.is_whitespace())
        .collect();
    visible.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Per-instance state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InstanceState {
    /// Profile DXMod opens (MO2's `selected_profile` is left untouched).
    pub active_profile: Option<String>,
    pub profiles: BTreeMap<String, ProfileState>,
    /// Automatic sections for installed mods (`None` = defaults: on, create missing).
    pub auto_sections: Option<doryx_insight::AutoSectionsSettings>,
    /// The owner's own build name (`None` = not named yet: the stage shows «Моя сборка»).
    pub build_name: Option<BuildName>,
    /// «Пульс Papyrus» (`None` = on).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pulse_enabled: Option<bool>,
}

/// The whole settings file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub version: u32,
    /// Instance opened automatically on startup.
    pub last_instance: Option<String>,
    /// Most recent first.
    pub recent_instances: Vec<String>,
    /// Keyed by the lower-cased instance folder.
    pub instances: BTreeMap<String, InstanceState>,
    /// «Помощник установки» (global, not per build): beginner / experienced, Nexus lookups.
    pub install_helper: crate::helper::InstallHelperSettings,
    /// «Разбор вылета» (global): `off` or `base` (the offline «База известных вылетов»).
    pub crash_explain: crate::crash_explain::CrashExplainSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: 1,
            last_instance: None,
            recent_instances: Vec::new(),
            instances: BTreeMap::new(),
            install_helper: crate::helper::InstallHelperSettings::default(),
            crash_explain: crate::crash_explain::CrashExplainSettings::default(),
        }
    }
}

/// Key of an instance folder in [`Settings::instances`].
pub fn instance_key(dir: &Path) -> String {
    dir.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_lowercase()
}

impl Settings {
    /// Remembers `dir` as the last and most recent instance.
    pub fn remember_instance(&mut self, dir: &Path) {
        let s = dir.to_string_lossy().into_owned();
        let key = instance_key(dir);
        self.recent_instances
            .retain(|r| instance_key(Path::new(r)) != key);
        self.recent_instances.insert(0, s.clone());
        self.recent_instances.truncate(MAX_RECENT);
        self.last_instance = Some(s);
    }

    /// State of an instance, created on demand.
    pub fn instance_mut(&mut self, dir: &Path) -> &mut InstanceState {
        self.instances.entry(instance_key(dir)).or_default()
    }

    /// State of an instance, if any.
    pub fn instance(&self, dir: &Path) -> Option<&InstanceState> {
        self.instances.get(&instance_key(dir))
    }

    /// State of a profile, if any.
    pub fn profile(&self, dir: &Path, profile: &str) -> Option<&ProfileState> {
        self.instance(dir)?.profiles.get(profile)
    }

    /// State of a profile, created on demand.
    pub fn profile_mut(&mut self, dir: &Path, profile: &str) -> &mut ProfileState {
        self.instance_mut(dir)
            .profiles
            .entry(profile.to_string())
            .or_default()
    }
}

/// The settings file with its in-memory copy.
pub struct SettingsStore {
    path: PathBuf,
    data: Mutex<Settings>,
}

impl SettingsStore {
    /// Loads `<data_dir>\settings.json`. A damaged file is kept as `settings.json.bad`
    /// and defaults are used.
    pub fn load(data_dir: &Path) -> SettingsStore {
        let path = data_dir.join(FILE_NAME);
        let data = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
                Ok(s) => s,
                Err(_) => {
                    let _ = std::fs::copy(&path, data_dir.join(format!("{FILE_NAME}.bad")));
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        };
        SettingsStore {
            path,
            data: Mutex::new(data),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Settings> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reads the settings.
    pub fn read<R>(&self, f: impl FnOnce(&Settings) -> R) -> R {
        f(&self.lock())
    }

    /// Changes the settings and saves them.
    pub fn update<R>(&self, f: impl FnOnce(&mut Settings) -> R) -> AppResult<R> {
        let mut data = self.lock();
        let r = f(&mut data);
        let json = serde_json::to_vec_pretty(&*data)
            .map_err(|e| AppError::new(format!("Не удалось сохранить настройки DXMod: {e}")))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| {
                AppError::new(format!(
                    "Не удалось создать папку настроек {}: {e}",
                    dir.display()
                ))
            })?;
        }
        doryx_core::fsutil::atomic_write(&self.path, &json).map_err(|e| {
            AppError::new(format!(
                "Не удалось сохранить настройки DXMod ({}): {e}",
                self.path.display()
            ))
        })?;
        Ok(r)
    }

    /// Path of the settings file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_recent_list() {
        let dir = std::env::temp_dir().join(format!("dxmod-settings-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SettingsStore::load(&dir);
        store
            .update(|s| {
                s.remember_instance(Path::new(r"D:\A"));
                s.remember_instance(Path::new(r"D:\B"));
                s.remember_instance(Path::new(r"d:\a\"));
                s.profile_mut(Path::new(r"D:\A"), "P").sort_mode = SortMode::Auto;
                s.profile_mut(Path::new(r"D:\A"), "P")
                    .locked_mods
                    .push("SkyUI".into());
            })
            .unwrap();
        let again = SettingsStore::load(&dir);
        again.read(|s| {
            assert_eq!(s.recent_instances, [r"d:\a\", r"D:\B"]);
            assert_eq!(s.last_instance.as_deref(), Some(r"d:\a\"));
            let p = s.profile(Path::new(r"D:\a"), "P").unwrap();
            assert_eq!(p.sort_mode, SortMode::Auto);
            assert_eq!(p.locked_mods, ["SkyUI"]);
        });
        std::fs::write(dir.join(FILE_NAME), "{ broken").unwrap();
        let broken = SettingsStore::load(&dir);
        broken.read(|s| assert!(s.last_instance.is_none()));
        assert!(dir.join("settings.json.bad").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_name_normalize_and_limits() {
        let n = |t: Option<&str>, s: Option<&str>| BuildName::normalize(t, s).unwrap();
        assert_eq!(
            n(Some("  Моя\tсборка \n DoryX  "), Some("  V1   Своя ")),
            Some(BuildName {
                title: "Моя сборка DoryX".into(),
                subtitle: Some("V1 Своя".into())
            })
        );
        // Empty or whitespace title clears the name, whatever the subtitle.
        assert_eq!(n(None, Some("x")), None);
        assert_eq!(n(Some(" \t\r\n "), Some("x")), None);
        // Empty subtitle is no subtitle; control characters are dropped.
        assert_eq!(
            n(Some("A\u{7}B"), Some("   ")),
            Some(BuildName {
                title: "AB".into(),
                subtitle: None
            })
        );
        // Limits count characters (Cyrillic is 2 bytes each), after trimming.
        let t48 = "Я".repeat(BuildName::TITLE_MAX);
        let s64 = "ё".repeat(BuildName::SUBTITLE_MAX);
        let ok = n(Some(&format!("  {t48}  ")), Some(&s64)).unwrap();
        assert_eq!(
            (
                ok.title.chars().count(),
                ok.subtitle.unwrap().chars().count()
            ),
            (48, 64)
        );
        let long_title = BuildName::normalize(Some(&format!("{t48}Я")), None).unwrap_err();
        assert!(
            long_title.to_string().contains("49 символов"),
            "{long_title}"
        );
        let long_sub = BuildName::normalize(Some("A"), Some(&format!("{s64}ё"))).unwrap_err();
        assert!(long_sub.to_string().contains("65 символов"), "{long_sub}");
    }

    #[test]
    fn old_settings_without_build_name_still_load() {
        let s: Settings =
            serde_json::from_str(r#"{"version":1,"instances":{"d:\\a":{"activeProfile":"P"}}}"#)
                .unwrap();
        let i = s.instance(Path::new(r"D:\A")).unwrap();
        assert_eq!(i.active_profile.as_deref(), Some("P"));
        assert!(i.build_name.is_none());
        let json = serde_json::to_value(InstanceState {
            build_name: Some(BuildName {
                title: "T".into(),
                subtitle: None,
            }),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            json["buildName"],
            serde_json::json!({"title": "T", "subtitle": null})
        );
    }
}
