//! `.rar` (RAR 2.9 - 5.x) through `doryx-unrar.exe`, DXMod's RAR helper (crate `doryx-unrar`,
//! protocol in its `main.rs`). The UnRAR library's licence is not GPL-compatible when linked, so
//! it runs as a separate program next to DXMod's exe, started without a window; MO2 keeps its
//! archive library apart the same way. RAR is read sequentially: the helper visits every file in
//! archive order, extracts or reads the wanted ones and skips the others (a solid archive still
//! decodes them).

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::{CANCELLED, Job, Out, RawEntry, corrupt, encrypted};

/// File name of the helper, next to DXMod's exe.
const HELPER_EXE: &str = "doryx-unrar.exe";

/// The helper: next to the running exe; debug builds and tests also take the one `build.rs`
/// built (test binaries live deep inside the target folder).
fn helper() -> Result<PathBuf, String> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    // A release build looks next to its exe only (a missing helper must show, not be masked).
    #[cfg(any(debug_assertions, test))]
    let built = option_env!("DXMOD_UNRAR_BUILT").map(PathBuf::from);
    #[cfg(not(any(debug_assertions, test)))]
    let built: Option<PathBuf> = None;
    let mut candidates = exe_dir.iter().map(|d| d.join(HELPER_EXE)).chain(built);
    candidates.find(|p| p.is_file()).ok_or_else(|| {
        format!(
            "Не найдена программа распаковки RAR {HELPER_EXE}: она должна лежать рядом с DXMod ({}). \
             Переустановите DXMod.",
            exe_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default()
        )
    })
}

/// Escapes a text field of the protocol: `\` → `\\`, TAB → `\t`, LF → `\n`, CR → `\r`.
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

/// One message of the helper's output.
#[derive(Debug, PartialEq)]
enum Msg {
    /// `E`: a header of `list`.
    Entry { ordinal: usize, flags: String, size: u64, crc: u32, attr: u32, name: String },
    /// `F`: a file written by `extract`.
    Done { size: u64 },
    /// `D` and the bytes after it: a file's data from `read`.
    Data { ordinal: usize, bytes: Vec<u8> },
    /// `OK`: the command finished.
    Ok,
    /// `ERR <kind> <detail>`.
    Err { kind: String, detail: String },
}

/// Parses one line (without its line break) other than a `D` frame.
fn parse(line: &str) -> Option<Msg> {
    let f: Vec<&str> = line.splitn(7, '\t').collect();
    let num = |i: usize| f.get(i).and_then(|s| s.parse::<u64>().ok());
    let hex = |i: usize| f.get(i).and_then(|s| u32::from_str_radix(s, 16).ok());
    Some(match f[0] {
        "E" if f.len() == 7 => Msg::Entry {
            ordinal: usize::try_from(num(1)?).ok()?,
            flags: f[2].to_string(),
            size: num(3)?,
            crc: hex(4)?,
            attr: hex(5)?,
            name: unescape(f[6]),
        },
        "F" if f.len() == 3 && num(1).is_some() => Msg::Done { size: num(2)? },
        "OK" => Msg::Ok,
        "ERR" if f.len() >= 2 => Msg::Err {
            kind: f[1].to_string(),
            detail: unescape(&f[2..].join("\t")),
        },
        _ => return None,
    })
}

/// `D <ordinal> <length>`: the frame header of `read`.
fn parse_data(line: &str) -> Option<(usize, u64)> {
    let mut f = line.strip_prefix("D\t")?.split('\t');
    let ordinal = f.next()?.parse().ok()?;
    let len = f.next()?.parse().ok()?;
    f.next().is_none().then_some((ordinal, len))
}

/// Reads the helper's stdout into messages (on its own thread). Ends on EOF or bad output.
fn read_messages(stdout: impl Read, tx: mpsc::Sender<Result<Msg, String>>) {
    let mut r = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        line.clear();
        match r.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\n', '\r']);
        let msg = if let Some((ordinal, len)) = parse_data(text) {
            let mut bytes = Vec::with_capacity(len.min(64 << 20) as usize);
            match (&mut r).take(len).read_to_end(&mut bytes) {
                Ok(n) if n as u64 == len => Ok(Msg::Data { ordinal, bytes }),
                _ => Err(format!("данные файла #{ordinal} оборвались")),
            }
        } else {
            parse(text).ok_or_else(|| {
                format!("непонятная строка «{}»", text.chars().take(200).collect::<String>())
            })
        };
        let bad = msg.is_err();
        if tx.send(msg).is_err() || bad {
            return;
        }
    }
}

