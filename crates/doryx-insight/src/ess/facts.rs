//! What a save says about itself, in a form that is cheap to cache (`SaveFacts`): header
//! fields, plugin lists, Papyrus counts, thread groups and every script definition with its
//! instance count. The app adds what depends on the current build (scripts whose `.pex` is
//! gone, plugins that are no longer enabled, the mod that provides a script).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{Compression, Ess, Papyrus};

/// Bumped when the facts change meaning (cached facts of an older version are recomputed).
pub const FACTS_VERSION: u32 = 2;

/// Threads grouped by frame 0 (script + event: the outermost frame, ReSaver's `topFrame`), or for a thread without a
/// stack by the function its suspended stack or message calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadGroupFacts {
    pub script: String,
    pub event: Option<String>,
    pub count: u32,
    /// Suspended (a suspended stack with the thread's id).
    pub suspended: u32,
    /// Running (a stack, not suspended, not terminated): what `zero-threads` stops.
    pub running: u32,
    /// Already stopped (every opcode NOP).
    pub terminated: u32,
    /// Deepest stack of the group.
    pub max_depth: u32,
}

/// A script definition of the save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFacts {
    pub name: String,
    /// Its parent script ("" = none).
    pub parent: String,
    pub instances: u32,
    pub references: u32,
    /// ReSaver's "undefined": no parent and not an implicit script (the game saved it without
    /// its `.pex`).
    pub undefined: bool,
}

/// A running thread (a stack with code; it may also be suspended at a native call).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningFacts {
    /// Frame 0 (the outermost frame, ReSaver's `topFrame`).
    pub script: String,
    pub event: String,
    /// Every script on the stack ([`script_key`], distinct): a thread that holds one of them
    /// keeps that script's events waiting.
    pub scripts: Vec<String>,
    pub depth: u32,
    /// The native function it waits in (a pending function message), `Script.Function`.
    pub waits_on: Option<String>,
    /// Also suspended (its stack waits for a native call to come back).
    pub suspended: bool,
}

/// At most this many running threads are kept in the facts.
pub const MAX_RUNNING_FACTS: usize = 2000;

/// The facts of one save.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveFacts {
    pub facts_version: u32,
    pub save_number: u32,
    pub character: String,
    pub level: u32,
    pub location: String,
    pub game_date: String,
    pub race: String,
    pub saved_ms: Option<i64>,
    pub compression: Option<Compression>,
    pub file_size: u64,
    pub body_size: u64,
    pub papyrus_bytes: u64,
    pub plugins: Vec<String>,
    pub light_plugins: Vec<String>,
    /// The body could not be read (only the header is known).
    pub error: Option<String>,
    /// The Papyrus section could not be read.
    pub papyrus_error: Option<String>,
    pub strings: u32,
    pub instances: u32,
    pub unattached: u32,
    pub references: u32,
    pub arrays: u32,
    pub threads: u32,
    pub running: u32,
    pub terminated: u32,
    /// Threads with a suspended stack.
    pub suspended_threads: u32,
    /// Suspended stacks 1 + 2.
    pub suspended_stacks: u32,
    pub function_messages: u32,
    /// Stack frames of all threads.
    pub frames: u32,
    pub max_depth: u32,
    pub unbinds: u32,
    /// ReSaver's undefined script definitions / their instances / undefined threads (with a
    /// stack, still running code) / undefined suspended threads.
    pub undefined_scripts: u32,
    pub undefined_instances: u32,
    pub undefined_threads: u32,
    pub undefined_suspended: u32,
    /// Duplicate ids (DXMod does not rewrite such a save).
    pub duplicates: bool,
    /// Biggest first.
    pub groups: Vec<ThreadGroupFacts>,
    pub scripts: Vec<ScriptFacts>,
    /// Running threads (at most [`MAX_RUNNING_FACTS`]).
    pub running_threads: Vec<RunningFacts>,
}

/// The matching key of a script name (case-insensitive, as Papyrus and the file system).
pub fn script_key(name: &str) -> String {
    name.to_lowercase()
}

impl SaveFacts {
    /// Facts of a parsed save.
    pub fn of(ess: &Ess) -> SaveFacts {
        let h = &ess.header;
        let mut f = SaveFacts {
            facts_version: FACTS_VERSION,
            save_number: h.save_number,
            character: h.character.clone(),
            level: h.level,
            location: h.location.clone(),
            game_date: h.game_date.clone(),
            race: h.race.clone(),
            saved_ms: h.saved_ms(),
            compression: Some(h.compression),
            file_size: ess.file_len as u64,
            body_size: ess.body.len() as u64,
            plugins: ess.plugins.clone(),
            light_plugins: ess.light_plugins.clone(),
            ..SaveFacts::default()
        };
        match &ess.papyrus {
            Ok(p) => f.add_papyrus(ess, p),
            Err(e) => f.papyrus_error = Some(e.to_string()),
        }
        f
    }

