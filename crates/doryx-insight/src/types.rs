//! Shapes shared with the UI contract (`app/src/api/contract.ts`): `Requirement`,
//! `SectionTarget`, `AutoSectionsSettings`. They serialise exactly as the TypeScript types.

use serde::{Deserialize, Serialize};

pub use doryx_sort::Confidence;

/// `Requirement.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReqStatus {
    /// Provided by an enabled mod or the game.
    Ok,
    /// Found only in a disabled mod (or the plugin is present but unchecked).
    Disabled,
    /// Not found in the build.
    Missing,
    /// Cannot tell.
    Unknown,
}

/// `Requirement.severity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Required,
    Optional,
}

/// What a mod needs to work (`Requirement` of the contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Requirement {
    /// Stable key: `skse`, `address-library`, `papyrusutil`, `master:Foo.esm`, ...
    pub id: String,
    /// Display name (`SKSE64`, `Foo.esm`).
    pub name: String,
    /// Russian: why it is needed (`плагин SKSE: SKSE/Plugins/x.dll`).
    pub reason: String,
    pub status: ReqStatus,
    /// Mod folder that provides it in the build (`None` = the game itself, or not found).
    pub provider: Option<String>,
    /// Where to get it (official Nexus page of known frameworks).
    pub url: Option<String>,
    pub severity: Severity,
    /// The need comes only from scripts inside these root archives of the mod
    /// (`requirements_in`); empty when a loose file, the content or a declaration needs it.
    /// Not part of the contract.
    #[serde(skip)]
    pub archives: Vec<String>,
}

/// Where a newly installed mod goes (`SectionTarget` of the contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionTarget {
    /// Category id (`animations`, `textures`, ...).
    pub category: String,
    /// Russian category title (`Анимации`).
    pub title: String,
    /// Display name of the section (existing or to be created).
    pub section: String,
    /// `true` = an existing section matched; `false` = it will be created.
    pub exists: bool,
    pub confidence: Confidence,
    /// Russian: why this category / section.
    pub reason: String,
}

/// One entry of [`AutoSectionsSettings::map`]: category -> chosen existing section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionMapEntry {
    pub category: String,
    pub title: String,
    /// Display name of an existing section; `None` = automatic.
    pub section: Option<String>,
}

/// `AutoSectionsSettings` of the contract. Stored per instance in DXMod's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoSectionsSettings {
    /// Put newly installed mods into category sections.
    pub enabled: bool,
    /// Create a section when none matches.
    pub create_missing: bool,
    pub map: Vec<SectionMapEntry>,
}

impl Default for AutoSectionsSettings {
    fn default() -> Self {
        AutoSectionsSettings {
            enabled: true,
            create_missing: true,
            map: Vec::new(),
        }
    }
}

impl AutoSectionsSettings {
    /// The settings with one map entry per auto-sectioned category (in [`crate::CATEGORIES`]
    /// order), keeping the user's choices: what the UI shows.
    pub fn normalized(&self) -> AutoSectionsSettings {
        let map = crate::classify::CATEGORIES
            .iter()
            .filter(|c| c.auto_section)
            .map(|c| SectionMapEntry {
                category: c.id.to_owned(),
                title: c.title.to_owned(),
                section: self
                    .map
                    .iter()
                    .find(|e| e.category == c.id)
                    .and_then(|e| e.section.clone())
                    .filter(|s| !s.trim().is_empty()),
            })
            .collect();
        AutoSectionsSettings {
            enabled: self.enabled,
            create_missing: self.create_missing,
            map,
        }
    }

    /// The user's chosen section for a category, if any.
    pub fn chosen(&self, category: &str) -> Option<&str> {
        self.map
            .iter()
            .find(|e| e.category == category)
            .and_then(|e| e.section.as_deref())
            .filter(|s| !s.trim().is_empty())
    }
}

/// Nexus facts about a mod, from MO2's download `.meta` (`category`, `modID`) or the mod's
/// `meta.ini` (`nexusCategory`, `modid`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NexusMeta {
    /// Nexus category id of Skyrim Special Edition (see [`crate::nexus`]); `None` / `0` = unknown.
    pub category: Option<i64>,
    /// Nexus mod id.
    pub mod_id: Option<i64>,
}

impl NexusMeta {
    /// From a mod's `meta.ini` (`nexusCategory`, `modid`). The raw `modid`: the app builds the Nexus
    /// page of an installed mod with its `insight::nexus_meta_of`
    /// (`doryx_install::archive::layout::installed_nexus_id`).
    pub fn from_meta_ini(meta: &doryx_core::MetaIni) -> NexusMeta {
        NexusMeta {
            category: meta.nexus_category.filter(|&c| c > 0),
            mod_id: meta.mod_id,
        }
    }
}

/// The detected category of a mod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    /// Category id (`animations`, ...), see [`crate::CATEGORIES`].
    pub id: &'static str,
    /// Russian title (`Анимации`).
    pub title: &'static str,
    pub confidence: Confidence,
    /// Russian: what decided it.
    pub reason: String,
}
