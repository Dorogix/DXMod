//! Compiled Papyrus scripts (`.pex`): which script types a script refers to.
//!
//! Format (Skyrim: big-endian; Fallout 4's little-endian files are read too; every
//! "string" below is an index into the string table):
//!
//! ```text
//! u32 magic 0xFA57C0DE | u8 major | u8 minor | u16 game | u64 compile time
//! wstring source | wstring user | wstring machine           (wstring = u16 length + bytes)
//! u16 count, count x wstring                                 string table
//! u8 has debug info; if set: u64 time, u16 count, count x {
//!     u16 object, u16 state, u16 function, u8 type, u16 n, n x u16 line }
//! u16 count, count x { u16 name, u8 flag index }             user flags
//! u16 count, count x object:
//!     u16 name, u32 size, u16 parent class, u16 doc, u32 user flags, u16 auto state
//!     u16 count, variables  { u16 name, u16 type, u32 user flags, value }
//!     u16 count, properties { u16 name, u16 type, u16 doc, u32 user flags, u8 flags,
//!                             flags&4: u16 auto var; flags&5==1: function; flags&6==2: function }
//!     u16 count, states     { u16 name, u16 count, count x { u16 name, function } }
//! function: u16 return type, u16 doc, u32 user flags, u8 flags,
//!           u16 count, params { u16 name, u16 type }, u16 count, locals { u16 name, u16 type },
//!           u16 count, instructions { u8 opcode, fixed args, [variadic: value count + values] }
//! value: u8 type: 0 none, 1 identifier u16, 2 string u16, 3 int u32, 4 float u32, 5 bool u8
//! ```
//!
//! Referenced types are the parent class, the types of variables, properties, parameters,
//! locals and return values (`Foo[]` counts as `Foo`), and the class of every static call
//! (`callstatic`, opcode 0x19, first argument). Names of variables, properties and string
//! literals are never taken as types, so a property called `MCM` is not a reference to MCM
//! Helper's `MCM` script.

/// What a script refers to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PexInfo {
    /// The script's own object name(s).
    pub objects: Vec<String>,
    /// Referenced script types (original case, without `[]`, deduplicated, builtin types
    /// and the script itself excluded).
    pub types: Vec<String>,
    /// String literals used by the code (deduplicated): `"SexLab.esm"` passed to
    /// `Game.GetModByName`, `"DbSkseFunctions"` passed to `SKSE.GetPluginVersion`...
    pub literals: Vec<String>,
    /// Objects that declare `Native` functions (function flag `0x02`): their code lives in the
    /// game or an SKSE plugin DLL, which registers it under the object name.
    pub natives: Vec<NativeObject>,
    /// Compile time from the header (seconds since 1970, as the compiler wrote it).
    pub compiled: u64,
    /// Functions the script's code calls (`callmethod`, `callparent`, `callstatic`; original
    /// case, deduplicated): a call site, not a declaration.
    pub calls: Vec<String>,
    /// Of them: those called from a non-`Global` function or a property (code that has a
    /// `self`); a `Global` helper acts on whatever object its caller hands it.
    pub member_calls: Vec<String>,
    /// Functions the script defines or declares itself (every state; `Native` ones included).
    pub defined: Vec<String>,
    /// [`parse_code`] only: the `callstatic`s of non-`Global` code as (class, function) — how a
    /// member function calls a `Global` function (its own script's too: the compiler names the
    /// class). Deduplicated, case-insensitive.
    pub member_static_calls: Vec<(String, String)>,
    /// [`parse_code`] only: (`Global` function of the script, function its code calls).
    pub global_calls: Vec<(String, String)>,
}

impl PexInfo {
    /// The script's code calls `name` (case-insensitive).
    pub fn calls(&self, name: &str) -> bool {
        self.calls.iter().any(|c| c.eq_ignore_ascii_case(name))
    }

    /// A non-`Global` function (or a property) of the script calls `name` (case-insensitive).
    pub fn member_calls(&self, name: &str) -> bool {
        self.member_calls.iter().any(|c| c.eq_ignore_ascii_case(name))
    }

    /// The script defines or declares a function `name` (case-insensitive).
    pub fn defines(&self, name: &str) -> bool {
        self.defined.iter().any(|c| c.eq_ignore_ascii_case(name))
    }
}

