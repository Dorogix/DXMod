//! Cleaning, exactly as ReSaver does it, then writing the save the way ReSaver's
//! `ESS.writeESS` writes it.
//!
//! * `zero-threads` = ReSaver «Terminate» (`ActiveScript.zero()`, what its thread menu does): every
//!   opcode of every frame of the chosen threads becomes `NOP`; the frames, their variables and
//!   the instruction pointer stay. Chosen = running threads (a stack with code; see
//!   [`super::Thread::running`]) whose frame 0 (the outermost frame, ReSaver's `topFrame`) runs one of the chosen scripts. On
//!   Save35 that is exactly the two threads the 14.11 `Clean.java` zeroed.
//! * `remove-unattached` = `Papyrus.removeUnattachedInstances()`: script instances whose RefID is
//!   0 are dropped (head and data).
//! * `remove-undefined` = `removeUndefinedElements()` + `terminateUndefinedThreads()`: script
//!   definitions without a parent (not implicit), their instances and references are dropped,
//!   and undefined threads are zeroed.
//!
//! ReSaver writes every element back byte for byte (raw strings, raw change forms, raw unknown
//! blocks) in the order of its maps: definitions and heads in file order, data blocks in head
//! order. It rebuilds the file location table (`FileLocationTable.rebuild`) and the Papyrus
//! block length. This writer does the same from the byte spans of the parse. A compressed save
//! is compressed again here with DXMod's own zlib/LZ4 encoder, so only its uncompressed body is
//! byte-identical to ReSaver's.

use std::collections::HashSet;

use super::{Compression, Ess, lz4};

/// What to clean.
#[derive(Debug, Clone, Default)]
pub struct CleanSpec {
    /// `zero-threads`: entry-frame scripts (case-insensitive) of the running threads to zero.
    pub zero_scripts: Vec<String>,
    pub remove_unattached: bool,
    pub remove_undefined: bool,
}

/// Why a save cannot be cleaned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanError {
    /// The Papyrus section did not parse.
    Unreadable(String),
    /// A save ReSaver would rewrite differently (duplicate ids).
    Unsupported(String),
}

impl std::fmt::Display for CleanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CleanError::Unreadable(m) | CleanError::Unsupported(m) => f.write_str(m),
        }
    }
}

/// What a clean selects (indices into the Papyrus lists).
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// Threads zeroed by `zero-threads`.
    pub zero_threads: Vec<usize>,
    /// Undefined threads zeroed by `remove-undefined` (with a stack; zeroing a thread without
    /// one changes nothing).
    pub undefined_threads: Vec<usize>,
    /// Undefined threads without a stack (suspended): ReSaver «terminates» them, which writes
    /// nothing.
    pub undefined_suspended: usize,
    /// Unattached instances.
    pub unattached: Vec<usize>,
    /// Undefined script definitions.
    pub undefined_scripts: Vec<usize>,
    /// Instances of undefined scripts.
    pub undefined_instances: Vec<usize>,
    /// References of undefined scripts.
    pub undefined_references: Vec<usize>,
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.zero_threads.is_empty()
            && self.undefined_threads.is_empty()
            && self.unattached.is_empty()
            && self.undefined_scripts.is_empty()
            && self.undefined_instances.is_empty()
            && self.undefined_references.is_empty()
    }
}

/// The cleaned file.
#[derive(Debug, Clone)]
pub struct Cleaned {
    pub bytes: Vec<u8>,
    pub selection: Selection,
}

