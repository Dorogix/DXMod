//! «Рецепты», stage B: the recipe file `<name>.dxrecipe` — a zip with
//! - `recipe.json` ([`RecipeJson`], schema 1 of the design note, appendix П1): every line of the
//!   mod list in priority order (the «Моды» screen's, lowest first; separators included, left-out
//!   mods not), each mod with its source by the decision, the recorded FOMOD choices of linked and
//!   manual mods, the plugin lists, the profile's INIs and settings;
//! - `files/mods/<mod>/…` (bundled mods, without their `meta.ini`), `files/profile/<ini>`,
//!   `files/overwrite/…`;
//! - `prints/<mod>.tsv` (`path\tsize`, `/` separators, sorted) of linked and manual mods: the
//!   player's DXMod matches FOMOD options and checks the install by them (stage D);
//! - `README.txt` (Russian).
//!
//! What stage C knows ([`super::check`]) goes along: a checked link carries the file found (id,
//! archive name, size, its version), how it was found, its state and the page's name; `adult` is the
//! check's. A link that was not checked is as the build has it (the user's pick aside).
//!
//! The zip is written to a temp file next to the target and renamed over it at the end; a cancel
//! or an error removes the temp file. Nothing else is written.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use doryx_core::text::fold_case;
use rayon::prelude::*;
use serde::Serialize;
use zip::write::SimpleFileOptions;

use super::check;
use super::fomod_choices::FomodStepChoice;
use super::scan::{Scan, ScanMod, folder_link};
use crate::api::{
    RecipeCheck, RecipeCheckRow, RecipeCheckState, RecipeExportOptions, RecipeExportPlan,
    RecipeFoundHow, RecipeModDecision as Dec, RecipeModRow, RecipeScope,
};

pub const FORMAT: &str = "dxmod-recipe";
pub const SCHEMA: u32 = 1;
/// The file extension (without the dot).
pub const EXTENSION: &str = "dxrecipe";
/// A cancelled export's error.
pub const CANCELLED: &str = "Экспорт остановлен: файл рецепта не записан.";
/// Prints walked together (the cancel is checked between such parts).
const PRINTS_AT_ONCE: usize = 64;
pub const NEXUS_MOD_URL: &str = "https://www.nexusmods.com/skyrimspecialedition/mods/";

/// `recipe.json`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeJson {
    pub format: &'static str,
    pub schema: u32,
    pub name: String,
    pub author: String,
    pub version: String,
    /// ISO, local time.
    pub created: String,
    /// DXMod's version.
    pub dxmod: String,
    pub game: GameJson,
    /// Stage C: a linked page is 18+ / none is; `null` = not known (not all pages were checked).
    pub adult: Option<bool>,
    pub base: Option<BaseJson>,
    pub profile: ProfileJson,
    /// The order of `mods`: the «Моды» screen's, lowest priority first (`modlist.txt` reversed).
    pub mod_order: &'static str,
    pub mods: Vec<ModLineJson>,
    pub plugins: PluginsJson,
    /// `files/overwrite/` when the recipe carries Overwrite.
    pub overwrite: Option<String>,
    /// A recipe made from a Nexus collection («Коллекции Nexus» E1, [`super::collection_recipe`]):
    /// what the collection has beyond schema 1 (its INI tweaks, plugin rules, per-line policies…),
    /// for stage E2. Readers of schema 1 ignore it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GameJson {
    pub id: &'static str,
    pub runtime: Option<String>,
    pub needs: Vec<&'static str>,
}

