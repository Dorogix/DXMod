//! Mod categories («Анимации», «Текстуры», ...): what kind of mod this is, from its files,
//! the Nexus category and its name.
//!
//! Evidence, added up per category (the highest wins):
//! * **Generator outputs** (Pandora, BodySlide, DynDOLOD, ... detected by `doryx-sort`) are
//!   their own category and are never put into a section automatically.
//! * **Files**: every payload file (docs, images, FOMOD and Papyrus sources ignored) falls
//!   into one bucket by its path (`meshes/actors/**/animations` hkx = animations,
//!   `textures/landscape` = landscape, `interface/*.swf` = UI, ...); a bucket's share of the
//!   payload gives up to 8 points to its category.
//! * **What it ships**: a known framework's own files (`PapyrusUtil.dll`, `SkyUI_SE.esp`, OAR,
//!   SMP...) give 6 points to that framework's category.
//! * **Nexus category** (`.meta` `category` / `meta.ini` `nexusCategory`): 4 points (2 for
//!   broad ones such as «Models and Textures»).
//! * **Name keywords** (`patch`, `fix`, `animation`, `ENB`, ...): 3 points; patches and fixes
//!   are mostly told by their name.
//!
//! Confidence: high when the winner has at least 6 points and leads by 3, medium from 3
//! points, low below.

use std::collections::HashMap;

use crate::data::frameworks;
use crate::files::{FileSet, ModFile};
use crate::types::{Category, Confidence, NexusMeta};

/// A category DXMod knows.
#[derive(Debug, Clone, Copy)]
pub struct CategoryDef {
    pub id: &'static str,
    /// Russian title, also the name of a new section.
    pub title: &'static str,
    /// Mods of this category may be put into a section automatically.
    pub auto_section: bool,
    /// Section-name synonyms: `stem*` = a word starting with `stem`, otherwise the whole
    /// word; several words = consecutive words. Weight 2 = says it, 1 = hints.
    pub section_words: &'static [(&'static str, u8)],
    /// Mod-name keywords (same pattern syntax).
    pub name_words: &'static [&'static str],
}

