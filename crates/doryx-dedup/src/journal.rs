//! `journal.jsonl`: the running apply or split, one JSON record per line. A `begin` record holds
//! everything the recovery needs (the set, the names, their original stamps) and is flushed to
//! disk before any file of its set is touched; `linked` / `split` lines are informational (the
//! recovery reads the file ids themselves); `end` carries the set as it ended. The journal is
//! removed once `links.json` holds the run's result.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::links::LinkSet;
use crate::store::{self, Store};

/// Which operation a journal belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Op {
    Apply,
    Split,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Record {
    /// First line: the operation.
    Run { op: Op, started_ms: i64 },
    /// Apply of one set: `set` as it will be when every name in `new` is linked (`new` are
    /// paths); `before`: the set as it was (`None`: a new set).
    Begin { set: LinkSet, new: Vec<String>, before: Option<LinkSet>, protect: bool },
    /// Split of names of one set (`paths`); `current_times`: the copies keep the shared file's
    /// times instead of their original ones (a rewrite that was kept).
    SplitBegin { set: LinkSet, paths: Vec<String>, current_times: bool },
    Linked { set: String, path: String },
    Split { set: String, path: String },
    /// The set as it ended (`None`: dissolved).
    End { key: String, set: Option<LinkSet> },
}

/// Appends records; `begin` records are flushed.
pub struct Writer {
    f: File,
    pub path: PathBuf,
}

impl Writer {
    /// Starts a journal (refuses when one exists: it must be recovered first).
    pub fn create(st: &Store, op: Op) -> io::Result<Writer> {
        fs::create_dir_all(&st.dir)?;
        let path = st.path(store::JOURNAL);
        let f = OpenOptions::new().append(true).create_new(true).open(&path)?;
        let mut w = Writer { f, path };
        w.put(&Record::Run { op, started_ms: crate::scan::now_ms() }, true)?;
        Ok(w)
    }

    pub fn put(&mut self, r: &Record, flush: bool) -> io::Result<()> {
        let mut line = serde_json::to_vec(r).map_err(io::Error::other)?;
        line.push(b'\n');
        self.f.write_all(&line)?;
        if flush {
            self.f.sync_all()?;
        }
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.f.sync_all()
    }
}

/// A journal is waiting for recovery.
pub fn pending(st: &Store) -> bool {
    st.path(store::JOURNAL).exists()
}

/// Reads a journal; a torn last line (power cut while appending) is ignored. `None` when there
/// is none; `Err` when it cannot be read at all.
pub fn read(st: &Store) -> io::Result<Option<Vec<Record>>> {
    let path = st.path(store::JOURNAL);
    let f = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for line in io::BufReader::new(f).split(b'\n') {
        let line = line?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice::<Record>(&line) {
            Ok(r) => out.push(r),
            // Only a torn tail is expected; anything after it is ignored too.
            Err(_) => break,
        }
    }
    Ok(Some(out))
}

pub fn remove(st: &Store) -> io::Result<()> {
    match fs::remove_file(st.path(store::JOURNAL)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