/// An addon's base: the mods whose folders appeared on or before `day`.
#[derive(Debug, Clone, Serialize)]
pub struct BaseJson {
    #[serde(rename = "type")]
    pub kind: &'static str,
    /// The build the player installs first; `null` = the author did not name it.
    pub name: Option<String>,
    pub day: String,
    /// The profile it was made from.
    pub profile: String,
    /// Lines with the source `base`.
    pub mods: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSettingsJson {
    pub local_saves: Option<bool>,
    pub local_settings: Option<bool>,
    pub automatic_archive_invalidation: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileJson {
    pub name: String,
    /// INI name → path inside the zip.
    pub files: BTreeMap<String, String>,
    pub settings: ProfileSettingsJson,
}

/// One line of the mod list.
#[derive(Debug, Clone, Serialize)]
pub struct ModLineJson {
    pub name: String,
    /// `"separator"` for a separator; absent for a mod.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fomod: Option<FomodJson>,
    /// `prints/<mod>.tsv`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub print: Option<String>,
    /// «Коллекции Nexus» E4: the collection's binary patches of this mod's files (absent for
    /// DXMod's own recipes).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<PatchJson>,
    /// E4 «как у автора» (Replicate): the author's file list of this mod — no installer, the
    /// archive's files laid out by it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hashes: Vec<HashJson>,
}

/// A collection's binary patch of one file of a mod (`ModLineJson.patches`).
#[derive(Debug, Clone, Serialize)]
pub struct PatchJson {
    /// The file inside the mod, as the collection names it (`\` or `/`).
    pub path: String,
    /// The CRC-32 of the file the author patched: 8 hex digits, upper case (as the collection
    /// wrote it when it is no CRC).
    pub crc32: String,
    /// The `.diff` inside the recipe (`files/patches/<mod>/<path>.diff`); `null`: the collection's
    /// archive did not have it.
    pub diff: Option<String>,
}

/// One file of the author's list (`ModLineJson.hashes`): its place in the mod and its hash.
#[derive(Debug, Clone, Serialize)]
pub struct HashJson {
    pub path: String,
    /// Hex.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub md5: Option<String>,
    /// XXH64 (seed 0), its 8 bytes big-endian in base64.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xxh64: Option<String>,
}

/// Where the player's DXMod takes a mod from.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum SourceJson {
    #[serde(rename_all = "camelCase")]
    Nexus {
        mod_id: i64,
        file_id: Option<i64>,
        file_name: Option<String>,
        version: Option<String>,
        /// The archive's size: Nexus's, else of the one in the author's downloads folder.
        size: Option<u64>,
        md5: Option<String>,
        policy: &'static str,
        /// How the file was found; absent: not found, or not checked.
        #[serde(skip_serializing_if = "Option::is_none")]
        found: Option<RecipeFoundHow>,
        /// Its state on Nexus; absent: not checked.
        #[serde(skip_serializing_if = "Option::is_none")]
        state: Option<RecipeCheckState>,
        /// The mod's name on Nexus.
        #[serde(skip_serializing_if = "Option::is_none")]
        page_name: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Manual {
        url: Option<String>,
        file_name: Option<String>,
        size: Option<u64>,
        /// The author's instructions (a collection's `direct` / `browse` / `manual` source).
        #[serde(skip_serializing_if = "Option::is_none")]
        instructions: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Bundle {
        path: String,
        files: u64,
        bytes: u64,
    },
    Generated {
        tool: String,
    },
    Game {
        needs: &'static str,
    },
    Dxmod {
        feature: String,
    },
    Base,
}

#[derive(Debug, Clone, Serialize)]
pub struct FomodJson {
    pub from: &'static str,
    pub archive: String,
    pub steps: Vec<FomodStepChoice>,
    /// Per step, the options' indices in their group (`-1`: not known), as a collection records
    /// them; absent for DXMod's own records.
    #[serde(rename = "optionIdx", skip_serializing_if = "Option::is_none")]
    pub option_idx: Option<Vec<Vec<i64>>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LockedJson {
    pub name: String,
    pub index: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginsJson {
    pub loadorder: Vec<String>,
    pub active: Vec<String>,
    pub locked: Vec<LockedJson>,
}

pub fn print_path(name: &str) -> String {
    format!("prints/{name}.tsv")
}

pub fn bundle_path(name: &str) -> String {
    format!("files/mods/{name}/")
}

/// Where a collection's patches of mod `name` go in the recipe.
pub fn patches_path(name: &str) -> String {
    format!("files/patches/{name}/")
}

/// The scan's mods paired with their plan rows (separators have none).
pub fn lines<'a>(
    scan: &'a Scan,
    plan: &'a RecipeExportPlan,
) -> Vec<(&'a ScanMod, Option<&'a RecipeModRow>)> {
    let mut rows = plan.rows.iter();
    scan.mods
        .iter()
        .map(|m| (m, if m.is_mod() { rows.next() } else { None }))
        .collect()
}

/// Files and bytes of the bundled mods as they go into the zip (by mod folder).
pub type Bundles = HashMap<String, (u64, u64)>;

/// What the check says of the linked mods, and the user's picks (by folded mod folder).
struct Known<'a> {
    rows: HashMap<String, &'a RecipeCheckRow>,
    picks: HashMap<String, i64>,
}

impl<'a> Known<'a> {
    fn of(check: &'a RecipeCheck, opts: &RecipeExportOptions) -> Known<'a> {
        Known {
            rows: check::by_mod(check),
            picks: check::picks(opts),
        }
    }

    fn row(&self, name: &str) -> Option<&'a RecipeCheckRow> {
        self.rows.get(fold_case(name).as_ref()).copied()
    }
}

/// The source of a linked mod: the file the check found (or the user's pick), else what the build
/// knows.
fn nexus_source(m: &ScanMod, r: &RecipeModRow, known: &Known<'_>) -> Option<SourceJson> {
    let n = r.nexus.as_ref()?;
    let row = known.row(&r.name);
    let how = row.and_then(|c| c.how);
    let file = row.and_then(|c| c.file.as_ref());
    // A pick nothing is known about (no kept answer): its id alone, unless it is the build's file.
    let blind = (how == Some(RecipeFoundHow::User) && file.is_none())
        .then(|| known.picks.get(fold_case(&r.name).as_ref()).copied())
        .flatten()
        .filter(|id| n.file_id != Some(*id));
    // What the build knows is of the file it has: not of one the user picked; the name and size of
    // its archive not of one guessed by the version either. Nexus gives no name for newer uploads
    // (`fileName` "": a storage path), so the build's own one fills in where it is the same file.
    let picked = how == Some(RecipeFoundHow::User);
    let guessed = picked || how == Some(RecipeFoundHow::Version);
    let (file_id, file_name, version, size) = match (file, blind) {
        (Some(f), _) => (
            Some(f.file_id),
            Some(f.file_name.clone())
                .filter(|s| !s.is_empty())
                .or_else(|| n.file_name.clone().filter(|_| !guessed)),
            f.version.clone().or_else(|| n.version.clone().filter(|_| !picked)),
            f.bytes.or(m.archive_size.filter(|_| !guessed)),
        ),
        (None, Some(id)) => (Some(id), None, None, None),
        (None, None) => (n.file_id, n.file_name.clone(), n.version.clone(), m.archive_size),
    };
    Some(SourceJson::Nexus {
        mod_id: n.mod_id,
        file_id,
        file_name,
        version,
        size,
        md5: None,
        policy: "exact",
        found: how,
        state: row.map(|c| c.state).filter(|s| *s != RecipeCheckState::Unchecked),
        page_name: row.and_then(|c| c.page_name.clone()),
    })
}

fn source_of(
    m: &ScanMod,
    r: &RecipeModRow,
    bundles: &Bundles,
    known: &Known<'_>,
) -> Option<SourceJson> {
    Some(match r.decision {
        Dec::LeaveOut => return None,
        Dec::Link => nexus_source(m, r, known)?,
        Dec::Manual => SourceJson::Manual {
            url: r.url.clone(),
            file_name: m.archive.clone(),
            size: m.archive_size,
            instructions: None,
        },
        Dec::Bundle => {
            let (files, bytes) = bundles.get(&m.name).copied().unwrap_or_default();
            SourceJson::Bundle {
                path: bundle_path(&m.name),
                files,
                bytes,
            }
        }
        Dec::Rebuild => SourceJson::Generated {
            tool: m.tool.clone().unwrap_or_else(|| "other".into()),
        },
        Dec::Requirement => SourceJson::Game {
            needs: m.needs.unwrap_or("anniversary-edition"),
        },
        Dec::Dxmod => SourceJson::Dxmod {
            feature: m.feature.clone().unwrap_or_else(|| "other".into()),
        },
        Dec::Base => SourceJson::Base,
    })
}

/// The named base build of an addon.
fn base_name(opts: &RecipeExportOptions) -> Option<&str> {
    Some(opts.base_name.trim()).filter(|n| !n.is_empty())
}

/// `recipe.json` of the plan.
pub fn recipe_json(
    scan: &Scan,
    plan: &RecipeExportPlan,
    opts: &RecipeExportOptions,
    check: &RecipeCheck,
    bundles: &Bundles,
    created: String,
) -> RecipeJson {
    let known = Known::of(check, opts);
    let mut mods = Vec::new();
    for (m, r) in lines(scan, plan) {
        let Some(r) = r else {
            mods.push(ModLineJson {
                name: m.name.clone(),
                kind: Some("separator"),
                enabled: m.enabled,
                source: None,
                fomod: None,
                print: None,
                patches: Vec::new(),
                hashes: Vec::new(),
            });
            continue;
        };
        let Some(source) = source_of(m, r, bundles, &known) else { continue };
        let fetched = matches!(r.decision, Dec::Link | Dec::Manual);
        mods.push(ModLineJson {
            name: m.name.clone(),
            kind: None,
            enabled: m.enabled,
            source: Some(source),
            fomod: m.fomod.as_ref().filter(|_| fetched).map(|f| FomodJson {
                from: "recorded",
                archive: f.archive.clone(),
                steps: f.steps.clone(),
                option_idx: None,
            }),
            print: fetched.then(|| print_path(&m.name)),
            patches: Vec::new(),
            hashes: Vec::new(),
        });
    }
    let decided = super::plan::decisions(plan);
    let (loadorder, active, locked) = super::plan::recipe_plugins(scan, &decided);
    let base = match (opts.scope, plan.base_day.as_ref()) {
        (RecipeScope::Addon, Some(day)) => Some(BaseJson {
            kind: "base-day",
            name: base_name(opts).map(str::to_string),
            day: day.clone(),
            profile: scan.profile.clone(),
            mods: plan.rows.iter().filter(|r| r.decision == Dec::Base).count(),
        }),
        _ => None,
    };
    let files = if opts.profile_ini {
        scan.inis
            .iter()
            .map(|n| (n.clone(), format!("files/profile/{n}")))
            .collect()
    } else {
        BTreeMap::new()
    };
    RecipeJson {
        format: FORMAT,
        schema: SCHEMA,
        name: opts.name.trim().to_string(),
        author: opts.author.trim().to_string(),
        version: opts.version.trim().to_string(),
        created,
        dxmod: env!("CARGO_PKG_VERSION").to_string(),
        game: GameJson {
            id: "skyrimse",
            runtime: scan.runtime.clone(),
            needs: if scan.needs_anniversary {
                vec!["anniversary-edition"]
            } else {
                Vec::new()
            },
        },
        adult: check.adult,
        base,
        profile: ProfileJson {
            name: scan.profile.clone(),
            files,
            settings: ProfileSettingsJson {
                local_saves: scan.local_saves,
                local_settings: scan.local_settings,
                automatic_archive_invalidation: scan.archive_invalidation,
            },
        },
        mod_order: "priority-ascending",
        mods,
        plugins: PluginsJson {
            loadorder,
            active,
            locked: locked
                .into_iter()
                .map(|(name, index)| LockedJson { name, index })
                .collect(),
        },
        overwrite: (opts.overwrite && scan.overwrite_files > 0).then(|| "files/overwrite/".into()),
        collection: None,
    }
}

/// Any text inside BBCode (names of the recipe, of mods, of pages, versions): one line, no
/// brackets — they are tags there («[RMB SPID] Core Framework» → «(RMB SPID) Core Framework»).
pub fn bb_text(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '[' => '(',
            ']' => ')',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

/// An address inside `[url=…]`: brackets, spaces and control characters percent-encoded, so the
/// tag stays whole.
pub fn bb_url(u: &str) -> String {
    let mut out = String::with_capacity(u.len());
    for c in u.trim().chars() {
        if c == '[' || c == ']' || c.is_whitespace() || c.is_control() {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `25.11.2026 14:05`, local time, of an ISO time.
fn day_time(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|t| t.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string())
        .unwrap_or_else(|_| iso.to_string())
}

/// How many mods of a check are in `state`.
fn in_state(check: &RecipeCheck, state: RecipeCheckState) -> usize {
    check.rows.iter().filter(|r| r.state == state).count()
}

/// The BBCode for the recipe's Nexus page: what it needs, with links (the pages' names as Nexus
/// gives them, where they were checked), the 18+ line and what was not checked.
pub fn nexus_page(
    plan: &RecipeExportPlan,
    opts: &RecipeExportOptions,
    check: &RecipeCheck,
) -> String {
    let known = check::by_mod(check);
    let linked: Vec<&RecipeModRow> = plan
        .rows
        .iter()
        .filter(|r| r.decision == Dec::Link && r.nexus.is_some())
        .collect();
    let manual: Vec<&RecipeModRow> = plan.rows.iter().filter(|r| r.decision == Dec::Manual).collect();
    let author = if opts.author.trim().is_empty() {
        "не указан"
    } else {
        opts.author.trim()
    };
    let mut out = vec![
        format!("[size=5][b]{}[/b][/size]", bb_text(opts.name.trim())),
        format!(
            "Версия {} · автор {}",
            bb_text(opts.version.trim()),
            bb_text(author)
        ),
        String::new(),
        if opts.scope == RecipeScope::Addon {
            format!(
                "Дополнение: сначала поставьте основную сборку{}, потом этот рецепт через DXMod.",
                base_name(opts)
                    .map(|n| format!(" «{}»", bb_text(n)))
                    .unwrap_or_default()
            )
        } else {
            "Полный рецепт: ставится через DXMod в новый профиль.".into()
        },
        String::new(),
        format!("[b]Моды с Nexus ({})[/b]", linked.len()),
        "[list]".into(),
    ];
    let mut per_page: HashMap<i64, usize> = HashMap::new();
    for n in linked.iter().filter_map(|r| r.nexus.as_ref()) {
        *per_page.entry(n.mod_id).or_default() += 1;
    }
    for r in &linked {
        let Some(n) = r.nexus.as_ref() else { continue };
        let row = known.get(fold_case(&r.name).as_ref());
        let file = row.and_then(|c| c.file.as_ref());
        let name = match row.and_then(|c| c.page_name.as_deref()) {
            // Several mods of one page: told apart by their files.
            Some(p) if per_page.get(&n.mod_id).is_some_and(|c| *c > 1) => format!(
                "{} — {}",
                bb_text(p),
                file.map(|f| bb_text(&f.name))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| bb_text(&r.name))
            ),
            Some(p) => bb_text(p),
            None => bb_text(&r.name),
        };
        // The build's version is not of a file the user picked.
        let picked = row.is_some_and(|c| c.how == Some(RecipeFoundHow::User));
        let version = file
            .and_then(|f| f.version.as_deref())
            .or_else(|| n.version.as_deref().filter(|_| !picked))
            .map(bb_text);
        out.push(format!(
            "[*][url={}]{name}[/url]{}",
            bb_url(&format!("{NEXUS_MOD_URL}{}", n.mod_id)),
            version.map(|v| format!(" {v}")).unwrap_or_default()
        ));
    }
    out.push("[/list]".into());
    if !manual.is_empty() {
        out.push(String::new());
        out.push(format!("[b]Скачать вручную ({})[/b]", manual.len()));
        out.push("[list]".into());
        for r in &manual {
            out.push(match &r.url {
                Some(u) => format!("[*][url={}]{}[/url]", bb_url(u), bb_text(&r.name)),
                None => format!("[*]{} — ссылки нет", bb_text(&r.name)),
            });
        }
        out.push("[/list]".into());
    }
    let game = plan.rows.iter().any(|r| r.decision == Dec::Requirement) || plan.game.needs_anniversary;
    let rebuild: Vec<String> = plan
        .rows
        .iter()
        .filter(|r| r.decision == Dec::Rebuild)
        .map(|r| bb_text(&r.name))
        .collect();
    if game || !rebuild.is_empty() {
        out.push(String::new());
        if game {
            out.push(format!(
                "[b]Нужна игра:[/b] Skyrim Special Edition{}{}.",
                if plan.game.needs_anniversary { " с Anniversary Edition" } else { "" },
                plan.game
                    .runtime
                    .as_deref()
                    .map(|r| format!(", версия {}", bb_text(r)))
                    .unwrap_or_default()
            ));
        }
        if !rebuild.is_empty() {
            out.push(format!(
                "[b]Пересобрать после установки ({}):[/b] {}.",
                rebuild.len(),
                rebuild.join(", ")
            ));
        }
    }
    if check.adult == Some(true) {
        out.push(String::new());
        out.push(format!(
            "[b]18+:[/b] в рецепте есть моды для взрослых ({}).",
            check.adult_mods
        ));
    }
    let unchecked = in_state(check, RecipeCheckState::Unchecked);
    if unchecked > 0 {
        out.push(String::new());
        out.push(format!(
            "Не проверено на Nexus: {unchecked} из {}. Эти файлы могли удалить или убрать в архив.",
            check.rows.len()
        ));
    }
    out.join("\n")
}

/// What `README.txt` says of the check: what was checked and when (empty without links).
fn readme_check(check: &RecipeCheck) -> String {
    use RecipeCheckState as S;
    if check.rows.is_empty() {
        return String::new();
    }
    let (total, unchecked) = (check.rows.len(), in_state(check, S::Unchecked));
    if unchecked == total {
        return "Проверка на Nexus: моды с Nexus перед экспортом не проверялись.\r\n".into();
    }
    let parts: Vec<String> = [
        ("на месте", S::Ok),
        ("среди старых версий", S::Old),
        ("в архиве", S::Archived),
        ("файл удалён", S::Removed),
        ("файл не выбран", S::Choose),
        ("файл не найден", S::NotFound),
        ("страница не видна", S::PageGone),
        ("не проверено", S::Unchecked),
    ]
    .into_iter()
    .map(|(what, s)| (what, in_state(check, s)))
    .filter(|(_, n)| *n > 0)
    .map(|(what, n)| format!("{what} — {n}"))
    .collect();
    format!(
        "Проверка на Nexus: проверено {} из {total}{}. Моды: {}. {}\r\n",
        total - unchecked,
        check
            .checked_at
            .as_deref()
            .map(|t| format!(", самый старый ответ — {}", day_time(t)))
            .unwrap_or_default(),
        parts.join(", "),
        match check.adult {
            Some(true) => "Есть моды 18+.",
            Some(false) => "Модов 18+ нет.",
            None => "Есть ли моды 18+, неизвестно.",
        }
    )
}

/// `README.txt`.
pub fn readme(json: &RecipeJson, plan: &RecipeExportPlan, check: &RecipeCheck) -> String {
    let count = |d: Dec| plan.rows.iter().filter(|r| r.decision == d).count();
    let author = if json.author.is_empty() { "не указан" } else { json.author.as_str() };
    let created = chrono::DateTime::parse_from_rfc3339(&json.created)
        .map(|t| t.format("%d.%m.%Y %H:%M").to_string())
        .unwrap_or_else(|_| json.created.clone());
    let mut s = String::new();
    s.push_str("Рецепт сборки DXMod\r\n===================\r\n\r\n");
    s.push_str(&format!(
        "«{}», версия {}, автор {author}.\r\nСделан {created} в DXMod {} из профиля «{}».\r\n\r\n",
        json.name,
        json.version,
        json.dxmod,
        json.profile.name
    ));
    s.push_str(
        "Что это. Рецепт — список модов сборки в точном порядке (с разделами, включёнными модами, \
         порядком и замками плагинов) и то, откуда взять каждый мод. Моды с Nexus и других сайтов \
         внутри не лежат: игрок скачивает их сам, по ссылкам из рецепта. Внутри — только файлы, \
         которые автор рецепта положил сам.\r\n\r\n",
    );
    match &json.base {
        Some(b) => s.push_str(&format!(
            "Это дополнение. Сначала поставьте основную сборку{} как обычно (у автора рецепта её моды \
             появились по {} включительно, их {}), потом этот рецепт.\r\n\r\n",
            b.name.as_deref().map(|n| format!(" «{n}»")).unwrap_or_default(),
            chrono::NaiveDate::parse_from_str(&b.day, "%Y-%m-%d")
                .map(|d| d.format("%d.%m.%Y").to_string())
                .unwrap_or_else(|_| b.day.clone()),
            b.mods
        )),
        None => s.push_str("Это полный рецепт: он ставится в новый профиль.\r\n\r\n"),
    }
    s.push_str(
        "Как поставить. Рецепт ставится через DXMod (DORYX Mod Manager): откройте в нём «Рецепты» \
         и выберите этот файл. Распаковывать его вручную не нужно.\r\n\r\n",
    );
    s.push_str("Что внутри:\r\n");
    s.push_str("- recipe.json — список модов, плагинов и откуда брать каждый мод;\r\n");
    s.push_str("- files/ — файлы автора рецепта (свои моды, настройки профиля, Overwrite), если он их положил;\r\n");
    s.push_str("- prints/ — отпечатки модов (файлы и размеры): по ним DXMod подберёт варианты установщиков и проверит установку.\r\n\r\n");
    s.push_str(&format!(
        "Состав: с Nexus — {}, скачать вручную — {}, файлы автора — {}, пересобрать (вывод генераторов) — {}, \
         контент игры — {}, делает DXMod — {}, из основной сборки — {}.\r\n",
        count(Dec::Link),
        count(Dec::Manual),
        count(Dec::Bundle),
        count(Dec::Rebuild),
        count(Dec::Requirement),
        count(Dec::Dxmod),
        count(Dec::Base)
    ));
    if let Some(r) = &json.game.runtime {
        s.push_str(&format!(
            "Игра: Skyrim Special Edition {r}{}.\r\n",
            if json.game.needs.contains(&"anniversary-edition") {
                ", нужна Anniversary Edition"
            } else {
                ""
            }
        ));
    }
    s.push_str(&readme_check(check));
    s
}

/// A file name for the save dialog: `suggested` without the characters Windows forbids, never a
/// reserved device name, with the `.dxrecipe` extension.
pub fn safe_file_name(suggested: &str) -> String {
    let mapped: String = suggested
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let ext = format!(".{EXTENSION}");
    let mut s = mapped.trim();
    if s.len() >= ext.len()
        && s.is_char_boundary(s.len() - ext.len())
        && s[s.len() - ext.len()..].eq_ignore_ascii_case(&ext)
    {
        s = &s[..s.len() - ext.len()];
    }
    let cut: String = s.trim().trim_end_matches(['.', ' ']).chars().take(120).collect();
    let mut s = cut.trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() {
        s = "Рецепт".into();
    }
    if device_name(&s) {
        s.insert(0, '_');
    }
    format!("{s}{ext}")
}

/// A name Windows keeps for a device (`CON`, `COM1.txt` …).
pub fn device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}

/// A file of a folder tree: (path with `/`, absolute path, size).
pub type TreeFile = (String, PathBuf, u64);

/// The files of a folder tree, sorted; `meta.ini` at the root left out when `skip_meta`; links to
/// folders are not followed. A folder that cannot be read is an error: a recipe never silently
/// misses files.
pub fn tree_files(dir: &Path, skip_meta: bool) -> Result<Vec<TreeFile>, String> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = stack.pop() {
        let unread = |e: std::io::Error| format!("Папка не прочитана: {} — {e}", d.display());
        for e in std::fs::read_dir(&d).map_err(unread)? {
            let e = e.map_err(unread)?;
            let ft = e.file_type().map_err(unread)?;
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if ft.is_dir() {
                stack.push((e.path(), rel));
                continue;
            }
            let own_meta = skip_meta && prefix.is_empty() && name.eq_ignore_ascii_case("meta.ini");
            if own_meta || folder_link(&e) {
                continue;
            }
            let size = if ft.is_symlink() {
                std::fs::metadata(e.path()).map_err(unread)?.len()
            } else {
                e.metadata().map_err(unread)?.len()
            };
            out.push((rel, e.path(), size));
        }
    }
    out.sort_by_cached_key(|f| fold_case(&f.0).into_owned());
    Ok(out)
}

/// The print of a mod folder (`path\tsize` lines).
pub fn print_of(dir: &Path) -> Result<String, String> {
    let mut s = String::new();
    for (rel, _, size) in tree_files(dir, true)? {
        s.push_str(&rel);
        s.push('\t');
        s.push_str(&size.to_string());
        s.push('\n');
    }
    Ok(s)
}

static TMP: AtomicU64 = AtomicU64::new(0);

/// The temp file of a recipe: next to it, hidden by its dot.
pub fn temp_path(target: &Path) -> PathBuf {
    let dir = target.parent().unwrap_or(Path::new("."));
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    dir.join(format!(
        ".{name}.dxmod-tmp.{}.{}",
        std::process::id(),
        TMP.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Temp files of `target` a power cut left next to it (untouched for ten minutes: a running
/// export writes all the time) are removed.
pub(super) fn clean_leftovers(target: &Path) {
    let Some(dir) = target.parent() else { return };
    let Some(name) = target.file_name().map(|n| n.to_string_lossy().into_owned()) else { return };
    let prefix = format!(".{name}.dxmod-tmp.");
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let ours = n
            .strip_prefix(&prefix)
            .and_then(|r| r.split_once('.'))
            .is_some_and(|(pid, k)| {
                [pid, k].iter().all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
            });
        let old = e
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() > 600);
        if ours && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Removes the temp file unless the recipe was put in place.
pub(super) struct TempGuard(pub(super) Option<PathBuf>);

impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Formats that are compressed already: stored as they are.
fn stored(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(
        ext.as_str(),
        "bsa" | "ba2" | "7z" | "zip" | "rar" | "gz" | "png" | "jpg" | "jpeg" | "ogg" | "mp3" | "fuz" | "xwm" | "bik" | "mp4" | "webm"
    )
}

fn options_for(name: &str, size: u64) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(if stored(name) {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        })
        .large_file(size >= u64::from(u32::MAX))
}

/// What the writer reports.
pub struct Progress<'a> {
    pub cancelled: &'a dyn Fn() -> bool,
    /// (fraction 0..1, detail).
    pub report: &'a dyn Fn(f64, &str),
}

impl Progress<'_> {
    pub(super) fn check(&self) -> Result<(), String> {
        if (self.cancelled)() {
            Err(CANCELLED.into())
        } else {
            Ok(())
        }
    }
}

pub(super) type Zip = zip::ZipWriter<BufWriter<std::fs::File>>;

pub(super) fn zip_err(what: &str, e: impl std::fmt::Display) -> String {
    format!("Рецепт не записан ({what}): {e}")
}

pub(super) fn add_bytes(z: &mut Zip, name: &str, data: &[u8]) -> Result<(), String> {
    z.start_file(name, options_for(name, data.len() as u64))
        .map_err(|e| zip_err(name, e))?;
    z.write_all(data).map_err(|e| zip_err(name, e))
}

/// Copies one file into the zip in chunks (the cancel is checked between them).
pub(super) fn add_file(
    z: &mut Zip,
    name: &str,
    src: &Path,
    size: u64,
    p: &Progress<'_>,
    copied: &mut u64,
    on_chunk: &dyn Fn(u64),
) -> Result<(), String> {
    let mut f = std::fs::File::open(src)
        .map_err(|e| format!("Файл не прочитан: {} — {e}", src.display()))?;
    z.start_file(name, options_for(name, size))
        .map_err(|e| zip_err(name, e))?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        p.check()?;
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("Файл не прочитан: {} — {e}", src.display()))?;
        if n == 0 {
            break;
        }
        z.write_all(&buf[..n]).map_err(|e| zip_err(name, e))?;
        *copied += n as u64;
        on_chunk(*copied);
    }
    Ok(())
}

/// Writes the recipe of `plan` to `target` (temp file next to it, then a rename over it).
/// Returns the size of the file.
pub fn write(
    scan: &Scan,
    plan: &RecipeExportPlan,
    opts: &RecipeExportOptions,
    check: &RecipeCheck,
    target: &Path,
    p: &Progress<'_>,
) -> Result<u64, String> {
    p.check()?;
    (p.report)(0.02, "Список модов");
    let pairs = lines(scan, plan);

    // The user's own files: the bundled mods and Overwrite.
    let mut own: Vec<TreeFile> = Vec::new();
    let mut bundles = Bundles::new();
    for (m, r) in &pairs {
        if r.is_some_and(|r| r.decision == Dec::Bundle) {
            let files = tree_files(&scan.mods_dir.join(&m.name), true)?;
            bundles.insert(
                m.name.clone(),
                (files.len() as u64, files.iter().map(|f| f.2).sum()),
            );
            let base = bundle_path(&m.name);
            own.extend(
                files
                    .into_iter()
                    .map(|(rel, abs, size)| (format!("{base}{rel}"), abs, size)),
            );
        }
    }
    if opts.overwrite && scan.overwrite_dir.is_dir() {
        own.extend(
            tree_files(&scan.overwrite_dir, false)?
                .into_iter()
                .map(|(rel, abs, size)| (format!("files/overwrite/{rel}"), abs, size)),
        );
    }

    let created = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let json = recipe_json(scan, plan, opts, check, &bundles, created);
    let data = serde_json::to_vec_pretty(&json).map_err(|e| zip_err("recipe.json", e))?;
    clean_leftovers(target);
    let tmp = temp_path(target);
    let file = std::fs::File::create(&tmp)
        .map_err(|e| format!("Файл рецепта не создан: {} — {e}", tmp.display()))?;
    let mut guard = TempGuard(Some(tmp.clone()));
    let mut z = zip::ZipWriter::new(BufWriter::with_capacity(1 << 20, file));
    add_bytes(&mut z, "recipe.json", &data)?;
    add_bytes(&mut z, "README.txt", readme(&json, plan, check).as_bytes())?;
    p.check()?;

    // Prints of the mods the player downloads.
    let fetched: Vec<&ScanMod> = pairs
        .iter()
        .filter(|(_, r)| r.is_some_and(|r| matches!(r.decision, Dec::Link | Dec::Manual)))
        .map(|(m, _)| *m)
        .collect();
    for (i, part) in fetched.chunks(PRINTS_AT_ONCE).enumerate() {
        p.check()?;
        (p.report)(
            0.05 + 0.3 * (i * PRINTS_AT_ONCE) as f64 / fetched.len() as f64,
            "Отпечатки файлов",
        );
        let prints: Vec<String> = part
            .par_iter()
            .map(|m| print_of(&scan.mods_dir.join(&m.name)))
            .collect::<Result<_, _>>()?;
        for (m, print) in part.iter().zip(&prints) {
            add_bytes(&mut z, &print_path(&m.name), print.as_bytes())?;
        }
    }

    let total: u64 = own.iter().map(|o| o.2).sum::<u64>().max(1);
    let mut copied = 0u64;
    let report = |done: u64| (p.report)(0.35 + 0.55 * (done as f64 / total as f64).min(1.0), "Свои файлы");
    for (name, abs, size) in &own {
        add_file(&mut z, name, abs, *size, p, &mut copied, &report)?;
    }
    if opts.profile_ini {
        p.check()?;
        (p.report)(0.92, "Настройки профиля");
        for n in &scan.inis {
            let abs = scan.profile_dir.join(n);
            let size = std::fs::metadata(&abs).map_or(0, |m| m.len());
            add_file(&mut z, &format!("files/profile/{n}"), &abs, size, p, &mut copied, &|_| {})?;
        }
    }

    p.check()?;
    (p.report)(0.96, "Запись файла");
    let w = z.finish().map_err(|e| zip_err("zip", e))?;
    let file = w.into_inner().map_err(|e| zip_err("zip", e.error()))?;
    file.sync_all().map_err(|e| zip_err("zip", e))?;
    drop(file);
    p.check()?;
    crate::timeline::store::durable_rename(&tmp, target)
        .map_err(|e| format!("Рецепт не записан: {} — {e}", target.display()))?;
    guard.0 = None;
    Ok(std::fs::metadata(target).map_or(0, |m| m.len()))
}
