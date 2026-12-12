//! What may be linked (design note §4): assets the game only reads, ≥ the size threshold, in
//! mod folders that are not generator outputs. Everything else is out, with a reason.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::fsops::ATTR_NEVER;

/// Kinds of linkable files (`DedupKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Textures,
    Meshes,
    Animations,
    Sounds,
    Scripts,
    Archives,
    Interface,
    Code,
    /// BodySlide shape data (`CalienteTools\`), only on request.
    Bodyslide,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Textures,
        Kind::Meshes,
        Kind::Animations,
        Kind::Sounds,
        Kind::Scripts,
        Kind::Archives,
        Kind::Interface,
        Kind::Code,
        Kind::Bodyslide,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Kind::Textures => "textures",
            Kind::Meshes => "meshes",
            Kind::Animations => "animations",
            Kind::Sounds => "sounds",
            Kind::Scripts => "scripts",
            Kind::Archives => "archives",
            Kind::Interface => "interface",
            Kind::Code => "code",
            Kind::Bodyslide => "bodyslide",
        }
    }

    /// Russian name for texts.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Textures => "текстуры",
            Kind::Meshes => "модели",
            Kind::Animations => "анимации",
            Kind::Sounds => "звуки",
            Kind::Scripts => "скрипты",
            Kind::Archives => "архивы",
            Kind::Interface => "интерфейс",
            Kind::Code => "библиотеки SKSE",
            Kind::Bodyslide => "заготовки BodySlide",
        }
    }

    /// The default set: everything except the BodySlide shape data.
    pub fn defaults() -> BTreeSet<Kind> {
        Kind::ALL.into_iter().filter(|k| *k != Kind::Bodyslide).collect()
    }
}

/// Why a file is not linked (`DedupSkipReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    GeneratorOutput,
    GeneratorTarget,
    Overwrite,
    Root,
    Config,
    Plugin,
    ToolData,
    BodyslideOff,
    Small,
    Attributes,
    Security,
    OtherVolume,
    InUse,
    Changed,
    LinkLimit,
}

impl Reason {
    pub fn id(self) -> &'static str {
        match self {
            Reason::GeneratorOutput => "generator-output",
            Reason::GeneratorTarget => "generator-target",
            Reason::Overwrite => "overwrite",
            Reason::Root => "root",
            Reason::Config => "config",
            Reason::Plugin => "plugin",
            Reason::ToolData => "tool-data",
            Reason::BodyslideOff => "bodyslide-off",
            Reason::Small => "small",
            Reason::Attributes => "attributes",
            Reason::Security => "security",
            Reason::OtherVolume => "other-volume",
            Reason::InUse => "in-use",
            Reason::Changed => "changed",
            Reason::LinkLimit => "link-limit",
        }
    }

    /// The honest Russian text of a skip (§7).
    pub fn text(self) -> &'static str {
        match self {
            Reason::GeneratorOutput => "Вывод генератора: следующий запуск перепишет его, поэтому он не связывается.",
            Reason::GeneratorTarget => "Этот путь пишет генератор (он есть в выводе генератора): не связывается.",
            Reason::Overwrite => "Overwrite: туда пишут игра и программы, не связывается.",
            Reason::Root => "Root: эти файлы попадают в папку игры, игра и ENB пишут туда, не связываются.",
            Reason::Config => "Настройки, логи и прочие не-ресурсы не связываются.",
            Reason::Plugin => "Плагины правят xEdit, Creation Kit и Synthesis: не связываются.",
            Reason::ToolData => "Данные SKSE-плагинов, MCM и рабочие папки инструментов: туда пишут во время игры, не связываются.",
            Reason::BodyslideOff => "Заготовки BodySlide (CalienteTools) выключены в настройках: Outfit Studio сохраняет их «на месте».",
            Reason::Small => "Файл меньше порога: экономии почти нет.",
            Reason::Attributes => "У копий разные атрибуты или файл сжат/зашифрован/разрежен — связать их значило бы изменить одну из них. Пропущено.",
            Reason::Security => "У копий разные права доступа — связать их значило бы изменить одну из них. Пропущено.",
            Reason::OtherVolume => "Копия на другом диске — жёсткая ссылка возможна только в пределах одного диска.",
            Reason::InUse => "Файл занят другой программой — пропущен, повторите позже.",
            Reason::Changed => "Файл изменился после поиска — пропущен. Запустите поиск ещё раз.",
            Reason::LinkLimit => "У одного файла не может быть больше 1023 имён — DXMod разбил группу на части.",
        }
    }
}

