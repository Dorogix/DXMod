//! What the preflight walk found for the generators (built by the scan stage in
//! `preflight\scan\regen_stage.rs`, read by [`super::eval`] and the records): the units of every
//! tool for the current list, with their providers and stamps. No file is read here.

use std::collections::HashMap;
use std::path::PathBuf;

use doryx_core::OriginKind;

/// One origin of the virtual Data (game Data, a mod, overwrite).
#[derive(Debug, Clone)]
pub struct SnapOrigin {
    pub name: String,
    pub kind: OriginKind,
    pub path: PathBuf,
    /// Folder creation time (ns): when the mod came to this disk.
    pub created: u64,
    /// Newest `max(mtime, ctime)` of its files (ns).
    pub newest: u64,
    pub files: usize,
    pub bytes: u64,
}

/// A file's place: the physical path and its stamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStamp {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: u64,
}

/// An input of a generator, as a person names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// `patch:<code>`, `fnis:<project>:<f>`, `set:<name>`, `preset:<name>`, `plugin:<name>`,
    /// `patcher:<name>`, `selection`, `engine`, `resources`.
    pub id: String,
    /// «Estrus OStim», «FNIS_WVLWerewolf_List», «Wine Duchess - Corset», «Debauchery.esp».
    pub label: String,
    pub hash: u64,
    /// Providing mods (origin names), in priority order.
    pub providers: Vec<String>,
    pub files: usize,
    /// Newest `max(mtime, ctime)` of its files (ns).
    pub newest: u64,
    /// Newest mtime of its files (ns).
    pub newest_mtime: u64,
    /// Animations of a list, outputs of a set…
    pub count: u64,
    /// Pandora: the patch code / the list name as `Engine.log` prints it (lower case).
    pub key: String,
}

/// A place a Pandora output could be: a walked origin with Pandora's bookkeeping.
#[derive(Debug, Clone)]
pub struct PandoraOutputCand {
    pub origin: u32,
    pub engine_log: Option<FileStamp>,
    pub active: Option<FileStamp>,
    pub previous: Option<FileStamp>,
}

/// Pandora's inputs.
#[derive(Debug, Clone, Default)]
pub struct PandoraSnap {
    /// `patch:<code>`, codes whose `info.ini`/`info.xml` wins.
    pub patches: Vec<Unit>,
    /// Codes without their info file anywhere (`snusnu`): `(code, providing mods)`.
    pub no_info: Vec<(String, Vec<String>)>,
    /// `fnis:<project>:<f>`, lists that pair with their graph.
    pub fnis: Vec<Unit>,
    /// Lists Pandora rejects: `(list name, mod)`.
    pub rejected: Vec<(String, String)>,
    pub outputs: Vec<PandoraOutputCand>,
}

/// A BodySlide slider set.
#[derive(Debug, Clone)]
pub struct SetSnap {
    pub unit: Unit,
    /// The project file's mod.
    pub origin: u32,
    /// The `.osp` file name.
    pub osp: String,
    /// `meshes\…\file` (folded, no extension).
    pub output: Option<String>,
    /// The origin that wins `<output>{_1,_0,}.nif`.
    pub winner: Option<u32>,
    pub gen_weights: bool,
    /// The body it is made for (`3ba`, `unp`, …).
    pub family: Option<&'static str>,
}

/// BodySlide's inputs.
#[derive(Debug, Clone, Default)]
pub struct BodySlideSnap {
    pub sets: Vec<SetSnap>,
    /// `preset:<name>` with `(preset name, body set, groups)` in `extra`.
    pub presets: Vec<(Unit, Option<String>, Vec<String>)>,
    /// `(group, members)`.
    pub groups: Vec<(String, Vec<String>)>,
    /// `CalienteTools\BodySlide` files that win: `buildselection.xml`, `config.xml`,
    /// `bodyslide.xml`, `log_bs.txt` (folded file name → stamp).
    pub meta: HashMap<String, FileStamp>,
    /// `ShapeData\<folder>` folders that win.
    pub shape_folders: usize,
    /// Distinct input files: projects, shape data, groups, presets.
    pub input_files: usize,
    /// The stage ran over its time budget: sets were hashed by their project files only.
    pub light: bool,
}

/// An active plugin, in load order.
#[derive(Debug, Clone)]
pub struct PluginSnap {
    pub name: String,
    pub origin: u32,
    pub size: u64,
    pub mtime: u64,
    pub ctime: u64,
    /// A base master or a Creation Club plugin of `Skyrim.ccc`.
    pub primary: bool,
    pub masters: Vec<String>,
    /// Record facts (`None`: unreadable).
    pub world: Option<WorldLite>,
}

/// [`doryx_insight::regen::WorldFacts`] as kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorldLite {
    pub top: Vec<String>,
    pub wrld: bool,
    pub refr: u32,
    pub land: u32,
    pub cell: u32,
    pub worlds: u32,
}

/// Everything the scan found, for one list of one profile.
#[derive(Debug, Clone, Default)]
pub struct RegenSnapshot {
    pub session: u64,
    pub generation: u64,
    pub profile: String,
    pub instance: PathBuf,
    pub origins: Vec<SnapOrigin>,
    pub pandora: PandoraSnap,
    pub bodyslide: BodySlideSnap,
    /// Active plugins in load order.
    pub plugins: Vec<PluginSnap>,
    /// Origins with LOD models or textures (`meshes\lod\**`, `textures\lod\**`): (origin,
    /// files) — TexGen's other inputs.
    pub lod_assets: Vec<(u32, usize)>,
    /// Folded mod name → origin index.
    pub by_name: HashMap<String, u32>,
    /// Time of the scan (ms since 1970).
    pub at_ms: i64,
    /// How long the stage took.
    pub stage_ms: u64,
}

impl RegenSnapshot {
    pub fn origin(&self, id: u32) -> &SnapOrigin {
        &self.origins[id as usize]
    }

    /// The origin of a mod by its list name.
    pub fn mod_origin(&self, name: &str) -> Option<u32> {
        self.by_name.get(doryx_core::text::fold_case(name).as_ref()).copied()
    }

    /// The display name of an origin for texts («Data игры» for the game's Data).
    pub fn origin_label(&self, id: u32) -> String {
        let o = self.origin(id);
        match o.kind {
            OriginKind::GameData => crate::tools::run::GAME_DATA_NAME.to_string(),
            OriginKind::Overwrite => "overwrite".to_string(),
            OriginKind::Mod => o.name.clone(),
        }
    }
}
