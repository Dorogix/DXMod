//! Program icons for `Executable.iconUrl`: the icon Explorer shows for a binary (its first
//! icon resource), as a 64x64 RGBA PNG `data:` URL, or `None` (the UI then draws its own
//! icon from `Executable.icon`).
//!
//! Extraction: `SHDefExtractIconW` at 64 px (Windows picks the best image of the icon
//! group and scales it) → `GetIconInfo` + `GetDIBits` → straight-alpha RGBA. Old icons
//! without an alpha channel take their transparency from the AND mask. Only `.exe`,
//! `.dll` and `.ico` files are read; scripts (`.bat`, ...) get `None`.
//!
//! Cache: `<data>\cache\icons\<key>.png` (`<key>.none` = the file has no icon), key =
//! FNV-1a of the cache folder, the case-folded path, size, mtime and icon size, plus an
//! in-memory copy of every looked-up key. A warm lookup is one `stat` per candidate.
//! Cold extractions run on worker threads; [`icon_urls`] waits for them at most `budget`,
//! later results only fill the cache for the next call.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant, UNIX_EPOCH};

use base64::Engine;
use doryx_core::text::fold_case;

use crate::state::lock;

/// Icon edge in pixels.
pub const ICON_SIZE: u32 = 64;
/// How long `listExecutables` waits for cold extractions.
pub const EXTRACT_BUDGET: Duration = Duration::from_millis(1500);
/// Extraction threads per call at most.
const WORKERS: usize = 6;
/// Bumped when the stored format changes.
const CACHE_VERSION: &[u8] = b"dxmod-icon-v1";
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// `<data>\cache\icons`.
pub fn cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("cache").join("icons")
}

/// Looked-up keys: the data URL, or `None` for a file without an icon.
static MEMORY: LazyLock<Mutex<HashMap<u64, Option<Arc<str>>>>> = LazyLock::new(Default::default);

/// Forgets the in-memory copies (tests measure the on-disk cache with it).
pub fn clear_memory_cache() {
    lock(&MEMORY).clear();
}

/// One data URL per item: the icon of the first candidate file that exists and has one.
/// Waits at most `budget` for icons that are not cached yet; those still being extracted
/// come back as `None` this time.
pub fn icon_urls(cache: &Path, items: &[Vec<PathBuf>], budget: Duration) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = vec![None; items.len()];
    let mut pending: VecDeque<(usize, Vec<PathBuf>)> = VecDeque::new();
    for (i, candidates) in items.iter().enumerate() {
        match resolve(cache, candidates, false) {
            Ok(url) => out[i] = url.map(|u| u.to_string()),
            Err(NotCached) => pending.push_back((i, candidates.clone())),
        }
    }
    if pending.is_empty() {
        return out;
    }
    let deadline = Instant::now() + budget;
    let total = pending.len();
    let workers = total.min(WORKERS);
    let queue = Arc::new(Mutex::new(pending));
    let (tx, rx) = mpsc::channel::<(usize, Option<Arc<str>>)>();
    let mut spawned = 0;
    for _ in 0..workers {
        let (queue, tx, cache) = (queue.clone(), tx.clone(), cache.to_path_buf());
        let started = std::thread::Builder::new()
            .name("dxmod-icons".into())
            .spawn(move || {
                loop {
                    let job = lock(&queue).pop_front();
                    let Some((i, candidates)) = job else { break };
                    let url = resolve(&cache, &candidates, true).unwrap_or(None);
                    // The caller may have stopped waiting: the result is cached anyway.
                    let _ = tx.send((i, url));
                }
            });
        if started.is_ok() {
            spawned += 1;
        }
    }
    drop(tx);
    if spawned == 0 {
        // No thread could be started: extract here (still within the cache rules).
        while let Some((i, candidates)) = lock(&queue).pop_front() {
            out[i] = resolve(cache, &candidates, true)
                .unwrap_or(None)
                .map(|u| u.to_string());
        }
        return out;
    }
    let mut received = 0;
    while received < total {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        match rx.recv_timeout(left) {
            Ok((i, url)) => {
                out[i] = url.map(|u| u.to_string());
                received += 1;
            }
            Err(_) => break, // timed out, or every worker is gone
        }
    }
    out
}

/// The item needs an extraction.
struct NotCached;