/// Smallest threshold the owner may choose (files ≤ ~700 bytes live in the MFT record and free
/// nothing; below 4 KiB the saving is tiny and the journal grows).
pub const MIN_FLOOR: u64 = 4096;
/// Default threshold.
pub const DEFAULT_MIN: u64 = 64 * 1024;
/// Largest threshold the owner may choose.
pub const MAX_MIN: u64 = 16 * 1024 * 1024;

/// The kind of an asset by its extension (lower case, no dot).
pub fn kind_of_ext(ext: &str) -> Option<Kind> {
    Some(match ext {
        "dds" => Kind::Textures,
        "nif" | "tri" | "btr" | "bto" => Kind::Meshes,
        "hkx" => Kind::Animations,
        "wav" | "xwm" | "fuz" | "lip" => Kind::Sounds,
        "pex" => Kind::Scripts,
        "bsa" | "ba2" => Kind::Archives,
        "swf" | "png" | "tga" | "jpg" | "jpeg" | "bmp" | "ttf" | "otf" | "gfx" | "bik" => Kind::Interface,
        "dll" => Kind::Code,
        "osd" => Kind::Bodyslide,
        _ => return None,
    })
}

/// Extension of a folded relative path (`""` without one).
pub fn ext_of(folded: &str) -> &str {
    let name = folded.rsplit('\\').next().unwrap_or(folded);
    match name.rfind('.') {
        Some(i) => &name[i + 1..],
        None => "",
    }
}

/// Where a file lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A mod folder; `generator`: a generator output mod.
    Mod { generator: bool },
    Overwrite,
}

/// Outcome of [`classify`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// May be linked.
    In(Kind),
    /// Kept out, with the reason reported in the plan.
    Out(Reason),
    /// A kind the owner turned off: not scanned and not reported.
    KindOff(Kind),
}

/// Classifies one file by its place and folded relative path (no I/O). `min` is the scan
/// threshold; `is_target` says whether a generator output provides the folded path too.
pub fn classify(
    place: Place,
    folded: &str,
    size: u64,
    attrs: u32,
    min: u64,
    kinds: &BTreeSet<Kind>,
    is_target: &dyn Fn(&str) -> bool,
) -> Class {
    match place {
        Place::Overwrite => return Class::Out(Reason::Overwrite),
        Place::Mod { generator: true } => return Class::Out(Reason::GeneratorOutput),
        Place::Mod { generator: false } => {}
    }
    let ext = ext_of(folded);
    if folded.starts_with("root\\") {
        return Class::Out(Reason::Root);
    }
    if folded.starts_with("skse\\plugins\\") && ext != "dll" {
        return Class::Out(Reason::ToolData);
    }
    if folded.starts_with("mcm\\") || folded.starts_with("nemesis_engine\\") || folded.starts_with("pandora_engine\\") {
        return Class::Out(Reason::ToolData);
    }
    if matches!(ext, "esp" | "esm" | "esl") {
        return Class::Out(Reason::Plugin);
    }
    let Some(mut kind) = kind_of_ext(ext) else {
        return Class::Out(Reason::Config);
    };
    // Code only as SKSE plugins (§4): a DLL anywhere else is not something the game only reads.
    if kind == Kind::Code && !folded.starts_with("skse\\plugins\\") {
        return Class::Out(Reason::Config);
    }
    if folded.starts_with("calientetools\\") {
        kind = Kind::Bodyslide;
    }
    if kind == Kind::Bodyslide && !kinds.contains(&Kind::Bodyslide) {
        return Class::Out(Reason::BodyslideOff);
    }
    if is_target(folded) {
        return Class::Out(Reason::GeneratorTarget);
    }
    if size < min.max(MIN_FLOOR) {
        return Class::Out(Reason::Small);
    }
    if attrs & ATTR_NEVER != 0 {
        return Class::Out(Reason::Attributes);
    }
    if !kinds.contains(&kind) {
        return Class::KindOff(kind);
    }
    Class::In(kind)
}

