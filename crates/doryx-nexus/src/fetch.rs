//! One HTTP transfer into `<target>.unfinished`, resumed with `Range` when the file already
//! has bytes. No API key or other secret header goes to the download servers, so redirects
//! are allowed here. Errors never carry the URL (it may hold a signed token).
//!
//! Download URLs come from Nexus as they are: older files have the archive name with spaces
//! (and sometimes non-ASCII letters) in the CDN path, which the HTTP stack refuses. Every
//! request goes through [`request_uri`] first.

use std::borrow::Cow;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use crate::NexusError;

/// Control flag values of a running transfer (see [`Control`]).
pub const CONTROL_NONE: u8 = 0;
pub const CONTROL_PAUSE: u8 = 1;
pub const CONTROL_CANCEL: u8 = 2;
pub const CONTROL_REMOVE: u8 = 3;

/// What the owner of a transfer asks it to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    None,
    Pause,
    Cancel,
    Remove,
}

impl Control {
    pub fn read(flag: &AtomicU8) -> Control {
        match flag.load(Ordering::SeqCst) {
            CONTROL_PAUSE => Control::Pause,
            CONTROL_CANCEL => Control::Cancel,
            CONTROL_REMOVE => Control::Remove,
            _ => Control::None,
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Control::None => CONTROL_NONE,
            Control::Pause => CONTROL_PAUSE,
            Control::Cancel => CONTROL_CANCEL,
            Control::Remove => CONTROL_REMOVE,
        }
    }
}

/// Progress of a transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Bytes in the partial file.
    pub done: u64,
    /// Total size when the server said it.
    pub total: Option<u64>,
    /// The server accepts byte ranges (pause / resume keep the progress).
    pub resumable: bool,
}

/// How a transfer ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchEnd {
    /// The whole file is in the partial file (`total` bytes).
    Complete { total: u64 },
    /// Stopped by [`Control::Pause`] / [`Control::Cancel`] / [`Control::Remove`].
    Stopped(Control),
    /// The download server refused the link (403 / 404 / 410): ask Nexus for a new one.
    Refused(u16),
    Failed(NexusError),
}

/// The agent for download servers: no global timeout (big files), 60 s without data = error.
pub fn download_agent(user_agent: &str) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .user_agent(user_agent)
        .build()
        .new_agent()
}

/// Read chunk size.
const CHUNK: usize = 256 * 1024;

fn is_hex(b: u8) -> bool {
    b.is_ascii_hexdigit()
}

/// Whether byte `i` of the path-and-query `b` cannot go into a request line as it is; `query`
/// is the index of the `?` that starts the query (`b.len()` without one).
fn must_escape(b: &[u8], i: usize, query: usize) -> bool {
    match b[i] {
        b' ' | b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}' => true,
        // In the path a `#` is part of a file name (`Mod #2.7z`), not a fragment; the query
        // is left as Nexus signed it.
        b'#' => i < query,
        // Control characters and every byte of a non-ASCII (UTF-8) character.
        0x00..=0x1f | 0x7f..=0xff => true,
        // A `%` that does not start an escape (`100%.7z`); `%20` stays as it is.
        b'%' => !(i + 2 < b.len() && is_hex(b[i + 1]) && is_hex(b[i + 2])),
        _ => false,
    }
}

/// `url` with the characters that are not allowed in a URI percent-encoded: space, non-ASCII
/// letters (their UTF-8 bytes), control characters, `"`, `<`, `>`, `\`, `^`, `` ` ``, `{`,
/// `|`, `}`, a `%` that starts no escape, and a `#` in the path. Only the part after the host
/// is touched; the scheme, the host, existing `%XX` escapes, `/` and the query (`?`, `&`,
/// `=`, `+`, `#`) stay exactly as they are, so an already valid URL is returned unchanged (no
/// double encoding).
pub fn request_uri(url: &str) -> Cow<'_, str> {
    // The path starts at the first `/` or `?` after `scheme://host[:port]`.
    let start = match url.find("://") {
        Some(p) => {
            let host = p + 3;
            url[host..]
                .find(['/', '?'])
                .map_or(url.len(), |j| host + j)
        }
        None => 0,
    };
    let rest = &url.as_bytes()[start..];
    let query = rest.iter().position(|&c| c == b'?').unwrap_or(rest.len());
    if !(0..rest.len()).any(|i| must_escape(rest, i, query)) {
        return Cow::Borrowed(url);
    }
    let mut out = String::with_capacity(url.len() + 32);
    out.push_str(&url[..start]);
    for (i, &c) in rest.iter().enumerate() {
        if must_escape(rest, i, query) {
            out.push_str(&format!("%{c:02X}"));
        } else {
            // Only ASCII is left unescaped.
            out.push(c as char);
        }
    }
    Cow::Owned(out)
}