/// Walks the candidates through the cache; with `extract`, extracts what is not cached.
fn resolve(
    cache: &Path,
    candidates: &[PathBuf],
    extract: bool,
) -> Result<Option<Arc<str>>, NotCached> {
    for path in candidates {
        let Some(key) = file_key(cache, path) else {
            continue;
        };
        match cached(cache, key) {
            Some(Some(url)) => return Ok(Some(url)),
            Some(None) => continue,
            None if !extract => return Err(NotCached),
            None => {
                if let Some(url) = extract_and_store(cache, path, key) {
                    return Ok(Some(url));
                }
            }
        }
    }
    Ok(None)
}

/// Cache key of an existing icon-bearing file; `None` when the file is missing or is not
/// an `.exe` / `.dll` / `.ico`.
fn file_key(cache: &Path, path: &Path) -> Option<u64> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    if !matches!(ext.as_str(), "exe" | "dll" | "ico") {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some(fnv1a(&[
        CACHE_VERSION,
        fold_case(&cache.to_string_lossy()).as_bytes(),
        fold_case(&path.to_string_lossy()).as_bytes(),
        &meta.len().to_le_bytes(),
        &mtime.to_le_bytes(),
        &ICON_SIZE.to_le_bytes(),
    ]))
}

fn fnv1a(parts: &[&[u8]]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in *part {
            h ^= u64::from(b);
            h = h.wrapping_mul(PRIME);
        }
        h ^= 0xff; // part separator
        h = h.wrapping_mul(PRIME);
    }
    h
}

fn png_path(cache: &Path, key: u64) -> PathBuf {
    cache.join(format!("{key:016x}.png"))
}

fn none_path(cache: &Path, key: u64) -> PathBuf {
    cache.join(format!("{key:016x}.none"))
}

/// `Some(url or no-icon)` when the key is cached in memory or on disk.
fn cached(cache: &Path, key: u64) -> Option<Option<Arc<str>>> {
    if let Some(hit) = lock(&MEMORY).get(&key) {
        return Some(hit.clone());
    }
    let hit = match std::fs::read(png_path(cache, key)) {
        Ok(bytes) if bytes.starts_with(PNG_SIGNATURE) => Some(data_url(&bytes)),
        _ if none_path(cache, key).is_file() => None,
        _ => return None,
    };
    lock(&MEMORY).insert(key, hit.clone());
    Some(hit)
}

fn extract_and_store(cache: &Path, path: &Path, key: u64) -> Option<Arc<str>> {
    let png = extract_rgba(path, ICON_SIZE).and_then(|px| encode_png(&px, ICON_SIZE));
    let _ = std::fs::create_dir_all(cache);
    // A failed cache write only costs a new extraction next time.
    let _ = match &png {
        Some(bytes) => doryx_core::fsutil::atomic_write(&png_path(cache, key), bytes),
        None => doryx_core::fsutil::atomic_write(&none_path(cache, key), b""),
    };
    let url = png.as_deref().map(data_url);
    lock(&MEMORY).insert(key, url.clone());
    url
}

fn data_url(png: &[u8]) -> Arc<str> {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
    .into()
}

/// RGBA (8 bits per channel, straight alpha) to PNG.
pub fn encode_png(rgba: &[u8], size: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::High);
    let mut writer = enc.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

/// The first icon of `path` as `size`x`size` straight-alpha RGBA, or `None` when the file
/// has no icon (or it is fully transparent).
#[cfg(windows)]
pub fn extract_rgba(path: &Path, size: u32) -> Option<Vec<u8>> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::SHDefExtractIconW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut icon: HICON = std::ptr::null_mut();
    // LOWORD = large icon size (the one we take), HIWORD = small icon size (discarded by
    // the shell because no small handle is asked for).
    let sizes = (size & 0xFFFF) | (16 << 16);
    // SAFETY: `wide` is NUL-terminated; `icon` receives an icon handle owned by us and
    // destroyed below; a null small-icon pointer is allowed.
    let hr =
        unsafe { SHDefExtractIconW(wide.as_ptr(), 0, 0, &mut icon, std::ptr::null_mut(), sizes) };
    if icon.is_null() {
        return None;
    }
    // SAFETY: `icon` is a valid icon handle from the shell; it is destroyed exactly once.
    let pixels = unsafe {
        let px = if hr == 0 { icon_rgba(icon) } else { None };
        DestroyIcon(icon);
        px
    };
    let (w, h, rgba) = pixels?;
    let rgba = if (w, h) == (size, size) {
        rgba
    } else {
        resize(&rgba, w, h, size)
    };
    rgba.as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] != 0)
        .then_some(rgba)
}

#[cfg(not(windows))]
pub fn extract_rgba(_path: &Path, _size: u32) -> Option<Vec<u8>> {
    None
}