/// Every category, in the order the settings list them.
pub const CATEGORIES: &[CategoryDef] = &[
    CategoryDef {
        id: "animations",
        title: "Анимации",
        auto_section: true,
        section_words: &[
            ("анимац*", 2),
            ("anim*", 2),
            ("oar", 1),
            ("dar", 1),
            ("поз", 1),
        ],
        name_words: &[
            "anim*",
            "анимац*",
            "idle*",
            "oar",
            "dar",
            "poses",
            "pose",
            "moveset*",
            "locomotion",
            "sprint*",
        ],
    },
    CategoryDef {
        id: "textures",
        title: "Текстуры",
        auto_section: true,
        section_words: &[
            ("текстур*", 2),
            ("ретекстур*", 2),
            ("texture*", 2),
            ("retex*", 2),
            ("графика", 1),
            ("графики", 1),
            ("visual*", 1),
            ("визуал*", 1),
            ("параллакс*", 1),
            ("parallax", 1),
            ("pbr", 1),
        ],
        name_words: &[
            "texture*",
            "retex*",
            "retexture*",
            "текстур*",
            "ретекстур*",
            "parallax",
            "pbr",
            "4k",
            "2k",
            "8k",
            "1k",
            "hd",
            "uhd",
        ],
    },
    CategoryDef {
        id: "models",
        title: "Модели",
        auto_section: true,
        section_words: &[
            ("модел*", 2),
            ("mesh*", 2),
            ("model*", 2),
            ("меш*", 2),
            ("предмет*", 1),
            ("обстановк*", 1),
            ("clutter", 1),
        ],
        name_words: &["mesh*", "model*", "clutter", "меш*", "модел*"],
    },
    CategoryDef {
        id: "armor-weapons",
        title: "Броня и оружие",
        auto_section: true,
        section_words: &[
            ("брон*", 2),
            ("оруж*", 2),
            ("одежд*", 2),
            ("экипир*", 2),
            ("armor*", 2),
            ("armour*", 2),
            ("weapon*", 2),
            ("cloth*", 2),
            ("outfit*", 2),
            ("артефакт*", 1),
            ("щит*", 1),
            ("shield*", 1),
        ],
        name_words: &[
            "armor*",
            "armour*",
            "weapon*",
            "sword*",
            "bow",
            "bows",
            "axe*",
            "dagger*",
            "staff",
            "staves",
            "shield*",
            "outfit*",
            "cloth*",
            "dress*",
            "robe*",
            "boots",
            "helmet*",
            "cuirass*",
            "брон*",
            "оруж*",
            "одежд*",
            "меч*",
        ],
    },
    CategoryDef {
        id: "body-physics",
        title: "Тело и физика",
        auto_section: true,
        section_words: &[
            ("тел", 2),
            ("тело", 2),
            ("тела", 2),
            ("физик*", 2),
            ("body", 2),
            ("bodies", 2),
            ("physics", 2),
            ("smp", 2),
            ("cbpc", 2),
            ("bodyslide", 2),
            ("скелет*", 2),
            ("skeleton*", 2),
        ],
        name_words: &[
            "body",
            "bodies",
            "3ba",
            "cbbe",
            "bhunp",
            "unp",
            "himbo",
            "sos",
            "tng",
            "smp",
            "hdt",
            "cbpc",
            "physics",
            "skeleton*",
            "xpmse",
            "xpmsse",
            "bodyslide",
            "тел",
            "тело",
            "физик*",
            "скелет*",
        ],
    },
    CategoryDef {
        id: "characters-npc",
        title: "Персонажи и NPC",
        auto_section: true,
        section_words: &[
            ("персонаж*", 2),
            ("нпс", 2),
            ("npc*", 2),
            ("лиц", 2),
            ("лицо", 2),
            ("волос*", 2),
            ("глаз*", 2),
            ("бров*", 1),
            ("макияж*", 2),
            ("татуир*", 2),
            ("спутник*", 2),
            ("компаньон*", 2),
            ("follower*", 2),
            ("companion*", 2),
            ("hair*", 2),
            ("face*", 1),
            ("eyes", 1),
            ("гг", 2),
            ("race menu", 2),
            ("racemenu", 2),
            ("дети", 1),
            ("child*", 1),
            ("существ*", 1),
            ("животн*", 1),
            ("creature*", 1),
        ],
        name_words: &[
            "npc*",
            "follower*",
            "companion*",
            "hair*",
            "hairstyle*",
            "eyes",
            "brows",
            "eyebrow*",
            "face*",
            "facegen",
            "preset*",
            "racemenu",
            "race*",
            "children",
            "child",
            "kids",
            "creature*",
            "dragon*",
            "horse*",
            "нпс",
            "спутни*",
            "волос*",
        ],
    },
    CategoryDef {
        id: "ui",
        title: "Интерфейс",
        auto_section: true,
        section_words: &[
            ("интерфейс*", 2),
            ("ui", 2),
            ("hud", 2),
            ("interface", 2),
            ("skyui", 2),
            ("меню", 1),
            ("menu*", 1),
            ("экран*", 1),
            ("индикатор*", 1),
            ("иконк*", 1),
            ("монитор*", 1),
            ("виджет*", 1),
            ("widget*", 1),
        ],
        name_words: &[
            "ui",
            "hud",
            "skyui",
            "interface",
            "menu*",
            "widget*",
            "icon*",
            "map",
            "font*",
            "loading",
            "screen*",
            "интерфейс*",
            "меню",
            "шрифт*",
            "иконк*",
        ],
    },
    CategoryDef {
        id: "audio",
        title: "Звук и музыка",
        auto_section: true,
        section_words: &[
            ("звук*", 2),
            ("музык*", 2),
            ("audio", 2),
            ("sound*", 2),
            ("music", 2),
            ("голос*", 1),
            ("voice*", 1),
            ("озвуч*", 2),
        ],
        name_words: &[
            "sound*",
            "audio",
            "music",
            "voice*",
            "sfx",
            "звук*",
            "музык*",
            "озвуч*",
        ],
    },
    CategoryDef {
        id: "lighting-weather",
        title: "Освещение и погода",
        auto_section: true,
        section_words: &[
            ("освещ*", 2),
            ("погод*", 2),
            ("свет*", 1),
            ("light*", 2),
            ("weather", 2),
            ("небо", 1),
            ("sky", 1),
            ("цветокор*", 1),
            ("enb light", 3),
        ],
        name_words: &[
            "light*",
            "lux",
            "weather*",
            "sky",
            "skies",
            "fog",
            "освещ*",
            "погод*",
            "свет*",
            "небо",
        ],
    },
    CategoryDef {
        id: "landscape-environment",
        title: "Ландшафт и окружение",
        auto_section: true,
        section_words: &[
            ("ландшафт*", 2),
            ("окружен*", 2),
            ("landscape*", 2),
            ("environment*", 2),
            ("трав*", 2),
            ("grass*", 2),
            ("дерев*", 2),
            ("tree*", 2),
            ("вода", 1),
            ("воды", 1),
            ("water", 2),
            ("лод*", 1),
            ("lod*", 1),
            ("сезон*", 1),
            ("season*", 1),
            ("мир", 1),
            ("terrain", 2),
            ("дорог*", 1),
            ("road*", 1),
            ("флора", 2),
            ("flora", 2),
        ],
        name_words: &[
            "landscape*",
            "terrain",
            "grass*",
            "tree*",
            "trees",
            "flora",
            "plant*",
            "water*",
            "rock*",
            "mountain*",
            "road*",
            "lod*",
            "season*",
            "snow*",
            "ландшафт*",
            "трав*",
            "дерев*",
            "вод*",
        ],
    },
    CategoryDef {
        id: "cities-locations",
        title: "Города и локации",
        auto_section: true,
        section_words: &[
            ("город*", 2),
            ("архитектур*", 2),
            ("city", 2),
            ("cities", 2),
            ("town*", 2),
            ("поселен*", 2),
            ("деревн*", 2),
            ("локац*", 2),
            ("подземел*", 2),
            ("dungeon*", 2),
            ("интерьер*", 2),
            ("interior*", 2),
            ("дома игрока", 2),
            ("location*", 2),
            ("village*", 2),
            ("брума", 1),
            ("вайтран*", 1),
            ("whiterun", 1),
            ("рифтен*", 1),
            ("riften", 1),
            ("солитьюд*", 1),
            ("solitude", 1),
            ("маркарт*", 1),
            ("markarth", 1),
            ("виндхельм*", 1),
            ("windhelm", 1),
            ("винтерхолд*", 1),
            ("winterhold", 1),
            ("фолкрит*", 1),
            ("falkreath", 1),
            ("морфал*", 1),
            ("morthal", 1),
            ("данстар*", 1),
            ("dawnstar", 1),
            ("рорикстед*", 1),
            ("rorikstead", 1),
        ],
        name_words: &[
            "city",
            "cities",
            "town*",
            "village*",
            "settlement*",
            "location*",
            "dungeon*",
            "interior*",
            "home",
            "house",
            "castle",
            "fort*",
            "inn",
            "архитектур*",
            "город*",
            "whiterun",
            "riften",
            "solitude",
            "markarth",
            "windhelm",
            "winterhold",
            "falkreath",
            "morthal",
            "dawnstar",
            "rorikstead",
            "riverwood",
            "вайтран*",
            "рифтен*",
            "солитьюд*",
            "маркарт*",
            "виндхельм*",
        ],
    },
    CategoryDef {
        id: "quests",
        title: "Квесты",
        auto_section: true,
        section_words: &[
            ("квест*", 2),
            ("сюжет*", 2),
            ("quest*", 2),
            ("story", 1),
            ("приключ*", 2),
            ("adventure*", 2),
        ],
        name_words: &["quest*", "квест*", "adventure*", "story", "storyline"],
    },
    CategoryDef {
        id: "gameplay",
        title: "Геймплей",
        auto_section: true,
        section_words: &[
            ("геймплей*", 2),
            ("gameplay", 2),
            ("механик*", 2),
            ("боев*", 2),
            ("бой", 2),
            ("combat", 2),
            ("магия", 1),
            ("маги*", 1),
            ("magic", 1),
            ("перк*", 2),
            ("perk*", 2),
            ("баланс*", 1),
            ("ребаланс*", 1),
            ("лут*", 1),
            ("loot", 1),
            ("опыт*", 1),
            ("передвиж*", 1),
            ("уклон*", 1),
            ("крафт*", 1),
            ("craft*", 1),
            ("выживан*", 2),
            ("survival", 2),
        ],
        name_words: &[
            "gameplay",
            "combat",
            "perk*",
            "magic",
            "spell*",
            "survival",
            "economy",
            "loot*",
            "craft*",
            "smithing",
            "alchemy",
            "enchant*",
            "stealth",
            "skill*",
            "level*",
            "balance",
            "rebalance",
            "overhaul",
            "боев*",
            "перк*",
        ],
    },
    CategoryDef {
        id: "frameworks",
        title: "Фреймворки и SKSE",
        auto_section: true,
        section_words: &[
            ("фреймворк*", 2),
            ("framework*", 2),
            ("библиотек*", 2),
            ("систем*", 1),
            ("skse", 2),
            ("базов*", 1),
            ("база", 1),
            ("ядро", 1),
            ("утилит*", 1),
            ("utilit*", 1),
            ("инструмент*", 1),
            ("tool*", 1),
            ("library", 2),
            ("libraries", 2),
        ],
        name_words: &[
            "framework",
            "frameworks",
            "library",
            "lib",
            "skse",
            "api",
            "util",
            "utils",
            "utility",
            "resource*",
            "фреймворк*",
        ],
    },
    CategoryDef {
        id: "fixes",
        title: "Исправления",
        auto_section: true,
        section_words: &[
            ("исправлен*", 2),
            ("фикс*", 2),
            ("fix*", 2),
            ("bugfix*", 2),
            ("баг*", 1),
            ("bug*", 1),
        ],
        name_words: &[
            "fix",
            "fixes",
            "fixed",
            "bugfix*",
            "фикс*",
            "исправлен*",
            "tweak*",
            "unofficial",
        ],
    },
    CategoryDef {
        id: "patches",
        title: "Патчи",
        auto_section: true,
        section_words: &[
            ("патч*", 2),
            ("patch*", 2),
            ("совместим*", 2),
            ("compat*", 2),
        ],
        name_words: &[
            "patch",
            "patches",
            "патч*",
            "compat*",
            "compatibility",
            "совместим*",
            "conflict*",
            "resolution",
        ],
    },
    CategoryDef {
        id: "translations",
        title: "Переводы",
        auto_section: true,
        section_words: &[
            ("перевод*", 2),
            ("русификац*", 2),
            ("translat*", 2),
            ("локализац*", 2),
        ],
        name_words: &[
            "перевод*",
            "русификац*",
            "русификатор*",
            "translation*",
            "translated",
            "localization",
            "localisation",
        ],
    },
    CategoryDef {
        id: "presets-enb",
        title: "Пресеты ENB и ReShade",
        auto_section: true,
        section_words: &[("enb", 2), ("reshade", 2), ("пресет*", 1)],
        name_words: &["enb", "reshade", "shader*", "community shaders"],
    },
    CategoryDef {
        id: "generator-output",
        title: "Вывод генераторов",
        auto_section: false,
        section_words: &[("аутпут*", 2), ("output*", 2), ("вывод*", 1)],
        name_words: &[],
    },
    CategoryDef {
        id: "other",
        title: "Разное",
        auto_section: false,
        section_words: &[("разное", 2), ("misc*", 2), ("другое", 1), ("прочее", 2)],
        name_words: &[],
    },
];