fn broken() -> NexusError {
    NexusError::Interrupted
}

/// Windows error codes of a full disk (`ERROR_HANDLE_DISK_FULL`, `ERROR_DISK_FULL`).
const DISK_FULL_CODES: [i32; 2] = [39, 112];

/// A failed write of the partial file `partial` as a Russian [`NexusError::Disk`]: disk full and
/// access denied get their own advice. Such errors never move on to another download server.
pub fn disk_error(e: &std::io::Error, partial: &Path) -> NexusError {
    let name = partial
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = name.strip_suffix(crate::manager::UNFINISHED).unwrap_or(&name).to_string();
    let dir = partial
        .parent()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    let full = e.kind() == std::io::ErrorKind::StorageFull
        || e.raw_os_error().is_some_and(|c| DISK_FULL_CODES.contains(&c));
    NexusError::Disk(if full {
        format!(
            "Не хватает места на диске для загрузки «{name}» (папка {dir}). Освободите место и \
             нажмите «Повторить» — загрузка продолжится с места остановки."
        )
    } else if e.kind() == std::io::ErrorKind::PermissionDenied {
        format!(
            "Нет доступа к файлу загрузки «{name}» в папке {dir}: Windows запретила запись. \
             Проверьте права на папку загрузок, атрибут «Только чтение» и антивирус, затем \
             нажмите «Повторить»."
        )
    } else {
        format!("Не удалось записать загружаемый файл «{name}» в папку {dir}: {e}")
    })
}

fn read_error(e: &std::io::Error) -> NexusError {
    if e.kind() == std::io::ErrorKind::TimedOut {
        return NexusError::Timeout;
    }
    // ureq wraps its own errors in io::Error; never print them (they may hold the URL).
    broken()
}

/// `bytes <start>-<end>/<total>` or `bytes */<total>`.
fn content_range(h: &ureq::http::HeaderMap) -> Option<(Option<u64>, Option<u64>)> {
    let v = h.get("content-range")?.to_str().ok()?.trim();
    let rest = v.strip_prefix("bytes")?.trim();
    let (range, total) = rest.split_once('/')?;
    let total = total.trim().parse::<u64>().ok();
    let start = if range.trim() == "*" {
        None
    } else {
        range.split('-').next()?.trim().parse::<u64>().ok()
    };
    Some((start, total))
}

fn header_u64(h: &ureq::http::HeaderMap, name: &str) -> Option<u64> {
    h.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn accepts_ranges(h: &ureq::http::HeaderMap) -> bool {
    h.get("accept-ranges")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("bytes"))
}

/// Downloads `url` into `partial`, continuing after the bytes already there. `on_progress` is
/// called after every chunk (the caller throttles). `control` is checked after every chunk.
pub fn fetch(
    agent: &ureq::Agent,
    url: &str,
    partial: &Path,
    control: &AtomicU8,
    on_progress: &mut dyn FnMut(Progress),
) -> FetchEnd {
    // One restart from zero when the server cannot continue (416 with another size).
    for _attempt in 0..2 {
        match fetch_once(agent, url, partial, control, on_progress) {
            Attempt::Restart => {
                if let Err(e) = std::fs::write(partial, b"") {
                    return FetchEnd::Failed(disk_error(&e, partial));
                }
            }
            Attempt::End(end) => return end,
        }
    }
    FetchEnd::Failed(NexusError::BadResponse(
        "сервер загрузки не может продолжить файл".into(),
    ))
}

enum Attempt {
    End(FetchEnd),
    Restart,
}

