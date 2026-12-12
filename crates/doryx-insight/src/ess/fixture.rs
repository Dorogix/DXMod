//! Synthetic SE saves for tests (DXMod's own and the app's): a complete, valid `.ess` with
//! every part the reader knows — plugins, global data, change forms of all three length sizes,
//! and a Papyrus section with scripts (one undefined), instances (some unattached), references,
//! arrays of every variable kind, running threads with real opcodes (extra-argument calls,
//! fragments), suspended threads with stacks, function messages, unknown ids and unbinds.

use std::collections::HashMap;

use super::{Compression, MAGIC, lz4};

/// What the fixture save contains.
#[derive(Debug, Clone)]
pub struct Fixture {
    pub number: u32,
    pub character: String,
    pub location: String,
    pub filetime: u64,
    pub compression: Compression,
    pub plugins: Vec<String>,
    pub light_plugins: Vec<String>,
    /// Suspended `OCollectorMCM.OnConfigManagerReady` threads.
    pub stuck: u32,
    /// Two running The Collector threads (`OCollectorMCM.OnInit`, `ocollectormain.OnInit`).
    pub collector_running: bool,
    /// Running `DynamicCrowSwitch.OnWeatherChange` threads (one is already terminated).
    pub crows: u32,
    /// Instances of `RemovedModScript` (a script the game saved without its `.pex`).
    pub undefined_instances: u32,
    /// Unattached instances (RefID 0).
    pub unattached: u32,
    /// Ordinary attached instances.
    pub attached: u32,
    /// Extra integer elements in one array (makes the save bigger).
    pub padding: u32,
    /// The player's level and XP (the header; and `PlayerSkills` when `player_form`).
    pub level: u32,
    pub xp: f32,
    /// Adds the player's ACHR change form (`0x400014`) with a `PlayerSkills` block.
    pub player_form: bool,
}

impl Default for Fixture {
    fn default() -> Fixture {
        Fixture {
            number: 35,
            character: "Лунарис".into(),
            location: "Riverwood Trader".into(),
            filetime: 134_077_755_940_000_000,
            compression: Compression::None,
            plugins: vec![
                "Skyrim.esm".into(),
                "Update.esm".into(),
                "OCollector.esp".into(),
            ],
            light_plugins: vec!["Light.esl".into()],
            stuck: 5,
            collector_running: true,
            crows: 2,
            undefined_instances: 1,
            unattached: 3,
            attached: 20,
            padding: 0,
            level: 2,
            xp: 103.0,
            player_form: false,
        }
    }
}

#[derive(Default)]
struct W {
    b: Vec<u8>,
}

impl W {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.b.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.b.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.b.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        self.b.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn ws(&mut self, s: &str) -> &mut Self {
        self.u16(s.len() as u16);
        self.b.extend_from_slice(s.as_bytes());
        self
    }
    fn raw(&mut self, d: &[u8]) -> &mut Self {
        self.b.extend_from_slice(d);
        self
    }
}

#[derive(Default)]
struct Strings {
    list: Vec<String>,
    index: HashMap<String, u32>,
}

impl Strings {
    fn get(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.index.get(s) {
            return i;
        }
        let i = self.list.len() as u32;
        self.list.push(s.to_string());
        self.index.insert(s.to_string(), i);
        i
    }
}

struct FrameSpec {
    script: &'static str,
    event: &'static str,
    native: bool,
}

/// One running thread's frames, outermost (frame 0) first.
fn frames(f: &[(&'static str, &'static str, bool)]) -> Vec<FrameSpec> {
    f.iter()
        .map(|&(script, event, native)| FrameSpec {
            script,
            event,
            native,
        })
        .collect()
}

/// A script definition: name, parent, members (name, type).
type ScriptSpec<'a> = (&'a str, &'a str, Vec<(&'a str, &'a str)>);

