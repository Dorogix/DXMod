//! Previews for «Конфликты наглядно»: the copy a preview reads (a loose file or an archive
//! entry), DDS → PNG rendering, NIF → geometry buffers, the disk cache
//! (`<data>\cache\previews`, at most [`CACHE_CAP`] bytes, oldest removed) and the opaque tokens
//! the `dxpreview` protocol serves.
//!
//! URLs carry tokens only (`/t/<token>.png`, `/m/<token>.bin`), never paths. A token belongs to
//! one generation of the virtual Data; an unknown or older one is answered with 410.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use doryx_insight::bsa::{BsaDirectory, open_entry};
use doryx_insight::dds::{self, DdsHeader, DdsSource, DecodeOptions, EntrySource, FileSource, View};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Disk cache cap.
pub const CACHE_CAP: u64 = 512 << 20;
/// Version of the DDS → PNG rendering (decoder, mip choice, views, roles, cube cross). Bump it on
/// any change that alters a picture: cached PNGs of other versions are never served and are
/// removed at start (`<cache>\tex-v<N>`).
pub const TEXTURE_PREVIEW_VERSION: u32 = 2;
/// Version of the NIF → geometry buffer reader (v1 read SSE positions as half floats). Bump it on
/// any change of the reader or the buffer layout (`<cache>\mesh-v<N>`).
pub const MESH_PREVIEW_VERSION: u32 = 2;
/// Tokens kept per session (least recently issued dropped).
pub const MAX_TOKENS: usize = 4096;
/// Biggest NIF read for a preview.
pub const MAX_NIF_BYTES: u64 = 512 << 20;
/// Scheme of the protocol (`http://dxpreview.localhost/…` on Windows).
pub const SCHEME: &str = "dxpreview";

/// The copy a preview reads.
#[derive(Debug, Clone)]
pub enum Source {
    Loose {
        path: PathBuf,
        size: u64,
        mtime_ms: i64,
    },
    Archive {
        archive: PathBuf,
        archive_len: u64,
        archive_mtime: i64,
        dir: Arc<BsaDirectory>,
        entry: u32,
    },
}

/// Why a source cannot be read now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    /// Size or time differ from the index: the list must be rebuilt.
    Changed,
    Other(String),
}

impl SourceError {
    pub fn text(&self) -> String {
        match self {
            SourceError::Changed => "Файл изменился — обновляю список…".into(),
            SourceError::Other(m) => m.clone(),
        }
    }
}

fn open_err(e: std::io::Error) -> SourceError {
    // ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION
    if matches!(e.raw_os_error(), Some(32) | Some(33)) {
        SourceError::Other("Файл занят другой программой — попробуйте позже".into())
    } else if e.kind() == std::io::ErrorKind::NotFound {
        SourceError::Changed
    } else {
        SourceError::Other(format!("Не удалось открыть файл: {e}"))
    }
}

