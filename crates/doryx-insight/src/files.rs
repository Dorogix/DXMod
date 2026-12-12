//! A mod's own files: normalised paths, path globs and small reads from disk.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Normalises a path inside a mod: `/` separators, lower case, no leading `./` or `/`.
pub fn normalize(path: &str) -> String {
    let p = path.replace('\\', "/");
    let mut p = p.as_str();
    loop {
        if let Some(rest) = p.strip_prefix("./") {
            p = rest;
        } else if let Some(rest) = p.strip_prefix('/') {
            p = rest;
        } else {
            break;
        }
    }
    if p.is_ascii() {
        p.to_ascii_lowercase()
    } else {
        p.to_lowercase()
    }
}

/// One file of a mod.
#[derive(Debug, Clone)]
pub(crate) struct ModFile<'a> {
    /// As given (for messages and `read`).
    pub path: &'a str,
    /// [`normalize`]d.
    pub norm: String,
}

impl ModFile<'_> {
    /// File name (normalised).
    pub fn name(&self) -> &str {
        self.norm.rsplit('/').next().unwrap_or(&self.norm)
    }

    /// Extension without the dot (normalised), `""` if none.
    pub fn ext(&self) -> &str {
        let name = self.name();
        name.rsplit_once('.').map_or("", |(_, e)| e)
    }

    /// Folder depth (0 = mod root).
    pub fn depth(&self) -> usize {
        self.norm.matches('/').count()
    }
}

/// The files of one mod with fast lookups.
pub(crate) struct FileSet<'a> {
    pub files: Vec<ModFile<'a>>,
    set: HashSet<String>,
}