/// A category by id.
pub fn category_def(id: &str) -> Option<&'static CategoryDef> {
    CATEGORIES.iter().find(|c| c.id == id)
}

/// Whether a word pattern matches at `words[i..]`; returns the number of words matched.
fn pattern_at(pattern: &str, words: &[String], i: usize) -> Option<usize> {
    let parts: Vec<&str> = pattern.split_whitespace().collect();
    if i + parts.len() > words.len() {
        return None;
    }
    for (k, p) in parts.iter().enumerate() {
        let w = &words[i + k];
        let ok = match p.strip_suffix('*') {
            Some(stem) => w.starts_with(stem),
            None => w == p,
        };
        if !ok {
            return None;
        }
    }
    Some(parts.len())
}

/// Whether a word pattern occurs anywhere in `words`.
pub(crate) fn has_pattern(pattern: &str, words: &[String]) -> bool {
    (0..words.len()).any(|i| pattern_at(pattern, words, i).is_some())
}

/// Lower-case words of a name (shared with smart sort).
pub(crate) fn words_of(name: &str) -> Vec<String> {
    doryx_sort::mods::shared::words(name)
}

// ------------------------------------------------------------------------------- buckets

/// Where one payload file points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Bucket {
    Anim,
    Body,
    Chars,
    Armor,
    Ui,
    Transl,
    Audio,
    Voice,
    Landscape,
    City,
    Sky,
    Enb,
    Skse,
    Scripts,
    Seq,
    Textures,
    Meshes,
    Plugin,
    Archive,
    Config,
}