fn mtime_ms(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

impl Source {
    /// A stable description for cache keys (path, size, time, entry).
    pub fn key(&self) -> String {
        match self {
            Source::Loose { path, size, mtime_ms } => format!("L|{}|{size}|{mtime_ms}", path.display()),
            Source::Archive {
                archive,
                archive_len,
                archive_mtime,
                entry,
                ..
            } => format!("A|{}|{archive_len}|{archive_mtime}|{entry}", archive.display()),
        }
    }

    /// The file on disk (the archive for an archive copy).
    pub fn disk_path(&self) -> &Path {
        match self {
            Source::Loose { path, .. } => path,
            Source::Archive { archive, .. } => archive,
        }
    }

    /// Checks that the file on disk is still the indexed one.
    pub fn check(&self) -> Result<(), SourceError> {
        let (p, size, t) = match self {
            Source::Loose { path, size, mtime_ms } => (path, *size, *mtime_ms),
            Source::Archive {
                archive,
                archive_len,
                archive_mtime,
                ..
            } => (archive, *archive_len, *archive_mtime),
        };
        let m = std::fs::metadata(p).map_err(open_err)?;
        if m.len() != size || (t != 0 && mtime_ms(&m) != t) {
            return Err(SourceError::Changed);
        }
        Ok(())
    }

    /// A DDS reader over the copy.
    pub fn dds(&self) -> Result<Box<dyn DdsSource>, SourceError> {
        self.check()?;
        match self {
            Source::Loose { path, size, .. } => {
                let file = File::open(path).map_err(open_err)?;
                Ok(Box::new(FileSource { file, len: *size }))
            }
            Source::Archive { archive, dir, entry, .. } => {
                let e = dir.entries.get(*entry as usize).ok_or(SourceError::Changed)?;
                let r = open_entry(archive, dir, e).map_err(SourceError::Other)?;
                Ok(Box::new(EntrySource(r)))
            }
        }
    }

    /// A streaming reader of the whole (unpacked) copy and its length.
    pub fn reader(&self) -> Result<(Box<dyn std::io::Read + Send>, u64), SourceError> {
        self.check()?;
        match self {
            Source::Loose { path, size, .. } => {
                let file = File::open(path).map_err(open_err)?;
                Ok((Box::new(std::io::BufReader::with_capacity(256 << 10, file)), *size))
            }
            Source::Archive { archive, dir, entry, .. } => {
                let e = dir.entries.get(*entry as usize).ok_or(SourceError::Changed)?;
                let r = open_entry(archive, dir, e).map_err(SourceError::Other)?;
                let n = r.unpacked_size;
                Ok((Box::new(r), n))
            }
        }
    }

    /// Reads the whole copy (at most `max` bytes, else an error).
    pub fn read_all(&self, max: u64) -> Result<Vec<u8>, SourceError> {
        use std::io::Read;
        let (r, n) = self.reader()?;
        if n > max {
            return Err(SourceError::Other(format!(
                "Файл слишком большой для просмотра ({} МБ)",
                n >> 20
            )));
        }
        let mut out = Vec::with_capacity(n as usize);
        r.take(n)
            .read_to_end(&mut out)
            .map_err(|e| SourceError::Other(format!("Не удалось прочитать файл: {e}")))?;
        Ok(out)
    }
}

// ------------------------------------------------------------------ tokens

/// What a token serves.
#[derive(Debug, Clone)]
pub enum TokenKind {
    /// A file in the disk cache.
    File { path: PathBuf, mime: &'static str },
    /// A texture rendered when first asked for (mesh textures).
    Texture(Box<TextureJob>),
}

/// The issued tokens of the session.
#[derive(Debug, Default)]
pub struct Tokens {
    map: HashMap<String, (u64, TokenKind)>,
    order: VecDeque<String>,
}

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(1);

fn new_token() -> String {
    let n = TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut h = Sha256::new();
    h.update(n.to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    h.update(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
            .to_le_bytes(),
    );
    let d = h.finalize();
    d[..12].iter().map(|b| format!("{b:02x}")).collect()
}

impl Tokens {
    /// Issues a token for `generation`.
    pub fn issue(&mut self, generation: u64, kind: TokenKind) -> String {
        let t = new_token();
        self.map.insert(t.clone(), (generation, kind));
        self.order.push_back(t.clone());
        while self.order.len() > MAX_TOKENS {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
        t
    }

    pub fn get(&self, token: &str) -> Option<&(u64, TokenKind)> {
        self.map.get(token)
    }

    /// Replaces a lazy token's kind once rendered.
    pub fn resolve(&mut self, token: &str, kind: TokenKind) {
        if let Some(e) = self.map.get_mut(token) {
            e.1 = kind;
        }
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// `http://dxpreview.localhost/<kind>/<token>.<ext>`.
pub fn url(kind: char, token: &str, ext: &str) -> String {
    format!("http://{SCHEME}.localhost/{kind}/{token}.{ext}")
}

// ------------------------------------------------------------------ disk cache

/// SHA-256 hex of a cache descriptor.
pub fn cache_key(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Writes through a temporary file and a rename (a cut write never looks complete).
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{}", TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&tmp, data)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            // Another thread wrote the same key first: theirs is as good.
            if path.is_file() { Ok(()) } else { Err(e) }
        }
    }
}

/// Folder of texture previews made by renderer `version`.
pub fn texture_dir(root: &Path, version: u32) -> PathBuf {
    root.join(format!("tex-v{version}"))
}

/// Folder of mesh buffers made by reader `version`.
pub fn mesh_dir(root: &Path, version: u32) -> PathBuf {
    root.join(format!("mesh-v{version}"))
}

/// Removes everything in the cache root except the folders of the current versions: older
/// versions' files (and the flat files of the first layout) can never be served again. Returns
/// how many entries were removed. Only DXMod's own regenerable cache is touched.
pub fn drop_old_versions(root: &Path, texture_version: u32, mesh_version: u32) -> usize {
    let keep = [format!("tex-v{texture_version}"), format!("mesh-v{mesh_version}")];
    let Ok(rd) = std::fs::read_dir(root) else { return 0 };
    let mut removed = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        if is_dir && keep.contains(&name) {
            continue;
        }
        let gone = if is_dir {
            std::fs::remove_dir_all(e.path()).is_ok()
        } else {
            std::fs::remove_file(e.path()).is_ok()
        };
        removed += usize::from(gone);
    }
    removed
}

/// Removes the oldest cache files (in the root and its version folders) until the cache is
/// under `cap`. Returns the bytes kept.
pub fn prune_cache(dir: &Path, cap: u64) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let mut add = |e: std::fs::DirEntry| {
        if let Ok(m) = e.metadata()
            && m.is_file()
        {
            files.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()));
        }
    };
    for e in rd.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            if let Ok(sub) = std::fs::read_dir(e.path()) {
                sub.flatten().for_each(&mut add);
            }
        } else {
            add(e);
        }
    }
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= cap {
        return total;
    }
    files.sort_by_key(|f| f.0);
    for (_, len, p) in files {
        if total <= cap * 9 / 10 {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total = total.saturating_sub(len);
        }
    }
    total
}