impl<'a> FileSet<'a> {
    pub fn new(files: &'a [(String, u64)]) -> FileSet<'a> {
        let files: Vec<ModFile<'a>> = files
            .iter()
            .map(|(p, _)| ModFile {
                path: p.as_str(),
                norm: normalize(p),
            })
            .filter(|f| !f.norm.is_empty())
            .collect();
        let set = files.iter().map(|f| f.norm.clone()).collect();
        FileSet { files, set }
    }

    /// Whether the mod contains `rel` (any case, `\` or `/`).
    pub fn contains(&self, rel: &str) -> bool {
        self.set.contains(&normalize(rel))
    }

    /// Files matching a [`glob`] pattern (lower case, `/`).
    pub fn matching<'s>(&'s self, pattern: &'s str) -> impl Iterator<Item = &'s ModFile<'a>> + 's {
        self.files.iter().filter(move |f| glob(pattern, &f.norm))
    }
}

/// Path glob over normalised paths: `*` matches any characters inside one folder level,
/// `**` any number of levels (also none). The pattern must be lower case.
pub fn glob(pattern: &str, path: &str) -> bool {
    let pat: Vec<&str> = pattern.split('/').collect();
    let segs: Vec<&str> = path.split('/').collect();
    glob_segments(&pat, &segs)
}

fn glob_segments(pat: &[&str], segs: &[&str]) -> bool {
    match pat.split_first() {
        None => segs.is_empty(),
        Some((&"**", rest)) => (0..=segs.len()).any(|k| glob_segments(rest, &segs[k..])),
        Some((p, rest)) => match segs.split_first() {
            Some((s, srest)) => glob_one(p.as_bytes(), s.as_bytes()) && glob_segments(rest, srest),
            None => false,
        },
    }
}

/// `*` wildcard match inside one segment (byte-wise: UTF-8 never splits a `*`).
fn glob_one(p: &[u8], s: &[u8]) -> bool {
    let (mut pi, mut si) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        if pi < p.len() && p[pi] != b'*' && p[pi] == s[si] {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some((pi, si));
            pi += 1;
        } else if let Some((sp, ss)) = star {
            pi = sp + 1;
            si = ss + 1;
            star = Some((sp, ss + 1));
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// Every file of a mod folder, relative with `/` (the root `meta.ini` is MO2's, not the
/// mod's, and is skipped), with sizes. Symlinked folders are not followed.
pub fn list_mod_files(dir: &Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if ft.is_dir() {
                stack.push((e.path(), rel));
            } else if ft.is_file() {
                if prefix.is_empty() && rel.eq_ignore_ascii_case("meta.ini") {
                    continue;
                }
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((rel, size));
            }
        }
    }
    out.sort();
    out
}

/// Largest DLL read whole for its strings.
pub const MAX_DLL_BYTES: u64 = 64 << 20;
/// Largest other file (scripts, xml, ini) read.
pub const MAX_SMALL_BYTES: u64 = 8 << 20;

/// Whether [`crate::requirements`] / [`crate::classify`] read the contents of the mod file
/// `rel` (path inside the mod folder), and up to what size: root plugins (whole files from an
/// archive, up to 256 MB), DLLs directly in `SKSE/Plugins` (64 MB), `.pex` scripts and `.xml`
/// files under `meshes/` (8 MB). Callers that read from archives prefetch exactly these.
pub fn content_limit(rel: &str) -> Option<u64> {
    let n = normalize(rel);
    let depth = n.matches('/').count();
    let ext = n.rsplit_once('.').map_or("", |(_, e)| e);
    match ext {
        "esp" | "esm" | "esl" if depth == 0 => Some(256 << 20),
        "dll" if depth == 2 && n.starts_with("skse/plugins/") => Some(MAX_DLL_BYTES),
        "pex" => Some(MAX_SMALL_BYTES),
        "xml" if n.starts_with("meshes/") => Some(MAX_SMALL_BYTES),
        _ => None,
    }
}

/// Reads what the analysis needs of `rel` inside the mod folder `dir`, keeping reads small:
/// plugins (`.esp/.esm/.esl`) only their skeleton (TES4 record + top-level group headers,
/// see [`read_plugin_skeleton`]), DLLs up to 64 MB, any other file up to 8 MB. `None` if
/// unreadable or too big.
pub fn read_mod_file(dir: &Path, rel: &str) -> Option<Vec<u8>> {
    let path = dir.join(rel.replace('/', "\\"));
    let norm = normalize(rel);
    if norm.ends_with(".esp") || norm.ends_with(".esm") || norm.ends_with(".esl") {
        return read_plugin_skeleton(&path);
    }
    let limit = if norm.ends_with(".dll") {
        MAX_DLL_BYTES
    } else {
        MAX_SMALL_BYTES
    };
    let len = std::fs::metadata(&path).ok()?.len();
    if len > limit {
        return None;
    }
    std::fs::read(&path).ok()
}

/// The TES4 record of a plugin file (24-byte record header + its data).
pub fn read_plugin_header(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 24];
    f.read_exact(&mut head).ok()?;
    if &head[0..4] != b"TES4" {
        return Some(head.to_vec());
    }
    let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if size > (16 << 20) {
        return None;
    }
    let mut out = head.to_vec();
    out.resize(24 + size, 0);
    f.read_exact(&mut out[24..]).ok()?;
    Some(out)
}

/// A plugin's skeleton: its TES4 record followed by the 24-byte headers of its top-level
/// groups (`GRUP`, size, record type...) without their contents. Enough for the masters and
/// for what kinds of records the plugin has (see [`crate::plugin::top_groups`]); one small
/// read per group.
pub fn read_plugin_skeleton(path: &Path) -> Option<Vec<u8>> {
    let mut out = read_plugin_header(path)?;
    if out.get(0..4) != Some(b"TES4") {
        return Some(out);
    }
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut pos = out.len() as u64;
    let mut head = [0u8; 24];
    for _ in 0..512 {
        if pos + 24 > len
            || f.seek(SeekFrom::Start(pos)).is_err()
            || f.read_exact(&mut head).is_err()
        {
            break;
        }
        if &head[0..4] != b"GRUP" {
            break;
        }
        let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        if size < 24 {
            break;
        }
        out.extend_from_slice(&head);
        pos += size;
    }
    Some(out)
}