/// Pixels of an icon: `(width, height, RGBA)`.
///
/// # Safety
/// `icon` must be a valid icon handle.
#[cfg(windows)]
unsafe fn icon_rgba(
    icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
) -> Option<(u32, u32, Vec<u8>)> {
    use windows_sys::Win32::Graphics::Gdi::DeleteObject;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    let mut info = ICONINFO::default();
    // SAFETY: valid icon handle (caller); GetIconInfo creates two bitmaps we delete.
    if unsafe { GetIconInfo(icon, &mut info) } == 0 {
        return None;
    }
    let (color, mask) = (info.hbmColor, info.hbmMask);
    // SAFETY: the bitmaps come from GetIconInfo and are not selected into any DC.
    let pixels = (|| unsafe {
        if color.is_null() {
            return None; // monochrome icon: not worth a picture
        }
        let (w, h) = bitmap_size(color)?;
        let bgra = dib_bits(color, w, h)?;
        let has_alpha = bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
        // The colour bitmap of a 32-bit icon holds straight (not premultiplied) alpha.
        // Icons without alpha are opaque where the AND mask is 0.
        let and_mask = if has_alpha || mask.is_null() {
            None
        } else {
            Some(dib_bits(mask, w, h)?)
        };
        let mut rgba = Vec::with_capacity(bgra.len());
        for (i, p) in bgra.as_chunks::<4>().0.iter().enumerate() {
            let a = match &and_mask {
                None if has_alpha => p[3],
                None => 255,
                Some(m) if m[i * 4] == 0 => 255,
                Some(_) => 0,
            };
            rgba.extend_from_slice(&[p[2], p[1], p[0], a]);
        }
        Some((w, h, rgba))
    })();
    // SAFETY: owned bitmaps from GetIconInfo, deleted once.
    unsafe {
        if !color.is_null() {
            DeleteObject(color);
        }
        if !mask.is_null() {
            DeleteObject(mask);
        }
    }
    pixels
}

/// # Safety
/// `bmp` must be a valid bitmap handle.
#[cfg(windows)]
unsafe fn bitmap_size(bmp: windows_sys::Win32::Graphics::Gdi::HBITMAP) -> Option<(u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{BITMAP, GetObjectW};
    let mut b = BITMAP::default();
    // SAFETY: valid handle (caller); the buffer is a BITMAP of the passed size.
    let n = unsafe {
        GetObjectW(
            bmp,
            std::mem::size_of::<BITMAP>() as i32,
            (&mut b as *mut BITMAP).cast(),
        )
    };
    let (w, h) = (b.bmWidth, b.bmHeight.abs());
    (n != 0 && (1..=1024).contains(&w) && (1..=1024).contains(&h)).then_some((w as u32, h as u32))
}

/// Top-down 32-bit BGRA bits of a bitmap.
///
/// # Safety
/// `bmp` must be a valid bitmap handle that is not selected into a DC.
#[cfg(windows)]
unsafe fn dib_bits(
    bmp: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    w: u32,
    h: u32,
) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        GetDIBits,
    };
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w as i32;
    bi.bmiHeader.biHeight = -(h as i32);
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    // SAFETY: a memory DC owned here; the buffer holds `h` rows of `w` 32-bit pixels as
    // described by `bi` (32 bpp BI_RGB has no colour table).
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let lines = GetDIBits(
            dc,
            bmp,
            0,
            h,
            buf.as_mut_ptr().cast(),
            &mut bi,
            DIB_RGB_COLORS,
        );
        DeleteDC(dc);
        (lines == h as i32).then_some(buf)
    }
}