impl Bucket {
    fn category(self) -> &'static str {
        match self {
            Bucket::Anim => "animations",
            Bucket::Body => "body-physics",
            Bucket::Chars => "characters-npc",
            Bucket::Armor => "armor-weapons",
            Bucket::Ui => "ui",
            Bucket::Transl => "translations",
            Bucket::Audio => "audio",
            Bucket::Voice => "audio",
            Bucket::Landscape => "landscape-environment",
            Bucket::City => "cities-locations",
            Bucket::Sky => "lighting-weather",
            Bucket::Enb => "presets-enb",
            Bucket::Skse => "frameworks",
            Bucket::Scripts => "gameplay",
            Bucket::Seq => "quests",
            Bucket::Textures => "textures",
            Bucket::Meshes => "models",
            Bucket::Plugin => "",
            Bucket::Archive => "",
            Bucket::Config => "",
        }
    }

    /// How much a full share of this bucket counts (0..8).
    fn weight(self) -> f32 {
        match self {
            Bucket::Plugin | Bucket::Scripts | Bucket::Transl => 3.0,
            Bucket::Voice => 3.0,
            Bucket::Skse => 4.0,
            Bucket::Seq => 6.0,
            Bucket::Archive | Bucket::Config => 0.0,
            _ => 8.0,
        }
    }

    fn what(self) -> &'static str {
        match self {
            Bucket::Anim => "анимации (hkx, OAR/DAR, патчи движка поведения)",
            Bucket::Body => "тело, скелет, физика или BodySlide",
            Bucket::Chars => "лица, волосы, глаза или существа",
            Bucket::Armor => "броня, одежда или оружие",
            Bucket::Ui => "файлы интерфейса (interface)",
            Bucket::Transl => "файлы перевода (strings, interface/translations)",
            Bucket::Audio => "звуки и музыка",
            Bucket::Voice => "озвучка",
            Bucket::Landscape => "ландшафт, трава, деревья, вода или LOD",
            Bucket::City => "архитектура и подземелья",
            Bucket::Sky => "небо и погода",
            Bucket::Enb => "файлы ENB/ReShade",
            Bucket::Skse => "плагины SKSE",
            Bucket::Scripts => "скрипты",
            Bucket::Seq => "сцены и диалоги (seq)",
            Bucket::Textures => "текстуры",
            Bucket::Meshes => "модели",
            Bucket::Plugin => "плагины",
            Bucket::Archive => "архивы BSA",
            Bucket::Config => "настройки",
        }
    }
}

