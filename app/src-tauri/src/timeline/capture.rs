//! The state a snapshot holds, read from disk:
//!
//! - the profile files: `modlist.txt`, `plugins.txt`, `loadorder.txt`, `lockedorder.txt`,
//!   `settings.ini` and the profile INIs (`Skyrim.ini`, `SkyrimPrefs.ini`, `SkyrimCustom.ini`)
//!   that exist in the profile folder, byte for byte;
//! - the mod set: every mod folder with its `meta.ini` version, Nexus id and
//!   `installationFile`, plus a cheap fingerprint from metadata only: the folder's modification
//!   time and the total size of the files directly in it. Mod files are never read or hashed.
//!
//! The mod set is cached per folder by (folder mtime, `meta.ini` size and mtime), so a capture
//! of a 3 500-mod build lists the mods folder, stats every `meta.ini` and reads only what
//! changed. `ModOrganizer.ini` is not part of a snapshot: DXMod never writes it, and a restore
//! must not either.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

use doryx_core::MetaIni;
use doryx_core::text::{cmp_fold, eq_fold, fold_case};
use rayon::prelude::*;

use super::store::{MANIFEST_VERSION, Manifest, Store, Written};

/// Profile files a snapshot holds (found case-insensitively).
pub const PROFILE_FILES: [&str; 8] = [
    "modlist.txt",
    "plugins.txt",
    "loadorder.txt",
    "lockedorder.txt",
    "settings.ini",
    "Skyrim.ini",
    "SkyrimPrefs.ini",
    "SkyrimCustom.ini",
];
/// First line of the mod table blob.
const MODS_HEADER: &str = "# dxmod mods 1";

/// One mod folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModFp {
    /// Folder name.
    pub name: String,
    pub version: Option<String>,
    pub nexus: Option<i64>,
    /// `meta.ini` `installationFile` (the archive it was installed from).
    pub file: Option<String>,
    /// Folder modification time, Unix ms.
    pub mtime: u64,
    /// Total size of the files directly in the folder.
    pub size: u64,
}

/// A captured (or loaded) state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub profile: String,
    /// (file name as on disk, bytes), sorted by name case-insensitively.
    pub files: Vec<(String, Vec<u8>)>,
    /// Sorted by folded name; `None` when unknown (imported from an old backup).
    pub mods: Option<Vec<ModFp>>,
    /// Only some profile files are known (see [`Manifest::partial`]).
    pub partial: bool,
}

impl State {
    /// A profile file, by case-insensitive name.
    pub fn file(&self, name: &str) -> Option<&[u8]> {
        self.files
            .iter()
            .find(|(n, _)| eq_fold(n, name))
            .map(|(_, d)| d.as_slice())
    }

    /// A mod of the set, by case-insensitive name.
    pub fn find_mod(&self, name: &str) -> Option<&ModFp> {
        let mods = self.mods.as_ref()?;
        let key = fold_case(name);
        mods.binary_search_by(|m| fold_case(&m.name).as_ref().cmp(key.as_ref()))
            .ok()
            .map(|i| &mods[i])
    }
}

fn ms_of(t: io::Result<SystemTime>) -> u64 {
    t.ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

/// Reads the profile files that exist in `dir`.
pub fn read_profile_files(dir: &Path) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !PROFILE_FILES.iter().any(|w| eq_fold(w, &name)) || !e.path().is_file() {
            continue;
        }
        out.push((name, fs::read(e.path())?));
    }
    out.sort_by(|a, b| cmp_fold(&a.0, &b.0));
    Ok(out)
}

/// Cached facts of one mod folder.
#[derive(Debug, Clone)]
struct Cached {
    key: (u64, Option<(u64, u64)>),
    version: Option<String>,
    nexus: Option<i64>,
    file: Option<String>,
    size: u64,
}

/// Per-folder cache of the mod set (keyed by folder path, folded).
#[derive(Debug, Default)]
pub struct ModCache {
    map: Mutex<HashMap<String, Cached>>,
}

impl ModCache {
    pub fn clear(&self) {
        crate::state::lock(&self.map).clear();
    }
}

/// A `meta.ini` value as a snapshot holds it: control characters as spaces, trimmed, `None`
/// when empty.
pub(crate) fn clean(s: Option<String>) -> Option<String> {
    s.map(|v| {
        v.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .trim()
            .to_string()
    })
    .filter(|v| !v.is_empty())
}