/// The kind of an eligible file by its folded path (as [`classify`] decides it).
pub fn kind_of_path(folded: &str) -> Option<Kind> {
    let k = kind_of_ext(ext_of(folded))?;
    Some(if folded.starts_with("calientetools\\") { Kind::Bodyslide } else { k })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_in_order() {
        let kinds = Kind::defaults();
        let t = |f: &str| f == "meshes\\gen\\out.nif";
        let m = Place::Mod { generator: false };
        let c = |p: Place, f: &str, size: u64| classify(p, f, size, 0x20, DEFAULT_MIN, &kinds, &t);
        let big = 1 << 20;
        assert_eq!(c(Place::Overwrite, "textures\\a.dds", big), Class::Out(Reason::Overwrite));
        assert_eq!(c(Place::Mod { generator: true }, "textures\\a.dds", big), Class::Out(Reason::GeneratorOutput));
        assert_eq!(c(m, "root\\enbseries\\a.dds", big), Class::Out(Reason::Root));
        assert_eq!(c(m, "skse\\plugins\\x.json", big), Class::Out(Reason::ToolData));
        assert_eq!(c(m, "skse\\plugins\\x.dll", big), Class::In(Kind::Code));
        assert_eq!(c(m, "netscriptframework\\plugins\\x.dll", big), Class::Out(Reason::Config));
        assert_eq!(c(m, "mcm\\settings\\a.ini", big), Class::Out(Reason::ToolData));
        assert_eq!(c(m, "pandora_engine\\x.hkx", big), Class::Out(Reason::ToolData));
        assert_eq!(c(m, "a.esp", big), Class::Out(Reason::Plugin));
        assert_eq!(c(m, "meta.ini", big), Class::Out(Reason::Config));
        assert_eq!(c(m, "textures\\a.dds.mohidden", big), Class::Out(Reason::Config));
        assert_eq!(c(m, "calientetools\\bodyslide\\shapedata\\a.nif", big), Class::Out(Reason::BodyslideOff));
        assert_eq!(c(m, "calientetools\\bodyslide\\shapedata\\a.osp", big), Class::Out(Reason::Config));
        assert_eq!(c(m, "meshes\\gen\\out.nif", big), Class::Out(Reason::GeneratorTarget));
        assert_eq!(c(m, "textures\\a.dds", 1000), Class::Out(Reason::Small));
        assert_eq!(classify(m, "textures\\a.dds", big, 0x800, DEFAULT_MIN, &kinds, &t), Class::Out(Reason::Attributes));
        assert_eq!(c(m, "textures\\a.dds", big), Class::In(Kind::Textures));
        assert_eq!(c(m, "sound\\fx\\a.wav", big), Class::In(Kind::Sounds));
        assert_eq!(c(m, "interface\\a.swf", big), Class::In(Kind::Interface));
        let mut with_bs = kinds.clone();
        with_bs.insert(Kind::Bodyslide);
        assert_eq!(
            classify(m, "calientetools\\bodyslide\\shapedata\\a.nif", big, 0, DEFAULT_MIN, &with_bs, &t),
            Class::In(Kind::Bodyslide)
        );
        let only_tex: BTreeSet<Kind> = [Kind::Textures].into_iter().collect();
        assert_eq!(classify(m, "meshes\\a.nif", big, 0, DEFAULT_MIN, &only_tex, &t), Class::KindOff(Kind::Meshes));
        assert_eq!(kind_of_path("calientetools\\x.osd"), Some(Kind::Bodyslide));
        assert_eq!(ext_of("a.b\\c"), "");
    }
}