/// Builds the fixture save.
pub fn fixture_save(fx: &Fixture) -> Vec<u8> {
    let mut st = Strings::default();
    // Strings used everywhere.
    for s in ["", "None", "::temp0", "self", "Int", "Float", "akActor"] {
        st.get(s);
    }

    // ---- Papyrus (body of the strings table, built after everything asked for its strings).
    let scripts: Vec<ScriptSpec> = vec![
        ("Form", "", vec![]),
        ("Quest", "Form", vec![]),
        ("ObjectReference", "Form", vec![]),
        ("Armor", "Form", vec![]),
        ("utility", "", vec![]),
        ("SKI_ConfigBase", "Quest", vec![("ModName", "String")]),
        ("OCollectorMCM", "SKI_ConfigBase", vec![("Count", "Int")]),
        ("ocollectormain", "Quest", vec![("Running", "Bool")]),
        ("ocollectorarsenal", "Quest", vec![]),
        ("DynamicCrowSwitch", "ObjectReference", vec![]),
        ("RemovedModScript", "", vec![("Value", "Int")]),
    ];
    let mut sc = W::default();
    sc.u32(scripts.len() as u32);
    for (name, parent, members) in &scripts {
        sc.u32(st.get(name)).u32(st.get(parent)).u32(members.len() as u32);
        for (m, t) in members {
            sc.u32(st.get(m)).u32(st.get(t));
        }
    }

    // Instances: (eid, script, refid).
    let mut inst: Vec<(u64, &str, u32)> = Vec::new();
    let mut eid = 0x1000u64;
    let mut next = || {
        eid += 7;
        eid
    };
    inst.push((next(), "OCollectorMCM", 0x01_0D62));
    inst.push((next(), "ocollectormain", 0x01_0D63));
    for k in 0..fx.attached {
        inst.push((next(), "DynamicCrowSwitch", 0x00_1000 + k));
    }
    for _ in 0..fx.unattached {
        inst.push((next(), "ocollectorarsenal", 0));
    }
    for k in 0..fx.undefined_instances {
        inst.push((next(), "RemovedModScript", 0x02_0001 + k));
    }
    let mut ih = W::default();
    ih.u32(inst.len() as u32);
    for (i, &(e, s, r)) in inst.iter().enumerate() {
        ih.u64(e).u32(st.get(s)).u16(0).u16(if i == 0 { 0xFFFF } else { 0 });
        ih.raw(&[(r >> 16) as u8, (r >> 8) as u8, r as u8]).u8(0);
    }
    // References: one of an ordinary script, one of the undefined one.
    let refs: Vec<(u64, &str)> = vec![(next(), "ocollectormain"), (next(), "RemovedModScript")];
    let mut rh = W::default();
    rh.u32(refs.len() as u32);
    for &(e, s) in &refs {
        rh.u64(e).u32(st.get(s));
    }
    // Arrays: (eid, element type, reftype, elements).
    let arr_ref = next();
    let arr_int = next();
    let arr_var = next();
    let mut ah = W::default();
    ah.u32(3);
    ah.u64(arr_ref).u8(1).u32(st.get("Armor")).u32(2);
    ah.u64(arr_int).u8(3).u32(3 + fx.padding);
    ah.u64(arr_var).u8(6).u32(4);
    // Threads: running, suspended.
    struct T {
        id: u32,
        frames: Vec<FrameSpec>,
        terminated: bool,
        fragment: u8,
    }
    let mut threads: Vec<T> = Vec::new();
    if fx.collector_running {
        threads.push(T {
            id: 0x5b2,
            frames: frames(&[
                ("OCollectorMCM", "OnInit", false),
                ("OCollectorMCM", "OnGameReload", false),
                ("ocollectormain", "Kick", false),
                ("ocollectorarsenal", "EnsureScanned", false),
                ("ocollectorarsenal", "ScanArmor", false),
            ]),
            terminated: false,
            fragment: 0,
        });
        threads.push(T {
            id: 0x1bfa,
            frames: frames(&[
                ("ocollectormain", "OnInit", false),
                ("ocollectormain", "Kick", false),
                ("Armor", "IsShield", false),
                ("Armor", "HasKeywordString", true),
            ]),
            terminated: false,
            fragment: 1,
        });
    }
    for k in 0..fx.crows {
        threads.push(T {
            id: 0x300 + k,
            frames: frames(&[
                ("DynamicCrowSwitch", "OnWeatherChange", false),
                ("utility", "Wait", true),
            ]),
            terminated: k == 0,
            fragment: if k % 2 == 0 { 2 } else { 3 },
        });
    }
    if fx.undefined_instances > 0 {
        threads.push(T {
            id: 0x777,
            frames: frames(&[("RemovedModScript", "OnUpdate", false)]),
            terminated: false,
            fragment: 0,
        });
    }
    let stuck_ids: Vec<u32> = (0..fx.stuck).map(|k| 0x2000 + k * 3).collect();
    let mut th = W::default();
    th.u32((threads.len() + stuck_ids.len() + 1) as u32);
    for t in &threads {
        th.u32(t.id).u8(1);
    }
    for &id in &stuck_ids {
        th.u32(id).u8(2);
    }
    th.u32(0x2295).u8(2); // suspended ocollectormain.OnUpdate (in stacks 2)

    // Data blocks, in head order (as the game writes them and ReSaver writes them back).
    let mut d = W::default();
    for &(e, s, _) in &inst {
        let flag = if s == "OCollectorMCM" { 4 } else { 0 };
        d.u64(e).u8(flag).u32(st.get("")).u32(0x11);
        if flag & 4 != 0 {
            d.u32(0x22);
        }
        match s {
            "OCollectorMCM" => {
                d.u32(2);
                d.u8(2).u32(st.get("The Collector")); // String
                d.u8(3).u32(193); // Int
            }
            "ocollectormain" => {
                d.u32(1);
                d.u8(5).u32(1); // Bool
            }
            "RemovedModScript" => {
                d.u32(1);
                d.u8(3).u32(7);
            }
            _ => {
                d.u32(0);
            }
        }
    }
    for &(e, s) in &refs {
        d.u64(e).u8(4).u32(st.get(s)).u32(0).u32(0x33).u32(2);
        d.u8(4).raw(&1.5f32.to_le_bytes()); // Float
        d.u8(1).u32(st.get("Armor")).u64(arr_ref); // Ref
    }
    d.u64(arr_ref);
    d.u8(1).u32(st.get("Armor")).u64(0x55);
    d.u8(0).u32(0); // Null
    d.u64(arr_int);
    for k in 0..3 + fx.padding {
        d.u8(3).u32(k);
    }
    d.u64(arr_var);
    d.u8(6).u8(3).u32(9); // Variant(Int)
    d.u8(6).u8(6).u8(2).u32(st.get("deep")); // Variant(Variant(String))
    d.u8(11).u32(st.get("Armor")).u64(arr_ref); // RefArray
    d.u8(13).u64(arr_int); // IntArray
    for t in &threads {
        d.u32(t.id).u8(3).u8(2);
        d.u8(0).u32(0); // unknown var: Null
        d.u8(1).u8(0).u32(0xABCD); // flag 1 → u32
        d.u8(t.fragment);
        match t.fragment {
            1 => {
                d.u32(10).raw(b"QuestStage").raw(&[0x01, 0x0D, 0x62]).u16(10).u8(0);
            }
            2 => {
                d.u8(3).u32(5); // Type2 has nothing in Skyrim; then a variable
            }
            3 => {
                d.u32(12).raw(b"SceneResults").raw(&[0x00, 0x12, 0x34]);
                d.u8(2).u32(st.get("scene")); // variable
            }
            _ => {}
        }
        d.u32(t.frames.len() as u32);
        for f in &t.frames {
            let vars = if f.native { 0 } else { 2 };
            d.u32(vars).u8(0).u8(0); // flag 0 + fn type NULL → status string
            d.u32(st.get(f.script)).u32(st.get(f.script)).u32(st.get(f.event));
            d.u32(st.get("")); // status
            d.u8(3).u8(2).u32(st.get("None")).u32(st.get("doc"));
            d.u32(0).u8(if f.native { 2 } else { 0 });
            d.u16(1).u32(st.get("akActor")).u32(st.get("Actor"));
            d.u16(1).u32(st.get("::temp0")).u32(st.get("Int"));
            if f.native {
                d.u16(0);
            } else if t.terminated {
                d.u16(4).raw(&[0, 0, 0, 0]);
            } else {
                d.u16(5);
                // IADD ::temp0, 1, 2
                d.u8(1).u8(1).u32(st.get("::temp0")).u8(3).u32(1).u8(3).u32(2);
                // CALLMETHOD Wait self ::temp0 2 "s" 0.5
                d.u8(0x17).u8(1).u32(st.get("Wait")).u8(1).u32(st.get("self"));
                d.u8(1).u32(st.get("::temp0")).u8(3).u32(2);
                d.u8(2).u32(st.get("s")).u8(4).raw(&0.5f32.to_le_bytes());
                // ASSIGN ::temp0 true
                d.u8(0x0d).u8(1).u32(st.get("::temp0")).u8(5).u8(1);
                // JMP -2
                d.u8(0x14).u8(3).u32(0xFFFF_FFFE);
                // RETURN None
                d.u8(0x1a).u8(0);
            }
            d.u32(2); // instruction pointer
            d.u8(1).u32(st.get(f.script)).u64(inst[0].0); // owner: Ref
            for _ in 0..vars {
                d.u8(3).u32(42);
            }
        }
        if !t.frames.is_empty() {
            d.u8(0);
        }
    }
    for &id in stuck_ids.iter().chain([0x2295u32].iter()) {
        d.u32(id).u8(3).u8(2).u8(0).u32(0).u8(0).u8(0).u8(0).u32(0);
    }
    // Function messages: one of a running thread (Armor.HasKeywordString), one without an id.
    let mut tail = W::default();
    tail.u32(2);
    tail.u8(1).u32(0x1bfa).u8(1);
    tail.u8(0).u32(st.get("Armor")).u32(st.get("HasKeywordString")).u8(0).u32(0).u32(1);
    tail.u8(3).u32(1);
    tail.u8(3).u8(0); // flag 3: no id, no message
    // Suspended stacks 1 and 2.
    tail.u32(stuck_ids.len() as u32);
    for &id in &stuck_ids {
        tail.u32(id).u8(1);
        tail.u8(0)
            .u32(st.get("OCollectorMCM"))
            .u32(st.get("OnConfigManagerReady"))
            .u8(0)
            .u32(0)
            .u32(0);
    }
    tail.u32(1);
    tail.u32(0x2295).u8(1);
    tail.u8(0).u32(st.get("ocollectormain")).u32(st.get("OnUpdate")).u8(0).u32(0).u32(0);
    tail.u32(1).u32(0xDEAD); // unk1, unk2
    tail.u32(1).u64(0xBEEF); // unknown ids
    tail.u32(1).u64(inst[1].0).u32(9); // unbinds
    tail.u16(0x0102); // save file version
    tail.raw(b"OTHERDATA"); // the arrays block ReSaver keeps raw

    let mut pap = W::default();
    pap.u16(3);
    pap.u32(st.list.len() as u32);
    for s in &st.list {
        pap.ws(s);
    }
    pap.raw(&sc.b).raw(&ih.b).raw(&rh.b).raw(&ah.b).u32(0x99).raw(&th.b);
    pap.raw(&d.b).raw(&tail.b);

    // ---- Header.
    let mut h = W::default();
    let threshold = 75.0 + 25.0 * fx.level as f32;
    h.u32(12).u32(fx.number).ws(&fx.character).u32(fx.level).ws(&fx.location);
    h.ws("001.41.00").ws("NordRace").u16(1);
    h.raw(&fx.xp.to_le_bytes()).raw(&threshold.to_le_bytes());
    h.u64(fx.filetime).u32(4).u32(2);
    h.u16(match fx.compression {
        Compression::None => 0,
        Compression::Zlib => 1,
        Compression::Lz4 => 2,
    });
    let mut head = W::default();
    head.raw(MAGIC).u32(h.b.len() as u32).raw(&h.b);
    for k in 0..8u8 {
        head.raw(&[k * 30, 100, 255 - k * 30, 255]);
    }
    let head_len = head.b.len();

    // ---- Body.
    let mut plugins = W::default();
    plugins.u8(fx.plugins.len() as u8);
    for p in &fx.plugins {
        plugins.ws(p);
    }
    plugins.u16(fx.light_plugins.len() as u16);
    for p in &fx.light_plugins {
        plugins.ws(p);
    }
    let block = |kind: u32, data: &[u8]| {
        let mut w = W::default();
        w.u32(kind).u32(data.len() as u32).raw(data);
        w.b
    };
    let t1: Vec<u8> = [block(0, &[1, 2, 3, 4, 5]), block(3, &[0x04, 1, 2, 3, 0, 0, 0x80, 0x3f])]
        .concat();
    let t2: Vec<u8> = block(100, b"table2").to_vec();
    let mut cf = W::default();
    cf.raw(&[0x00, 0x00, 0x14]).u32(2).u8(0x00).u8(1).u8(3).u8(0).raw(b"abc");
    cf.raw(&[0x40, 0x00, 0x01]).u32(0).u8(0x40 | 4).u8(1).u16(4).u16(0).raw(b"wxyz");
    cf.raw(&[0x00, 0x00, 0x07]).u32(1).u8(0x80 | 9).u8(2).u32(2).u32(9).raw(b"zz");
    let mut forms = 3;
    if fx.player_form {
        // The player's ACHR: some data, PlayerSkills (xp, threshold, 18, 18 × 16-byte skill
        // records), more data. The threshold alone appears earlier too (as in real saves).
        let mut d = W::default();
        d.raw(b"ACHR-before").raw(&threshold.to_le_bytes()).raw(&[0, 0, 0xa0, 0x40]);
        d.raw(&fx.xp.to_le_bytes()).raw(&threshold.to_le_bytes()).u32(18);
        for k in 0..18u32 {
            d.raw(&(15.0 + k as f32).to_le_bytes()).raw(&(k as f32 * 2.5).to_le_bytes());
            d.raw(&178.25f32.to_le_bytes()).u32(0);
        }
        d.raw(b"ACHR-after: animations and the rest");
        cf.raw(&[0x40, 0x00, 0x14]).u32(0xb000_0c32).u8(0x40 | 1).u8(78);
        cf.u16(d.b.len() as u16).u16(0).raw(&d.b);
        forms += 1;
    }
    let t3: Vec<u8> = [block(1000, b"t3a"), block(1001, &pap.b), block(1002, &[0, 0, 0, 0])].concat();
    let table1 = head_len + 1 + 4 + plugins.b.len() + 100;
    let table2 = table1 + t1.len();
    let cfo = table2 + t2.len();
    let table3 = cfo + cf.b.len();
    let form_ids = table3 + t3.len();
    let unknown3 = form_ids + 4 + 12 + 4 + 4;
    let mut body = W::default();
    body.u8(78).u32(plugins.b.len() as u32).raw(&plugins.b);
    body.u32(form_ids as u32).u32(unknown3 as u32);
    body.u32(table1 as u32).u32(table2 as u32).u32(cfo as u32).u32(table3 as u32);
    body.u32(2).u32(1).u32(2).u32(forms);
    for k in 0..15 {
        body.u32(if k == 0 { 0x51 } else { 0 });
    }
    body.raw(&t1).raw(&t2).raw(&cf.b).raw(&t3);
    body.u32(3).u32(0x14).u32(0x01_0D62).u32(0xFF00_0001);
    body.u32(1).u32(0x3c);
    body.raw(&[9, 8, 7, 6, 5]);

    let mut out = head.b;
    match fx.compression {
        Compression::None => out.extend_from_slice(&body.b),
        c => {
            let packed = if c == Compression::Lz4 {
                lz4::compress(&body.b)
            } else {
                use std::io::Write;
                let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
                let _ = e.write_all(&body.b);
                e.finish().unwrap_or_default()
            };
            out.extend_from_slice(&(body.b.len() as u32).to_le_bytes());
            out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&packed);
        }
    }
    out
}