#[cfg(windows)]
fn is_hidden(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x2 != 0
}

#[cfg(not(windows))]
fn is_hidden(_: &fs::Metadata) -> bool {
    false
}

/// Every mod folder of `mods_dir` (hidden folders and DXMod's `.dxmod-*` service folders are
/// skipped, as MO2 and DXMod skip them), sorted by folded name.
pub fn scan_mods(mods_dir: &Path, cache: &ModCache) -> io::Result<Vec<ModFp>> {
    let mut dirs: Vec<(String, std::path::PathBuf, u64)> = Vec::new();
    for e in fs::read_dir(mods_dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        let meta = if ft.is_symlink() {
            fs::metadata(&path)
        } else {
            e.metadata()
        };
        let Ok(meta) = meta else { continue };
        if !meta.is_dir() || is_hidden(&meta) {
            continue;
        }
        dirs.push((name, path, ms_of(meta.modified())));
    }
    let fresh: Vec<(String, Cached)> = dirs
        .par_iter()
        .map(|(name, path, mtime)| {
            let key_name = fold_case(&path.to_string_lossy()).into_owned();
            let meta_ini = path.join("meta.ini");
            let meta_key = fs::metadata(&meta_ini)
                .ok()
                .map(|m| (m.len(), ms_of(m.modified())));
            let key = (*mtime, meta_key);
            if let Some(c) = crate::state::lock(&cache.map).get(&key_name)
                && c.key == key
            {
                return (name.clone(), c.clone());
            }
            let mut size = 0u64;
            if let Ok(rd) = fs::read_dir(path) {
                for f in rd.flatten() {
                    if let Ok(m) = f.metadata()
                        && m.is_file()
                    {
                        size += m.len();
                    }
                }
            }
            let meta = meta_key
                .and_then(|_| fs::read(&meta_ini).ok())
                .map(|d| MetaIni::parse(&d));
            let c = Cached {
                key,
                version: clean(meta.as_ref().and_then(|m| m.version.clone())),
                nexus: meta.as_ref().and_then(|m| m.mod_id),
                file: clean(meta.as_ref().and_then(|m| m.installation_file.clone())),
                size,
            };
            crate::state::lock(&cache.map).insert(key_name, c.clone());
            (name.clone(), c)
        })
        .collect();
    let mut mods: Vec<ModFp> = fresh
        .into_iter()
        .zip(&dirs)
        .map(|((name, c), (_, _, mtime))| ModFp {
            name,
            version: c.version,
            nexus: c.nexus,
            file: c.file,
            mtime: *mtime,
            size: c.size,
        })
        .collect();
    mods.sort_by(|a, b| fold_case(&a.name).cmp(&fold_case(&b.name)));
    Ok(mods)
}

/// Captures the current state of a profile.
pub fn capture(
    profile: &str,
    profile_dir: &Path,
    mods_dir: &Path,
    cache: &ModCache,
) -> io::Result<State> {
    let (files, mods) = rayon::join(
        || read_profile_files(profile_dir),
        || scan_mods(mods_dir, cache),
    );
    Ok(State {
        profile: profile.to_string(),
        files: files?,
        mods: Some(mods?),
        partial: false,
    })
}

/// The mod table blob: a header line, then one tab-separated line per mod.
pub fn mods_table(mods: &[ModFp]) -> Vec<u8> {
    let mut s = String::with_capacity(mods.len() * 96);
    s.push_str(MODS_HEADER);
    s.push('\n');
    for m in mods {
        let opt = |v: &Option<String>| v.clone().unwrap_or_default();
        s.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            m.name,
            opt(&m.version),
            m.nexus.map(|n| n.to_string()).unwrap_or_default(),
            opt(&m.file),
            m.mtime,
            m.size
        ));
    }
    s.into_bytes()
}

/// Parses [`mods_table`] output (unknown or broken lines are skipped).
pub fn parse_mods_table(data: &[u8]) -> Vec<ModFp> {
    let text = String::from_utf8_lossy(data);
    let mut out: Vec<ModFp> = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 6 || f[0].is_empty() {
                return None;
            }
            let opt = |s: &str| (!s.is_empty()).then(|| s.to_string());
            Some(ModFp {
                name: f[0].to_string(),
                version: opt(f[1]),
                nexus: f[2].parse().ok(),
                file: opt(f[3]),
                mtime: f[4].parse().unwrap_or(0),
                size: f[5].parse().unwrap_or(0),
            })
        })
        .collect();
    out.sort_by(|a, b| fold_case(&a.name).cmp(&fold_case(&b.name)));
    out
}

