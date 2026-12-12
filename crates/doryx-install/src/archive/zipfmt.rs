//! `.zip` through the `zip` crate (Deflate, Deflate64, BZip2, LZMA, XZ, PPMd, Stored).
//! Entries are independent, so extraction runs on several threads, each with its own handle.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use zip::ZipArchive;
use zip::result::ZipError;

use super::{Job, Out, RawEntry, corrupt, encrypted, io_err, names};


type Zip = ZipArchive<BufReader<File>>;

fn open(path: &Path) -> Result<Zip, String> {
    let f = File::open(path).map_err(|e| io_err(path, &e))?;
    ZipArchive::new(BufReader::with_capacity(1 << 16, f)).map_err(|e| map_err(path, e))
}

pub(super) fn map_err(path: &Path, e: ZipError) -> String {
    match e {
        ZipError::UnsupportedArchive(m) if m.to_lowercase().contains("password") => encrypted(path),
        ZipError::InvalidPassword => encrypted(path),
        ZipError::UnsupportedArchive(m) => format!(
            "Архив {} использует неподдерживаемую возможность zip: {m}.",
            path.display()
        ),
        ZipError::CompressionMethodNotSupported(m) => format!(
            "Архив {} сжат неподдерживаемым методом zip (код {m}). Перепакуйте его в 7z или обычный zip.",
            path.display()
        ),
        ZipError::Io(io) => corrupt(path, &io.to_string()),
        other => corrupt(path, &other.to_string()),
    }
}

/// Lists the files; fails on encrypted entries.
pub(super) fn list(path: &Path) -> Result<Vec<RawEntry>, String> {
    let z = open(path)?;
    let mut raw: Vec<(Vec<u8>, bool, u64, bool, bool, bool)> = Vec::with_capacity(z.len());
    // The central directory's CRC-32 of each entry (always there in a zip).
    let mut crcs: Vec<u32> = Vec::with_capacity(z.len());
    for i in 0..z.len() {
        let e = z.by_index_data(i).map_err(|e| map_err(path, e))?;
        let utf8 = e.flags().as_u16() & 0x0800 != 0;
        raw.push((e.name_raw().to_vec(), utf8, e.size(), e.is_dir(), e.encrypted(), e.is_symlink()));
        crcs.push(e.crc32());
    }
    let legacy: Vec<&[u8]> = raw.iter().filter(|r| !r.1).map(|r| r.0.as_slice()).collect();
    let enc = names::detect(&legacy);
    let mut out = Vec::with_capacity(raw.len());
    for (i, (name, utf8, size, is_dir, enc_flag, symlink)) in raw.into_iter().enumerate() {
        if is_dir {
            continue;
        }
        if enc_flag {
            return Err(encrypted(path));
        }
        out.push(RawEntry {
            name: names::decode(&name, utf8, enc),
            size,
            index: i,
            symlink,
            crc: Some(crcs[i]),
        });
    }
    Ok(out)
}

/// Reads one entry fully.
pub(super) fn read(path: &Path, index: usize) -> Result<Vec<u8>, String> {
    let mut z = open(path)?;
    read_entry(path, &mut z, index)
}

fn read_entry(path: &Path, z: &mut Zip, index: usize) -> Result<Vec<u8>, String> {
    let mut f = z.by_index(index).map_err(|e| map_err(path, e))?;
    let mut buf = Vec::with_capacity(f.size().min(64 << 20) as usize);
    f.read_to_end(&mut buf).map_err(|e| corrupt(path, &e.to_string()))?;
    Ok(buf)
}

/// Reads several entries with one open of the archive (the central directory is parsed once:
/// 2.7 ms per entry when every entry re-opened an 8 932-entry zip). A failed entry fails alone;
/// once `cancel` is set, the entries not read yet fail with [`crate::source::READ_STOPPED`].
pub(super) fn read_many(
    path: &Path,
    indices: &[usize],
    cancel: Option<&AtomicBool>,
) -> Result<Vec<Result<Vec<u8>, String>>, String> {
    let mut z = open(path)?;
    Ok(indices
        .iter()
        .map(|&i| {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(crate::source::READ_STOPPED.to_string());
            }
            read_entry(path, &mut z, i)
        })
        .collect())
}

/// The first `n` bytes of one entry (only that much is decompressed).
pub(super) fn read_head(path: &Path, index: usize, n: usize) -> Result<Vec<u8>, String> {
    let mut z = open(path)?;
    let f = z.by_index(index).map_err(|e| map_err(path, e))?;
    let mut buf = Vec::with_capacity(n.min(1 << 20));
    f.take(n as u64).read_to_end(&mut buf).map_err(|e| corrupt(path, &e.to_string()))?;
    Ok(buf)
}

/// Extracts `jobs` with up to 8 threads.
pub(super) fn extract(path: &Path, jobs: &[Job], out: &Out) -> Result<(), String> {
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(1, 8)
        .min(jobs.len().max(1));
    let next = AtomicUsize::new(0);
    let error: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let fail = |e: String| {
                    let mut g = error.lock().unwrap_or_else(|p| p.into_inner());
                    if g.is_none() {
                        *g = Some(e);
                    }
                    out.stop();
                };
                let mut z = match open(path) {
                    Ok(z) => z,
                    Err(e) => return fail(e),
                };
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    if out.stopped() {
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(i) else { return };
                    let mut entry = match z.by_index(job.index) {
                        Ok(e) => e,
                        Err(e) => return fail(map_err(path, e)),
                    };
                    if let Err(e) = out.write(&job.rel, &mut entry, &mut buf) {
                        return fail(e.message(path));
                    }
                }
            });
        }
    });
    if out.cancelled() {
        return Err(super::CANCELLED.to_string());
    }
    match error.into_inner().unwrap_or_else(|p| p.into_inner()) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}
