//! The Papyrus section of an SE save (global data type 1001), ported from ReSaver's
//! `resaver.ess.papyrus` (`Papyrus`, `StringTable`, `Script`, `ScriptInstance`, `Reference`,
//! `ArrayInfo`, `ActiveScript`, `StackFrame`, `OpcodeData`, `Parameter`, `Variable`,
//! `FragmentTask`, `FunctionMessage`, `FunctionMessageData`, `SuspendedStack`, `QueuedUnbind`).
//!
//! SE uses 32-bit string indices and 64-bit element ids (thread and stack ids are 32-bit).
//! Every element keeps its byte span in the body; values the counts do not need are skipped
//! with the same rules ReSaver reads them with, so a file ReSaver cannot read fails here too.

use std::borrow::Cow;
use std::collections::HashMap;

use super::{Cur, EssResult, err};

/// Scripts that exist only implicitly (ReSaver `Script.NATIVE_SCRIPTS`): never "undefined".
pub const NATIVE_SCRIPTS: &[&str] = &[
    "ActiveMagicEffect",
    "Alias",
    "Debug",
    "Form",
    "Game",
    "Input",
    "Math",
    "ModEvent",
    "SKSE",
    "StringUtil",
    "UI",
    "Utility",
    "CommonArrayFunctions",
    "ScriptObject",
    "InputEnableLayer",
];

/// Fixed argument counts of the opcodes (ReSaver `pex.Opcode`); negative = that many fixed
/// arguments minus one, the last of them counting the extra ones.
const OPCODE_ARGS: [i8; 48] = [
    0, 3, 3, 3, 3, 3, 3, 3, 3, 3, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 1, 2, 2, -3, -2, -3, 1, 3, 3, 3,
    2, 2, 3, 3, 4, 4, 3, 1, 3, 3, 5, 3, 3, 3, 1, 3, 1, 6,
];

/// A script definition.
#[derive(Debug, Clone)]
pub struct ScriptDef {
    /// String index of the name.
    pub name: u32,
    /// String index of the parent ("type"); an empty parent marks an undefined script.
    pub parent: u32,
    /// Body span `[start, end)`.
    pub span: (u32, u32),
}

/// A script instance.
#[derive(Debug, Clone)]
pub struct Instance {
    pub eid: u64,
    /// String index of the script.
    pub script: u32,
    /// The 3-byte RefID of the object it is attached to (0 = unattached).
    pub refid: u32,
    /// Body offset of the 20-byte head.
    pub head: u32,
    /// Body span of the data.
    pub data: (u32, u32),
}

impl Instance {
    /// ReSaver `ScriptInstance.isUnattached`: the RefID's value part is 0.
    pub fn unattached(&self) -> bool {
        self.refid & 0x3F_FFFF == 0
    }
}

/// A reference (struct-like object owned by a script).
#[derive(Debug, Clone)]
pub struct RefElem {
    pub eid: u64,
    pub script: u32,
    /// Body offset of the 12-byte head.
    pub head: u32,
    pub data: (u32, u32),
}

/// An array.
#[derive(Debug, Clone)]
pub struct ArrayElem {
    pub eid: u64,
    pub head: (u32, u32),
    pub data: (u32, u32),
    pub len: u32,
}

/// A stack frame of a thread.
#[derive(Debug, Clone)]
pub struct Frame {
    /// String index of the script.
    pub script: u32,
    /// String index of the function / event.
    pub event: u32,
    /// A native function (no code).
    pub native: bool,
    /// Body span of the opcodes.
    pub code: (u32, u32),
    /// Number of opcodes.
    pub ops: u16,
    /// All opcodes are NOP (ReSaver `StackFrame.isZeroed`).
    pub zeroed: bool,
}

/// An active script (a thread).
#[derive(Debug, Clone)]
pub struct Thread {
    pub id: u32,
    /// Body offset of the 5-byte head.
    pub head: u32,
    pub data: (u32, u32),
    /// In file order. Frame 0 is the outermost frame (the event that started the thread) —
    /// what ReSaver's `ActiveScript.toString` calls `topFrame`; the last frame is the innermost
    /// one. On Save35 frame 0 of thread 1bfa is `ocollectormain.OnInit` and its last frame the
    /// native `Armor.HasKeywordString` the thread waits in (its pending function message).
    pub frames: Vec<Frame>,
    /// A suspended stack with this id exists.
    pub suspended: bool,
    /// A function message with this id exists.
    pub has_message: bool,
}

