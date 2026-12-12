//! The embedded framework table `data/frameworks.json` (see the comment at its top).
//!
//! An entry with `"checked": null` is **pending**: written but not fact-checked yet, so it is
//! not part of [`frameworks`] (requirements, README matching); [`pending_frameworks`] lists
//! it. An entry without the key is one of the table's original entries (checked 2026-11-14).

use std::sync::OnceLock;

use serde::Deserialize;

use crate::types::Severity;

const RAW: &str = include_str!("../data/frameworks.json");

/// How the build provides a framework.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProvidedBy {
    /// Data-relative files (any one is enough).
    pub data: Vec<String>,
    /// Files next to `SkyrimSE.exe` (game folder or a mod's `Root` folder).
    pub root: Vec<String>,
    /// Lower-case text in the file name of a configured MO2 executable.
    pub exe: Vec<String>,
    /// Special check (`address-library`).
    pub special: Option<String>,
    /// Data-relative files another mod may ship instead of the framework (a shim that answers
    /// its script API): when only a shim is present the framework counts as provided through
    /// it (`OSLArousedNative.pex` of an «OSL Aroused» shim over SexLab Aroused NG).
    pub shims: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFramework {
    id: String,
    name: String,
    url: Option<String>,
    #[serde(default)]
    severity: Option<Severity>,
    #[serde(default)]
    provided_by: ProvidedBy,
    #[serde(default)]
    scripts: Vec<String>,
    #[serde(default)]
    content: Vec<String>,
    #[serde(default)]
    smp_xml: Vec<String>,
    #[serde(default)]
    any_of: Vec<String>,
    /// Other names a README may use (matching aid, «Помощник установки»).
    #[serde(default)]
    aliases: Vec<String>,
    /// `null` = pending fact check; absent = an original entry.
    #[serde(default = "original_entry")]
    checked: Option<serde_json::Value>,
    /// Where the entry's facts come from (titles and pages).
    #[serde(default)]
    sources: Vec<Source>,
}

/// One source of an entry: a title and its page (may be empty for the owner's build).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Source {
    pub title: String,
    pub url: String,
}

fn original_entry() -> Option<serde_json::Value> {
    Some(serde_json::Value::Bool(true))
}

#[derive(Deserialize)]
struct RawFile {
    frameworks: Vec<RawFramework>,
}

/// One framework of the table.
#[derive(Debug, Clone)]
pub struct Framework {
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub severity: Severity,
    pub provided_by: ProvidedBy,
    /// Exact script type names, lower case.
    pub script_names: Vec<String>,
    /// Script type prefixes (`ski_` for `SKI_*`), lower case.
    pub script_prefixes: Vec<String>,
    /// Path globs over the mod's own files, lower case.
    pub content: Vec<String>,
    /// Markers of SMP physics xml files under `meshes/`.
    pub smp_xml: Vec<String>,
    /// Satisfied by any of these frameworks.
    pub any_of: Vec<String>,
    /// Other names (README matching).
    pub aliases: Vec<String>,
    /// Fact-checked (or an original entry); `false` = pending.
    pub checked: bool,
    pub sources: Vec<Source>,
}

impl Framework {
    /// Whether a script type name belongs to this framework.
    pub fn owns_script(&self, type_name: &str) -> bool {
        let t = type_name.to_ascii_lowercase();
        self.script_names.contains(&t)
            || self
                .script_prefixes
                .iter()
                .any(|p| t.starts_with(p.as_str()))
    }

    /// The Nexus mod id of [`Framework::url`] (`…/skyrimspecialedition/mods/<id>`).
    pub fn nexus_mod_id(&self) -> Option<i64> {
        let u = self.url.as_deref()?;
        let rest = u.split("/skyrimspecialedition/mods/").nth(1)?;
        rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok().filter(|&i| i > 0)
    }

    /// The official page outside Nexus among the sources (LoversLab, GitHub, the author's
    /// site), for a requirement DXMod cannot download: never a Nexus page and never the
    /// owner's build.
    pub fn official_page(&self) -> Option<&str> {
        self.sources
            .iter()
            .map(|s| s.url.trim())
            .find(|u| u.starts_with("https://") && !u.contains("nexusmods.com"))
    }

    /// Whether `type_name` is one of this framework's exact script names (prefixes do not
    /// count): for names guessed from a string table, where a variable such as
    /// `sSliderFormats` must not match SexLab's `ssl*`.
    pub fn owns_script_exactly(&self, type_name: &str) -> bool {
        self.script_names.contains(&type_name.to_ascii_lowercase())
    }
}

fn parse(text: &str) -> Result<Vec<Framework>, String> {
    let raw: RawFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for f in raw.frameworks {
        let (prefixes, names): (Vec<String>, Vec<String>) = f
            .scripts
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .partition(|s| s.ends_with('*'));
        out.push(Framework {
            id: f.id,
            name: f.name,
            url: f.url,
            severity: f.severity.unwrap_or(Severity::Required),
            provided_by: f.provided_by,
            script_names: names,
            script_prefixes: prefixes
                .into_iter()
                .map(|p| p.trim_end_matches('*').to_owned())
                .collect(),
            content: f.content.iter().map(|c| c.to_lowercase()).collect(),
            smp_xml: f.smp_xml.iter().map(|c| c.to_ascii_lowercase()).collect(),
            any_of: f.any_of,
            aliases: f.aliases,
            checked: f.checked.is_some_and(|v| !v.is_null()),
            sources: f.sources,
        });
    }
    for f in &out {
        for m in &f.any_of {
            if !out.iter().any(|x| &x.id == m) {
                return Err(format!("{}: unknown anyOf member {m}", f.id));
            }
        }
    }
    Ok(out)
}

