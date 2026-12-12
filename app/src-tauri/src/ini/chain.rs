//! Who decides a game setting (design note §1.7, §3.5, §4.2). The links, in the order the
//! game reads them:
//!
//! 1. the game's own default (`Skyrim_Default.ini`, or `Skyrim\SkyrimPrefs.ini` of the game
//!    folder) — it decides only when no INI has the key;
//! 2. `Skyrim.ini` → `SkyrimPrefs.ini` → `SkyrimCustom.ini` of the profile (or My Games);
//! 3. the INI of every active plugin (`<plugin>.ini`, the VFS winner at the Data root) in load
//!    order — proven on this build for `[Papyrus]` (LotD's INI writes the log although
//!    `SkyrimCustom.ini` says 0), except for the keys of SkyrimPrefs.ini: by STEP's description
//!    those beat plugin INIs. That rule is not verified on SE 1.6.1170, so it lives in one place
//!    ([`PREFS_BEAT_PLUGIN_INIS`]) and its links are marked `uncertain`.
//!
//! The last link that applies wins; in one file the last occurrence of a key counts (as
//! DXMod's readers always did). When the SkyrimPrefs rule discards a plugin link, the winner is
//! `uncertain` too (it wins only by that rule); when nothing else has the key (no profile INI,
//! no default), the last discarded link is shown as the effective value, uncertain, rather than
//! no chain at all.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use doryx_core::OriginKind;
use doryx_core::text::fold_case;
use doryx_insight::ini::IniDoc;

use super::Ctx;
use super::files::{self, GAME_INIS};
use super::model::{IniChainLink, IniEffective, IniFileKind, IniScope};

/// «SkyrimPrefs.ini beats plugin INIs» (STEP, «по описанию STEP, не проверено»). `true`: a
/// plugin INI's value of a key of the SkyrimPrefs set is not used and its link is uncertain.
/// A `getini` session in the game (with the owner's consent) will settle it.
pub(crate) const PREFS_BEAT_PLUGIN_INIS: bool = true;

/// Whether a plugin INI's value of a key applies, and whether that is uncertain.
pub(crate) fn plugin_rule(in_prefs_set: bool) -> (bool, bool) {
    if in_prefs_set {
        (!PREFS_BEAT_PLUGIN_INIS, true)
    } else {
        (true, false)
    }
}

/// One game INI of the profile (or My Games).
#[derive(Debug, Clone)]
pub(crate) struct GameFile {
    pub kind: IniFileKind,
    pub scope: IniScope,
    pub name: String,
    pub doc: IniDoc,
}

impl GameFile {
    pub fn who(&self) -> String {
        match self.scope {
            IniScope::Profile => format!("{} профиля", self.name),
            _ => format!("{} в «Документах»", self.name),
        }
    }
}

/// One plugin INI (the VFS winner of `<plugin>.ini`).
#[derive(Debug, Clone)]
pub(crate) struct PluginFile {
    pub name: String,
    pub path: PathBuf,
    pub origin: OriginKind,
    pub origin_name: String,
    pub doc: IniDoc,
}

impl PluginFile {
    /// «мод «NAT-ENB»», «папка overwrite», «папка Data игры».
    pub fn source(&self) -> String {
        match self.origin {
            OriginKind::Mod => format!("мод «{}»", self.origin_name),
            OriginKind::Overwrite => "папка overwrite".into(),
            OriginKind::GameData => "папка Data игры".into(),
        }
    }

    /// «мод «NAT-ENB» (NAT-ENB.ini)».
    pub fn who(&self) -> String {
        format!("{} ({})", self.source(), self.name)
    }

    /// After «из»: «NAT-ENB.ini мода «NAT-ENB»», «X.ini в папке overwrite», «X.ini в папке Data
    /// игры».
    pub fn of(&self) -> String {
        match self.origin {
            OriginKind::Mod => format!("{} мода «{}»", self.name, self.origin_name),
            OriginKind::Overwrite => format!("{} в папке overwrite", self.name),
            OriginKind::GameData => format!("{} в папке Data игры", self.name),
        }
    }
}

