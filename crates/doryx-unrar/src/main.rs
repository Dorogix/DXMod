//! `doryx-unrar.exe`: DXMod's RAR helper. Lists, reads and extracts `.rar` archives
//! (RAR 2.9 - 5.x) through the official UnRAR library (`unrar` crate) as a separate program:
//! the UnRAR licence is not GPL-compatible when linked, so `DXMod.exe` (GPL) never links it and
//! starts this program instead (`doryx-install`, `archive::rar`), like MO2 keeps its archive
//! library apart.
//!
//! Protocol: UTF-8 lines on stdout, fields separated by TAB; text fields are escaped (`\\`,
//! `\t`, `\n`, `\r`). `<ordinal>` is a header's position in the archive counted from 0, folders
//! included (the same in every command).
//!
//! ```text
//! doryx-unrar list <archive>
//!     E <ordinal> <flags> <size> <crc32, 8 hex> <attributes, hex> <name>   per header, in order
//!     OK <headers>
//!     <flags>: "d" folder, "e" encrypted, "-" neither (e.g. "de" for an encrypted folder)
//! doryx-unrar extract <archive> <folder>
//!     every entry under its own name (UnRAR's path checks apply)
//!     F <ordinal> <size>          after each file written
//!     OK <files>
//! doryx-unrar extract <archive> <folder> --select
//!     stdin: "<ordinal> TAB <relative path>" per line; each of these entries is written to
//!     <folder>\<relative path> (parent folders created), the others are skipped
//!     F <ordinal> <size>          after each file written
//!     OK <files>
//! doryx-unrar read <archive>
//!     stdin: one ordinal per line; per found file, in archive order:
//!     D <ordinal> <length>        followed by exactly <length> bytes of its data
//!     OK <files>
//! ```
//!
//! A failure ends the output with `ERR <kind> <detail>` and exit code 1. Kinds: `password`
//! (encrypted), `open` (cannot open: access, or a part of a multi-volume archive without the
//! others), `format` (not RAR / unknown format), `memory`, `write` (cannot create or write a
//! file), `mkdir` (detail `<folder>: <error>`), `corrupt` (detail: UnRAR's error), `missing` (the
//! archive ended before every selected entry). Bad arguments or input: `ERR usage`, exit code 2.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use unrar::error::{Code, UnrarError};

// UnRAR uses the registry, process tokens and CryptoAPI (advapi32), which `unrar_sys` does not
// link and the Rust standard library no longer pulls in.
#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {}

const USAGE: &str = "doryx-unrar: DXMod's RAR helper (UnRAR library)
usage:
  doryx-unrar list <archive>
  doryx-unrar extract <archive> <folder> [--select]   (--select: \"<ordinal>\\t<path>\" lines on stdin)
  doryx-unrar read <archive>                          (stdin: one ordinal per line)";

/// Why a command stopped.
enum Fail {
    /// `ERR <kind> <detail>`, exit code 1.
    Err(&'static str, String),
    /// `ERR usage <detail>`, exit code 2.
    Usage(String),
    /// Writing stdout failed (the caller went away): exit quietly.
    Pipe,
}

impl From<UnrarError> for Fail {
    fn from(e: UnrarError) -> Fail {
        let kind = match e.code {
            Code::MissingPassword | Code::BadPassword => "password",
            Code::EOpen => "open",
            Code::UnknownFormat => "format",
            Code::NoMemory => "memory",
            Code::ECreate | Code::EWrite => "write",
            _ => "corrupt",
        };
        Fail::Err(kind, e.to_string())
    }
}

impl From<io::Error> for Fail {
    fn from(_: io::Error) -> Fail {
        Fail::Pipe
    }
}

type Res<T> = Result<T, Fail>;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut out = BufWriter::new(io::stdout().lock());
    let res = run(&args, &mut out);
    let code = match res {
        Ok(()) => 0,
        Err(Fail::Err(kind, detail)) => {
            let _ = writeln!(out, "ERR\t{kind}\t{}", escape(&detail));
            1
        }
        Err(Fail::Usage(detail)) => {
            let _ = writeln!(out, "ERR\tusage\t{}", escape(&detail));
            2
        }
        Err(Fail::Pipe) => 3,
    };
    let _ = out.flush();
    ExitCode::from(code)
}

fn run(args: &[OsString], out: &mut impl Write) -> Res<()> {
    let cmd = args.first().and_then(|a| a.to_str()).unwrap_or("");
    match (cmd, args.len()) {
        ("list", 2) => list(Path::new(&args[1]), out),
        ("read", 2) => read(Path::new(&args[1]), &ordinals(&stdin()?)?, out),
        ("extract", 3) => extract(Path::new(&args[1]), Path::new(&args[2]), None, out),
        ("extract", 4) if args[3] == "--select" => {
            let jobs = selection(&stdin()?)?;
            extract(Path::new(&args[1]), Path::new(&args[2]), Some(&jobs), out)
        }
        ("--help" | "-h" | "help", 1) | ("--version" | "-V", 1) => {
            writeln!(out, "{USAGE}\nversion {}", env!("CARGO_PKG_VERSION"))?;
            Ok(())
        }
        _ => Err(Fail::Usage(USAGE.replace('\n', " "))),
    }
}

/// Escapes a text field: `\` → `\\`, TAB → `\t`, LF → `\n`, CR → `\r`.
fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c => o.push(c),
        }
    }
    o
}