/// Files that say nothing about the mod (docs, images, FOMOD, Papyrus sources).
fn ignorable(f: &ModFile) -> bool {
    let n = &f.norm;
    let ext = f.ext();
    if n.starts_with("fomod/") || n.starts_with("docs/") || n.starts_with("readme") {
        return true;
    }
    if matches!(
        ext,
        "psc"
            | "pdb"
            | "md"
            | "pdf"
            | "url"
            | "html"
            | "htm"
            | "rtf"
            | "doc"
            | "docx"
            | "log"
            | "bak"
    ) {
        return true;
    }
    if n.starts_with("source/") || n.contains("/source/") {
        return true;
    }
    f.depth() == 0
        && matches!(
            ext,
            "txt" | "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "json" | "ini" | ""
        )
}

/// Words in asset paths and file names that mean armour, clothing or weapons.
const GEAR_WORDS: [&str; 34] = [
    "armor",
    "armour",
    "weapon",
    "sword",
    "dagger",
    "mace",
    "waraxe",
    "battleaxe",
    "warhammer",
    "greatsword",
    "claymore",
    "bow",
    "crossbow",
    "staff",
    "scabbard",
    "sheath",
    "cuirass",
    "boots",
    "gauntlet",
    "glove",
    "helmet",
    "hood",
    "circlet",
    "shield",
    "outfit",
    "cloth",
    "dress",
    "robe",
    "cloak",
    "jewel",
    "spear",
    "halberd",
    "katana",
    "quiver",
];

/// An asset folder name (first folder below `meshes/` or `textures/`, DLC folders skipped).
fn asset_bucket(dir: &str) -> Option<Bucket> {
    Some(match dir {
        "armor" | "armour" | "clothes" | "clothing" | "weapons" | "weapon" | "jewelry"
        | "cloaks" | "shields" | "backpacks" => Bucket::Armor,
        "architecture" | "dungeons" | "interiors" | "cities" | "towns" | "settlements" => {
            Bucket::City
        }
        "landscape" | "terrain" | "lod" | "water" | "plants" | "grass" | "trees" | "tileable"
        | "rocks" | "mountains" => Bucket::Landscape,
        "sky" => Bucket::Sky,
        "interface" => Bucket::Ui,
        _ => return None,
    })
}

/// `meshes/actors/...` and `textures/actors/...` (`rest` = the folders after `actors`).
fn actor_bucket(textures: bool, rest: &[&str], name: &str, path: &str) -> Bucket {
    if path.contains("/openanimationreplacer/")
        || path.contains("/dynamicanimationreplacer/")
        || path.contains("/_customconditions/")
    {
        return Bucket::Anim;
    }
    if !textures
        && (rest
            .iter()
            .any(|d| matches!(*d, "animations" | "behaviors" | "behaviours" | "_1stperson"))
            || name.starts_with("fnis_")
            || (name.ends_with(".hkx") && !name.starts_with("skeleton")))
    {
        return Bucket::Anim;
    }
    let creature = rest.first().is_some_and(|d| *d != "character");
    if creature {
        return Bucket::Chars;
    }
    let sub = rest.get(1).copied().unwrap_or("");
    match sub {
        "facegendata" | "hair" | "eyes" | "brows" | "beards" | "overlays" | "tattoos"
        | "makeup" => Bucket::Chars,
        "character assets" if path.contains("tintmask") => Bucket::Chars,
        _ if path.contains("/hair") || path.contains("/eyes/") || path.contains("facegen") => {
            Bucket::Chars
        }
        _ => Bucket::Body,
    }
}