/// Which file a link comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkFrom {
    Default,
    Game(IniFileKind),
    Plugin(usize),
}

/// One link of a chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub from: LinkFrom,
    pub file: String,
    pub source: String,
    pub who: String,
    /// The file and whose it is, after «из» («SkyrimCustom.ini профиля», «X.ini мода «Y»»).
    pub of: String,
    pub value: String,
    /// `false`: a plugin INI's value of a SkyrimPrefs key, discarded by [`plugin_rule`].
    pub applies: bool,
    /// Decided by the unverified SkyrimPrefs rule: a discarded plugin link, and whatever wins
    /// over it (or, with nothing else, the last discarded link itself).
    pub uncertain: bool,
}

/// The chain of one key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chain {
    pub links: Vec<Link>,
    /// The deciding link.
    pub winner: Option<usize>,
}

impl Chain {
    pub fn decider(&self) -> Option<&Link> {
        self.winner.and_then(|w| self.links.get(w))
    }

    pub fn value(&self) -> Option<&str> {
        self.decider().map(|l| l.value.as_str())
    }

    pub fn to_api(&self) -> Option<IniEffective> {
        let d = self.decider()?;
        Some(IniEffective {
            value: d.value.clone(),
            decided_by: d.who.clone(),
            chain: self
                .links
                .iter()
                .enumerate()
                .map(|(i, l)| IniChainLink {
                    file: l.file.clone(),
                    source: l.source.clone(),
                    value: l.value.clone(),
                    wins: Some(i) == self.winner,
                    uncertain: l.uncertain,
                })
                .collect(),
        })
    }
}

/// Everything the chain reads.
#[derive(Debug, Clone, Default)]
pub(crate) struct GameInis {
    pub files: Vec<GameFile>,
    pub plugins: Vec<PluginFile>,
    /// (file label, doc): `Skyrim_Default.ini`, `Skyrim\SkyrimPrefs.ini` of the game folder.
    pub defaults: Vec<(String, IniDoc)>,
    /// Folded (section, key) of SkyrimPrefs.ini's keys (the profile's, the game's default
    /// file's and the launcher presets').
    pub prefs_keys: HashSet<(String, String)>,
    /// The launcher presets (`Low.ini`…) that exist: (file name, doc).
    pub presets: Vec<(String, IniDoc)>,
    /// Last values by folded (section, key), aligned with `files`, `plugins`, `defaults`.
    file_maps: Vec<ValueMap>,
    plugin_maps: Vec<ValueMap>,
    default_maps: Vec<ValueMap>,
}

/// A file's last values by folded (section, key).
type ValueMap = HashMap<(String, String), String>;

fn lookup(m: Option<&ValueMap>, section: &str, key: &str) -> Option<String> {
    m?.get(&key_of(section, key)).cloned()
}

fn read_doc(p: &Path) -> Option<IniDoc> {
    files::read_capped(p).ok().flatten().map(|d| IniDoc::parse(&d))
}

fn key_of(section: &str, key: &str) -> (String, String) {
    (fold_case(section).into_owned(), fold_case(key).into_owned())
}

impl GameInis {
    /// Reads the game INIs, the plugin INIs (winners through the index, else the enabled mods
    /// from the highest priority, then Data) and the game's default files.
    pub fn load(ctx: &Ctx) -> GameInis {
        let mut g = GameInis::default();
        for t in files::game_files(ctx) {
            if let Some(doc) = read_doc(&t.path) {
                g.files.push(GameFile { kind: t.kind, scope: t.scope, name: t.name(), doc });
            }
        }
        for plugin in &ctx.plugins {
            let Some(stem) = Path::new(plugin).file_stem() else { continue };
            let name = format!("{}.ini", stem.to_string_lossy());
            let found = match &ctx.index {
                Some(ix) => files::winner_of(ix, &name),
                None => fallback_winner(ctx, &name),
            };
            if let Some((path, origin, origin_name)) = found
                && let Some(doc) = read_doc(&path)
            {
                let name = path.file_name().map_or(name, |n| n.to_string_lossy().into_owned());
                g.plugins.push(PluginFile { name, path, origin, origin_name, doc });
            }
        }
        for (label, rel) in [("Skyrim_Default.ini", "Skyrim_Default.ini"), (r"Skyrim\SkyrimPrefs.ini", r"Skyrim\SkyrimPrefs.ini")] {
            if let Some(doc) = read_doc(&ctx.game_dir.join(rel)) {
                g.defaults.push((label.to_string(), doc));
            }
        }
        for p in ["Low.ini", "Medium.ini", "High.ini", "Ultra.ini"] {
            if let Some(path) = crate::launch::find_file_ci(&ctx.game_dir, p)
                && let Some(doc) = read_doc(&path)
            {
                g.presets.push((p.to_string(), doc));
            }
        }
        g.index();
        g
    }