/// Every entry of the table, parsed once (a parse error is a build defect, covered by tests).
fn all_frameworks() -> &'static [Framework] {
    static DATA: OnceLock<Vec<Framework>> = OnceLock::new();
    DATA.get_or_init(|| parse(RAW).expect("embedded data/frameworks.json is valid"))
}

/// The checked framework table (pending entries left out).
pub fn frameworks() -> &'static [Framework] {
    static DATA: OnceLock<Vec<Framework>> = OnceLock::new();
    DATA.get_or_init(|| all_frameworks().iter().filter(|f| f.checked).cloned().collect())
}

/// Entries written but not fact-checked yet (`"checked": null`).
pub fn pending_frameworks() -> Vec<&'static Framework> {
    all_frameworks().iter().filter(|f| !f.checked).collect()
}

/// The table as if every pending entry were checked (dry runs and tests of the README matcher
/// before the fact check).
pub fn frameworks_including_pending() -> &'static [Framework] {
    all_frameworks()
}

/// A framework by id.
pub fn framework(id: &str) -> Option<&'static Framework> {
    frameworks().iter().find(|f| f.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_parses_and_urls_are_nexus_pages() {
        let fw = frameworks();
        assert!(fw.len() >= 30);
        assert!(framework("skse").unwrap().owns_script("StringUtil"));
        assert!(framework("skyui").unwrap().owns_script("ski_configbase"));
        assert!(!framework("skyui").unwrap().owns_script("SkiLodge"));
        assert!(
            framework("papyrus-extender")
                .unwrap()
                .owns_script("PO3_Events_Form")
        );
        assert_eq!(framework("bodyslide").unwrap().severity, Severity::Optional);
        for f in fw {
            if let Some(u) = &f.url {
                assert!(
                    u.starts_with("https://www.nexusmods.com/skyrimspecialedition/mods/"),
                    "{}: {u}",
                    f.id
                );
            }
            let has_check = !f.provided_by.data.is_empty()
                || !f.provided_by.root.is_empty()
                || !f.provided_by.exe.is_empty()
                || f.provided_by.special.is_some()
                || !f.any_of.is_empty();
            assert!(has_check, "{} has no way to be found in a build", f.id);
        }
        // Ids are unique (pending entries included).
        let all = frameworks_including_pending();
        let mut ids: Vec<&str> = all.iter().map(|f| f.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
    }

    /// «Помощник установки» additions (19.11.2026): the lead's fact check (same day) confirmed
    /// five against the owner's installed mods; OSL Aroused stays pending (the real mod is not in
    /// the build, only a shim; SLA NG can ship a dummy `OSLAroused.esp`). Pending entries have
    /// sources and do not count; the checked ones carry a date and count.
    #[test]
    fn pending_additions_have_sources_and_do_not_count() {
        let raw: serde_json::Value = serde_json::from_str(RAW).unwrap();
        let entries = raw["frameworks"].as_array().unwrap();
        let pending: Vec<&serde_json::Value> = entries.iter().filter(|e| e.get("checked").is_some_and(|c| c.is_null())).collect();
        let ids: Vec<&str> = pending.iter().map(|e| e["id"].as_str().unwrap()).collect();
        assert!(ids.contains(&"osl-aroused"), "osl-aroused must stay pending: {ids:?}");
        assert!(framework("osl-aroused").is_none(), "osl-aroused must not count before the fact check");
        for id in ["sexlab-aroused-ng", "zaz", "omind", "fuz-ro-doh", "skyrimnet"] {
            assert!(!ids.contains(&id), "{id} was fact-checked 2026-11-19");
            assert!(framework(id).is_some(), "{id} counts after the fact check");
            let e = entries.iter().find(|e| e["id"] == id).unwrap();
            assert_eq!(e["checked"], "2026-11-19", "{id}");
        }
        for e in &pending {
            let sources = e["sources"].as_array().unwrap_or_else(|| panic!("{}: no sources", e["id"]));
            assert!(!sources.is_empty(), "{}", e["id"]);
            for s in sources {
                assert!(s["title"].as_str().is_some_and(|t| !t.is_empty()), "{}", e["id"]);
            }
        }
        assert_eq!(pending_frameworks().len(), pending.len());
        let osl = frameworks_including_pending().iter().find(|f| f.id == "osl-aroused").unwrap();
        assert!(osl.owns_script("OSLArousedNative"));
        // «Докачать недостающее»: no Nexus page, the official page is LoversLab.
        assert_eq!(osl.nexus_mod_id(), None);
        assert!(osl.official_page().is_some_and(|u| u.starts_with("https://www.loverslab.com/")), "{:?}", osl.official_page());
        assert_eq!(framework("papyrusutil").unwrap().nexus_mod_id(), Some(13048));
        assert_eq!(framework("sexlab-aroused-ng").unwrap().official_page(), Some("https://crajjjj.github.io/SexlabArousedNG/"));
        assert!(osl.provided_by.shims.iter().any(|s| s.eq_ignore_ascii_case("scripts/OSLArousedNative.pex")));
        assert!(frameworks().iter().all(|f| f.checked));
    }
}
