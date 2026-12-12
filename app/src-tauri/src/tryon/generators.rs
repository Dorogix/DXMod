//! What the try-on set needs from the generators (design §3.3), from the set's own files:
//! - Pandora: a Nemesis / Pandora patch folder (`info.ini` / `info.xml`, the patch code new to the
//!   real output's `ActiveMods.json`) or an FNIS list Pandora takes (its graph in the set or the
//!   build) → «needed», with the try-on build offered;
//! - BodySlide: `.osp` sets whose meshes exist neither in the set nor in the build → «needed»;
//! - Synthesis: a new plugin of the set loads before `Synthesis.esp` and has record types that
//!   `Synthesis.esp` has (what the enabled patchers edit, as «Автоперегенерация» reads it), or —
//!   when `Synthesis.esp` cannot be read — the types patchers commonly edit → «maybe»;
//! - DynDOLOD / xLODGen: a `DynDOLOD.esp` loads and a new plugin adds exterior world objects or
//!   landscape (`REFR` / `LAND` in its `WRLD` group) → «maybe».
//!
//! Plugins are read by their headers only ([`doryx_insight::regen::world_facts_file`] without the
//! walk, [`doryx_insight::regen::world_has_objects`] stopping at the first hit). The texts are
//! §11's. OAR animations need nothing.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use doryx_core::PluginList;
use doryx_core::text::{eq_fold, fold_case};

use super::model::{GenNeed, GenTool, TryOnBuild, TryOnGenerator};

/// The record types Synthesis patchers commonly edit, used when `Synthesis.esp` cannot be read.
pub const COMMON_PATCHED: [&str; 9] = ["WEAP", "ARMO", "AMMO", "NPC_", "LVLI", "LVLN", "COBJ", "ALCH", "OTFT"];

/// What the set's new plugins mean for Synthesis and the LOD tools.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginNotes {
    /// The record types (Russian words, at most 3; empty = no word for them) the new plugins that
    /// load before `Synthesis.esp` share with it; `None` = no note.
    pub synthesis: Option<Vec<&'static str>>,
    /// New plugins that add exterior world objects or landscape while `DynDOLOD.esp` loads.
    pub lod: usize,
}

/// The active plugins of a list in load order: (name, file).
pub fn load_order(list: &PluginList) -> Vec<(String, PathBuf)> {
    list.plugins.iter().filter(|p| p.active || p.force_loaded).map(|p| (p.name.clone(), p.path.clone())).collect()
}

/// [`PluginNotes`] of `new_plugins` (names) in the try-on load order `order` ([`load_order`]).
pub fn plugin_notes(order: &[(String, PathBuf)], new_plugins: &[String]) -> PluginNotes {
    let mut notes = PluginNotes::default();
    let pos = |name: &str| order.iter().position(|(n, _)| eq_fold(n, name));
    let new: Vec<(usize, &Path)> = new_plugins.iter().filter_map(|n| pos(n).map(|i| (i, order[i].1.as_path()))).collect();
    if new.is_empty() {
        return notes;
    }
    if let Some(si) = pos("Synthesis.esp") {
        let patched: HashSet<String> = match doryx_insight::regen::world_facts_file(&order[si].1, false) {
            Ok(w) => w.top.into_iter().filter(|t| t != "TES4").collect(),
            Err(_) => COMMON_PATCHED.iter().map(|t| (*t).to_string()).collect(),
        };
        let mut shared: Vec<String> = Vec::new();
        for (i, path) in &new {
            if *i > si {
                continue; // loads after Synthesis.esp: its own values win
            }
            if let Ok(w) = doryx_insight::regen::world_facts_file(path, false) {
                for t in w.top {
                    if patched.contains(&t) && !shared.contains(&t) {
                        shared.push(t);
                    }
                }
            }
        }
        if !shared.is_empty() {
            let mut words: Vec<&'static str> = shared.iter().filter_map(|t| doryx_insight::regen::record_type_ru(t)).collect();
            words.dedup();
            words.truncate(3);
            notes.synthesis = Some(words);
        }
    }
    if pos("DynDOLOD.esp").or_else(|| pos("DynDOLOD.esm")).is_some() {
        notes.lod = new.iter().filter(|(_, p)| doryx_insight::regen::world_has_objects(p).unwrap_or(false)).count();
    }
    notes
}