/// An object with `Native` functions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeObject {
    pub name: String,
    /// `Native` functions (methods and property accessors).
    pub natives: usize,
    /// Of them `Global` (flag `0x01`): the shape of a DLL's API script (`PO3_SKSEFunctions`,
    /// `StorageUtil`, `JMap`...).
    pub global_natives: usize,
    /// All functions of the object's states.
    pub functions: usize,
    /// Names of the first native functions (for messages).
    pub names: Vec<String>,
}

impl NativeObject {
    /// Looks like the Papyrus side of a DLL: at least half of its functions are global
    /// natives. Scripts that re-declare a game function as `native` by mistake, or alias /
    /// quest scripts with one native event, do not.
    pub fn is_dll_api(&self) -> bool {
        self.global_natives > 0 && self.global_natives * 2 >= self.functions.max(1)
    }
}

/// Why a file could not be read completely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PexError {
    /// Not a `.pex` file (bad magic) or cut before the string table ends.
    NotPex,
    /// The string table was read but the rest is malformed: `strings` holds it.
    Body { strings: Vec<String> },
}

struct Reader<'a> {
    d: &'a [u8],
    i: usize,
    be: bool,
}

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.d.get(self.i..self.i.checked_add(n)?)?;
        self.i += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.bytes(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        let b = self.bytes(2)?;
        let a = [b[0], b[1]];
        Some(if self.be {
            u16::from_be_bytes(a)
        } else {
            u16::from_le_bytes(a)
        })
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.bytes(4)?;
        let a = [b[0], b[1], b[2], b[3]];
        Some(if self.be {
            u32::from_be_bytes(a)
        } else {
            u32::from_le_bytes(a)
        })
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.bytes(n).map(|_| ())
    }
    fn wstring(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        Some(String::from_utf8_lossy(self.bytes(n)?).into_owned())
    }
}

/// Number of fixed arguments of each Skyrim opcode, and whether a variadic list follows.
fn opcode_args(op: u8) -> Option<(usize, bool)> {
    Some(match op {
        0x00 => (0, false),        // nop
        0x01..=0x09 => (3, false), // iadd .. imod
        0x0A..=0x0E => (2, false), // not, ineg, fneg, assign, cast
        0x0F..=0x13 => (3, false), // cmp_*
        0x14 => (1, false),        // jmp
        0x15 | 0x16 => (2, false), // jmpt, jmpf
        0x17 => (3, true),         // callmethod
        0x18 => (2, true),         // callparent
        0x19 => (3, true),         // callstatic
        0x1A => (1, false),        // return
        0x1B..=0x1D => (3, false), // strcat, propget, propset
        0x1E | 0x1F => (2, false), // array_create, array_length
        0x20 | 0x21 => (3, false), // array_get/setelement
        0x22 | 0x23 => (4, false), // array_(r)findelement
        _ => return None,
    })
}

/// An instruction argument.
enum Value {
    Ident(u16),
    Str(u16),
    Other,
    Int(u32),
}

fn value(r: &mut Reader) -> Option<Value> {
    Some(match r.u8()? {
        0 => Value::Other,
        1 => Value::Ident(r.u16()?),
        2 => Value::Str(r.u16()?),
        3 => Value::Int(r.u32()?),
        4 => {
            r.u32()?;
            Value::Other
        }
        5 => {
            r.u8()?;
            Value::Other
        }
        _ => return None,
    })
}

/// A call site of the code.
struct RawCall {
    /// The called function.
    name: u16,
    /// The caller is a `Global` function.
    global: bool,
    /// The calling function (`None`: a property accessor).
    from: Option<u16>,
    /// The class of a `callstatic`.
    class: Option<u16>,
}