/// Selects what `spec` cleans in `ess`.
pub fn select(ess: &Ess, spec: &CleanSpec) -> Result<Selection, CleanError> {
    let p = ess
        .papyrus
        .as_ref()
        .map_err(|e| CleanError::Unreadable(format!("раздел Papyrus не читается: {e}")))?;
    let b = &ess.body;
    let mut sel = Selection::default();
    if !spec.zero_scripts.is_empty() {
        let want: HashSet<String> = spec.zero_scripts.iter().map(|s| s.to_lowercase()).collect();
        for (i, t) in p.threads.iter().enumerate() {
            if t.running() && want.contains(&p.string(b, t.frames[0].script).to_lowercase()) {
                sel.zero_threads.push(i);
            }
        }
    }
    if spec.remove_unattached {
        sel.unattached = (0..p.instances.len())
            .filter(|&i| p.instances[i].unattached())
            .collect();
    }
    if spec.remove_undefined {
        let undefined: HashSet<u32> = p
            .scripts
            .iter()
            .filter(|s| p.script_undefined(b, s))
            .map(|s| s.name)
            .collect();
        let defined: HashSet<u32> = p.scripts.iter().map(|s| s.name).collect();
        sel.undefined_scripts = (0..p.scripts.len())
            .filter(|&i| undefined.contains(&p.scripts[i].name))
            .collect();
        sel.undefined_instances = (0..p.instances.len())
            .filter(|&i| undefined.contains(&p.instances[i].script))
            .collect();
        sel.undefined_references = (0..p.references.len())
            .filter(|&i| undefined.contains(&p.references[i].script))
            .collect();
        // ReSaver `ActiveScript.isUndefined` (frames: any non-native frame of an undefined
        // script; no frames: the suspended stack's message), then `!isTerminated()`.
        let stacks: std::collections::HashMap<u32, &super::Stack> =
            p.stacks1.iter().chain(p.stacks2.iter()).map(|s| (s.id, s)).collect();
        for (i, t) in p.threads.iter().enumerate() {
            let undef = if !t.frames.is_empty() {
                t.frames
                    .iter()
                    .any(|f| !f.native && undefined.contains(&f.script))
            } else if t.suspended {
                stacks.get(&t.id).and_then(|s| s.msg).is_some_and(|m| {
                    !m.native
                        && if defined.contains(&m.script) {
                            undefined.contains(&m.script)
                        } else {
                            !super::papyrus::is_native(&p.string(b, m.script))
                        }
                })
            } else {
                false
            };
            // `!isTerminated()`; an already stopped thread is skipped too (zeroing it again
            // writes the same bytes).
            if undef && !t.stopped() {
                if t.frames.iter().any(|f| f.ops > 0) {
                    sel.undefined_threads.push(i);
                } else {
                    sel.undefined_suspended += 1;
                }
            }
        }
    }
    Ok(sel)
}