impl Thread {
    /// ReSaver `ActiveScript.isTerminated`: not suspended, no pending function message, the
    /// frame 0 and every other non-native frame zeroed.
    pub fn terminated(&self) -> bool {
        !self.has_message && self.stopped()
    }

    /// Stopped by zeroing: [`Thread::terminated`] without the suspended and function-message
    /// conditions (a zeroed thread that waits in or for a native call has no code left either;
    /// zeroing it again changes no byte).
    pub fn stopped(&self) -> bool {
        if self.frames.is_empty() {
            return false;
        }
        let f = &self.frames[0];
        !f.native && f.zeroed && self.frames.iter().all(|f| f.zeroed || f.native)
    }

    /// Running: has a stack with code that is not zeroed yet. A thread can also be suspended at
    /// the same time (its stack waits for a native call to come back — The Collector's scan in
    /// Save32); a suspended thread without a stack is only a queued call and is not running.
    /// These are the threads `zero-threads` stops (ReSaver «Terminate» on them; zeroing a
    /// thread without a stack or an already stopped one writes nothing).
    pub fn running(&self) -> bool {
        !self.frames.is_empty() && !self.stopped()
    }
}

/// The function a message or suspended stack calls.
#[derive(Debug, Clone, Copy)]
pub struct MsgRef {
    pub script: u32,
    pub event: u32,
    /// Bit 0 of the function flags (ReSaver `FunctionMessageData.isNative`).
    pub native: bool,
}

/// A function message.
#[derive(Debug, Clone)]
pub struct FnMessage {
    pub id: Option<u32>,
    pub msg: Option<MsgRef>,
}

/// A suspended stack.
#[derive(Debug, Clone)]
pub struct Stack {
    pub id: u32,
    pub msg: Option<MsgRef>,
}

/// Byte positions of the Papyrus parts the writer needs (body offsets).
#[derive(Debug, Clone, Default)]
pub struct Sections {
    /// `u32` script count.
    pub scripts: usize,
    /// `u32` instance count.
    pub instances: usize,
    /// `u32` reference count.
    pub references: usize,
    /// `u32` array count; arrays, the runtime id and the thread heads follow up to
    /// `instance_data`.
    pub arrays: usize,
    /// Where the data blocks start.
    pub instance_data: usize,
    /// `u32` function message count; everything from here to the end is copied as is.
    pub messages: usize,
    /// The suspended stacks 1 and 2, the unknown ids, the unbinds and the rest.
    pub stacks1: usize,
    pub stacks2: usize,
    pub unknowns: usize,
    pub unbinds: usize,
    pub version: usize,
    pub end: usize,
}

/// The Papyrus section.
#[derive(Debug, Clone)]
pub struct Papyrus {
    /// Body offset of the data (after the block's type and length).
    pub start: usize,
    pub len: usize,
    /// `(body offset, length)` of each string.
    pub strings: Vec<(u32, u16)>,
    pub scripts: Vec<ScriptDef>,
    pub instances: Vec<Instance>,
    pub references: Vec<RefElem>,
    pub arrays: Vec<ArrayElem>,
    pub threads: Vec<Thread>,
    pub messages: Vec<FnMessage>,
    pub stacks1: Vec<Stack>,
    pub stacks2: Vec<Stack>,
    pub unknown_ids: u32,
    pub unbinds: u32,
    pub sections: Sections,
    /// Two elements of one kind share an id (or two scripts a name): ReSaver would merge them
    /// on writing, so DXMod does not write such a save.
    pub duplicates: bool,
}

impl Papyrus {
    /// String `i` (lossy UTF-8).
    pub fn string<'b>(&self, body: &'b [u8], i: u32) -> Cow<'b, str> {
        match self.strings.get(i as usize) {
            Some(&(o, n)) => {
                let o = o as usize;
                String::from_utf8_lossy(&body[o..o + n as usize])
            }
            None => Cow::Borrowed(""),
        }
    }

    /// String `i` as raw bytes.
    pub fn string_bytes<'b>(&self, body: &'b [u8], i: u32) -> &'b [u8] {
        match self.strings.get(i as usize) {
            Some(&(o, n)) => &body[o as usize..o as usize + n as usize],
            None => &[],
        }
    }

    /// ReSaver `Script.isUndefined`: no parent and not one of the implicit scripts.
    pub fn script_undefined(&self, body: &[u8], s: &ScriptDef) -> bool {
        self.string_bytes(body, s.parent).is_empty() && !is_native(&self.string(body, s.name))
    }

    /// Suspended stacks of both lists.
    pub fn suspended_stacks(&self) -> usize {
        self.stacks1.len() + self.stacks2.len()
    }
}