/// Reverses [`escape`].
fn unescape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('t') => o.push('\t'),
            Some('n') => o.push('\n'),
            Some('r') => o.push('\r'),
            Some(x) => o.push(x),
            None => o.push('\\'),
        }
    }
    o
}

/// The whole of stdin as UTF-8 (read before the archive is opened).
fn stdin() -> Res<String> {
    let mut s = String::new();
    io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| Fail::Usage(format!("stdin: {e}")))?;
    Ok(s)
}

fn lines(input: &str) -> impl Iterator<Item = &str> {
    input.lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.is_empty())
}

fn ordinal(s: &str) -> Res<usize> {
    s.trim().parse().map_err(|_| Fail::Usage(format!("not an ordinal: {s:?}")))
}

/// `read` input: one ordinal per line.
fn ordinals(input: &str) -> Res<HashSet<usize>> {
    lines(input).map(ordinal).collect()
}

/// `extract --select` input: `<ordinal> TAB <relative path>` per line. A path must stay inside
/// the folder (no root, drive or `..`).
fn selection(input: &str) -> Res<HashMap<usize, PathBuf>> {
    let mut jobs = HashMap::new();
    for l in lines(input) {
        let (i, rel) = l
            .split_once('\t')
            .ok_or_else(|| Fail::Usage(format!("expected <ordinal>\\t<path>: {l:?}")))?;
        let rel = PathBuf::from(unescape(rel).replace('/', "\\"));
        let inside = rel.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !inside || rel.as_os_str().is_empty() {
            return Err(Fail::Usage(format!("not a relative path inside the folder: {}", rel.display())));
        }
        jobs.insert(ordinal(i)?, rel);
    }
    Ok(jobs)
}

fn flags(h: &unrar::FileHeader) -> String {
    let mut f = String::new();
    if h.is_directory() {
        f.push('d');
    }
    if h.is_encrypted() {
        f.push('e');
    }
    if f.is_empty() {
        f.push('-');
    }
    f
}

fn list(path: &Path, out: &mut impl Write) -> Res<()> {
    let archive = unrar::Archive::new(path).open_for_listing()?;
    if archive.has_encrypted_headers() {
        return Err(Fail::Err("password", "encrypted headers".into()));
    }
    let mut n = 0usize;
    for (i, h) in archive.enumerate() {
        let h = h?;
        writeln!(
            out,
            "E\t{i}\t{}\t{}\t{:08x}\t{:x}\t{}",
            flags(&h),
            h.unpacked_size,
            h.file_crc,
            h.file_attr,
            escape(&h.filename.to_string_lossy())
        )?;
        n += 1;
    }
    writeln!(out, "OK\t{n}")?;
    Ok(())
}