    /// Recomputes the lookups ([`GameInis::prefs_keys`], the value maps) after the files changed.
    pub fn index(&mut self) {
        self.file_maps = self.files.iter().map(|f| f.doc.value_map()).collect();
        self.plugin_maps = self.plugins.iter().map(|p| p.doc.value_map()).collect();
        self.default_maps = self.defaults.iter().map(|(_, d)| d.value_map()).collect();
        let mut set = HashSet::new();
        let prefs = self.files.iter().filter(|f| f.kind == IniFileKind::Prefs).map(|f| &f.doc);
        let game = self.defaults.iter().filter(|(l, _)| l.contains("Prefs")).map(|(_, d)| d);
        let presets = self.presets.iter().map(|(_, d)| d);
        for doc in prefs.chain(game).chain(presets) {
            for k in doc.keys() {
                if let Some(s) = &k.section {
                    set.insert(key_of(s, &k.key));
                }
            }
        }
        self.prefs_keys = set;
    }

    pub fn in_prefs_set(&self, section: &str, key: &str) -> bool {
        self.prefs_keys.contains(&key_of(section, key))
    }

    pub fn file(&self, kind: IniFileKind) -> Option<&GameFile> {
        self.files.iter().find(|f| f.kind == kind)
    }

    /// The last value of `[section] key` in one game INI.
    pub fn file_value(&self, kind: IniFileKind, section: &str, key: &str) -> Option<String> {
        let i = self.files.iter().position(|f| f.kind == kind)?;
        lookup(self.file_maps.get(i), section, key)
    }

    /// The game's default of a key: (value, file label).
    pub fn default_of(&self, section: &str, key: &str) -> Option<(String, String)> {
        self.defaults
            .iter()
            .enumerate()
            .find_map(|(i, (label, _))| lookup(self.default_maps.get(i), section, key).map(|v| (v, label.clone())))
    }

    /// The chain of `[section] key`; `None` when no file has it.
    pub fn chain(&self, section: &str, key: &str) -> Option<Chain> {
        self.chain_with(section, key, None)
    }

    /// The chain with one game INI replaced by `swap` (what a save would make it).
    pub fn chain_with(&self, section: &str, key: &str, swap: Option<(IniFileKind, &IniDoc)>) -> Option<Chain> {
        let mut links: Vec<Link> = Vec::new();
        if let Some((value, label)) = self.default_of(section, key) {
            let file = Path::new(&label).file_name().map_or(label.clone(), |n| n.to_string_lossy().into_owned());
            links.push(Link {
                from: LinkFrom::Default,
                file: file.clone(),
                source: "стандарт игры".into(),
                who: format!("стандарт игры ({file})"),
                of: format!("{file} (стандарт игры)"),
                value,
                applies: true,
                uncertain: false,
            });
        }
        for (name, kind) in GAME_INIS {
            let value = match swap {
                Some((k, d)) if k == kind => d.value(section, key),
                _ => self.file_value(kind, section, key),
            };
            let Some(value) = value else { continue };
            let who = self.file(kind).map_or_else(|| format!("{name} профиля"), GameFile::who);
            links.push(Link {
                from: LinkFrom::Game(kind),
                file: name.to_string(),
                source: who.clone(),
                of: who.clone(),
                who,
                value,
                applies: true,
                uncertain: false,
            });
        }
        let in_prefs = self.in_prefs_set(section, key);
        for (i, p) in self.plugins.iter().enumerate() {
            let Some(value) = lookup(self.plugin_maps.get(i), section, key) else { continue };
            let (applies, uncertain) = plugin_rule(in_prefs);
            links.push(Link {
                from: LinkFrom::Plugin(i),
                file: p.name.clone(),
                source: p.source(),
                who: p.who(),
                of: p.of(),
                value,
                applies,
                uncertain,
            });
        }
        if links.is_empty() {
            return None;
        }
        // The default decides only when no INI has the key.
        let winner = links
            .iter()
            .rposition(|l| l.applies && l.from != LinkFrom::Default)
            .or_else(|| links.iter().position(|l| l.from == LinkFrom::Default))
            // Only plugin INIs have it, and the unverified rule discards them all: if the rule
            // is wrong, the last of them is what the game uses — shown (uncertain), not lost.
            .or_else(|| links.iter().rposition(|l| !l.applies));
        // Who wins depends on that rule whenever one of its links is in the chain.
        if links.iter().any(|l| l.uncertain)
            && let Some(w) = winner.and_then(|w| links.get_mut(w))
        {
            w.uncertain = true;
        }
        Some(Chain { links, winner })
    }