/// One of [`NATIVE_SCRIPTS`] (case-insensitive).
pub fn is_native(name: &str) -> bool {
    NATIVE_SCRIPTS.iter().any(|n| n.eq_ignore_ascii_case(name))
}

struct P<'a> {
    c: Cur<'a>,
    strings: u32,
}

impl<'a> P<'a> {
    #[inline]
    fn tstr(&mut self) -> EssResult<u32> {
        let at = self.c.p;
        let i = self.c.i32()?;
        if i < 0 || i as u32 >= self.strings {
            return err(at, format!("неверный индекс строки {i} из {}", self.strings));
        }
        Ok(i as u32)
    }

    #[inline]
    fn eid64(&mut self) -> EssResult<u64> {
        self.c.u64()
    }

    /// ReSaver `Variable.read`.
    fn var(&mut self, depth: u32) -> EssResult<()> {
        let at = self.c.p;
        let t = self.c.u8()? as i8;
        match t {
            0 | 3 | 4 | 5 => self.c.skip(4),
            1 | 7 | 11 | 17 => {
                self.tstr()?;
                self.c.skip(8)
            }
            2 => self.tstr().map(|_| ()),
            6 => {
                if depth > 64 {
                    return err(at, "слишком глубокая вложенность Variant");
                }
                self.var(depth + 1)
            }
            12..=16 => self.c.skip(8),
            _ => err(at, format!("неверный тип переменной {t}")),
        }
    }

    fn vars(&mut self, n: usize) -> EssResult<()> {
        for _ in 0..n {
            self.var(0)?;
        }
        Ok(())
    }

    /// ReSaver `Type.read` for a variable type (`NULL`..`STRUCT`, `REF_ARRAY`..`STRUCT_ARRAY`).
    fn var_type(&mut self) -> EssResult<u8> {
        let at = self.c.p;
        let t = self.c.u8()? as i8;
        if !(0..=7).contains(&t) && !(11..=17).contains(&t) {
            return err(at, format!("неверный тип {t}"));
        }
        Ok(t as u8)
    }

    /// ReSaver `Parameter.read`; returns the integer value of an integer parameter.
    fn param(&mut self) -> EssResult<Option<i32>> {
        let at = self.c.p;
        match self.c.u8()? {
            0 => Ok(None),
            1 | 2 | 8 => self.tstr().map(|_| None),
            3 => Ok(Some(self.c.i32()?)),
            4 => self.c.skip(4).map(|_| None),
            5 => self.c.skip(1).map(|_| None),
            t => err(at, format!("неверный тип параметра {t}")),
        }
    }

    /// ReSaver `OpcodeData`; `true` = NOP.
    fn opcode(&mut self) -> EssResult<bool> {
        let at = self.c.p;
        let code = self.c.u8()? as i8;
        if code < 0 || code as usize >= OPCODE_ARGS.len() {
            return err(at, format!("неверный код операции {code}"));
        }
        let args = OPCODE_ARGS[code as usize];
        let fixed = if args < 0 { 1 - args } else { args } as usize;
        let mut last = None;
        for _ in 0..fixed {
            last = Some(self.param()?);
        }
        if args < 0 && fixed > 0 {
            let Some(Some(n)) = last else {
                return err(at, "у вызова нет числа аргументов");
            };
            for _ in 0..n.max(0) {
                self.param()?;
            }
        }
        Ok(code == 0)
    }

    /// ReSaver `FunctionMessageData`.
    fn message_data(&mut self) -> EssResult<MsgRef> {
        let flags = self.c.u8()?;
        let script = self.tstr()?;
        let event = self.tstr()?;
        self.var(0)?;
        let n = self.c.i32()?;
        self.vars(n.max(0) as usize)?;
        Ok(MsgRef {
            script,
            event,
            native: flags & 1 != 0,
        })
    }