/// Estimated seconds of a Pandora try-on build on the owner's build (49–54 s, PROGRESS 24).
pub const PANDORA_ESTIMATE_SEC: u64 = 50;

/// Folded paths (relative to the mod, `\`) of every file of `dir`.
pub fn files_of(dir: &Path) -> Vec<String> {
    super::overwrite::list(dir)
        .into_iter()
        .map(|(rel, _, _)| fold_case(&rel).into_owned())
        .filter(|r| r != "meta.ini" && !r.starts_with("root\\"))
        .collect()
}

/// What the set needs (see the module docs). `set`: (name, folder) of the tried mod and the
/// requirements; `exists`: whether a folded Data path is in the try-on build (index or set);
/// `active_codes`: the patch codes of the real output's `ActiveMods.json` (lower case);
/// `notes`: what the new plugins mean for Synthesis and the LOD tools ([`plugin_notes`]).
pub fn needs(
    set: &[(String, PathBuf)],
    exists: &dyn Fn(&str) -> bool,
    active_codes: &HashSet<String>,
    notes: &PluginNotes,
    built: bool,
    blocked: Option<String>,
) -> Vec<TryOnGenerator> {
    let mut out = Vec::new();
    let mut patches: Vec<(String, String)> = Vec::new(); // (code, name)
    let mut lists: Vec<String> = Vec::new();
    let mut osp_unbuilt = 0usize;
    let mut set_files: HashSet<String> = HashSet::new();
    for (_, dir) in set {
        let files = files_of(dir);
        set_files.extend(files.iter().cloned());
        for rel in &files {
            if let Some((engine, code, inner)) = doryx_insight::regen::patch_path(rel)
                && doryx_insight::regen::is_patch_info(engine, inner)
            {
                let text = std::fs::read_to_string(dir.join(rel)).unwrap_or_default();
                let name = match engine {
                    doryx_insight::regen::PatchEngine::Nemesis => doryx_insight::regen::info_ini_name(&text),
                    doryx_insight::regen::PatchEngine::Pandora => doryx_insight::regen::info_xml_name(&text),
                }
                .unwrap_or_else(|| code.to_string());
                if !patches.iter().any(|(c, _)| c == code) {
                    patches.push((code.to_string(), name));
                }
            }
            let file = rel.rsplit('\\').next().unwrap_or("");
            if file.starts_with("fnis_") && file.ends_with("_list.txt") {
                lists.push(rel.clone());
            }
            if rel.starts_with("calientetools\\bodyslide\\slidersets\\") && rel.ends_with(".osp") {
                let text = std::fs::read_to_string(dir.join(rel)).unwrap_or_default();
                for s in doryx_insight::regen::parse_osp(&text) {
                    let Some(o) = s.output() else { continue };
                    let built = ["_1.nif", ".nif"].iter().any(|x| {
                        let p = format!("{o}{x}");
                        set_files.contains(&p) || exists(&p)
                    });
                    if !built {
                        osp_unbuilt += 1;
                    }
                }
            }
        }
    }
    let in_build = |p: &str| set_files.contains(p) || exists(p);
    let (pairs, _) = doryx_insight::regen::pair_fnis_lists(&lists, &in_build);
    let new_patches: Vec<&(String, String)> = patches.iter().filter(|(c, _)| !active_codes.contains(c)).collect();
    if !patches.is_empty() || !pairs.is_empty() {
        let k = patches.len();
        let f = pairs.len();
        let what = match (k, f) {
            (0, f) => crate::ru::count(f, ["список FNIS", "списка FNIS", "списков FNIS"]),
            (k, 0) => crate::ru::count(k, ["патч", "патча", "патчей"]),
            (k, f) => format!(
                "{}, {}",
                crate::ru::count(k, ["патч", "патча", "патчей"]),
                crate::ru::count(f, ["список FNIS", "списка FNIS", "списков FNIS"])
            ),
        };
        let mut text = format!(
            "В моде есть анимации для Pandora ({what}). Без пересборки они не заработают — возможны Т-позы."
        );
        if !new_patches.is_empty() {
            text.push_str(&format!(
                " Новые патчи ({}) для примерки будут отмечены.",
                new_patches.iter().map(|(_, n)| format!("«{n}»")).collect::<Vec<_>>().join(", ")
            ));
        }
        out.push(TryOnGenerator {
            tool: GenTool::Pandora,
            need: GenNeed::Needed,
            text,
            build: Some(TryOnBuild { estimate_sec: Some(PANDORA_ESTIMATE_SEC), blocked }),
            built,
        });
    }
    if osp_unbuilt > 0 {
        out.push(TryOnGenerator {
            tool: GenTool::Bodyslide,
            need: GenNeed::Needed,
            text: format!(
                "{} одежды не {} в BodySlide — в игре {} будут невидимыми или на теле по умолчанию. Собрать их \
                 можно после «Оставить».",
                crate::ru::count(osp_unbuilt, ["комплект", "комплекта", "комплектов"]),
                if osp_unbuilt == 1 { "собран" } else { "собраны" },
                if osp_unbuilt == 1 { "он" } else { "они" }
            ),
            build: None,
            built: false,
        });
    }
    if let Some(words) = &notes.synthesis {
        let what = if words.is_empty() { "записи тех же типов".to_string() } else { words.join(", ") };
        out.push(TryOnGenerator {
            tool: GenTool::Synthesis,
            need: GenNeed::Maybe,
            text: format!(
                "Synthesis.esp собран без этого мода и загружается после него: мод меняет то же, что и патчеры ({what}), — \
                 для одинаковых записей в игре победят старые значения из Synthesis.esp."
            ),
            build: None,
            built: false,
        });
    }
    if notes.lod > 0 {
        out.push(TryOnGenerator {
            tool: GenTool::Lod,
            need: GenNeed::Maybe,
            text: "Дальние объекты мода не появятся до пересборки DynDOLOD/xLODGen — для примерки это не важно.".into(),
            build: None,
            built: false,
        });
    }
    out
}

