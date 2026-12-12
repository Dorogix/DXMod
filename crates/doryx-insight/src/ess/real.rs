//! Read-only checks on the owner's real saves (`--ignored`). Nothing is written anywhere.
//!
//! On a machine without the owner's data, Java or ReSaver they say why they did nothing and
//! pass. With `DXMOD_REAL_DATA=1` any missing input FAILS them instead, so a run that is meant
//! as evidence cannot pass silently:
//! `set DXMOD_REAL_DATA=1 && cargo test -p doryx-insight -- --ignored --nocapture`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::*;

const SAVES: &str = r"D:\TrueAE\TRUEAE_V54_EXT\profiles\V5.4 NO-LORE\saves";
const BACKUP: &str = r"D:\TrueAE\TRUEAE_V54_EXT\skyrim-assistant\backup\2026-11-14_resaver";
const SAVE35: &str =
    "Save35_2ABE283C_0_D09BD183D0BDD0B0D180D0B8D181_RiverwoodRiverwoodTrader_000134_20261113220634_2_1";

/// `DXMOD_REAL_DATA=1`: a missing input is a failure.
fn required() -> bool {
    std::env::var("DXMOD_REAL_DATA").is_ok_and(|v| v == "1")
}

/// A missing input: fails with `DXMOD_REAL_DATA=1`, else says so (the caller returns).
fn missing(what: &str) {
    assert!(!required(), "DXMOD_REAL_DATA=1, but {what}");
    eprintln!("SKIPPED: {what} (set DXMOD_REAL_DATA=1 to make this a failure)");
}

fn saves() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(SAVES)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ess")))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|p| {
        let n = p.file_name().unwrap().to_string_lossy().to_string();
        n.trim_start_matches("Save")
            .split('_')
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0)
    });
    v
}

/// The Save35 oracle: zeroing the two running The Collector threads of the original gives the
/// file ReSaver wrote on 14.11 (now in the owner's saves), byte for byte.
#[test]
#[ignore]
fn save35_zero_threads_matches_resaver_byte_for_byte() {
    let original = Path::new(BACKUP).join(format!("{SAVE35}.ess.original"));
    let resaver = Path::new(SAVES).join(format!("{SAVE35}.ess"));
    if !original.is_file() || !resaver.is_file() {
        missing("the Save35 original or ReSaver's cleaned Save35 is not there");
        return;
    }
    let ess = Ess::read(&original).unwrap();
    let spec = CleanSpec {
        zero_scripts: vec!["OCollectorMCM".into(), "ocollectormain".into()],
        ..CleanSpec::default()
    };
    let out = clean(&ess, &spec).unwrap();
    let p = ess.papyrus.as_ref().unwrap();
    let ids: Vec<String> = out
        .selection
        .zero_threads
        .iter()
        .map(|&i| format!("{:08x}", p.threads[i].id))
        .collect();
    assert_eq!(ids, ["000005b2", "00001bfa"]);
    let want = std::fs::read(&resaver).unwrap();
    assert_eq!(out.bytes.len(), want.len(), "size");
    if let Some(k) = out.bytes.iter().zip(&want).position(|(a, b)| a != b) {
        panic!("first different byte at {k}");
    }
    println!(
        "Save35 oracle: {} bytes, identical to ReSaver's output",
        out.bytes.len()
    );
}

/// Every real save parses; writing it back unchanged gives the same bytes; a table of counts.
#[test]
#[ignore]
fn real_saves_parse_and_round_trip() {
    let mut files = saves();
    let original = Path::new(BACKUP).join(format!("{SAVE35}.ess.original"));
    if original.is_file() {
        files.push(original);
    } else if required() {
        missing("the Save35 original is not there");
    }
    if files.is_empty() {
        missing("the owner's saves are not there");
        return;
    }
    println!(
        "| save | MB | co-save KB | plugins | instances | unattached | refs | arrays | threads | \
         running | suspended | fn msgs | frames | max depth | undefined (scripts/inst) | biggest group | parse ms |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for p in &files {
        let data = std::fs::read(p).unwrap();
        let t0 = Instant::now();
        let ess = Ess::parse(data.clone()).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let ms = t0.elapsed().as_millis();
        if let Err(e) = &ess.papyrus {
            panic!("{}: Papyrus: {e}", p.display());
        }
        let f = SaveFacts::of(&ess);
        let same = clean(&ess, &CleanSpec::default()).unwrap();
        assert!(same.bytes == data, "{}: unchanged rewrite differs", p.display());
        let name = p.file_name().unwrap().to_string_lossy();
        let short = name.split('_').next().unwrap_or(&name).to_string()
            + if name.ends_with(".original") { " (original)" } else { "" };
        let skse = p.with_extension("skse");
        let skse = if name.ends_with(".original") {
            Path::new(BACKUP).join(format!("{SAVE35}.skse.original"))
        } else {
            skse
        };
        let co = std::fs::metadata(&skse).map(|m| m.len() / 1024).unwrap_or(0);
        let g = f.groups.first();
        println!(
            "| {short} | {:.1} | {co} | {}+{} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {}/{} | {} | {ms} |",
            f.file_size as f64 / 1048576.0,
            f.plugins.len(),
            f.light_plugins.len(),
            f.instances,
            f.unattached,
            f.references,
            f.arrays,
            f.threads,
            f.running,
            f.suspended_stacks,
            f.function_messages,
            f.frames,
            f.max_depth,
            f.undefined_scripts,
            f.undefined_instances,
            g.map(|g| format!(
                "{}.{} ×{} ({} susp.)",
                g.script,
                g.event.as_deref().unwrap_or("?"),
                g.count,
                g.suspended
            ))
            .unwrap_or_default(),
        );
    }
    println!(
        "round trip: {} saves parsed, {} unchanged rewrites byte-identical to the file",
        files.len(),
        files.len()
    );
}