/// File paths inside a Skyrim `.bsa` (versions 103, 104 and 105), read from the archive's
/// directory only (header, folder and file records, names), never the packed data.
pub fn bsa_paths(path: &Path) -> Option<Vec<String>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 36];
    f.read_exact(&mut head).ok()?;
    let len = bsa_directory_len(&head)?;
    let mut data = head.to_vec();
    data.resize(len, 0);
    f.read_exact(&mut data[36..]).ok()?;
    bsa_paths_from_bytes(&data)
}

fn le32(d: &[u8], at: usize) -> Option<usize> {
    d.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

/// Bytes from the start of a BSA to the end of its file names.
fn bsa_directory_len(head: &[u8]) -> Option<usize> {
    if head.get(0..4) != Some(b"BSA\0") {
        return None;
    }
    let version = le32(head, 4)?;
    let offset = le32(head, 8)?;
    let flags = le32(head, 12)?;
    let folders = le32(head, 16)?;
    let files = le32(head, 20)?;
    let folder_names = le32(head, 24)?;
    let file_names = le32(head, 28)?;
    let rec = if version >= 105 { 24 } else { 16 };
    let mut len = offset + folders * rec + files * 16;
    if flags & 1 != 0 {
        len += folders + folder_names;
    }
    if flags & 2 != 0 {
        len += file_names;
    }
    (len <= 256 << 20).then_some(len)
}

/// The files inside the `.bsa` archives at the root of a mod folder (`files` as listed by
/// [`list_mod_files`]), as paths relative to Data with `/`. For classification: what a
/// packed mod contains counts like loose files.
pub fn archive_entries(dir: &Path, files: &[(String, u64)]) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    for (rel, _) in files {
        if rel.contains('/') || !rel.to_ascii_lowercase().ends_with(".bsa") {
            continue;
        }
        if let Some(paths) = bsa_paths(&dir.join(rel)) {
            out.extend(paths.into_iter().map(|p| (p.replace('\\', "/"), 0)));
        }
    }
    out
}

/// One `.bsa` at the root of a mod, as [`ModFiles`] reads it.
struct ModArchive {
    name: String,
    path: std::path::PathBuf,
    dir: crate::bsa::BsaDirectory,
    file: std::sync::OnceLock<Option<std::sync::Arc<crate::bsa::ArchiveFile>>>,
}

/// A mod's files as the requirement check sees them: its loose files plus the Papyrus scripts
/// (`.pex`) inside the `.bsa` archives at its root — the game reads those scripts as if they
/// were loose; a loose script of the same path wins, as in the game. Other archived files do
/// not count: SKSE loads no DLL from an archive, and SPID/KID, FNIS, Nemesis or the SMP physics
/// read loose files only. [`ModFiles::read`] reads a loose file first, else the archived copy
/// (both capped at 8 MiB for scripts).
pub struct ModFiles {
    dir: std::path::PathBuf,
    /// Loose files as [`list_mod_files`] lists them.
    pub loose: Vec<(String, u64)>,
    archives: Vec<ModArchive>,
    /// `(path relative to Data with '/', archive, entry)`, one per normalised path.
    archived: Vec<(String, u32, u32)>,
    lookup: std::collections::HashMap<String, usize>,
    reads: std::sync::atomic::AtomicUsize,
}