fn fetch_once(
    agent: &ureq::Agent,
    url: &str,
    partial: &Path,
    control: &AtomicU8,
    on_progress: &mut dyn FnMut(Progress),
) -> Attempt {
    use Attempt::End;
    let have = crate::fsx::file_len(partial);
    let mut req = agent
        .get(&*request_uri(url))
        .header("Accept-Encoding", "identity");
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(e) => return End(FetchEnd::Failed(NexusError::from_transport(&e))),
    };
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let (start, total, resumable) = match status {
        206 => {
            let Some((Some(start), total)) = content_range(&headers) else {
                return End(FetchEnd::Failed(NexusError::BadResponse(
                    "нет Content-Range".into(),
                )));
            };
            if start > have {
                return Attempt::Restart;
            }
            (start, total, true)
        }
        200 => {
            let total = header_u64(&headers, "content-length");
            (0, total, accepts_ranges(&headers))
        }
        416 => {
            // Nothing after `have`: complete when the server's size is exactly `have`.
            return match content_range(&headers) {
                Some((_, Some(total))) if total == have && have > 0 => {
                    End(FetchEnd::Complete { total })
                }
                _ => Attempt::Restart,
            };
        }
        403 | 404 | 410 => return End(FetchEnd::Refused(status)),
        429 => {
            let wait = crate::client::retry_after_secs(&headers, crate::now_secs());
            return End(FetchEnd::Failed(NexusError::RateLimited(wait)));
        }
        500..=599 => return End(FetchEnd::Failed(NexusError::Server(status))),
        s => return End(FetchEnd::Failed(NexusError::Status(s))),
    };
    let mut file = match OpenOptions::new().create(true).write(true).truncate(false).open(partial) {
        Ok(f) => f,
        Err(e) => return End(FetchEnd::Failed(disk_error(&e, partial))),
    };
    if let Err(e) = file.set_len(start).and_then(|_| file.seek(SeekFrom::Start(start)).map(|_| ())) {
        return End(FetchEnd::Failed(disk_error(&e, partial)));
    }
    let mut done = start;
    on_progress(Progress {
        done,
        total,
        resumable,
    });
    let mut reader = resp.into_body().into_reader();
    let mut buf = vec![0u8; CHUNK];
    loop {
        match Control::read(control) {
            Control::None => {}
            c => {
                let _ = file.flush();
                return End(FetchEnd::Stopped(c));
            }
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                let _ = file.flush();
                return End(FetchEnd::Failed(read_error(&e)));
            }
        };
        if let Err(e) = file.write_all(&buf[..n]) {
            return End(FetchEnd::Failed(disk_error(&e, partial)));
        }
        done += n as u64;
        if total.is_some_and(|t| done > t) {
            return End(FetchEnd::Failed(NexusError::BadResponse(
                "сервер прислал больше данных, чем обещал".into(),
            )));
        }
        on_progress(Progress {
            done,
            total,
            resumable,
        });
    }
    if let Err(e) = file.flush().and_then(|_| file.sync_all()) {
        return End(FetchEnd::Failed(disk_error(&e, partial)));
    }
    drop(file);
    if let Some(t) = total
        && t != done
    {
        return End(FetchEnd::Failed(broken()));
    }
    End(FetchEnd::Complete { total: done })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The request URI is what the HTTP stack (`http::Uri`, used by ureq) accepts.
    fn parses(uri: &str) -> bool {
        uri.parse::<ureq::http::Uri>().is_ok()
    }

    #[test]
    fn request_uri_escapes_only_what_a_uri_cannot_hold() {
        // A real older USSEP link: spaces in the archive name, signed query after it.
        let raw = "https://cf-files.nexusmods.com/cdn/1704/266/Unofficial Skyrim Special Edition \
                   Patch-266-4-3-8a-1774132896.7z?md5=Ab-9_x&expires=1774200000&user_id=4242";
        assert!(!parses(raw), "the raw link is refused by the HTTP stack");
        let fixed = request_uri(raw);
        assert_eq!(
            fixed,
            "https://cf-files.nexusmods.com/cdn/1704/266/Unofficial%20Skyrim%20Special%20Edition%20\
             Patch-266-4-3-8a-1774132896.7z?md5=Ab-9_x&expires=1774200000&user_id=4242"
        );
        assert!(parses(&fixed));
        // Cyrillic (UTF-8 bytes), `+` kept, an existing escape kept (no double encoding).
        let ru = "http://127.0.0.1:8080/cdn/1/2/Дороги Скайрима+HD%20v2.7z?token=a+b%2Fc&x=1";
        assert_eq!(
            request_uri(ru),
            "http://127.0.0.1:8080/cdn/1/2/%D0%94%D0%BE%D1%80%D0%BE%D0%B3%D0%B8%20%D0%A1%D0%BA%D0%B0%D0%B9%D1%80%D0%B8%D0%BC%D0%B0+HD%20v2.7z?token=a+b%2Fc&x=1"
        );
        assert!(parses(&request_uri(ru)));
        // A valid URL comes back untouched (borrowed, byte for byte).
        let ok = "https://cdn.example/files/Mod%20Name-1-2.7z?md5=x&expires=1&a=b+c";
        assert!(matches!(request_uri(ok), Cow::Borrowed(s) if s == ok));
        // The other characters a URI cannot hold, in the path and in the query.
        assert_eq!(
            request_uri("https://h/a\"b<c>d\\e^f`g{h|i}j?q=1 2&r=<x>"),
            "https://h/a%22b%3Cc%3Ed%5Ce%5Ef%60g%7Bh%7Ci%7Dj?q=1%202&r=%3Cx%3E"
        );
        // A `%` that starts no escape is escaped itself; `%41` stays.
        assert_eq!(request_uri("https://h/100%.7z?p=%41%"), "https://h/100%25.7z?p=%41%25");
        // A `#` in the path is a file name character (else the rest would be cut off as a
        // fragment); in the query it is left as it is.
        assert_eq!(
            request_uri("https://h/cdn/1/2/Mod #2 (fix).7z?md5=a#b&x=1"),
            "https://h/cdn/1/2/Mod%20%232%20(fix).7z?md5=a#b&x=1"
        );
        let fixed = request_uri("https://h/a#b.7z");
        assert_eq!(fixed, "https://h/a%23b.7z");
        assert_eq!(fixed.parse::<ureq::http::Uri>().unwrap().path(), "/a%23b.7z");
        // Scheme and host are never touched; nothing after the host means nothing to do.
        assert_eq!(request_uri("http://127.0.0.1:9/"), "http://127.0.0.1:9/");
        assert_eq!(request_uri("https://h"), "https://h");
        assert_eq!(request_uri("https://h?x=a b"), "https://h?x=a%20b");
        for u in [raw, ru, "https://h/a b/ü?x=ä&y=+"] {
            let once = request_uri(u).into_owned();
            assert_eq!(request_uri(&once), once.as_str(), "idempotent: {u}");
            assert!(parses(&once), "{once}");
        }
    }

    #[test]
    fn content_range_forms() {
        let mut h = ureq::http::HeaderMap::new();
        h.insert("content-range", "bytes 100-199/1000".parse().unwrap());
        assert_eq!(content_range(&h), Some((Some(100), Some(1000))));
        h.insert("content-range", "bytes */1000".parse().unwrap());
        assert_eq!(content_range(&h), Some((None, Some(1000))));
        h.insert("content-range", "bytes 0-9/*".parse().unwrap());
        assert_eq!(content_range(&h), Some((Some(0), None)));
    }

    #[test]
    fn disk_errors_are_russian_and_never_a_reason_for_another_server() {
        let partial = Path::new(r"D:\Mods\downloads\Big Mod-1-2.7z.unfinished");
        let full = disk_error(&std::io::Error::from_raw_os_error(112), partial);
        let text = full.to_string();
        assert!(text.starts_with("Не хватает места на диске для загрузки «Big Mod-1-2.7z»"), "{text}");
        assert!(text.contains(r"D:\Mods\downloads"), "{text}");
        let full2 = disk_error(&std::io::Error::from(std::io::ErrorKind::StorageFull), partial);
        assert!(full2.to_string().starts_with("Не хватает места"));
        let denied = disk_error(&std::io::Error::from_raw_os_error(5), partial);
        assert!(denied.to_string().starts_with("Нет доступа к файлу загрузки «Big Mod-1-2.7z»"), "{denied}");
        let other = disk_error(&std::io::Error::other("сбой"), partial);
        assert!(other.to_string().starts_with("Не удалось записать загружаемый файл «Big Mod-1-2.7z»"));
        for e in [&full, &full2, &denied, &other] {
            assert!(matches!(e, NexusError::Disk(_)));
            assert!(!e.next_server_may_help(), "{e}");
        }
        for e in [
            broken(),
            NexusError::Offline,
            NexusError::Timeout,
            NexusError::Server(503),
            NexusError::Status(400),
            NexusError::RateLimited(Some(60)),
            NexusError::BadResponse("x".into()),
        ] {
            assert!(e.next_server_may_help(), "{e}");
        }
    }
}