/// Stores a state; returns the snapshot id.
pub fn store_state(store: &Store, st: &State) -> io::Result<(String, Written)> {
    let mut written = Written::default();
    let mut files = Vec::with_capacity(st.files.len());
    for (name, data) in &st.files {
        let (r, w) = store.put_blob(data)?;
        written += w;
        files.push((name.clone(), r));
    }
    let mods = match &st.mods {
        Some(m) => {
            let (r, w) = store.put_blob(&mods_table(m))?;
            written += w;
            Some(r)
        }
        None => None,
    };
    let (id, w) = store.put_manifest(&Manifest {
        v: MANIFEST_VERSION,
        profile: st.profile.clone(),
        files,
        mods,
        partial: st.partial,
    })?;
    written += w;
    Ok((id, written))
}

/// Loads a stored state.
pub fn load_state(store: &Store, id: &str) -> io::Result<State> {
    let m = store.get_manifest(id)?;
    let mut files = Vec::with_capacity(m.files.len());
    for (name, r) in &m.files {
        files.push((name.clone(), store.get_blob(r)?));
    }
    files.sort_by(|a, b| cmp_fold(&a.0, &b.0));
    let mods = match &m.mods {
        Some(r) => Some(parse_mods_table(&store.get_blob(r)?)),
        None => None,
    };
    Ok(State {
        profile: m.profile,
        files,
        mods,
        partial: m.partial,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_store_and_load_round_trip() {
        let d = std::env::temp_dir().join(format!("dxmod-tl-capture-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (profile, mods) = (d.join("profile"), d.join("mods"));
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join("modlist.txt"), "+A\r\n-B\r\n").unwrap();
        fs::write(profile.join("SKYRIM.ini"), "[General]\r\n").unwrap();
        fs::write(profile.join("notes.txt"), "not a profile file").unwrap();
        fs::create_dir_all(mods.join("A")).unwrap();
        fs::write(
            mods.join(r"A\meta.ini"),
            "[General]\r\nmodid=42\r\nversion=1.2\r\ninstallationFile=a-42-1-2.7z\r\n",
        )
        .unwrap();
        fs::write(mods.join(r"A\a.esp"), vec![0u8; 1000]).unwrap();
        fs::create_dir_all(mods.join(r"B\textures")).unwrap();
        fs::create_dir_all(mods.join(".dxmod-replaced")).unwrap();
        let cache = ModCache::default();
        let st = capture("Default", &profile, &mods, &cache).unwrap();
        assert_eq!(
            st.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
            ["modlist.txt", "SKYRIM.ini"]
        );
        assert_eq!(st.file("skyrim.INI"), Some(&b"[General]\r\n"[..]));
        let m = st.mods.as_ref().unwrap();
        assert_eq!(m.len(), 2, "service folders are not mods");
        let a = st.find_mod("a").unwrap();
        assert_eq!(a.version.as_deref(), Some("1.2"));
        assert_eq!(a.nexus, Some(42));
        assert_eq!(a.file.as_deref(), Some("a-42-1-2.7z"));
        assert!(a.size > 1000);
        assert!(a.mtime > 0);
        assert_eq!(st.find_mod("B").unwrap().version, None);

        let store = Store::new(d.join("timeline"));
        let (id, w) = store_state(&store, &st).unwrap();
        assert!(w.objects >= 3);
        assert_eq!(load_state(&store, &id).unwrap(), st);
        let (id2, w2) = store_state(&store, &st).unwrap();
        assert_eq!(
            (id2, w2),
            (id, Written::default()),
            "same state, same snapshot, nothing new"
        );

        // The cache follows meta.ini changes.
        fs::write(
            mods.join(r"A\meta.ini"),
            "[General]\r\nmodid=42\r\nversion=1.3.0\r\n",
        )
        .unwrap();
        let st2 = capture("Default", &profile, &mods, &cache).unwrap();
        assert_eq!(st2.find_mod("A").unwrap().version.as_deref(), Some("1.3.0"));
        let _ = fs::remove_dir_all(&d);
    }
}