fn bucket(f: &ModFile) -> Option<Bucket> {
    let n = f.norm.as_str();
    let ext = f.ext();
    let name = f.name();
    let under = |p: &str| n.starts_with(p);
    if f.depth() == 0 {
        return match ext {
            "esp" | "esm" | "esl" => Some(Bucket::Plugin),
            "bsa" | "ba2" => Some(Bucket::Archive),
            "fx" => Some(Bucket::Enb),
            _ => None,
        };
    }
    if under("root/") {
        return if name.starts_with("enb")
            || name.starts_with("reshade")
            || ext == "fx"
            || n.contains("/enbseries/")
            || n.contains("reshade-shaders/")
        {
            Some(Bucket::Enb)
        } else {
            Some(Bucket::Skse)
        };
    }
    if under("enbseries/") || under("reshade-shaders/") || under("enbcache/") {
        return Some(Bucket::Enb);
    }
    if under("nemesis_engine/") || under("pandora_engine/") {
        return Some(Bucket::Anim);
    }
    if under("calientetools/bodyslide/") {
        if under("calientetools/bodyslide/sliderpresets/")
            || under("calientetools/bodyslide/slidergroups/")
        {
            return Some(Bucket::Body);
        }
        let body = [
            "body", "cbbe", "3ba", "himbo", "bhunp", "uunp", "hands", "feet", "tng", "sos",
        ];
        let rest = &n["calientetools/bodyslide/".len()..];
        if body.iter().any(|w| rest.contains(w)) {
            return Some(Bucket::Body);
        }
        return Some(Bucket::Armor);
    }
    if under("skse/plugins/hdtskinnedmeshconfigs/")
        || (under("skse/plugins/") && name.starts_with("cbp"))
    {
        return Some(Bucket::Body);
    }
    if under("skse/plugins/chargen/") || under("skse/plugins/nioverride") {
        return Some(Bucket::Chars);
    }
    if under("interface/translations/") || under("strings/") {
        return Some(Bucket::Transl);
    }
    if under("interface/") {
        return Some(Bucket::Ui);
    }
    if under("sound/voice/") {
        return Some(Bucket::Voice);
    }
    if under("sound/") || under("music/") {
        return Some(Bucket::Audio);
    }
    if under("seq/") {
        return Some(Bucket::Seq);
    }
    if under("grass/") {
        return Some(Bucket::Landscape);
    }
    if under("skse/") {
        return Some(if ext == "dll" {
            Bucket::Skse
        } else {
            Bucket::Config
        });
    }
    if under("scripts/") {
        return Some(Bucket::Scripts);
    }
    let segs: Vec<&str> = n.split('/').collect();
    let top = segs[0];
    if top == "meshes" || top == "textures" {
        let textures = top == "textures";
        let mut dirs = &segs[1..segs.len() - 1];
        // DLC sub-trees (`meshes/dlc01/...`, `textures/dlc02/...`) mirror the base layout.
        if dirs
            .first()
            .is_some_and(|d| d.starts_with("dlc0") || *d == "dlc1" || *d == "dlc2")
        {
            dirs = &dirs[1..];
        }
        if dirs.first() == Some(&"actors") {
            return Some(actor_bucket(textures, &dirs[1..], name, n));
        }
        if let Some(b) = dirs.first().and_then(|d| asset_bucket(d)) {
            // New architecture is a location; its textures alone are a retexture.
            return Some(if b == Bucket::City && textures {
                Bucket::Textures
            } else {
                b
            });
        }
        if dirs.contains(&"grass") || dirs.contains(&"trees") {
            return Some(Bucket::Landscape);
        }
        // Author folders: gear words in folder or file names, weight-slider pairs (`_0.nif`).
        let gear = dirs
            .iter()
            .chain(std::iter::once(&name))
            .any(|s| GEAR_WORDS.iter().any(|w| s.contains(w)));
        if gear || (!textures && (name.ends_with("_0.nif") || name.ends_with("_1.nif"))) {
            return Some(Bucket::Armor);
        }
        if !textures && ext == "hkx" {
            return Some(Bucket::Anim);
        }
        return Some(if textures {
            Bucket::Textures
        } else {
            Bucket::Meshes
        });
    }
    if under("mcm/") || matches!(ext, "ini" | "json" | "toml" | "yaml") {
        return Some(Bucket::Config);
    }
    None
}