/// Marks a cache file as recently used.
fn touch(path: &Path) {
    if let Ok(f) = File::options().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

// ------------------------------------------------------------------ textures

/// A texture preview request.
#[derive(Debug, Clone)]
pub struct TextureJob {
    pub source: Source,
    pub size: u32,
    pub view: View,
    pub face: Option<u32>,
    pub exact: bool,
}

/// What a rendered texture is (kept next to the PNG as `<key>.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    pub mip: u32,
    pub coarse: bool,
    pub cross: bool,
}

/// The header of a texture copy.
pub fn texture_header(src: &Source) -> Result<(DdsHeader, u64), SourceError> {
    let mut r = src.dds()?;
    let len = r.len();
    let h = dds::read_header(r.as_mut()).map_err(|e| SourceError::Other(format!("Файл повреждён или это не DDS: {e}.")))?;
    Ok((h, len))
}

/// Encodes RGBA8 as PNG (fast compression).
pub fn encode_png(img: &dds::Rgba) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&img.data).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Renders (or finds in the cache under `root`) a texture preview: the PNG path, what it shows,
/// and the bytes written to the cache (0 on a hit).
pub fn render_texture(root: &Path, job: &TextureJob) -> Result<(PathBuf, Rendered, u64), SourceError> {
    render_texture_as(root, job, TEXTURE_PREVIEW_VERSION)
}

/// [`render_texture`] for a given renderer version (tests bump it).
pub fn render_texture_as(root: &Path, job: &TextureJob, version: u32) -> Result<(PathBuf, Rendered, u64), SourceError> {
    let cache_dir = texture_dir(root, version);
    let face = job.face.map_or("-".to_string(), |f| f.to_string());
    let tag = format!("tex-v{version}");
    let key = cache_key(&[
        &tag,
        &job.source.key(),
        &job.size.to_string(),
        job.view.name(),
        &face,
        if job.exact { "exact" } else { "fit" },
    ]);
    let png_path = cache_dir.join(format!("{key}.png"));
    let meta_path = cache_dir.join(format!("{key}.json"));
    if png_path.is_file()
        && let Ok(m) = std::fs::read(&meta_path)
        && let Ok(r) = serde_json::from_slice::<Rendered>(&m)
    {
        touch(&png_path);
        return Ok((png_path, r, 0));
    }
    let mut src = job.source.dds()?;
    let h = dds::read_header(src.as_mut()).map_err(|e| SourceError::Other(format!("Файл повреждён или это не DDS: {e}.")))?;
    let decoded = dds::decode_preview(
        src.as_mut(),
        &h,
        DecodeOptions {
            size: job.size,
            view: job.view,
            face: job.face,
            exact: job.exact,
        },
    )
    .map_err(SourceError::Other)?;
    let png = encode_png(&decoded.image).map_err(|e| SourceError::Other(format!("Не удалось сохранить картинку: {e}")))?;
    let r = Rendered {
        width: decoded.image.width,
        height: decoded.image.height,
        mip: decoded.mip,
        coarse: decoded.coarse,
        cross: decoded.cross,
    };
    write_atomic(&png_path, &png).map_err(|e| SourceError::Other(format!("Не удалось записать кэш превью: {e}")))?;
    let meta = serde_json::to_vec(&r).unwrap_or_default();
    let _ = write_atomic(&meta_path, &meta);
    Ok((png_path, r, (png.len() + meta.len()) as u64))
}

