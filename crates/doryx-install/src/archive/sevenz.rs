//! `.7z` through `sevenz-rust2` (LZMA, LZMA2, BCJ, BCJ2, ARM..., PPMd, Deflate, BZip2, Delta;
//! solid blocks). Blocks are independent: several blocks are decoded on several threads; one
//! big solid block uses the decoder's own LZMA2 threads.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use sevenz_rust2::{Archive, ArchiveEntry, BlockDecoder, EncoderMethod, Error, Password};

use super::{CANCELLED, Job, Out, RawEntry, corrupt, encrypted, io_err};

pub(super) fn map_err(path: &Path, e: Error) -> String {
    match e {
        Error::PasswordRequired | Error::MaybeBadPassword(_) => encrypted(path),
        Error::UnsupportedCompressionMethod(m) if m.to_uppercase().contains("AES") => encrypted(path),
        Error::UnsupportedCompressionMethod(m) => format!(
            "Архив {} сжат методом «{m}», который DXMod не поддерживает. Перепакуйте его в обычный 7z или zip.",
            path.display()
        ),
        Error::FileOpen(io, _) => io_err(path, &io),
        Error::Io(io, _) if io.kind() == std::io::ErrorKind::Interrupted && io.to_string() == CANCELLED => {
            CANCELLED.to_string()
        }
        Error::MaxMemLimited { .. } => format!(
            "Архив {} требует слишком много памяти для распаковки (словарь больше лимита).",
            path.display()
        ),
        other => corrupt(path, &other.to_string()),
    }
}

/// The parsed header (file list, blocks).
pub(super) fn open(path: &Path) -> Result<Archive, String> {
    let mut f = BufReader::new(File::open(path).map_err(|e| io_err(path, &e))?);
    Archive::read(&mut f, &Password::empty()).map_err(|e| map_err(path, e))
}

pub(super) fn list(path: &Path, archive: &Archive) -> Result<Vec<RawEntry>, String> {
    if archive
        .blocks
        .iter()
        .any(|b| b.coders.iter().any(|c| c.encoder_method_id() == EncoderMethod::ID_AES256_SHA256))
    {
        return Err(encrypted(path));
    }
    Ok(archive
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.is_directory && !f.is_anti_item)
        .map(|(i, f)| RawEntry {
            name: f.name.clone(),
            size: f.size,
            index: i,
            // Unix symlink (high 16 bits = st_mode with the 0x8000 "unix extension" flag).
            symlink: f.has_windows_attributes
                && f.windows_attributes & 0x8000 != 0
                && (f.windows_attributes >> 16) & 0o170000 == 0o120000,
            // The unpacked data's CRC-32 when the header has it (an empty file has no stream).
            crc: if f.has_crc {
                Some(f.crc as u32)
            } else if f.size == 0 {
                Some(0)
            } else {
                None
            },
        })
        .collect())
}

/// Index of `entry` in `archive.files` (entries handed to the callbacks live in that vector).
fn index_of(addr: &HashMap<usize, usize>, entry: &ArchiveEntry) -> Option<usize> {
    addr.get(&(entry as *const ArchiveEntry as usize)).copied()
}

fn addresses(archive: &Archive) -> HashMap<usize, usize> {
    archive
        .files
        .iter()
        .enumerate()
        .map(|(i, f)| (f as *const ArchiveEntry as usize, i))
        .collect()
}

/// Reads the files `wanted` (indices into `archive.files`); decodes each block only up to the
/// last wanted file in it. Once `cancel` is set, decoding stops at the next entry (what was read
/// so far is returned).
pub(super) fn read_many(
    path: &Path,
    archive: &Archive,
    wanted: &HashSet<usize>,
    cancel: Option<&AtomicBool>,
) -> Result<HashMap<usize, Vec<u8>>, String> {
    let stopped = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    let addr = addresses(archive);
    let mut out: HashMap<usize, Vec<u8>> = HashMap::new();
    let mut blocks: Vec<usize> = Vec::new();
    for &i in wanted {
        match archive.stream_map.file_block_index.get(i).copied().flatten() {
            Some(b) => blocks.push(b),
            None => {
                out.insert(i, Vec::new());
            }
        }
    }
    blocks.sort_unstable();
    blocks.dedup();
    let mut file = BufReader::new(File::open(path).map_err(|e| io_err(path, &e))?);
    let password = Password::empty();
    for b in blocks {
        if stopped() {
            break;
        }
        let mut left: usize = archive
            .files
            .iter()
            .enumerate()
            .filter(|(i, _)| wanted.contains(i) && archive.stream_map.file_block_index[*i] == Some(b))
            .count();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
        BlockDecoder::new(threads, b, archive, &password, &mut file)
            .for_each_entries(&mut |entry, reader| {
                if stopped() {
                    return Ok(false);
                }
                if let Some(i) = index_of(&addr, entry)
                    && wanted.contains(&i)
                {
                    let mut data = Vec::with_capacity(entry.size.min(64 << 20) as usize);
                    reader.read_to_end(&mut data)?;
                    out.insert(i, data);
                    left -= 1;
                }
                Ok(left > 0)
            })
            .map_err(|e| map_err(path, e))?;
    }
    Ok(out)
}

/// Extracts `jobs`: several blocks in parallel (own file handle each); zero-length files
/// (no stream) are created directly.
pub(super) fn extract(path: &Path, archive: &Archive, jobs: &[Job], out: &Out) -> Result<(), String> {
    let addr = addresses(archive);
    let by_index: HashMap<usize, &Job> = jobs.iter().map(|j| (j.index, j)).collect();
    let mut blocks: Vec<usize> = Vec::new();
    for j in jobs {
        match archive.stream_map.file_block_index.get(j.index).copied().flatten() {
            Some(b) => blocks.push(b),
            None => out
                .write(&j.rel, &mut std::io::empty(), &mut [0u8; 0])
                .map_err(|e| e.message(path))?,
        }
    }
    blocks.sort_unstable();
    blocks.dedup();
    let total_threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    let workers = total_threads.min(blocks.len().max(1));
    // One block: let LZMA2 use the threads; several: one thread per block decoder.
    let decoder_threads = if workers == 1 { total_threads as u32 } else { 1 };
    let next = AtomicUsize::new(0);
    let error: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                let fail = |e: String| {
                    let mut g = error.lock().unwrap_or_else(|p| p.into_inner());
                    if g.is_none() {
                        *g = Some(e);
                    }
                    out.stop();
                };
                let mut file = match File::open(path) {
                    Ok(f) => BufReader::with_capacity(1 << 20, f),
                    Err(e) => return fail(io_err(path, &e)),
                };
                let password = Password::empty();
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    if out.stopped() {
                        return;
                    }
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&b) = blocks.get(k) else { return };
                    let mut write_error: Option<String> = None;
                    let r = BlockDecoder::new(decoder_threads, b, archive, &password, &mut file)
                        .for_each_entries(&mut |entry, reader| {
                            if out.stopped() {
                                return Ok(false);
                            }
                            if let Some(job) = index_of(&addr, entry).and_then(|i| by_index.get(&i))
                                && let Err(e) = out.write(&job.rel, reader, &mut buf)
                            {
                                write_error = Some(e.message(path));
                                return Ok(false);
                            }
                            Ok(true)
                        });
                    if let Some(e) = write_error {
                        return fail(e);
                    }
                    if let Err(e) = r {
                        return fail(map_err(path, e));
                    }
                }
            });
        }
    });
    if out.cancelled() {
        return Err(CANCELLED.to_string());
    }
    match error.into_inner().unwrap_or_else(|p| p.into_inner()) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}