impl ModFiles {
    /// Loose files only (no archive is opened).
    pub fn loose_only(dir: &Path, loose: Vec<(String, u64)>) -> ModFiles {
        ModFiles {
            dir: dir.to_path_buf(),
            loose,
            archives: Vec::new(),
            archived: Vec::new(),
            lookup: std::collections::HashMap::new(),
            reads: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// The loose files (`loose`, as listed) plus the directories of the `.bsa` files at the mod
    /// root (an unreadable archive is left out). Reads directories only.
    pub fn open(dir: &Path, loose: Vec<(String, u64)>) -> ModFiles {
        let mut mf = ModFiles::loose_only(dir, loose);
        let mut roots: Vec<String> = mf
            .loose
            .iter()
            .map(|(p, _)| p.clone())
            .filter(|p| !p.contains(['/', '\\']) && p.to_ascii_lowercase().ends_with(".bsa"))
            .collect();
        if roots.is_empty() {
            return mf;
        }
        roots.sort_by_key(|p| p.to_lowercase());
        let loose_set: HashSet<String> = mf.loose.iter().map(|(p, _)| normalize(p)).collect();
        let mut archives = Vec::new();
        for rel in roots {
            let path = dir.join(&rel);
            let Ok(bsa) = crate::bsa::BsaDirectory::read(&path) else { continue };
            let ai = archives.len() as u32;
            for (ei, e) in bsa.entries.iter().enumerate() {
                if !bsa.name(e).to_ascii_lowercase().ends_with(".pex") {
                    continue;
                }
                let p = bsa.path(e).replace('\\', "/");
                let n = normalize(&p);
                if loose_set.contains(&n) || mf.lookup.contains_key(&n) {
                    continue;
                }
                mf.lookup.insert(n, mf.archived.len());
                mf.archived.push((p, ai, ei as u32));
            }
            archives.push(ModArchive {
                name: rel,
                path,
                dir: bsa,
                file: std::sync::OnceLock::new(),
            });
        }
        mf.archives = archives;
        mf
    }

    /// Names of the archives read (as listed at the mod root).
    pub fn archive_names(&self) -> Vec<&str> {
        self.archives.iter().map(|a| a.name.as_str()).collect()
    }

    /// Archived scripts without a loose copy: `(path relative to Data with '/', archive name)`.
    pub fn archived(&self) -> impl Iterator<Item = (&str, &str)> {
        self.archived.iter().map(|(p, a, _)| {
            (
                p.as_str(),
                self.archives.get(*a as usize).map_or("", |x| x.name.as_str()),
            )
        })
    }

    /// Archived files counted (scripts without a loose copy).
    pub fn archived_count(&self) -> usize {
        self.archived.len()
    }

    /// Archive entries read so far.
    pub fn archive_reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Reads archived file `k` (index of [`ModFiles::archived`]), at most 8 MiB unpacked.
    pub fn read_archived(&self, k: usize) -> Option<Vec<u8>> {
        let (_, ai, ei) = self.archived.get(k)?;
        let a = self.archives.get(*ai as usize)?;
        let e = a.dir.entries.get(*ei as usize)?;
        let file = a
            .file
            .get_or_init(|| crate::bsa::ArchiveFile::open(&a.path).ok().map(std::sync::Arc::new))
            .clone()?;
        self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut r = file.entry(&a.dir, e).ok()?;
        if r.unpacked_size > MAX_SMALL_BYTES {
            return None;
        }
        let mut out = Vec::with_capacity(r.unpacked_size as usize);
        (&mut r).take(MAX_SMALL_BYTES).read_to_end(&mut out).ok()?;
        Some(out)
    }

    /// A loose file first, else its archived copy.
    pub fn read(&self, rel: &str) -> Option<Vec<u8>> {
        match self.lookup.get(&normalize(rel)) {
            Some(&k) => self.read_archived(k),
            None => read_mod_file(&self.dir, rel),
        }
    }
}

/// [`bsa_paths`] over bytes (the whole archive or at least its directory).
pub fn bsa_paths_from_bytes(data: &[u8]) -> Option<Vec<String>> {
    bsa_directory_len(data)?;
    let version = le32(data, 4)?;
    let offset = le32(data, 8)?;
    let flags = le32(data, 12)?;
    let folders = le32(data, 16)?;
    let files = le32(data, 20)?;
    let rec = if version >= 105 { 24 } else { 16 };
    if flags & 1 == 0 || flags & 2 == 0 {
        return None;
    }
    let mut counts = Vec::with_capacity(folders);
    for i in 0..folders {
        counts.push(le32(data, offset + i * rec + 8)?);
    }
    let mut pos = offset + folders * rec;
    let mut dirs: Vec<(String, usize)> = Vec::with_capacity(folders);
    for &count in &counts {
        let n = *data.get(pos)? as usize;
        let raw = data.get(pos + 1..pos + 1 + n)?;
        let name = String::from_utf8_lossy(raw.strip_suffix(&[0]).unwrap_or(raw)).into_owned();
        pos += 1 + n + count * 16;
        dirs.push((name, count));
    }
    let names = data.get(pos..)?;
    let mut it = names.split(|&b| b == 0);
    let mut out = Vec::with_capacity(files);
    for (dir, count) in dirs {
        for _ in 0..count {
            let file = String::from_utf8_lossy(it.next()?).into_owned();
            out.push(format!("{dir}\\{file}"));
        }
    }
    Some(out)
}

/// Writes a small SE `.bsa` (names only, no real data) for tests, here and in other crates.
pub fn test_bsa(entries: &[(&str, &[&str])]) -> Vec<u8> {
    let folders = entries.len();
    let files: usize = entries.iter().map(|e| e.1.len()).sum();
    let folder_names: usize = entries.iter().map(|e| e.0.len() + 1).sum();
    let file_names: usize = entries
        .iter()
        .flat_map(|e| e.1.iter())
        .map(|f| f.len() + 1)
        .sum();
    let mut d = Vec::new();
    d.extend_from_slice(b"BSA\0");
    for v in [
        105u32,
        36,
        3,
        folders as u32,
        files as u32,
        folder_names as u32,
        file_names as u32,
    ] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d.extend_from_slice(&[0, 0, 0, 0]);
    for e in entries {
        d.extend_from_slice(&0u64.to_le_bytes());
        d.extend_from_slice(&(e.1.len() as u32).to_le_bytes());
        d.extend_from_slice(&[0; 4]);
        d.extend_from_slice(&0u64.to_le_bytes());
    }
    for e in entries {
        d.push((e.0.len() + 1) as u8);
        d.extend_from_slice(e.0.as_bytes());
        d.push(0);
        d.extend(std::iter::repeat_n(0u8, 16 * e.1.len()));
    }
    for e in entries {
        for f in e.1 {
            d.extend_from_slice(f.as_bytes());
            d.push(0);
        }
    }
    d.extend_from_slice(b"packed data");
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bsa_listing() {
        let d = test_bsa(&[
            (r"meshes\architecture\whiterun", &["a.nif", "b.nif"]),
            (r"textures\x", &["c.dds"]),
        ]);
        assert_eq!(
            bsa_paths_from_bytes(&d).unwrap(),
            [
                r"meshes\architecture\whiterun\a.nif",
                r"meshes\architecture\whiterun\b.nif",
                r"textures\x\c.dds"
            ]
        );
        assert!(bsa_paths_from_bytes(b"BSA\0 short").is_none());
    }

    #[test]
    fn normalise_and_glob() {
        assert_eq!(normalize(r".\SKSE\Plugins\X.DLL"), "skse/plugins/x.dll");
        assert_eq!(normalize("/Meshes/Ящик.NIF"), "meshes/ящик.nif");
        assert!(glob("*_distr.ini", "myarmor_distr.ini"));
        assert!(!glob("*_distr.ini", "sub/myarmor_distr.ini"));
        assert!(glob(
            "meshes/**/openanimationreplacer/**",
            "meshes/actors/character/animations/openanimationreplacer/a/config.json"
        ));
        assert!(glob(
            "meshes/**/_customconditions/**",
            "meshes/actors/character/animations/dynamicanimationreplacer/_customconditions/100/x.hkx"
        ));
        assert!(glob(
            "skse/plugins/cbpconfig*.txt",
            "skse/plugins/cbpconfig_3ba.txt"
        ));
        assert!(glob("mcm/config/**", "mcm/config/mymod/config.json"));
        assert!(!glob("mcm/config/**", "mcm/settings/x.ini"));
        assert!(glob("**", "a/b"));
        assert!(glob(
            "meshes/**/fnis_*_list.txt",
            "meshes/actors/character/animations/x/fnis_x_list.txt"
        ));
    }
}