/// The category a top-level record group of a plugin points to (`CELL` -> locations...).
fn record_category(label: &[u8; 4]) -> &'static str {
    match label {
        b"CELL" | b"WRLD" | b"LCTN" | b"DOOR" => "cities-locations",
        b"NPC_" | b"RACE" | b"HDPT" | b"LVLN" | b"EYES" | b"HAIR" | b"VTYP" => "characters-npc",
        b"ARMO" | b"ARMA" | b"WEAP" | b"AMMO" | b"OTFT" => "armor-weapons",
        b"DIAL" | b"SCEN" | b"DLBR" | b"DLVW" | b"SMQN" | b"SMBN" | b"SMEN" => "quests",
        b"SPEL" | b"MGEF" | b"PERK" | b"ENCH" | b"GMST" | b"ALCH" | b"INGR" | b"SHOU" | b"WOOP"
        | b"AVIF" | b"LVSP" | b"EXPL" | b"PROJ" | b"HAZD" | b"COBJ" | b"LVLI" | b"CSTY"
        | b"PACK" => "gameplay",
        b"LIGH" | b"IMGS" | b"IMAD" | b"WTHR" | b"CLMT" | b"LGTM" => "lighting-weather",
        b"SOUN" | b"SNDR" | b"SNCT" | b"SOPM" | b"MUSC" | b"MUST" | b"REVB" => "audio",
        b"IDLE" | b"AACT" | b"ANIO" => "animations",
        b"GRAS" | b"TREE" | b"FLOR" | b"LTEX" | b"WATR" => "landscape-environment",
        _ => "",
    }
}

/// The category a framework a mod ships belongs to.
fn framework_category(id: &str) -> &'static str {
    match id {
        "skyui" | "uiextensions" | "iwant-widgets" => "ui",
        "racemenu" => "characters-npc",
        "smp" | "cbpc" => "body-physics",
        _ => "frameworks",
    }
}

/// Russian plural of «файл».
fn files_word(n: usize) -> String {
    let v = n % 100;
    let w = if (11..=14).contains(&v) {
        "файлов"
    } else {
        match v % 10 {
            1 => "файл",
            2..=4 => "файла",
            _ => "файлов",
        }
    };
    format!("{n} {w}")
}

struct Scores {
    pts: HashMap<&'static str, f32>,
    why: HashMap<&'static str, Vec<String>>,
}

impl Scores {
    fn add(&mut self, cat: &'static str, pts: f32, why: String) {
        if cat.is_empty() || pts <= 0.0 {
            return;
        }
        *self.pts.entry(cat).or_default() += pts;
        self.why.entry(cat).or_default().push(why);
    }
}

fn finish(id: &'static str, confidence: Confidence, reason: String) -> Category {
    let def = category_def(id).expect("known category");
    Category {
        id: def.id,
        title: def.title,
        confidence,
        reason,
    }
}