/// Reads one function (`from`: its name, `None` for a property accessor); returns its flags
/// (`0x01` global, `0x02` native). `calls` gets every function its code calls
/// (`callmethod` / `callparent`: first argument, `callstatic`: second, with the class).
fn function(
    r: &mut Reader,
    types: &mut Vec<u16>,
    literals: &mut Vec<u16>,
    calls: &mut Vec<RawCall>,
    from: Option<u16>,
) -> Option<u8> {
    types.push(r.u16()?); // return type
    r.u16()?; // doc
    r.u32()?; // user flags
    let flags = r.u8()?;
    let global = flags & 0x01 != 0;
    let params = r.u16()?;
    for _ in 0..params {
        r.u16()?;
        types.push(r.u16()?);
    }
    let locals = r.u16()?;
    for _ in 0..locals {
        r.u16()?;
        types.push(r.u16()?);
    }
    let n = r.u16()?;
    for _ in 0..n {
        let op = r.u8()?;
        let (fixed, variadic) = opcode_args(op)?;
        let mut class = None;
        for k in 0..fixed {
            let call = |name: u16, class: Option<u16>| RawCall { name, global, from, class };
            match value(r)? {
                // callstatic: first argument is the class name.
                Value::Ident(ix) if op == 0x19 && k == 0 => {
                    types.push(ix);
                    class = Some(ix);
                }
                // The called function's name.
                Value::Ident(ix) if (op == 0x17 || op == 0x18) && k == 0 => calls.push(call(ix, None)),
                Value::Ident(ix) if op == 0x19 && k == 1 => calls.push(call(ix, class)),
                Value::Str(ix) => literals.push(ix),
                _ => {}
            }
        }
        if variadic {
            let Value::Int(extra) = value(r)? else {
                return None;
            };
            for _ in 0..extra {
                if let Value::Str(ix) = value(r)? {
                    literals.push(ix);
                }
            }
        }
    }
    Some(flags)
}

/// Parses a `.pex` file (each object's size field must match its data).
pub fn parse(data: &[u8]) -> Result<PexInfo, PexError> {
    parse_with(data, true)
}

/// [`parse`] for the code of scripts, also of those whose compiler writes another value in the
/// objects' size field (seen on CI-built scripts: QuickLoot IE's): the size is not checked, the
/// walk must end exactly at the end of the file instead. Fills the call details too
/// (`member_static_calls`, `global_calls`).
pub fn parse_code(data: &[u8]) -> Result<PexInfo, PexError> {
    parse_with(data, false)
}