/// The patch codes of the set (lower case), for the try-on Pandora build's selection.
pub fn patch_codes(set: &[(String, PathBuf)]) -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    for (_, dir) in set {
        for rel in files_of(dir) {
            if let Some((engine, code, inner)) = doryx_insight::regen::patch_path(&rel)
                && doryx_insight::regen::is_patch_info(engine, inner)
                && !codes.iter().any(|c| c == code)
            {
                codes.push(code.to_string());
            }
        }
    }
    codes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(t: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut v = t.to_vec();
        v.extend((data.len() as u32).to_le_bytes());
        v.extend([0u8; 16]);
        v.extend(data);
        v
    }

    fn grup(label: &[u8; 4], kind: u32, body: &[u8]) -> Vec<u8> {
        let mut v = b"GRUP".to_vec();
        v.extend(((body.len() + 24) as u32).to_le_bytes());
        v.extend(label);
        v.extend(kind.to_le_bytes());
        v.extend([0u8; 8]);
        v.extend(body);
        v
    }

    /// A plugin with one record in each of the top groups `types` (and an exterior `REFR` with
    /// `world`).
    fn plugin(path: &Path, types: &[&[u8; 4]], world: bool) {
        let mut data = rec(b"TES4", b"hdr");
        for t in types {
            data.extend(grup(t, 0, &rec(t, b"x")));
        }
        if world {
            let cell = [rec(b"CELL", b"c"), grup(&[0; 4], 9, &rec(b"REFR", b"r"))].concat();
            data.extend(grup(b"WRLD", 0, &[rec(b"WRLD", b"w"), grup(&[0; 4], 1, &grup(&[0; 4], 4, &cell))].concat()));
        }
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }

    #[test]
    fn pandora_inputs_and_unbuilt_sets_are_found_in_the_set() {
        let base = std::env::temp_dir().join(format!("dxmod-tryon-gen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let m = base.join("Anim");
        let w = |p: &Path, d: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, d).unwrap();
        };
        w(&m.join(r"Nemesis_Engine\mod\flufy\info.ini"), "name=FlufyFox\r\n");
        w(&m.join(r"meshes\actors\character\animations\Flufy\FNIS_Flufy_List.txt"), "b a a.hkx");
        w(&m.join(r"meshes\actors\character\behaviors\FNIS_Flufy_Behavior.hkx"), "graph");
        w(&m.join(r"CalienteTools\BodySlide\SliderSets\Outfit.osp"),
          "<SliderSetInfo><SliderSet name=\"Outfit\"><DataFolder>Outfit</DataFolder><SourceFile>o.nif</SourceFile><OutputPath>meshes\\outfit</OutputPath><OutputFile>body</OutputFile></SliderSet></SliderSetInfo>");
        let set = vec![("Anim".to_string(), m.clone())];
        let active: HashSet<String> = ["tkds".to_string()].into();
        let notes = PluginNotes { synthesis: Some(vec!["оружие"]), lod: 0 };
        let g = needs(&set, &|_| false, &active, &notes, false, None);
        let tools: Vec<GenTool> = g.iter().map(|x| x.tool).collect();
        assert_eq!(tools, [GenTool::Pandora, GenTool::Bodyslide, GenTool::Synthesis]);
        assert_eq!((g[0].need, g[2].need), (GenNeed::Needed, GenNeed::Maybe));
        assert!(g[0].text.contains("1 патч, 1 список FNIS") && g[0].text.contains("«FlufyFox»"), "{}", g[0].text);
        assert_eq!(g[0].build.as_ref().unwrap().estimate_sec, Some(PANDORA_ESTIMATE_SEC));
        assert!(g[1].text.starts_with("1 комплект одежды не собран"), "{}", g[1].text);
        assert!(g[2].text.contains("(оружие)") && !g[2].text.contains("  "), "{}", g[2].text);
        assert_eq!(patch_codes(&set), ["flufy"]);
        // The meshes exist in the build: nothing to build in BodySlide.
        let g = needs(&set, &|p| p == r"meshes\outfit\body_1.nif", &active, &PluginNotes::default(), false, None);
        assert_eq!(g.iter().map(|x| x.tool).collect::<Vec<_>>(), [GenTool::Pandora]);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Synthesis and LOD notes come from the new plugins' record types, not from their mere
    /// presence: a plugin with only SPEL / MGEF / QUST records (like the owner's «БЕСКОНЕЧНАЯ
    /// СТАМИНА») gets neither.
    #[test]
    fn synthesis_and_lod_notes_follow_the_record_types() {
        let base = std::env::temp_dir().join(format!("dxmod-tryon-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let p = |n: &str| base.join(n);
        plugin(&p("Synthesis.esp"), &[b"WEAP", b"ARMO", b"NPC_"], false);
        plugin(&p("DynDOLOD.esp"), &[b"STAT"], true);
        plugin(&p("Stamina.esl"), &[b"SPEL", b"MGEF", b"QUST"], false);
        plugin(&p("Swords.esp"), &[b"WEAP", b"COBJ"], false);
        plugin(&p("Town.esp"), &[b"STAT"], true);
        let order = |names: &[&str]| -> Vec<(String, PathBuf)> { names.iter().map(|n| (n.to_string(), p(n))).collect() };
        let lo = order(&["Stamina.esl", "Swords.esp", "Town.esp", "Synthesis.esp", "DynDOLOD.esp"]);
        let t = std::time::Instant::now();
        let none = plugin_notes(&lo, &["Stamina.esl".to_string()]);
        assert_eq!(none, PluginNotes::default(), "spells, effects and quests: no Synthesis or LOD note");
        assert!(needs(&[], &|_| false, &HashSet::new(), &none, false, None).is_empty());
        let swords = plugin_notes(&lo, &["Swords.esp".to_string()]);
        assert_eq!(swords, PluginNotes { synthesis: Some(vec!["оружие"]), lod: 0 });
        let town = plugin_notes(&lo, &["Town.esp".to_string()]);
        assert_eq!(town, PluginNotes { synthesis: None, lod: 1 });
        assert!(t.elapsed() < std::time::Duration::from_millis(300), "{:?}", t.elapsed());
        // After Synthesis.esp its own values win; without DynDOLOD no LOD note.
        let lo2 = order(&["Synthesis.esp", "Swords.esp", "Town.esp"]);
        assert_eq!(plugin_notes(&lo2, &["Swords.esp".to_string(), "Town.esp".to_string()]), PluginNotes::default());
        // Synthesis.esp unreadable: the commonly patched types.
        std::fs::write(p("Synthesis.esp"), b"broken").unwrap();
        assert_eq!(plugin_notes(&lo, &["Swords.esp".to_string()]).synthesis, Some(vec!["оружие", "рецепты"]));
        assert_eq!(plugin_notes(&lo, &["Stamina.esl".to_string()]).synthesis, None);
        let _ = std::fs::remove_dir_all(&base);
    }
}