/// Reads the selected files into memory and writes them as `D` frames.
fn read(path: &Path, wanted: &HashSet<usize>, out: &mut impl Write) -> Res<()> {
    let mut archive = unrar::Archive::new(path).open_for_processing()?;
    let (mut i, mut found) = (0usize, 0usize);
    while found < wanted.len() {
        let Some(h) = archive.read_header()? else {
            break;
        };
        archive = if wanted.contains(&i) && h.entry().is_file() {
            let (data, next) = h.read()?;
            writeln!(out, "D\t{i}\t{}", data.len())?;
            out.write_all(&data)?;
            out.flush()?;
            found += 1;
            next
        } else {
            h.skip()?
        };
        i += 1;
    }
    writeln!(out, "OK\t{found}")?;
    Ok(())
}

/// `\\?\` prefix for long absolute paths (UnRAR creates the files itself).
fn long_path(p: &Path) -> PathBuf {
    let s = p.as_os_str().to_string_lossy();
    if s.len() >= 240 && !s.starts_with(r"\\?\") && p.is_absolute() {
        PathBuf::from(format!(r"\\?\{}", s.replace('/', "\\")))
    } else {
        p.to_path_buf()
    }
}

/// Extracts every entry (`jobs` = `None`) or the selected ones in one sequential pass.
fn extract(
    path: &Path,
    folder: &Path,
    jobs: Option<&HashMap<usize, PathBuf>>,
    out: &mut impl Write,
) -> Res<()> {
    let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    std::fs::create_dir_all(&folder)
        .map_err(|e| Fail::Err("mkdir", format!("{}: {e}", folder.display())))?;
    let mut archive = unrar::Archive::new(path).open_for_processing()?;
    let (mut i, mut done) = (0usize, 0usize);
    loop {
        if jobs.is_some_and(|j| done >= j.len()) {
            break;
        }
        let Some(h) = archive.read_header()? else {
            break;
        };
        let is_file = h.entry().is_file();
        let size = h.entry().unpacked_size;
        archive = match jobs {
            None => {
                let next = h.extract_with_base(long_path(&folder))?;
                if is_file {
                    writeln!(out, "F\t{i}\t{size}")?;
                    out.flush()?;
                    done += 1;
                }
                next
            }
            Some(jobs) => match jobs.get(&i) {
                Some(rel) if is_file => {
                    let dest = folder.join(rel);
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| Fail::Err("mkdir", format!("{}: {e}", parent.display())))?;
                    }
                    let next = h.extract_to(long_path(&dest))?;
                    writeln!(out, "F\t{i}\t{size}")?;
                    out.flush()?;
                    done += 1;
                    next
                }
                _ => h.skip()?,
            },
        };
        i += 1;
    }
    if let Some(jobs) = jobs
        && done < jobs.len()
    {
        return Err(Fail::Err(
            "missing",
            format!("the archive ended before {} of {} selected entries", jobs.len() - done, jobs.len()),
        ));
    }
    writeln!(out, "OK\t{done}")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_round_trip() {
        for s in ["plain", r"a\b\c", "tab\there", "line\nfeed\r", "\\t literal", "Плагин.esp", ""] {
            assert_eq!(unescape(&escape(s)), s);
            assert!(!escape(s).contains(['\t', '\n', '\r']));
        }
        assert_eq!(escape("a\\b\tc"), "a\\\\b\\tc");
    }

    #[test]
    fn selection_refuses_paths_outside_the_folder() {
        // A backslash in a path is escaped like any text field.
        let ok = selection("3\tData/meshes/a.nif\n7\tПапка\\\\b.txt\r\n\n").ok().unwrap();
        assert_eq!(ok[&3], PathBuf::from(r"Data\meshes\a.nif"));
        assert_eq!(ok[&7], PathBuf::from(r"Папка\b.txt"));
        // Paths as sent (escaped): `C:\x`, `\x`, `\\server\share\x`, `D:x`.
        for path in ["../x", r"C:\\x", r"\\x", "a/../../x", r"\\\\server\\share\\x", "D:x", "C:/x", "/x", ""] {
            let line = format!("1\t{path}");
            assert!(matches!(selection(&line), Err(Fail::Usage(_))), "{line}");
        }
        for bad in ["x\ta", "1"] {
            assert!(matches!(selection(bad), Err(Fail::Usage(_))), "{bad}");
        }
        assert_eq!(ordinals("1\n2\r\n\n5").ok().unwrap(), HashSet::from([1, 2, 5]));
        assert!(ordinals("1\nx").is_err());
    }
}