/// Cleans `ess` as `spec` says and returns the new file (ReSaver's output for an uncompressed
/// save). Nothing selected = the save as ReSaver would write it unchanged.
pub fn clean(ess: &Ess, spec: &CleanSpec) -> Result<Cleaned, CleanError> {
    let sel = select(ess, spec)?;
    let p = ess.papyrus.as_ref().map_err(|e| CleanError::Unreadable(e.to_string()))?;
    if p.duplicates {
        return Err(CleanError::Unsupported(
            "в разделе Papyrus есть повторяющиеся идентификаторы — такой сейв DXMod не \
             переписывает, его можно почистить в ReSaver"
                .into(),
        ));
    }
    let b = &ess.body;
    let s = &p.sections;
    let mut drop_script = vec![false; p.scripts.len()];
    for &i in &sel.undefined_scripts {
        drop_script[i] = true;
    }
    let mut drop_inst = vec![false; p.instances.len()];
    for &i in sel.unattached.iter().chain(&sel.undefined_instances) {
        drop_inst[i] = true;
    }
    let mut drop_ref = vec![false; p.references.len()];
    for &i in &sel.undefined_references {
        drop_ref[i] = true;
    }
    let mut zero = vec![false; p.threads.len()];
    for &i in sel.zero_threads.iter().chain(&sel.undefined_threads) {
        zero[i] = true;
    }
    let span = |(a, z): (u32, u32)| &b[a as usize..z as usize];

    // The Papyrus block, in ReSaver's write order.
    let mut pap = Vec::with_capacity(p.len);
    pap.extend_from_slice(&b[p.start..s.scripts]);
    let kept = drop_script.iter().filter(|d| !**d).count() as u32;
    pap.extend_from_slice(&kept.to_le_bytes());
    for (x, d) in p.scripts.iter().zip(&drop_script) {
        if !d {
            pap.extend_from_slice(span(x.span));
        }
    }
    let kept = drop_inst.iter().filter(|d| !**d).count() as u32;
    pap.extend_from_slice(&kept.to_le_bytes());
    for (x, d) in p.instances.iter().zip(&drop_inst) {
        if !d {
            pap.extend_from_slice(&b[x.head as usize..x.head as usize + 20]);
        }
    }
    let kept = drop_ref.iter().filter(|d| !**d).count() as u32;
    pap.extend_from_slice(&kept.to_le_bytes());
    for (x, d) in p.references.iter().zip(&drop_ref) {
        if !d {
            pap.extend_from_slice(&b[x.head as usize..x.head as usize + 12]);
        }
    }
    pap.extend_from_slice(&b[s.arrays..s.instance_data]);
    for (x, d) in p.instances.iter().zip(&drop_inst) {
        if !d {
            pap.extend_from_slice(span(x.data));
        }
    }
    for (x, d) in p.references.iter().zip(&drop_ref) {
        if !d {
            pap.extend_from_slice(span(x.data));
        }
    }
    for x in &p.arrays {
        pap.extend_from_slice(span(x.data));
    }
    for (t, z) in p.threads.iter().zip(&zero) {
        if !z {
            pap.extend_from_slice(span(t.data));
            continue;
        }
        // StackFrame.zero(): every opcode → NOP (one zero byte), for every frame.
        let mut at = t.data.0 as usize;
        for f in &t.frames {
            if f.ops == 0 {
                continue;
            }
            pap.extend_from_slice(&b[at..f.code.0 as usize]);
            pap.resize(pap.len() + f.ops as usize, 0);
            at = f.code.1 as usize;
        }
        pap.extend_from_slice(&b[at..t.data.1 as usize]);
    }
    pap.extend_from_slice(&b[s.messages..s.end]);

    // The body: everything raw except the rebuilt file location table and Papyrus block.
    let l = &ess.layout;
    let mut body = Vec::with_capacity(b.len());
    body.extend_from_slice(&b[..l.flt]);
    let flt_at = body.len();
    body.extend_from_slice(&b[l.flt..l.flt + 100]);
    let t1 = l.table1.first().map(|x| x.start).unwrap_or(l.flt + 100);
    body.extend_from_slice(&b[l.flt + 100..t1]);
    let block_len = |x: &super::Block| x.len + 8;
    let t1_size: usize = l.table1.iter().map(block_len).sum();
    let t2_size: usize = l.table2.iter().map(block_len).sum();
    let cf_size = l.change_forms.1 - l.change_forms.0;
    for x in l.table1.iter().chain(&l.table2) {
        body.extend_from_slice(&b[x.start..x.end()]);
    }
    body.extend_from_slice(&b[l.change_forms.0..l.change_forms.1]);
    let mut t3_size = 0;
    for x in &l.table3 {
        if x.kind == 1001 && x.data_start() == p.start {
            body.extend_from_slice(&1001u32.to_le_bytes());
            body.extend_from_slice(&(pap.len() as u32).to_le_bytes());
            body.extend_from_slice(&pap);
            t3_size += pap.len() + 8;
        } else {
            body.extend_from_slice(&b[x.start..x.end()]);
            t3_size += x.len + 8;
        }
    }
    body.extend_from_slice(&b[l.tail..]);
    // FileLocationTable.rebuild(): offsets count from the start of the file.
    let hl = ess.header.head_len;
    let table1 = hl + 1 + (l.plugins.1 - l.plugins.0) + 100;
    let table2 = table1 + t1_size;
    let change_forms = table2 + t2_size;
    let table3 = change_forms + cf_size;
    let form_ids = table3 + t3_size;
    let unknown3 = form_ids + 4 + 4 * l.form_ids as usize + 4 + 4 * l.visited_worldspaces as usize;
    for (k, v) in [form_ids, unknown3, table1, table2, change_forms, table3]
        .into_iter()
        .enumerate()
    {
        body[flt_at + 4 * k..flt_at + 4 * k + 4].copy_from_slice(&(v as u32).to_le_bytes());
    }

    let mut out = Vec::with_capacity(ess.head.len() + body.len() + 8);
    out.extend_from_slice(&ess.head);
    match ess.header.compression {
        Compression::None => out.extend_from_slice(&body),
        c => {
            let packed = match c {
                Compression::Lz4 => lz4::compress(&body),
                _ => {
                    use std::io::Write;
                    let mut e = flate2::write::ZlibEncoder::new(
                        Vec::with_capacity(body.len() / 2),
                        flate2::Compression::default(),
                    );
                    let _ = e.write_all(&body);
                    e.finish().unwrap_or_default()
                }
            };
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&packed);
        }
    }
    Ok(Cleaned {
        bytes: out,
        selection: sel,
    })
}