    #[cfg(test)]
    /// Keys of Skyrim.ini whose value SkyrimCustom.ini replaces with another one (by meaning).
    pub fn custom_clashes(&self) -> Vec<(String, String, String, String)> {
        let (Some(game), Some(custom)) = (self.file(IniFileKind::Game), self.file(IniFileKind::Custom)) else {
            return Vec::new();
        };
        game.doc
            .entries()
            .into_iter()
            .filter_map(|e| {
                let s = e.section?;
                let c = self.file_value(custom.kind, &s, &e.key)?;
                (!doryx_insight::ini::same_value(&e.value, &c)).then_some((s, e.key, e.value, c))
            })
            .collect()
    }

    #[cfg(test)]
    /// Values of plugin INIs that differ from the profile's value of the same key (by meaning):
    /// (plugin INI, section, key, plugin value, profile value, uncertain).
    pub fn plugin_overrides(&self) -> Vec<(String, String, String, String, String, bool)> {
        let mut out = Vec::new();
        for p in &self.plugins {
            for e in p.doc.entries() {
                let Some(s) = e.section else { continue };
                let profile = GAME_INIS
                    .iter()
                    .filter_map(|(_, k)| self.file_value(*k, &s, &e.key))
                    .next_back();
                let Some(profile) = profile else { continue };
                if !doryx_insight::ini::same_value(&e.value, &profile) {
                    let uncertain = plugin_rule(self.in_prefs_set(&s, &e.key)).1;
                    out.push((p.name.clone(), s, e.key, e.value, profile, uncertain));
                }
            }
        }
        out
    }
}