/// Classifies a mod from its files (paths relative to the mod folder; entries of its BSA
/// archives may be added, see [`crate::files::bsa_paths`]), Nexus facts and name. `read` is
/// called for root plugins only: what kinds of records they hold (their top-level groups,
/// see [`crate::plugin::top_groups`]) count like files.
pub fn classify(
    files: &[(String, u64)],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    meta: Option<NexusMeta>,
    name: &str,
) -> Category {
    let fs = FileSet::new(files);

    // 1. Generator outputs.
    let has_file = |p: &str| fs.contains(p);
    if let Some((_, title)) = doryx_sort::mods::shared::generator_output(name, &has_file) {
        let what = if title.is_empty() {
            "генератора".to_owned()
        } else {
            title.to_owned()
        };
        return finish(
            "generator-output",
            Confidence::High,
            format!("вывод {what}: собирается заново, всегда внизу списка"),
        );
    }

    let mut s = Scores {
        pts: HashMap::new(),
        why: HashMap::new(),
    };

    // 2. Files by bucket.
    let payload: Vec<&ModFile> = fs.files.iter().filter(|f| !ignorable(f)).collect();
    let mut counts: HashMap<Bucket, usize> = HashMap::new();
    for f in &payload {
        if let Some(b) = bucket(f) {
            *counts.entry(b).or_default() += 1;
        }
    }
    let tex = counts.get(&Bucket::Textures).copied().unwrap_or(0);
    let meshes = counts.get(&Bucket::Meshes).copied().unwrap_or(0);
    if tex > 0 && meshes > 0 && tex * 4 >= meshes {
        counts.remove(&Bucket::Meshes);
        *counts.entry(Bucket::Textures).or_default() += meshes;
    }
    let counted: usize = counts
        .iter()
        .filter(|(b, _)| b.weight() > 0.0)
        .map(|(_, n)| n)
        .sum();

    // What the plugins hold: record groups by size (cells, NPCs, armour, quests...).
    let mut record_bytes: HashMap<&'static str, u64> = HashMap::new();
    let mut record_total = 0u64;
    for f in fs
        .files
        .iter()
        .filter(|f| f.depth() == 0 && crate::plugin::is_plugin_name(f.name()))
    {
        let Some(data) = read(f.path) else { continue };
        for (label, size) in crate::plugin::top_groups(&data) {
            let cat = record_category(&label);
            if !cat.is_empty() {
                *record_bytes.entry(cat).or_default() += size;
                record_total += size;
            }
        }
    }
    let plugin_records = record_total > 0;

    // Plugin records decide what generic textures/meshes in an author's own folder are for
    // (an NPC replacer, a new armour...): those then count half.
    let generic_factor = if plugin_records { 0.5 } else { 1.0 };
    if counted > 0 {
        let mut by: Vec<(Bucket, usize)> = counts.iter().map(|(b, n)| (*b, *n)).collect();
        by.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (b, n) in by {
            if b.weight() <= 0.0 {
                continue;
            }
            let share = n as f32 / counted as f32;
            let w = if matches!(b, Bucket::Textures | Bucket::Meshes) {
                b.weight() * generic_factor
            } else {
                b.weight()
            };
            s.add(
                b.category(),
                share * w,
                format!("{}: {}", b.what(), files_word(n)),
            );
        }
    }
    // Plugins with nothing else of weight: a gameplay mod (or a patch, by its name).
    let only_plugins = counted > 0 && counts.get(&Bucket::Plugin).copied().unwrap_or(0) == counted;

    // Records count less when the mod also has many recognised assets (the plugin then
    // mostly places them); generic textures/meshes count half here too.
    if plugin_records {
        let code = [
            Bucket::Plugin,
            Bucket::Scripts,
            Bucket::Config,
            Bucket::Transl,
            Bucket::Skse,
        ];
        let assets: f32 = counts
            .iter()
            .filter(|(b, _)| b.weight() > 0.0 && !code.contains(b))
            .map(|(b, n)| {
                if matches!(b, Bucket::Textures | Bucket::Meshes) {
                    *n as f32 * 0.5
                } else {
                    *n as f32
                }
            })
            .sum();
        let asset_share = if counted > 0 {
            assets / counted as f32
        } else {
            0.0
        };
        let mut by: Vec<(&'static str, u64)> = record_bytes.into_iter().collect();
        by.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (cat, bytes) in by {
            let share = bytes as f32 / record_total as f32;
            s.add(
                cat,
                share * 5.0 * (1.0 - asset_share),
                format!("записи плагина: {:.0}%", share * 100.0),
            );
        }
    }

    // 3. Shipped frameworks.
    for fw in frameworks() {
        let p = &fw.provided_by;
        let ships = p.data.iter().any(|d| fs.contains(d))
            || p.root.iter().any(|r| fs.contains(&format!("root/{r}")));
        if ships {
            let tool = matches!(
                fw.id.as_str(),
                "pandora" | "nemesis" | "fnis-tool" | "bodyslide"
            );
            s.add(
                framework_category(&fw.id),
                if tool { 10.0 } else { 6.0 },
                format!("содержит {}", fw.name),
            );
        }
    }
    if fs.files.iter().any(|f| {
        f.norm.starts_with("skse/plugins/")
            && f.depth() == 2
            && (f.name().starts_with("versionlib-") || f.name().starts_with("version-"))
    }) {
        s.add("frameworks", 6.0, "содержит Address Library".into());
    }

    // 4. Nexus category.
    if let Some(cat) = meta.and_then(|m| m.category)
        && let Some((id, nexus_name, strong)) = crate::nexus::category_of(cat)
    {
        let pts = if strong { 4.0 } else { 2.0 };
        s.add(id, pts, format!("категория Nexus «{nexus_name}»"));
    }

    // 5. Name keywords.
    let words = words_of(name);
    for c in CATEGORIES {
        if let Some(p) = c.name_words.iter().find(|p| has_pattern(p, &words)) {
            let pts = match c.id {
                "patches" | "fixes" => 6.0,
                _ => 3.0,
            };
            s.add(
                c.id,
                pts,
                format!("в названии «{}»", p.trim_end_matches('*')),
            );
        }
    }
    if only_plugins && !plugin_records {
        s.add("gameplay", 1.0, "только плагины".into());
    }

    let mut ranked: Vec<(&'static str, f32)> = s.pts.iter().map(|(k, v)| (*k, *v)).collect();
    ranked.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| order(a.0).cmp(&order(b.0)))
    });
    let Some(&(best, pts)) = ranked.first() else {
        return finish(
            "other",
            Confidence::Low,
            "нет признаков: ни известных файлов, ни категории Nexus".into(),
        );
    };
    let second = ranked.get(1).map_or(0.0, |r| r.1);
    let confidence = if pts >= 6.0 && pts - second >= 3.0 {
        Confidence::High
    } else if pts >= 3.0 {
        Confidence::Medium
    } else {
        Confidence::Low
    };
    let reason = s.why.get(best).map(|w| w.join("; ")).unwrap_or_default();
    finish(best, confidence, reason)
}

/// Tie-break: the order of [`CATEGORIES`].
fn order(id: &str) -> usize {
    CATEGORIES
        .iter()
        .position(|c| c.id == id)
        .unwrap_or(usize::MAX)
}