/// Where the geometry buffer of a mesh copy is cached for reader `version`.
pub fn mesh_cache_path(root: &Path, source: &Source, version: u32) -> PathBuf {
    let tag = format!("mesh-v{version}");
    mesh_dir(root, version).join(format!("{}.bin", cache_key(&[&tag, &source.key()])))
}

/// Human size: «21,3 МБ».
pub fn size_text(b: u64) -> String {
    let (v, unit) = if b >= 1 << 30 {
        (b as f64 / (1u64 << 30) as f64, "ГБ")
    } else if b >= 1 << 20 {
        (b as f64 / (1u64 << 20) as f64, "МБ")
    } else if b >= 1 << 10 {
        (b as f64 / 1024.0, "КБ")
    } else {
        return format!("{b} Б");
    };
    format!("{v:.1} {unit}").replace('.', ",")
}

// ------------------------------------------------------------------ protocol

/// A protocol answer (turned into an `http::Response` by the Tauri wrapper).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtoResponse {
    pub status: u16,
    pub mime: &'static str,
    pub body: Vec<u8>,
}

impl ProtoResponse {
    pub fn text(status: u16, msg: &str) -> ProtoResponse {
        ProtoResponse {
            status,
            mime: "text/plain; charset=utf-8",
            body: msg.as_bytes().to_vec(),
        }
    }

    /// Headers sent with every answer: CORS for WebGL / fetch from the app page, caching for
    /// content-addressed tokens.
    pub fn headers(&self) -> Vec<(&'static str, &'static str)> {
        let mut h = vec![
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "GET, OPTIONS"),
            ("Access-Control-Allow-Headers", "*"),
            ("Content-Type", self.mime),
        ];
        if self.status == 200 {
            h.push(("Cache-Control", "private, max-age=31536000, immutable"));
        } else {
            h.push(("Cache-Control", "no-store"));
        }
        h
    }
}