/// Area-average resample of straight-alpha RGBA to `size`x`size` (alpha-weighted, so
/// transparent pixels do not darken the edges; upscaling repeats pixels).
pub fn resize(src: &[u8], w: u32, h: u32, size: u32) -> Vec<u8> {
    let mut out = vec![0u8; (size * size * 4) as usize];
    for ty in 0..size {
        let y0 = ty * h / size;
        let y1 = ((ty + 1) * h / size).max(y0 + 1);
        for tx in 0..size {
            let x0 = tx * w / size;
            let x1 = ((tx + 1) * w / size).max(x0 + 1);
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = &src[((y * w + x) * 4) as usize..][..4];
                    let pa = u64::from(p[3]);
                    r += u64::from(p[0]) * pa;
                    g += u64::from(p[1]) * pa;
                    b += u64::from(p[2]) * pa;
                    a += pa;
                    n += 1;
                }
            }
            let o = &mut out[((ty * size + tx) * 4) as usize..][..4];
            // Fully transparent areas stay black (a = 0).
            for (dst, sum) in o.iter_mut().zip([r, g, b]) {
                *dst = sum.checked_div(a).unwrap_or(0) as u8;
            }
            o[3] = (a / n) as u8;
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Decodes a `data:image/png;base64,` URL: `(width, height, RGBA)`.
    pub(crate) fn decode_data_url(url: &str) -> (u32, u32, Vec<u8>) {
        let b64 = url
            .strip_prefix("data:image/png;base64,")
            .expect("PNG data URL");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .expect("valid base64");
        let dec = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = dec.read_info().expect("valid PNG");
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        buf.truncate(info.buffer_size());
        (info.width, info.height, buf)
    }

    /// Scratch folder under the target dir (as in `crate::tests`), emptied first.
    fn scratch(name: &str) -> PathBuf {
        let p = Path::new(env!("DXMOD_HELPERS_DIR"))
            .join(r"..\..\dxmod-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[cfg(windows)]
    #[test]
    fn explorer_icon_is_a_64px_png_and_cached() {
        let windir = std::env::var_os("WINDIR").unwrap();
        let explorer = Path::new(&windir).join("explorer.exe");
        let dir = scratch("icons");
        let cache = cache_dir(&dir);
        let missing = dir.join("nope.exe");
        let fake = dir.join("fake.exe");
        std::fs::write(&fake, "not a PE file").unwrap();
        let script = dir.join("run.bat");
        std::fs::write(&script, "@echo off").unwrap();
        let items = vec![
            vec![explorer.clone()],
            vec![missing.clone(), fake.clone(), explorer.clone()], // falls through to explorer
            vec![missing.clone()],
            vec![fake.clone()],
            vec![script.clone()],
        ];

        let t = Instant::now();
        let cold = icon_urls(&cache, &items, Duration::from_secs(20));
        let cold_ms = t.elapsed().as_secs_f64() * 1000.0;
        let url = cold[0].as_deref().expect("explorer.exe has an icon");
        let (w, h, px) = decode_data_url(url);
        assert_eq!((w, h), (ICON_SIZE, ICON_SIZE));
        assert_eq!(px.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        let alpha: Vec<u8> = px.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        assert!(alpha.contains(&0), "transparent background");
        assert!(alpha.contains(&255), "opaque body");
        let straight = px
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0].max(p[1]).max(p[2]) > p[3])
            .count();
        println!(
            "explorer.exe icon: cold {cold_ms:.1} ms, {} B URL, {straight} px with colour > alpha",
            url.len()
        );
        assert_eq!(
            cold[1].as_deref(),
            Some(url),
            "fallback to the next candidate"
        );
        assert_eq!(cold[2], None, "missing file");
        assert_eq!(cold[3], None, "file without icon");
        assert_eq!(cold[4], None, "scripts are not read");

        // On disk: one PNG (explorer) and one no-icon marker (fake.exe); nothing for the
        // missing file or the script.
        let names: Vec<String> = std::fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names.iter().filter(|n| n.ends_with(".png")).count(),
            1,
            "{names:?}"
        );
        assert_eq!(
            names.iter().filter(|n| n.ends_with(".none")).count(),
            1,
            "{names:?}"
        );

        let t = Instant::now();
        let warm = icon_urls(&cache, &items, Duration::ZERO);
        let warm_ms = t.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(warm, cold, "memory cache");
        clear_memory_cache();
        let t = Instant::now();
        let disk = icon_urls(&cache, &items, Duration::ZERO);
        let disk_ms = t.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(disk, cold, "disk cache");
        println!("warm (memory) {warm_ms:.2} ms, warm (disk) {disk_ms:.2} ms");

        // A changed file gets a new key.
        std::fs::write(&fake, "still not a PE file, but longer").unwrap();
        let k1 = file_key(&cache, &fake).unwrap();
        assert!(cached(&cache, k1).is_none(), "new size → not cached");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resize_averages_with_alpha() {
        // 2x2: opaque red, transparent (green ignored), opaque red, transparent.
        let src = [
            255, 0, 0, 255, 0, 255, 0, 0, //
            255, 0, 0, 255, 0, 255, 0, 0,
        ];
        let out = resize(&src, 2, 2, 1);
        assert_eq!(out, [255, 0, 0, 127]);
        let up = resize(&[1, 2, 3, 4], 1, 1, 2);
        assert_eq!(up, [1, 2, 3, 4, 1, 2, 3, 4, 1, 2, 3, 4, 1, 2, 3, 4]);
        let png = encode_png(&up, 2).unwrap();
        assert!(png.starts_with(PNG_SIGNATURE));
    }
}