/// `strict_size`: [`parse`] (the size fields checked, no call details); else [`parse_code`].
fn parse_with(data: &[u8], strict_size: bool) -> Result<PexInfo, PexError> {
    let be = match data.get(0..4) {
        Some([0xFA, 0x57, 0xC0, 0xDE]) => true,
        Some([0xDE, 0xC0, 0x57, 0xFA]) => false,
        _ => return Err(PexError::NotPex),
    };
    let mut r = Reader { d: data, i: 4, be };
    let compiled = data
        .get(8..16)
        .map(|b| {
            let a: [u8; 8] = b.try_into().unwrap_or([0; 8]);
            if be {
                u64::from_be_bytes(a)
            } else {
                u64::from_le_bytes(a)
            }
        })
        .unwrap_or(0);
    let strings = (|| {
        r.skip(2 + 2 + 8)?;
        for _ in 0..3 {
            r.wstring()?;
        }
        let n = r.u16()?;
        (0..n).map(|_| r.wstring()).collect::<Option<Vec<String>>>()
    })()
    .ok_or(PexError::NotPex)?;

    let mut objects: Vec<u16> = Vec::new();
    let mut native_counts: Vec<NativeObject> = Vec::new();
    let mut type_ix: Vec<u16> = Vec::new();
    let mut lit_ix: Vec<u16> = Vec::new();
    let mut call_ix: Vec<RawCall> = Vec::new();
    let mut def_ix: Vec<u16> = Vec::new();
    let body = (|| -> Option<()> {
        if r.u8()? != 0 {
            r.skip(8)?;
            let n = r.u16()?;
            for _ in 0..n {
                r.skip(2 + 2 + 2 + 1)?;
                let lines = r.u16()? as usize;
                r.skip(lines * 2)?;
            }
        }
        let flags = r.u16()?;
        r.skip(flags as usize * 3)?;
        let n_obj = r.u16()?;
        for _ in 0..n_obj {
            objects.push(r.u16()?);
            let mut no = NativeObject::default();
            let size_at = r.i;
            let size = r.u32()? as usize;
            type_ix.push(r.u16()?); // parent class
            r.u16()?; // doc
            r.u32()?; // user flags
            r.u16()?; // auto state
            let vars = r.u16()?;
            for _ in 0..vars {
                r.u16()?;
                type_ix.push(r.u16()?);
                r.u32()?;
                value(&mut r)?;
            }
            let props = r.u16()?;
            for _ in 0..props {
                r.u16()?;
                type_ix.push(r.u16()?);
                r.u16()?;
                r.u32()?;
                let flags = r.u8()?;
                if flags & 4 != 0 {
                    r.u16()?;
                }
                if flags & 5 == 1
                    && function(&mut r, &mut type_ix, &mut lit_ix, &mut call_ix, None)? & 0x02 != 0
                {
                    no.natives += 1;
                }
                if flags & 6 == 2
                    && function(&mut r, &mut type_ix, &mut lit_ix, &mut call_ix, None)? & 0x02 != 0
                {
                    no.natives += 1;
                }
            }
            let states = r.u16()?;
            for _ in 0..states {
                r.u16()?;
                let fns = r.u16()?;
                for _ in 0..fns {
                    let name = r.u16()?;
                    def_ix.push(name);
                    let f = function(&mut r, &mut type_ix, &mut lit_ix, &mut call_ix, Some(name))?;
                    no.functions += 1;
                    if f & 0x02 != 0 {
                        no.natives += 1;
                        if f & 0x01 != 0 {
                            no.global_natives += 1;
                        }
                        if no.names.len() < 8 {
                            no.names
                                .push(strings.get(name as usize).cloned().unwrap_or_default());
                        }
                    }
                }
            }
            native_counts.push(no);
            // The size field counts itself and the object data: a cross-check.
            if strict_size && size != 0 && size_at + size != r.i {
                return None;
            }
        }
        // Without the size check: nothing may be left over.
        if !strict_size && r.i != data.len() {
            return None;
        }
        Some(())
    })();
    if body.is_none() {
        return Err(PexError::Body { strings });
    }

    let get = |ix: u16| strings.get(ix as usize).map(String::as_str);
    let natives: Vec<NativeObject> = objects
        .iter()
        .zip(native_counts)
        .filter(|(_, n)| n.natives > 0)
        .filter_map(|(&i, mut n)| {
            n.name = get(i)?.to_owned();
            Some(n)
        })
        .collect();
    let objects: Vec<String> = objects
        .iter()
        .filter_map(|&i| get(i))
        .map(str::to_owned)
        .collect();
    let mut types: Vec<String> = Vec::new();
    for &ix in &type_ix {
        let Some(t) = get(ix) else { continue };
        let t = t.strip_suffix("[]").unwrap_or(t);
        if t.is_empty()
            || is_builtin(t)
            || objects.iter().any(|o| o.eq_ignore_ascii_case(t))
            || types.iter().any(|x| x.eq_ignore_ascii_case(t))
        {
            continue;
        }
        types.push(t.to_owned());
    }
    let mut literals: Vec<String> = Vec::new();
    for &ix in &lit_ix {
        if let Some(l) = get(ix)
            && !l.is_empty()
            && !literals.iter().any(|x| x == l)
        {
            literals.push(l.to_owned());
        }
    }
    let names = |ix: &[u16]| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for &i in ix {
            if let Some(n) = get(i)
                && !n.is_empty()
                && !out.iter().any(|x| x.eq_ignore_ascii_case(n))
            {
                out.push(n.to_owned());
            }
        }
        out
    };
    let all: Vec<u16> = call_ix.iter().map(|c| c.name).collect();
    let member: Vec<u16> = call_ix.iter().filter(|c| !c.global).map(|c| c.name).collect();
    let calls = names(&all);
    let member_calls = names(&member);
    let defined = names(&def_ix);
    // Call details (parse_code only): pairs of names, deduplicated case-insensitively.
    let pairs = |it: &mut dyn Iterator<Item = (u16, u16)>| -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for (a, b) in it {
            let (Some(a), Some(b)) = (get(a), get(b)) else { continue };
            if a.is_empty()
                || b.is_empty()
                || out.iter().any(|(x, y)| x.eq_ignore_ascii_case(a) && y.eq_ignore_ascii_case(b))
            {
                continue;
            }
            out.push((a.to_owned(), b.to_owned()));
        }
        out
    };
    let (member_static_calls, global_calls) = if strict_size {
        (Vec::new(), Vec::new())
    } else {
        (
            pairs(&mut call_ix.iter().filter(|c| !c.global).filter_map(|c| Some((c.class?, c.name)))),
            pairs(&mut call_ix.iter().filter(|c| c.global).filter_map(|c| Some((c.from?, c.name)))),
        )
    };
    Ok(PexInfo {
        objects,
        types,
        literals,
        natives,
        compiled,
        calls,
        member_calls,
        defined,
        member_static_calls,
        global_calls,
    })
}