/// Why a helper run failed.
enum Fail {
    /// `ERR <kind> <detail>` from the helper.
    Helper { kind: String, detail: String },
    /// A finished message for the user.
    Text(String),
}

impl Fail {
    fn message(self, path: &Path) -> String {
        let (kind, detail) = match self {
            Fail::Text(t) => return t,
            Fail::Helper { kind, detail } => (kind, detail),
        };
        match kind.as_str() {
            "password" => encrypted(path),
            "open" => format!(
                "Не удалось открыть архив {} (нет доступа, или это часть многотомного архива без \
                 остальных частей).",
                path.display()
            ),
            "format" => format!("Файл {} — не архив RAR или повреждён.", path.display()),
            "memory" => format!("Не хватило памяти для распаковки {}.", path.display()),
            "write" => format!(
                "Не удалось записать файл при распаковке {} (мало места на диске или нет доступа).",
                path.display()
            ),
            "mkdir" => format!("Не удалось создать папку {detail}"),
            "missing" => corrupt(path, "архив закончился раньше, чем ожидалось"),
            "usage" => format!("Программа распаковки RAR {HELPER_EXE} не приняла задание: {detail}"),
            _ => corrupt(path, &detail),
        }
    }
}

/// How a run ended without a failure.
#[derive(Debug, PartialEq)]
enum Ended {
    Finished,
    /// `stop()` said so: the helper was killed.
    Stopped,
}

/// Kills the helper and waits for it, so its files are closed.
fn kill(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Runs the helper with `args`; `input` goes to its stdin, each message to `on_msg` in order.
/// `stop` is polled while waiting: when it is set, the helper is killed and waited for.
fn run(
    args: &[&OsStr],
    input: Vec<u8>,
    stop: &dyn Fn() -> bool,
    on_msg: &mut dyn FnMut(Msg) -> Result<(), String>,
) -> Result<Ended, Fail> {
    if stop() {
        return Ok(Ended::Stopped);
    }
    let exe = helper().map_err(Fail::Text)?;
    let mut cmd = Command::new(&exe);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| Fail::Text(format!("Не удалось запустить {}: {e}", exe.display())))?;
    // The helper reads all of stdin before it writes anything; the writer thread keeps a helper
    // that fails early from blocking this one.
    let stdin = child.stdin.take();
    let writer = std::thread::spawn(move || {
        if let Some(mut s) = stdin {
            let _ = s.write_all(&input);
        }
    });
    let stderr = child.stderr.take();
    let errors = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let (tx, rx) = mpsc::channel();
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        if let Some(o) = stdout {
            read_messages(o, tx);
        }
    });
    let mut finished = false;
    let mut failure: Option<Fail> = None;
    loop {
        if stop() {
            kill(&mut child);
            let _ = (writer.join(), reader.join(), errors.join());
            return Ok(Ended::Stopped);
        }
        let msg = match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(m) => m,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let handled = match msg {
            Ok(Msg::Ok) => {
                finished = true;
                Ok(())
            }
            Ok(Msg::Err { kind, detail }) => {
                failure = Some(Fail::Helper { kind, detail });
                Ok(())
            }
            Ok(m) => on_msg(m),
            Err(bad) => Err(format!("Программа распаковки RAR {HELPER_EXE} ответила непонятно: {bad}")),
        };
        if let Err(e) = handled {
            kill(&mut child);
            let _ = (writer.join(), reader.join(), errors.join());
            return Err(Fail::Text(e));
        }
    }
    let status = child.wait();
    let _ = (writer.join(), reader.join());
    let err_text = errors.join().unwrap_or_default();
    if let Some(f) = failure {
        return Err(f);
    }
    match status {
        Ok(s) if s.success() && finished => Ok(Ended::Finished),
        status => {
            let code = status.map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
            let err_text = err_text.trim();
            let tail = &err_text[err_text.floor_char_boundary(err_text.len().saturating_sub(400))..];
            Err(Fail::Text(format!(
                "Программа распаковки RAR {HELPER_EXE} завершилась с ошибкой ({code}).{}",
                if tail.is_empty() { String::new() } else { format!(" {tail}") }
            )))
        }
    }
}