    /// Facts of a save whose body did not parse (header only).
    pub fn unreadable(h: Option<&super::Header>, file_size: u64, error: String) -> SaveFacts {
        let mut f = SaveFacts {
            facts_version: FACTS_VERSION,
            file_size,
            error: Some(error),
            ..SaveFacts::default()
        };
        if let Some(h) = h {
            f.save_number = h.save_number;
            f.character = h.character.clone();
            f.level = h.level;
            f.location = h.location.clone();
            f.game_date = h.game_date.clone();
            f.race = h.race.clone();
            f.saved_ms = h.saved_ms();
            f.compression = Some(h.compression);
        }
        f
    }

    fn add_papyrus(&mut self, ess: &Ess, p: &Papyrus) {
        let b = &ess.body;
        let s = |i: u32| p.string(b, i).into_owned();
        self.papyrus_bytes = p.len as u64;
        self.strings = p.strings.len() as u32;
        self.instances = p.instances.len() as u32;
        self.unattached = p.instances.iter().filter(|i| i.unattached()).count() as u32;
        self.references = p.references.len() as u32;
        self.arrays = p.arrays.len() as u32;
        self.threads = p.threads.len() as u32;
        self.suspended_stacks = p.suspended_stacks() as u32;
        self.function_messages = p.messages.len() as u32;
        self.unbinds = p.unbinds;
        self.duplicates = p.duplicates;

        let mut inst: HashMap<u32, u32> = HashMap::new();
        for i in &p.instances {
            *inst.entry(i.script).or_default() += 1;
        }
        let mut refs: HashMap<u32, u32> = HashMap::new();
        for r in &p.references {
            *refs.entry(r.script).or_default() += 1;
        }
        for d in &p.scripts {
            let undefined = p.script_undefined(b, d);
            let n = inst.get(&d.name).copied().unwrap_or(0);
            if undefined {
                self.undefined_scripts += 1;
                self.undefined_instances += n;
            }
            self.scripts.push(ScriptFacts {
                name: s(d.name),
                parent: s(d.parent),
                instances: n,
                references: refs.get(&d.name).copied().unwrap_or(0),
                undefined,
            });
        }

        let stacks: HashMap<u32, &super::Stack> =
            p.stacks1.iter().chain(p.stacks2.iter()).map(|s| (s.id, s)).collect();
        let messages: HashMap<u32, &super::FnMessage> = p
            .messages
            .iter()
            .filter_map(|m| m.id.map(|id| (id, m)))
            .collect();
        let mut groups: Vec<ThreadGroupFacts> = Vec::new();
        let mut index: HashMap<(String, String), usize> = HashMap::new();
        for t in &p.threads {
            let (script, event) = if let Some(f) = t.frames.first() {
                (s(f.script), Some(s(f.event)))
            } else if let Some(m) = stacks.get(&t.id).and_then(|s| s.msg) {
                (s(m.script), Some(s(m.event)))
            } else if let Some(m) = messages.get(&t.id).and_then(|m| m.msg) {
                (s(m.script), Some(s(m.event)))
            } else {
                ("?".to_string(), None)
            };
            let key = (
                script_key(&script),
                event.as_deref().map(script_key).unwrap_or_default(),
            );
            let gi = *index.entry(key).or_insert_with(|| {
                groups.push(ThreadGroupFacts {
                    script,
                    event,
                    count: 0,
                    suspended: 0,
                    running: 0,
                    terminated: 0,
                    max_depth: 0,
                });
                groups.len() - 1
            });
            let g = &mut groups[gi];
            let depth = t.frames.len() as u32;
            g.count += 1;
            g.max_depth = g.max_depth.max(depth);
            self.frames += depth;
            self.max_depth = self.max_depth.max(depth);
            if t.suspended {
                g.suspended += 1;
                self.suspended_threads += 1;
            }
            if t.stopped() {
                g.terminated += 1;
                self.terminated += 1;
            } else if t.running() {
                g.running += 1;
                self.running += 1;
                if self.running_threads.len() < MAX_RUNNING_FACTS {
                    let mut scripts: Vec<String> =
                        t.frames.iter().map(|f| script_key(&s(f.script))).collect();
                    scripts.sort();
                    scripts.dedup();
                    let f0 = &t.frames[0];
                    self.running_threads.push(RunningFacts {
                        script: s(f0.script),
                        event: s(f0.event),
                        scripts,
                        depth,
                        waits_on: messages
                            .get(&t.id)
                            .and_then(|m| m.msg)
                            .map(|m| format!("{}.{}", s(m.script), s(m.event))),
                        suspended: t.suspended,
                    });
                }
            }
        }
        if let Ok(sel) = super::select(
            ess,
            &super::CleanSpec {
                remove_undefined: true,
                ..super::CleanSpec::default()
            },
        ) {
            self.undefined_threads = sel.undefined_threads.len() as u32;
            self.undefined_suspended = sel.undefined_suspended as u32;
        }
        groups.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.script.to_lowercase().cmp(&b.script.to_lowercase()))
                .then_with(|| a.event.cmp(&b.event))
        });
        self.groups = groups;
    }
}