fn is_builtin(t: &str) -> bool {
    [
        "none", "int", "float", "bool", "string", "var", "self", "parent",
    ]
    .iter()
    .any(|b| t.eq_ignore_ascii_case(b))
}

/// Test helper: writes a minimal big-endian `.pex` with one object.
#[cfg(test)]
pub(crate) mod build {
    /// `vars`/`props`: (name, type); `calls`: static calls (class, function) made from one
    /// function `OnInit` that also has one local per `locals` (name, type).
    pub fn pex(
        name: &str,
        parent: &str,
        vars: &[(&str, &str)],
        props: &[(&str, &str)],
        locals: &[(&str, &str)],
        calls: &[(&str, &str)],
        literals: &[&str],
    ) -> Vec<u8> {
        let mut strings: Vec<String> = Vec::new();
        let mut ix = |s: &str| -> u16 {
            if let Some(p) = strings.iter().position(|x| x == s) {
                return p as u16;
            }
            strings.push(s.to_owned());
            (strings.len() - 1) as u16
        };
        let w16 = |o: &mut Vec<u8>, v: u16| o.extend_from_slice(&v.to_be_bytes());
        let w32 = |o: &mut Vec<u8>, v: u32| o.extend_from_slice(&v.to_be_bytes());

        let name_i = ix(name);
        let parent_i = ix(parent);
        let empty = ix("");
        let none = ix("None");
        let state_name = ix("");
        let fn_name = ix("OnInit");
        let var_ix: Vec<(u16, u16)> = vars.iter().map(|(n, t)| (ix(n), ix(t))).collect();
        let prop_ix: Vec<(u16, u16, u16)> = props
            .iter()
            .map(|(n, t)| (ix(n), ix(t), ix(&format!("::{n}_var"))))
            .collect();
        let local_ix: Vec<(u16, u16)> = locals.iter().map(|(n, t)| (ix(n), ix(t))).collect();
        let call_ix: Vec<(u16, u16)> = calls.iter().map(|(c, f)| (ix(c), ix(f))).collect();
        let temp = ix("::temp0");
        let lit_ix: Vec<u16> = literals.iter().map(|l| ix(l)).collect();

        // Object body (after the size field).
        let mut obj = Vec::new();
        w16(&mut obj, parent_i);
        w16(&mut obj, empty);
        w32(&mut obj, 0);
        w16(&mut obj, empty);
        w16(&mut obj, var_ix.len() as u16);
        for (n, t) in &var_ix {
            w16(&mut obj, *n);
            w16(&mut obj, *t);
            w32(&mut obj, 0);
            obj.push(0);
        }
        w16(&mut obj, prop_ix.len() as u16);
        for (n, t, v) in &prop_ix {
            w16(&mut obj, *n);
            w16(&mut obj, *t);
            w16(&mut obj, empty);
            w32(&mut obj, 0);
            obj.push(7); // read | write | auto
            w16(&mut obj, *v);
        }
        w16(&mut obj, 1); // states
        w16(&mut obj, state_name);
        w16(&mut obj, 1); // functions
        w16(&mut obj, fn_name);
        w16(&mut obj, none); // return type
        w16(&mut obj, empty);
        w32(&mut obj, 0);
        obj.push(0);
        w16(&mut obj, 0); // params
        w16(&mut obj, local_ix.len() as u16);
        for (n, t) in &local_ix {
            w16(&mut obj, *n);
            w16(&mut obj, *t);
        }
        w16(&mut obj, (call_ix.len() + lit_ix.len()) as u16);
        for (c, f) in &call_ix {
            obj.push(0x19);
            obj.push(1);
            w16(&mut obj, *c);
            obj.push(1);
            w16(&mut obj, *f);
            obj.push(1);
            w16(&mut obj, temp);
            obj.push(3);
            w32(&mut obj, 1); // one extra argument
            obj.push(3);
            w32(&mut obj, 5);
        }
        for l in &lit_ix {
            obj.push(0x0D); // assign temp, "literal"
            obj.push(1);
            w16(&mut obj, temp);
            obj.push(2);
            w16(&mut obj, *l);
        }

        let mut out = Vec::new();
        out.extend_from_slice(&[0xFA, 0x57, 0xC0, 0xDE, 3, 2]);
        w16(&mut out, 1);
        out.extend_from_slice(&0u64.to_be_bytes());
        for s in ["test.psc", "user", "machine"] {
            w16(&mut out, s.len() as u16);
            out.extend_from_slice(s.as_bytes());
        }
        w16(&mut out, strings.len() as u16);
        for s in &strings {
            w16(&mut out, s.len() as u16);
            out.extend_from_slice(s.as_bytes());
        }
        out.push(0); // no debug info
        w16(&mut out, 0); // user flags
        w16(&mut out, 1); // objects
        w16(&mut out, name_i);
        w32(&mut out, (obj.len() + 4) as u32);
        out.extend_from_slice(&obj);
        out
    }
}