    /// ReSaver `FragmentTask` (Skyrim).
    fn fragment(&mut self, kind: i8) -> EssResult<()> {
        if kind != 2 {
            let at = self.c.p;
            let n = self.c.i32()?;
            if n < 0 {
                return err(at, "неверная длина фрагмента");
            }
            let name = self.c.take(n as usize)?;
            match name {
                b"QuestStage" => self.c.skip(6)?,
                b"ScenePhaseResults" | b"SceneActionResults" => self.c.skip(7)?,
                b"SceneResults" => self.c.skip(3)?,
                b"TerminalRunResults" => {
                    self.c.skip(8)?;
                    self.tstr()?;
                }
                b"TopicInfo" => {}
                _ => {
                    return err(
                        at,
                        format!("неизвестный фрагмент {}", String::from_utf8_lossy(name)),
                    );
                }
            }
        }
        if kind == 2 || kind == 3 {
            self.var(0)?;
        }
        Ok(())
    }

    /// ReSaver `StackFrame`.
    fn frame(&mut self) -> EssResult<Frame> {
        let at = self.c.p;
        let var_count = self.c.i32()?;
        if !(0..=50_000).contains(&var_count) {
            return err(at, format!("неверное число переменных кадра {var_count}"));
        }
        let flag = self.c.u8()?;
        let fn_type = self.var_type()?;
        let script = self.tstr()?;
        let _base = self.tstr()?;
        let event = self.tstr()?;
        if flag & 1 == 0 && fn_type == 0 {
            self.tstr()?; // status
        }
        self.c.skip(2)?; // opcode version
        self.tstr()?; // return type
        self.tstr()?; // doc string
        self.c.skip(4)?; // user flags
        let fn_flags = self.c.u8()?;
        let params = self.c.u16()?;
        for _ in 0..params {
            self.tstr()?;
            self.tstr()?;
        }
        let locals = self.c.u16()?;
        for _ in 0..locals {
            self.tstr()?;
            self.tstr()?;
        }
        let ops = self.c.u16()?;
        let code0 = self.c.p;
        let mut all_nop = true;
        for _ in 0..ops {
            all_nop &= self.opcode()?;
        }
        let code1 = self.c.p;
        self.c.skip(4)?; // instruction pointer
        self.var(0)?; // owner
        self.vars(var_count as usize)?;
        let native = fn_flags & 2 != 0;
        Ok(Frame {
            script,
            event,
            native,
            code: (code0 as u32, code1 as u32),
            ops,
            zeroed: !native && ops > 0 && all_nop,
        })
    }

    /// ReSaver `ActiveScriptData`.
    fn thread_data(&mut self) -> EssResult<Vec<Frame>> {
        let at = self.c.p;
        let major = self.c.u8()? as i8;
        let minor = self.c.u8()? as i8;
        if major > 0 && !(1..=2).contains(&minor) {
            return err(at, format!("неверная версия потока {major}.{minor}"));
        }
        self.var(0)?;
        let flag = self.c.u8()?;
        self.c.skip(1)?;
        if flag & 1 != 0 {
            self.c.skip(4)?;
        }
        let u3 = self.c.u8()? as i8;
        if (1..=3).contains(&u3) {
            self.fragment(u3)?;
        }
        let at = self.c.p;
        let n = self.c.i32()?;
        if n < 0 {
            return err(at, format!("неверное число кадров {n}"));
        }
        let mut frames = Vec::with_capacity((n as usize).min(4096));
        for _ in 0..n {
            frames.push(self.frame()?);
        }
        if n > 0 {
            self.c.skip(1)?;
        }
        Ok(frames)
    }

    /// `(flag, data)` of an instance or reference (ReSaver `ScriptData` / `ReferenceData`).
    fn object_data(&mut self) -> EssResult<()> {
        let flag = self.c.u8()?;
        self.tstr()?;
        self.c.skip(4)?;
        if flag & 4 != 0 {
            self.c.skip(4)?;
        }
        let n = self.c.i32()?;
        self.vars(n.max(0) as usize)
    }

    fn count(&mut self, what: &str) -> EssResult<usize> {
        let at = self.c.p;
        let n = self.c.i32()?;
        if n < 0 || n as usize > self.c.d.len() {
            return err(at, format!("{what}: неверное число {n}"));
        }
        Ok(n as usize)
    }

    fn stacks(&mut self, what: &str) -> EssResult<Vec<Stack>> {
        let n = self.count(what)?;
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            let id = self.c.u32()?;
            let flag = self.c.u8()?;
            let msg = if flag != 0 {
                Some(self.message_data()?)
            } else {
                None
            };
            v.push(Stack { id, msg });
        }
        Ok(v)
    }
}