pub(super) fn list(path: &Path) -> Result<Vec<RawEntry>, String> {
    let mut out = Vec::new();
    let mut locked = false;
    run(&[OsStr::new("list"), path.as_os_str()], Vec::new(), &|| false, &mut |m| {
        let Msg::Entry { ordinal, flags, size, crc, attr, name } = m else {
            return Ok(());
        };
        locked |= flags.contains('e');
        if flags.contains('d') || locked {
            return Ok(());
        }
        out.push(RawEntry {
            name: name.replace('\\', "/"),
            size,
            index: ordinal,
            // FILE_ATTRIBUTE_REPARSE_POINT on Windows, S_IFLNK on Unix hosts.
            symlink: attr & 0x400 != 0 || (attr & 0o170000) == 0o120000,
            // A RAR5 file hashed with BLAKE2 instead has no CRC-32: UnRAR then reports 0, which a
            // non-empty file almost never has.
            crc: (crc != 0 || size == 0).then_some(crc),
        });
        Ok(())
    })
    .map_err(|f| f.message(path))?;
    if locked {
        return Err(encrypted(path));
    }
    Ok(out)
}

/// Reads the entries with the given ordinals (header order). Once `cancel` is set, what was
/// read so far is returned.
pub(super) fn read_many(
    path: &Path,
    wanted: &HashSet<usize>,
    cancel: Option<&AtomicBool>,
) -> Result<HashMap<usize, Vec<u8>>, String> {
    let mut out = HashMap::new();
    if wanted.is_empty() {
        return Ok(out);
    }
    let mut ordinals: Vec<usize> = wanted.iter().copied().collect();
    ordinals.sort_unstable();
    let input: String = ordinals.iter().map(|i| format!("{i}\n")).collect();
    let stop = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    run(&[OsStr::new("read"), path.as_os_str()], input.into_bytes(), &stop, &mut |m| {
        if let Msg::Data { ordinal, bytes } = m {
            out.insert(ordinal, bytes);
        }
        Ok(())
    })
    .map_err(|f| f.message(path))?;
    Ok(out)
}

/// Extracts `jobs` in one sequential pass.
pub(super) fn extract(path: &Path, jobs: &[Job], out: &Out) -> Result<(), String> {
    if jobs.is_empty() {
        return Ok(());
    }
    let input: String = jobs.iter().map(|j| format!("{}\t{}\n", j.index, escape(&j.rel))).collect();
    let args = [OsStr::new("extract"), path.as_os_str(), out.root.as_os_str(), OsStr::new("--select")];
    let ended = run(&args, input.into_bytes(), &|| out.cancelled(), &mut |m| {
        if let Msg::Done { size } = m {
            out.files.fetch_add(1, Ordering::Relaxed);
            out.add_done(size);
        }
        Ok(())
    })
    .map_err(|f| f.message(path))?;
    match ended {
        Ended::Stopped => Err(CANCELLED.to_string()),
        Ended::Finished => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_lines() {
        for s in ["plain", r"a\b\c", "tab\there", "line\nfeed\r", "\\t literal", "Плагин.esp", ""] {
            assert_eq!(unescape(&escape(s)), s);
        }
        assert_eq!(
            parse("E\t4\t-\t70\t0000abcd\t20\tData\\\\Плагин\\tx.esp"),
            Some(Msg::Entry {
                ordinal: 4,
                flags: "-".into(),
                size: 70,
                crc: 0xabcd,
                attr: 0x20,
                name: "Data\\Плагин\tx.esp".into()
            })
        );
        assert_eq!(parse("F\t3\t12"), Some(Msg::Done { size: 12 }));
        assert_eq!(parse("OK\t2"), Some(Msg::Ok));
        assert_eq!(
            parse("ERR\tmkdir\tD:\\\\x: нет доступа"),
            Some(Msg::Err { kind: "mkdir".into(), detail: "D:\\x: нет доступа".into() })
        );
        assert_eq!(parse_data("D\t5\t3"), Some((5, 3)));
        for bad in ["", "E\t1", "F\tx\t1", "what"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        for bad in ["D\t1", "D\t1\tz", "D\t1\t2\t3", "E\t1\t2"] {
            assert_eq!(parse_data(bad), None, "{bad}");
        }
    }

    /// `D` frames carry raw bytes, line breaks included; a cut frame is an error.
    #[test]
    fn data_frames() {
        let (tx, rx) = mpsc::channel();
        read_messages(&b"D\t2\t5\na\nb\r\nD\t9\t0\nOK\t2\n"[..], tx);
        let got: Vec<Msg> = rx.into_iter().map(|m| m.unwrap()).collect();
        assert_eq!(
            got,
            [
                Msg::Data { ordinal: 2, bytes: b"a\nb\r\n".to_vec() },
                Msg::Data { ordinal: 9, bytes: Vec::new() },
                Msg::Ok
            ]
        );
        let (tx, rx) = mpsc::channel();
        read_messages(&b"D\t1\t10\nabc"[..], tx);
        assert!(rx.recv().unwrap().is_err());
    }
}