/// Function flags for [`write_minimal`]: a plain function, a global native (a DLL's API) and
/// a member native.
pub const PLAIN: u8 = 0x00;
pub const GLOBAL_NATIVE: u8 = 0x03;
pub const MEMBER_NATIVE: u8 = 0x02;

/// Writes a minimal big-endian `.pex`: object `name` extending `parent`, one state with the
/// given functions (`(name, flags)`, see [`GLOBAL_NATIVE`]; natives have no code), compiled
/// at `compiled`. Public for the tests of other crates (DXMod's preflight fixtures).
pub fn write_minimal(name: &str, parent: &str, functions: &[(&str, u8)], compiled: u64) -> Vec<u8> {
    let with: Vec<(&str, u8, &[&str])> = functions.iter().map(|(f, n)| (*f, *n, &[][..])).collect();
    write_with_calls(name, parent, &with, compiled)
}

/// [`write_minimal`] whose functions call others: `(name, flags, called)`, each called function
/// a `callmethod <name> self ::NoneVar` without arguments in the caller's code; `Class.Name` is a
/// `callstatic Class Name ::NoneVar` (a `Global` function's call).
pub fn write_with_calls(
    name: &str,
    parent: &str,
    functions: &[(&str, u8, &[&str])],
    compiled: u64,
) -> Vec<u8> {
    let mut strings: Vec<String> = Vec::new();
    let mut ix = |s: &str| -> u16 {
        if let Some(p) = strings.iter().position(|x| x == s) {
            return p as u16;
        }
        strings.push(s.to_owned());
        (strings.len() - 1) as u16
    };
    let name_i = ix(name);
    let parent_i = ix(parent);
    let empty = ix("");
    let none = ix("None");
    let fn_ix: Vec<(u16, u8)> = functions.iter().map(|(f, n, _)| (ix(f), *n)).collect();
    // Only scripts with calls get the strings of a call (the bytes of `write_minimal` stay).
    let any_call = functions.iter().any(|(_, _, c)| !c.is_empty());
    let (self_i, nonevar) = if any_call { (ix("self"), ix("::NoneVar")) } else { (0, 0) };
    // (class of a callstatic, function) per call.
    let call_ix: Vec<Vec<(Option<u16>, u16)>> = functions
        .iter()
        .map(|(_, _, c)| {
            c.iter()
                .map(|x| match x.split_once('.') {
                    Some((class, f)) => (Some(ix(class)), ix(f)),
                    None => (None, ix(x)),
                })
                .collect()
        })
        .collect();
    let w16 = |o: &mut Vec<u8>, v: u16| o.extend_from_slice(&v.to_be_bytes());
    let w32 = |o: &mut Vec<u8>, v: u32| o.extend_from_slice(&v.to_be_bytes());
    let mut obj = Vec::new();
    w16(&mut obj, parent_i);
    w16(&mut obj, empty);
    w32(&mut obj, 0);
    w16(&mut obj, empty);
    w16(&mut obj, 0); // variables
    w16(&mut obj, 0); // properties
    w16(&mut obj, 1); // states
    w16(&mut obj, empty);
    w16(&mut obj, fn_ix.len() as u16);
    for ((f, flags), calls) in fn_ix.iter().zip(&call_ix) {
        w16(&mut obj, *f);
        w16(&mut obj, none); // return type
        w16(&mut obj, empty); // doc
        w32(&mut obj, 0); // user flags
        obj.push(*flags);
        w16(&mut obj, 0); // params
        w16(&mut obj, 0); // locals
        w16(&mut obj, calls.len() as u16); // instructions
        for (class, c) in calls {
            // callmethod <c> self ::NoneVar / callstatic <class> <c> ::NoneVar, no arguments.
            obj.push(if class.is_some() { 0x19 } else { 0x17 });
            match class {
                Some(k) => {
                    obj.push(1);
                    w16(&mut obj, *k);
                    obj.push(1);
                    w16(&mut obj, *c);
                }
                None => {
                    obj.push(1);
                    w16(&mut obj, *c);
                    obj.push(1);
                    w16(&mut obj, self_i);
                }
            }
            obj.push(1);
            w16(&mut obj, nonevar);
            obj.push(3);
            w32(&mut obj, 0);
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(&[0xFA, 0x57, 0xC0, 0xDE, 3, 2]);
    w16(&mut out, 1);
    out.extend_from_slice(&compiled.to_be_bytes());
    for s in ["test.psc", "user", "machine"] {
        w16(&mut out, s.len() as u16);
        out.extend_from_slice(s.as_bytes());
    }
    w16(&mut out, strings.len() as u16);
    for s in &strings {
        w16(&mut out, s.len() as u16);
        out.extend_from_slice(s.as_bytes());
    }
    out.push(0); // no debug info
    w16(&mut out, 0); // user flags
    w16(&mut out, 1); // objects
    w16(&mut out, name_i);
    w32(&mut out, (obj.len() + 4) as u32);
    out.extend_from_slice(&obj);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Call sites (`callmethod`, `callstatic`) versus functions a script defines or declares.
    #[test]
    fn calls_and_definitions() {
        let caller = write_with_calls(
            "MyConfig",
            "SKI_ConfigBase",
            &[("OnPageReset", PLAIN, &["AddKeyMapOptionST", "RegisterForKey"][..]), ("OnInit", PLAIN, &[][..])],
            1,
        );
        let info = parse(&caller).unwrap();
        assert!(info.calls("addkeymapoptionst") && info.calls("RegisterForKey"), "{:?}", info.calls);
        assert!(info.member_calls("RegisterForKey"));
        // From a Global function: a call, not a member call.
        let helper = write_with_calls("Utils", "", &[("RegisterAll", 0x01, &["RegisterForKey"][..])], 1);
        let info_h = parse(&helper).unwrap();
        assert!(info_h.calls("RegisterForKey") && !info_h.member_calls("RegisterForKey"));
        assert!(info.defines("OnPageReset") && info.defines("oninit") && !info.defines("RegisterForKey"));
        // Call details (`parse_code` only): a member function's `callstatic` of a Global function
        // (class and name), and what a Global function calls.
        let mixed = write_with_calls(
            "MyQuest",
            "Quest",
            &[
                ("OnInit", PLAIN, &["MyUtil.RegisterAll", "RegisterForKey", "myutil.registerall"][..]),
                ("Helper", 0x01, &["RegisterForKey", "MyUtil.Other"][..]),
            ],
            1,
        );
        let d = parse_code(&mixed).unwrap();
        assert_eq!(d.member_static_calls, vec![("MyUtil".to_string(), "RegisterAll".to_string())]);
        assert_eq!(d.global_calls, vec![("Helper".to_string(), "RegisterForKey".to_string()), ("Helper".into(), "Other".into())]);
        assert!(d.calls("RegisterAll") && d.types.iter().any(|t| t == "MyUtil"), "{d:?}");
        let p = parse(&mixed).unwrap();
        assert!(p.member_static_calls.is_empty() && p.global_calls.is_empty() && p.calls("RegisterAll"));
        // SKSE's Form.pex: RegisterForKey declared native, never called.
        let decl = write_minimal("Form", "", &[("RegisterForKey", MEMBER_NATIVE), ("UnregisterForKey", MEMBER_NATIVE)], 1);
        let info = parse(&decl).unwrap();
        assert!(info.defines("RegisterForKey") && !info.calls("RegisterForKey") && info.calls.is_empty());
        // A static call: the function, not the class.
        let st = build::pex("A", "Quest", &[], &[], &[], &[("JMap", "setInt")], &[]);
        let info = parse(&st).unwrap();
        assert!(info.calls("setInt") && !info.calls("JMap"));
        // A compiler that writes another object size (QuickLoot IE's CI build): `parse` refuses
        // the body, `parse_code` reads it when the walk ends exactly at the end of the file.
        let mut odd = caller.clone();
        let at = (0..odd.len().saturating_sub(4))
            .rev()
            .find(|&p| u32::from_be_bytes([odd[p], odd[p + 1], odd[p + 2], odd[p + 3]]) as usize + p == odd.len())
            .expect("the size field");
        odd[at..at + 4].copy_from_slice(&0xA66A_0000u32.to_be_bytes());
        assert!(matches!(parse(&odd), Err(PexError::Body { .. })));
        assert!(parse_code(&odd).unwrap().calls("RegisterForKey"));
        let mut tail = odd.clone();
        tail.push(0);
        assert!(parse_code(&tail).is_err(), "bytes left over");
        assert!(parse_code(&caller).unwrap().calls("AddKeyMapOptionST"), "a normal file too");
        // write_minimal's bytes did not change with the call writer.
        assert_eq!(write_minimal("X", "Quest", &[("F", PLAIN)], 3), write_with_calls("X", "Quest", &[("F", PLAIN, &[][..])], 3));
    }

    #[test]
    fn natives_and_compile_time() {
        let data = write_minimal(
            "SLACK_Util",
            "Quest",
            &[
                ("Accelerate", GLOBAL_NATIVE),
                ("OnInit", PLAIN),
                ("Flush", GLOBAL_NATIVE),
            ],
            1_762_000_000,
        );
        let info = parse(&data).unwrap();
        assert_eq!(info.natives.len(), 1);
        let n = &info.natives[0];
        assert_eq!(
            (n.name.as_str(), n.natives, n.global_natives, n.functions),
            ("SLACK_Util", 2, 2, 3)
        );
        assert_eq!(n.names, ["Accelerate", "Flush"]);
        assert!(n.is_dll_api());
        assert_eq!(info.compiled, 1_762_000_000);
        // One member native among plain functions (an alias script re-declaring a game
        // function): not a DLL's API.
        let alias = write_minimal(
            "HD1DeathDenied1",
            "ReferenceAlias",
            &[
                ("OnDying", PLAIN),
                ("OnHit", PLAIN),
                ("SetEssential", MEMBER_NATIVE),
            ],
            1,
        );
        let info = parse(&alias).unwrap();
        assert_eq!(info.natives[0].natives, 1);
        assert!(!info.natives[0].is_dll_api());
        let plain = write_minimal("Plain", "Quest", &[("OnInit", PLAIN)], 5);
        assert!(parse(&plain).unwrap().natives.is_empty());
        // The older builder (no natives) still parses without any.
        let old = build::pex("A", "Quest", &[], &[], &[], &[("JMap", "setInt")], &[]);
        assert!(parse(&old).unwrap().natives.is_empty());
    }

    #[test]
    fn types_not_names_or_literals() {
        let data = build::pex(
            "MyModConfig",
            "SKI_ConfigBase",
            &[("StorageKey", "String"), ("Partner", "SexLabFramework")],
            &[("MCM", "MyModConfig"), ("Targets", "Actor[]")],
            &[("arr", "Form[]")],
            &[
                ("StorageUtil", "SetIntValue"),
                ("PO3_SKSEFunctions", "GetFormEditorID"),
            ],
            &["JMap", "UIExtensions"],
        );
        let info = parse(&data).unwrap();
        assert_eq!(info.objects, ["MyModConfig"]);
        assert_eq!(
            info.types,
            [
                "SKI_ConfigBase",
                "SexLabFramework",
                "Actor",
                "Form",
                "StorageUtil",
                "PO3_SKSEFunctions"
            ]
        );
        assert_eq!(info.literals, ["JMap", "UIExtensions"]);
    }

    #[test]
    fn bad_files() {
        assert_eq!(parse(b"nope"), Err(PexError::NotPex));
        let mut data = build::pex("A", "Quest", &[], &[], &[], &[("JMap", "setInt")], &[]);
        data.truncate(data.len() - 3);
        match parse(&data) {
            Err(PexError::Body { strings }) => assert!(strings.iter().any(|s| s == "JMap")),
            other => panic!("{other:?}"),
        }
    }
}