/// ReSaver's own library as the oracle for every fix: the same cleaning through
/// `tools\resaver-oracle\Oracle.java` (ReSaver.jar from FallrimTools) on COPIES of real saves
/// and of the synthetic fixture, compared byte for byte with DXMod's cleaner. Needs Java and
/// ReSaver; the copies live in the repo's `target\resaver-oracle` and are deleted afterwards.
#[test]
#[ignore]
fn resaver_library_oracles() {
    let jar = Path::new(r"D:\Program Files\FallrimTools\target\ReSaver.jar");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\tools\resaver-oracle\Oracle.java");
    if !jar.is_file() || !src.is_file() {
        missing("ReSaver.jar or tools\\resaver-oracle\\Oracle.java is not there");
        return;
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\target\resaver-oracle");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let javac = std::process::Command::new("javac")
        .arg("-cp")
        .arg(jar)
        .arg("-d")
        .arg(&dir)
        .arg(&src)
        .status();
    if !javac.is_ok_and(|s| s.success()) {
        let _ = std::fs::remove_dir_all(&dir);
        missing("javac is missing or failed");
        return;
    }
    let find = |prefix: &str| {
        saves().into_iter().find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&format!("{prefix}_"))
        })
    };
    let fixture = dir.join("fixture.ess");
    std::fs::write(
        &fixture,
        super::fixture::fixture_save(&super::fixture::Fixture::default()),
    )
    .unwrap();
    let mut inputs: Vec<(String, PathBuf)> = vec![("fixture".into(), fixture)];
    let original = Path::new(BACKUP).join(format!("{SAVE35}.ess.original"));
    if original.is_file() {
        inputs.push(("Save35 original".into(), original));
    }
    for n in ["Save1", "Save11", "Save40", "Save41"] {
        if let Some(p) = find(n) {
            inputs.push((n.into(), p));
        }
    }
    if inputs.len() < 6 {
        missing(&format!(
            "only {} of the 6 inputs are there (fixture, Save35 original, Save1, Save11, Save40, Save41)",
            inputs.len()
        ));
    }
    type Case = (&'static str, &'static [&'static str], CleanSpec);
    let zero = |s: &[&str]| CleanSpec {
        zero_scripts: s.iter().map(|x| x.to_string()).collect(),
        ..CleanSpec::default()
    };
    let cases: Vec<Case> = vec![
        (
            "unattached",
            &["unattached"],
            CleanSpec {
                remove_unattached: true,
                ..CleanSpec::default()
            },
        ),
        (
            "undefined",
            &["undefined"],
            CleanSpec {
                remove_undefined: true,
                ..CleanSpec::default()
            },
        ),
        (
            "all three",
            &[
                "unattached",
                "undefined",
                "zero=OCollectorMCM,ocollectormain,DynamicCrowSwitch,HW_regretdeath",
            ],
            CleanSpec {
                zero_scripts: ["OCollectorMCM", "ocollectormain", "DynamicCrowSwitch", "HW_regretdeath"]
                    .iter()
                    .map(|x| x.to_string())
                    .collect(),
                remove_unattached: true,
                remove_undefined: true,
            },
        ),
        (
            "zero crows",
            &["zero=DynamicCrowSwitch,WetFunctionEffect"],
            zero(&["DynamicCrowSwitch", "WetFunctionEffect"]),
        ),
    ];
    // Every comparison is made; mismatches are collected and reported together. Each case must
    // also really change at least one input (else an «identical» result proves nothing).
    let mut identical = 0;
    let mut different: Vec<String> = Vec::new();
    let mut changed = vec![0usize; cases.len()];
    for (name, input) in &inputs {
        let data = std::fs::read(input).unwrap();
        let ess = Ess::parse(data.clone()).unwrap();
        let copy = dir.join("in.ess");
        std::fs::write(&copy, &data).unwrap();
        for (k, (case, args, spec)) in cases.iter().enumerate() {
            let out = dir.join(format!("out{k}.ess"));
            let _ = std::fs::remove_file(&out);
            let cp = format!("{};{}", dir.display(), jar.display());
            let o = std::process::Command::new("java")
                .args(["-Xmx4g", "-cp", &cp, "Oracle"])
                .arg(&copy)
                .arg(&out)
                .args(*args)
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&o.stdout).to_string();
            assert!(o.status.success(), "{name} / {case}: ReSaver failed\n{log}\n{}", String::from_utf8_lossy(&o.stderr));
            let want = std::fs::read(&out).unwrap();
            let got = clean(&ess, spec).unwrap();
            let s = &got.selection;
            let same = got.bytes == want;
            println!(
                "{name} / {case}: ReSaver «{}» → {} bytes; DXMod: zero {} + undefined threads {}, \
                 unattached {}, undefined scripts {} / instances {} / refs {} → {}",
                log.lines().filter(|l| !l.starts_with("written")).collect::<Vec<_>>().join("; "),
                want.len(),
                s.zero_threads.len(),
                s.undefined_threads.len(),
                s.unattached.len(),
                s.undefined_scripts.len(),
                s.undefined_instances.len(),
                s.undefined_references.len(),
                if same { "IDENTICAL" } else { "DIFFERENT" }
            );
            if want != data {
                changed[k] += 1;
            }
            if same {
                identical += 1;
            } else {
                let at = got
                    .bytes
                    .iter()
                    .zip(&want)
                    .position(|(a, b)| a != b)
                    .unwrap_or(got.bytes.len().min(want.len()));
                different.push(format!(
                    "{name} / {case}: first different byte at {at} (sizes {} / {})",
                    got.bytes.len(),
                    want.len()
                ));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    let total = inputs.len() * cases.len();
    println!(
        "ReSaver-library oracles: {identical}/{total} IDENTICAL ({} inputs × {} cases); \
         inputs changed by each case: {}",
        inputs.len(),
        cases.len(),
        cases
            .iter()
            .zip(&changed)
            .map(|((c, _, _), n)| format!("{c} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    assert!(different.is_empty(), "{}", different.join("\n"));
    for ((case, _, _), n) in cases.iter().zip(&changed) {
        assert!(*n > 0, "case «{case}» changed no input: the comparison proves nothing");
    }
}

/// «Поднять уровень» on every real save (`--ignored`): the player's XP is found with every
/// guard, a level-up to L+3 is written to a NEW file in the work folder (never next to the
/// saves), checked (only the two XP fields differ, it parses again with the new XP) and, for a
/// few saves, read by ReSaver's own library (`tools\resaver-oracle\LevelProbe.java`): the same
/// status as the untouched save («Failed to read ACHR 00000014»), the new XP in its header and
/// its unchanged rewrite byte-identical to the new file. `DXMOD_LEVELUP_SAVES` points at copies
/// of the saves (default: the owner's saves, only read).
#[test]
#[ignore]
fn level_up_real_saves() {
    use super::level::{self, LevelError};
    let dir = std::env::var("DXMOD_LEVELUP_SAVES").unwrap_or_else(|_| SAVES.to_string());
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ess")))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|p| {
        let n = p.file_name().unwrap().to_string_lossy().to_string();
        n.trim_start_matches("Save")
            .split('_')
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0)
    });
    if files.len() < 41 {
        missing(&format!("only {} saves in {dir}", files.len()));
        if files.is_empty() {
            return;
        }
    }
    let work = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\target\levelup-oracle");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    let short = |p: &Path| {
        let n = p.file_name().unwrap().to_string_lossy().to_string();
        n.split('_').next().unwrap_or(&n).to_string()
    };
    println!("| save | level | xp / threshold | target | + XP | new XP | changed bytes |");
    println!("|---|---|---|---|---|---|---|");
    let mut done: Vec<(String, PathBuf, PathBuf, f32)> = Vec::new();
    let mut banked = Vec::new();
    for p in &files {
        let data = std::fs::read(p).unwrap();
        let ess = Ess::parse(data.clone()).unwrap();
        let px = level::locate_player_xp(&ess).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert_eq!(px.header_offset, ess.header.xp_offset);
        let target = px.level + 3;
        let up = match level::plan(&px, target) {
            Ok(u) => u,
            Err(LevelError::Banked(_)) if px.xp >= px.threshold => {
                println!("| {} | {} | {} / {} | — | banked: refused | | |", short(p), px.level, px.xp, px.threshold);
                banked.push(short(p));
                continue;
            }
            Err(e) => panic!("{}: {e}", p.display()),
        };
        let out = level::write(&ess, &up).unwrap();
        level::verify(&ess, &out, &up).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let changed: Vec<usize> = (0..out.len()).filter(|&i| out[i] != data[i]).collect();
        assert!(!changed.is_empty() && changed.len() <= 8, "{}: {changed:?}", p.display());
        for i in &changed {
            assert!(
                (px.header_offset..px.header_offset + 4).contains(i)
                    || (px.skills_offset..px.skills_offset + 4).contains(i),
                "{}: byte {i}",
                p.display()
            );
        }
        let again = Ess::parse(out.clone()).unwrap();
        assert_eq!(again.header.cur_xp, up.new_xp);
        assert_eq!(level::locate_player_xp(&again).unwrap().xp, up.new_xp);
        assert_eq!(again.papyrus.is_ok(), ess.papyrus.is_ok());
        println!(
            "| {} | {} | {} / {} | {target} | {} | {} | {} (in 2 fields) |",
            short(p),
            px.level,
            px.xp,
            px.threshold,
            up.xp_to_add,
            up.new_xp,
            changed.len()
        );
        if ["Save1", "Save11", "Save29", "Save35", "Save41"].contains(&short(p).as_str()) {
            let np = work.join(format!("{}_DXModLv{target}.ess", short(p)));
            std::fs::write(&np, &out).unwrap();
            done.push((short(p), p.clone(), np, up.new_xp));
        }
    }
    println!("banked level-ups refused: {banked:?}");
    assert!(banked.iter().all(|s| s == "Save28"), "{banked:?}");

    // ReSaver's library reads the new files like the untouched ones.
    let jar = Path::new(r"D:\Program Files\FallrimTools\target\ReSaver.jar");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\tools\resaver-oracle\LevelProbe.java");
    let classes = work.join("classes");
    let javac = std::process::Command::new("javac")
        .arg("-cp")
        .arg(jar)
        .arg("-d")
        .arg(&classes)
        .arg(&src)
        .status();
    if !jar.is_file() || !javac.is_ok_and(|s| s.success()) {
        let _ = std::fs::remove_dir_all(&work);
        missing("ReSaver.jar, javac or LevelProbe.java");
        return;
    }
    if done.len() < 5 {
        missing(&format!("only {} of Save1/11/29/35/41 are there", done.len()));
    }
    let probe = |input: &Path, out: Option<&Path>| -> Vec<String> {
        let cp = format!("{};{}", classes.display(), jar.display());
        let mut cmd = std::process::Command::new("java");
        cmd.args(["-Xmx4g", "-cp", &cp, "LevelProbe"]).arg(input);
        if let Some(o) = out {
            cmd.arg(o);
        }
        let o = cmd.output().unwrap();
        let log = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(o.status.success(), "{}: ReSaver failed\n{log}\n{}", input.display(), String::from_utf8_lossy(&o.stderr));
        log.lines().map(str::to_string).collect()
    };
    for (name, orig, new, xp) in &done {
        let a = probe(orig, None);
        let rewrite = work.join("rewrite.ess");
        let _ = std::fs::remove_file(&rewrite);
        let b = probe(new, Some(&rewrite));
        let header = |v: &[String]| v.iter().find(|l| l.starts_with("header")).cloned().unwrap_or_default();
        assert!(header(&b).contains(&format!("xp={xp:?}")), "{name}: {b:?}");
        let rest = |v: &[String]| -> Vec<String> {
            v.iter()
                .filter(|l| !l.starts_with("header") && !l.starts_with("written"))
                .cloned()
                .collect()
        };
        assert_eq!(rest(&a), rest(&b), "{name}: ReSaver sees the new save differently");
        assert!(rest(&b).iter().any(|l| l == "broken=false"), "{name}: {b:?}");
        assert!(
            rest(&b).iter().any(|l| l == "warning: Failed to read ACHR 00000014"),
            "{name}: {b:?}"
        );
        let same = std::fs::read(&rewrite).unwrap() == std::fs::read(new).unwrap();
        assert!(same, "{name}: ReSaver's unchanged rewrite differs from the new file");
        println!(
            "ReSaver {name}: «{}» → «{}»; {}; unchanged rewrite IDENTICAL",
            header(&a),
            header(&b),
            rest(&b).join("; ")
        );
    }
    let _ = std::fs::remove_dir_all(&work);
}