/// Parses the Papyrus block at `body[start..start + len]`.
pub(crate) fn parse(body: &[u8], start: usize, len: usize) -> EssResult<Papyrus> {
    let end = start + len;
    if end > body.len() {
        return err(start, "раздел Papyrus обрывается");
    }
    if len < 7 {
        return err(start, "раздел Papyrus пуст: Papyrus был перегружен при сохранении");
    }
    let d = &body[..end];
    let mut p = P {
        c: Cur::new(d, start),
        strings: 0,
    };
    let mut s = Sections::default();
    let mut duplicates = false;

    p.c.skip(2)?; // header
    let n = p.count("строки")?;
    let mut strings = Vec::with_capacity(n);
    for _ in 0..n {
        let b = p.c.wstring()?;
        strings.push(((p.c.p - b.len()) as u32, b.len() as u16));
    }
    p.strings = n as u32;

    s.scripts = p.c.p;
    let n = p.count("скрипты")?;
    let mut scripts = Vec::with_capacity(n);
    let mut seen_names: HashMap<u32, ()> = HashMap::with_capacity(n);
    for _ in 0..n {
        let s0 = p.c.p;
        let name = p.tstr()?;
        let parent = p.tstr()?;
        let members = p.count("члены скрипта")?;
        for _ in 0..members {
            p.tstr()?;
            p.tstr()?;
        }
        duplicates |= seen_names.insert(name, ()).is_some();
        scripts.push(ScriptDef {
            name,
            parent,
            span: (s0 as u32, p.c.p as u32),
        });
    }

    s.instances = p.c.p;
    let n = p.count("экземпляры")?;
    let mut instances = Vec::with_capacity(n);
    for _ in 0..n {
        let head = p.c.p as u32;
        let eid = p.eid64()?;
        let script = p.tstr()?;
        if !seen_names.contains_key(&script) {
            return err(head as usize, "экземпляр скрипта без определения скрипта");
        }
        p.c.skip(4)?;
        let r = p.c.take(3)?;
        let refid = (r[0] as u32) << 16 | (r[1] as u32) << 8 | r[2] as u32;
        p.c.skip(1)?;
        instances.push(Instance {
            eid,
            script,
            refid,
            head,
            data: (0, 0),
        });
    }

    s.references = p.c.p;
    let n = p.count("ссылки")?;
    let mut references = Vec::with_capacity(n);
    for _ in 0..n {
        let head = p.c.p as u32;
        let eid = p.eid64()?;
        let script = p.tstr()?;
        if !seen_names.contains_key(&script) {
            return err(head as usize, "ссылка без определения скрипта");
        }
        references.push(RefElem {
            eid,
            script,
            head,
            data: (0, 0),
        });
    }

    s.arrays = p.c.p;
    let n = p.count("массивы")?;
    let mut arrays = Vec::with_capacity(n);
    for _ in 0..n {
        let h0 = p.c.p;
        let eid = p.eid64()?;
        let at = p.c.p;
        let t = p.var_type()?;
        if t > 7 {
            return err(at, format!("неверный тип массива {t}"));
        }
        if t == 1 || t == 7 {
            p.tstr()?;
        }
        let len = p.c.u32()?;
        arrays.push(ArrayElem {
            eid,
            head: (h0 as u32, p.c.p as u32),
            data: (0, 0),
            len,
        });
    }

    p.c.skip(4)?; // runtime id
    let n = p.count("потоки")?;
    let mut threads = Vec::with_capacity(n);
    for _ in 0..n {
        let head = p.c.p as u32;
        let id = p.c.u32()?;
        p.c.skip(1)?;
        threads.push(Thread {
            id,
            head,
            data: (0, 0),
            frames: Vec::new(),
            suspended: false,
            has_message: false,
        });
    }

    s.instance_data = p.c.p;
    // Instance data: by id, any order.
    let mut by_id: HashMap<u64, usize> = HashMap::with_capacity(instances.len());
    for (i, x) in instances.iter().enumerate() {
        duplicates |= by_id.insert(x.eid, i).is_some();
    }
    for _ in 0..instances.len() {
        let d0 = p.c.p;
        let eid = p.eid64()?;
        let Some(&i) = by_id.get(&eid) else {
            return err(d0, "данные экземпляра без экземпляра");
        };
        p.object_data()?;
        if instances[i].data.1 != 0 {
            return err(d0, "данные экземпляра повторяются");
        }
        instances[i].data = (d0 as u32, p.c.p as u32);
    }
    let mut by_id: HashMap<u64, usize> = HashMap::with_capacity(references.len());
    for (i, x) in references.iter().enumerate() {
        duplicates |= by_id.insert(x.eid, i).is_some();
    }
    for _ in 0..references.len() {
        let d0 = p.c.p;
        let eid = p.eid64()?;
        let Some(&i) = by_id.get(&eid) else {
            return err(d0, "данные ссылки без ссылки");
        };
        p.object_data()?;
        if references[i].data.1 != 0 {
            return err(d0, "данные ссылки повторяются");
        }
        references[i].data = (d0 as u32, p.c.p as u32);
    }
    let mut by_id: HashMap<u64, usize> = HashMap::with_capacity(arrays.len());
    for (i, x) in arrays.iter().enumerate() {
        duplicates |= by_id.insert(x.eid, i).is_some();
    }
    for _ in 0..arrays.len() {
        let d0 = p.c.p;
        let eid = p.eid64()?;
        let Some(&i) = by_id.get(&eid) else {
            return err(d0, "данные массива без массива");
        };
        p.vars(arrays[i].len as usize)?;
        if arrays[i].data.1 != 0 {
            return err(d0, "данные массива повторяются");
        }
        arrays[i].data = (d0 as u32, p.c.p as u32);
    }
    let mut by_id: HashMap<u32, usize> = HashMap::with_capacity(threads.len());
    for (i, x) in threads.iter().enumerate() {
        duplicates |= by_id.insert(x.id, i).is_some();
    }
    for _ in 0..threads.len() {
        let d0 = p.c.p;
        let id = p.c.u32()?;
        let Some(&i) = by_id.get(&id) else {
            return err(d0, "данные потока без потока");
        };
        let frames = p.thread_data()?;
        if threads[i].data.1 != 0 {
            return err(d0, "данные потока повторяются");
        }
        threads[i].data = (d0 as u32, p.c.p as u32);
        threads[i].frames = frames;
    }

    s.messages = p.c.p;
    let n = p.count("сообщения функций")?;
    let mut messages = Vec::with_capacity(n);
    for _ in 0..n {
        let flag = p.c.u8()? as i8;
        let id = if flag <= 2 { Some(p.c.u32()?) } else { None };
        let flags = p.c.u8()?;
        let msg = if flags != 0 {
            Some(p.message_data()?)
        } else {
            None
        };
        messages.push(FnMessage { id, msg });
    }
    s.stacks1 = p.c.p;
    let stacks1 = p.stacks("приостановленные стеки 1")?;
    s.stacks2 = p.c.p;
    let stacks2 = p.stacks("приостановленные стеки 2")?;
    s.unknowns = p.c.p;
    let unk1 = p.c.u32()?;
    if unk1 != 0 {
        p.c.skip(4)?;
    }
    let unknown_ids = p.count("неизвестные id")?;
    p.c.skip(8 * unknown_ids)?;
    s.unbinds = p.c.p;
    let unbinds = p.count("отвязки")?;
    p.c.skip(12 * unbinds)?;
    s.version = p.c.p;
    p.c.skip(2)?;
    s.end = end;

    let mut sids: HashMap<u32, ()> = HashMap::new();
    for st in stacks1.iter() {
        duplicates |= sids.insert(st.id, ()).is_some();
    }
    let mut sids2: HashMap<u32, ()> = HashMap::new();
    for st in stacks2.iter() {
        duplicates |= sids2.insert(st.id, ()).is_some();
    }
    for t in threads.iter_mut() {
        t.suspended = sids.contains_key(&t.id) || sids2.contains_key(&t.id);
    }
    let mids: HashMap<u32, ()> = messages.iter().filter_map(|m| m.id).map(|i| (i, ())).collect();
    for t in threads.iter_mut() {
        t.has_message = mids.contains_key(&t.id);
    }

    Ok(Papyrus {
        start,
        len,
        strings,
        scripts,
        instances,
        references,
        arrays,
        threads,
        messages,
        stacks1,
        stacks2,
        unknown_ids: unknown_ids as u32,
        unbinds: unbinds as u32,
        sections: s,
        duplicates,
    })
}