/// Parses `/t/<token>.png`, `/m/<token>.bin` or `/w/<token>.png` (a «Карта мира» picture, served
/// by [`crate::worldmap`]) → (kind, token).
pub fn parse_path(path: &str) -> Option<(char, &str)> {
    let p = path.trim_start_matches('/');
    let (kind, rest) = p.split_once('/')?;
    let kind = match kind {
        "t" => 't',
        "m" => 'm',
        "w" => 'w',
        _ => return None,
    };
    let (token, ext) = rest.rsplit_once('.')?;
    let ok_ext = matches!((kind, ext), ('t' | 'w', "png") | ('m', "bin"));
    let ok_token = !token.is_empty() && token.len() <= 64 && token.bytes().all(|b| b.is_ascii_hexdigit());
    (ok_ext && ok_token).then_some((kind, token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_tokens_and_sizes() {
        assert_eq!(parse_path("/t/0a1b2c.png"), Some(('t', "0a1b2c")));
        assert_eq!(parse_path("/m/ff.bin"), Some(('m', "ff")));
        assert_eq!(parse_path("/t/ff.bin"), None, "wrong extension for the kind");
        assert_eq!(parse_path("/w/0a1b.png"), Some(('w', "0a1b")));
        assert_eq!(parse_path("/w/0a1b.bin"), None);
        assert_eq!(parse_path("/t/../x.png"), None);
        assert_eq!(parse_path(r"/t/C:\x.png"), None);
        assert_eq!(parse_path("/t/.png"), None);
        assert_eq!(parse_path("/x/ff.png"), None);
        let mut t = Tokens::default();
        let first = t.issue(1, TokenKind::File { path: PathBuf::from("a"), mime: "image/png" });
        assert_eq!(first.len(), 24);
        assert!(parse_path(&format!("/t/{first}.png")).is_some(), "tokens are valid URL parts");
        for _ in 0..MAX_TOKENS {
            t.issue(1, TokenKind::File { path: PathBuf::from("b"), mime: "image/png" });
        }
        assert_eq!(t.len(), MAX_TOKENS);
        assert!(t.get(&first).is_none(), "the oldest token is dropped");
        assert!(url('t', "ab", "png").starts_with("http://dxpreview.localhost/t/ab"));
        assert_eq!(size_text(512), "512 Б");
        assert_eq!(size_text(22_334_000), "21,3 МБ");
        let r = ProtoResponse::text(410, "gone");
        assert!(r.headers().contains(&("Cache-Control", "no-store")));
        assert!(r.headers().contains(&("Access-Control-Allow-Origin", "*")));
    }

    #[test]
    fn cache_is_pruned_oldest_first() {
        let dir = std::env::temp_dir().join(format!("dxmod-preview-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for i in 0..10u32 {
            let p = dir.join(format!("{i}.png"));
            write_atomic(&p, &vec![0u8; 1000]).unwrap();
            let f = File::options().write(true).open(&p).unwrap();
            f.set_modified(old + std::time::Duration::from_secs(i as u64)).unwrap();
        }
        assert_eq!(prune_cache(&dir, 20_000), 10_000, "under the cap: nothing removed");
        let kept = prune_cache(&dir, 5_000);
        assert!(kept <= 4_500, "{kept}");
        assert!(!dir.join("0.png").exists() && dir.join("9.png").exists(), "oldest first");
        assert!(prune_cache(&dir.join("missing"), 1) == 0);
        assert_eq!(cache_key(&["a", "b"]), cache_key(&["a", "b"]));
        assert_ne!(cache_key(&["ab", ""]), cache_key(&["a", "b"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A renderer / reader version bump never serves a file of the old version.
    #[test]
    fn version_bump_never_serves_old_files() {
        use doryx_insight::dds::{Format, View, write_test_dds};
        let root = std::env::temp_dir().join(format!("dxmod-preview-version-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let tex = root.join("src.dds");
        std::fs::write(&tex, write_test_dds(Format::Bc1, 32, 32, 1, false, None, |_, _, _| 0x1F)).unwrap();
        let m = std::fs::metadata(&tex).unwrap();
        let source = Source::Loose { path: tex.clone(), size: m.len(), mtime_ms: mtime_ms(&m) };
        let job = TextureJob { source: source.clone(), size: 32, view: View::Rgb, face: None, exact: false };
        let cache = root.join("previews");

        let (p1, _, w1) = render_texture_as(&cache, &job, 7).unwrap();
        assert!(w1 > 0 && p1.starts_with(texture_dir(&cache, 7)));
        // Poison the cached picture: the same version serves it (a hit) ...
        std::fs::write(&p1, b"stale picture").unwrap();
        let (p1b, _, w1b) = render_texture_as(&cache, &job, 7).unwrap();
        assert_eq!((p1b.as_path(), w1b), (p1.as_path(), 0));
        assert_eq!(std::fs::read(&p1b).unwrap(), b"stale picture");
        // ... a bumped version renders afresh, elsewhere.
        let (p2, _, w2) = render_texture_as(&cache, &job, 8).unwrap();
        assert!(w2 > 0 && p2 != p1 && p2.starts_with(texture_dir(&cache, 8)));
        assert_eq!(&std::fs::read(&p2).unwrap()[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        // Mesh buffers: the version is part of the path and the key.
        let m1 = mesh_cache_path(&cache, &source, 1);
        let m2 = mesh_cache_path(&cache, &source, 2);
        assert!(m1 != m2 && m1.starts_with(mesh_dir(&cache, 1)) && m2.starts_with(mesh_dir(&cache, 2)));
        assert_ne!(m1.file_name(), m2.file_name());
        // At start, everything but the current versions' folders goes (the flat first layout too).
        write_atomic(&m1, b"old buffer").unwrap();
        write_atomic(&cache.join("0123abcd.bin"), b"flat old buffer").unwrap();
        assert_eq!(drop_old_versions(&cache, 8, 2), 3, "tex-v7, mesh-v1, the flat file");
        assert!(!texture_dir(&cache, 7).exists() && !mesh_dir(&cache, 1).exists());
        assert!(!cache.join("0123abcd.bin").exists() && p2.is_file());
        let kept = prune_cache(&cache, CACHE_CAP);
        assert!(kept >= std::fs::metadata(&p2).unwrap().len(), "pruning counts the version folders");
        let _ = std::fs::remove_dir_all(&root);
    }
}