/// Without an index: Overwrite, then the enabled mods from the highest priority, then Data.
fn fallback_winner(ctx: &Ctx, name: &str) -> Option<(PathBuf, OriginKind, String)> {
    if let Some(p) = crate::launch::find_file_ci(&ctx.overwrite, name) {
        return Some((p, OriginKind::Overwrite, "Overwrite".into()));
    }
    for (m, dir) in ctx.enabled.iter().rev() {
        if let Some(p) = crate::launch::find_file_ci(dir, name) {
            return Some((p, OriginKind::Mod, m.clone()));
        }
    }
    crate::launch::find_file_ci(&ctx.data_dir, name).map(|p| (p, OriginKind::GameData, "Data".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gf(kind: IniFileKind, name: &str, text: &str) -> GameFile {
        GameFile { kind, scope: IniScope::Profile, name: name.into(), doc: IniDoc::parse(text.as_bytes()) }
    }

    fn plugin(name: &str, m: &str, text: &str) -> PluginFile {
        PluginFile { name: name.into(), path: PathBuf::from(name), origin: OriginKind::Mod, origin_name: m.into(), doc: IniDoc::parse(text.as_bytes()) }
    }

    #[test]
    fn the_order_and_the_prefs_rule() {
        let mut g = GameInis {
            files: vec![
                gf(IniFileKind::Game, "Skyrim.ini", "[Display]\r\nfDefaultWorldFOV=100\r\n[Papyrus]\r\nbEnableLogging=0\r\n"),
                gf(IniFileKind::Prefs, "SkyrimPrefs.ini", "[Display]\r\nbSAOEnable=1\r\n"),
                gf(IniFileKind::Custom, "SkyrimCustom.ini", "[Display]\r\nfDefaultWorldFOV=96.42\r\n[Papyrus]\r\nbEnableLogging=0\r\n"),
            ],
            plugins: vec![
                plugin("NAT-ENB.ini", "NAT-ENB", "[Display]\r\nbSAOEnable=0\r\nfSAOIntensity=0.45\r\n"),
                plugin("LegacyoftheDragonborn.ini", "Legacy of the Dragonborn", "[Papyrus]\r\nbEnableLogging=1\r\n"),
            ],
            defaults: vec![("Skyrim_Default.ini".into(), IniDoc::parse(b"[Papyrus]\r\nbEnableTrace=0\r\nbEnableLogging=0\r\n"))],
            // A launcher preset puts fSAOIntensity into the SkyrimPrefs set.
            presets: vec![("High.ini".into(), IniDoc::parse(b"[Display]\r\nfSAOIntensity=1.0\r\n"))],
            ..GameInis::default()
        };
        g.index();
        // Custom over Skyrim.ini.
        let c = g.chain("display", "FDEFAULTWORLDFOV").unwrap();
        assert_eq!(c.value(), Some("96.42"));
        assert_eq!(c.decider().unwrap().who, "SkyrimCustom.ini профиля");
        // A plugin INI over both ([Papyrus], proven on the build).
        let c = g.chain("Papyrus", "bEnableLogging").unwrap();
        assert_eq!(c.value(), Some("1"));
        assert_eq!(c.decider().unwrap().who, "мод «Legacy of the Dragonborn» (LegacyoftheDragonborn.ini)");
        assert_eq!(c.links.len(), 4);
        // A SkyrimPrefs key in a plugin INI: not used, uncertain — and so is the winner, since
        // it wins only by that rule.
        let c = g.chain("Display", "bSAOEnable").unwrap();
        assert_eq!(c.value(), Some("1"));
        let api = c.to_api().unwrap();
        assert!(api.chain[1].uncertain && !api.chain[1].wins && api.chain[0].wins);
        assert!(api.chain[0].uncertain, "the SkyrimPrefs.ini link wins only by STEP's rule");
        // A SkyrimPrefs key only a plugin INI sets, without a default: the chain is not lost —
        // the discarded link is shown as the (uncertain) effective value.
        let c = g.chain("Display", "fSAOIntensity").expect("the chain stays");
        let api = c.to_api().expect("an effective value");
        assert_eq!((api.value.as_str(), api.decided_by.as_str()), ("0.45", "мод «NAT-ENB» (NAT-ENB.ini)"));
        assert_eq!(api.chain.len(), 1);
        assert!(api.chain[0].wins && api.chain[0].uncertain);
        assert!(!c.links[0].applies);
        assert_eq!(c.decider().unwrap().of, "NAT-ENB.ini мода «NAT-ENB»");
        // A key no rule touches: nothing uncertain.
        let c = g.chain("Papyrus", "bEnableLogging").unwrap();
        assert!(c.links.iter().all(|l| !l.uncertain));
        // Only the default.
        let c = g.chain("Papyrus", "bEnableTrace").unwrap();
        assert_eq!(c.decider().unwrap().who, "стандарт игры (Skyrim_Default.ini)");
        assert!(g.chain("Nope", "x").is_none());
        // What a save would change.
        let new = IniDoc::parse(b"[Display]\r\nfDefaultWorldFOV=80\r\n");
        assert_eq!(g.chain_with("Display", "fDefaultWorldFOV", Some((IniFileKind::Custom, &new))).unwrap().value(), Some("80"));
        // The counts the real-build test reports.
        assert_eq!(g.custom_clashes().len(), 1);
        let o = g.plugin_overrides();
        assert_eq!(o.len(), 2, "{o:?}");
        assert_eq!(o.iter().filter(|x| x.5).count(), 1);
    }
}
