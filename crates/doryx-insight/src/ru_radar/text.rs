//! Strings and record types (design note §1.2, §3.2): which strings count as Cyrillic or Latin,
//! how plugin bytes are decoded, which record types the player sees and their Russian labels.

use std::borrow::Cow;

/// A classified string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrClass {
    Cyr,
    Lat,
}

/// Cyrillic when it has ≥ 2 Cyrillic letters and they are ≥ 30 % of its letters; Latin when it
/// has ≥ 2 Latin letters; else `None` (numbers, punctuation, one-letter marks).
pub fn classify(s: &str) -> Option<StrClass> {
    let (mut c, mut l) = (0usize, 0usize);
    for ch in s.chars() {
        if ('\u{0400}'..='\u{04FF}').contains(&ch) {
            c += 1;
        } else if ch.is_ascii_alphabetic() {
            l += 1;
        }
    }
    if c >= 2 && c * 10 >= (c + l) * 3 {
        Some(StrClass::Cyr)
    } else if l >= 2 {
        Some(StrClass::Lat)
    } else {
        None
    }
}

/// Windows-1251, bytes 0x80..=0xFF (0x98 is unassigned).
const CP1251_HIGH: [char; 128] = [
    'Ђ', 'Ѓ', '‚', 'ѓ', '„', '…', '†', '‡', '€', '‰', 'Љ', '‹', 'Њ', 'Ќ', 'Ћ', 'Џ', //
    'ђ', '‘', '’', '“', '”', '•', '–', '—', '\u{FFFD}', '™', 'љ', '›', 'њ', 'ќ', 'ћ', 'џ', //
    '\u{A0}', 'Ў', 'ў', 'Ј', '¤', 'Ґ', '¦', '§', 'Ё', '©', 'Є', '«', '¬', '\u{AD}', '®', 'Ї', //
    '°', '±', 'І', 'і', 'ґ', 'µ', '¶', '·', 'ё', '№', 'є', '»', 'ј', 'Ѕ', 'ѕ', 'ї', //
    'А', 'Б', 'В', 'Г', 'Д', 'Е', 'Ж', 'З', 'И', 'Й', 'К', 'Л', 'М', 'Н', 'О', 'П', //
    'Р', 'С', 'Т', 'У', 'Ф', 'Х', 'Ц', 'Ч', 'Ш', 'Щ', 'Ъ', 'Ы', 'Ь', 'Э', 'Ю', 'Я', //
    'а', 'б', 'в', 'г', 'д', 'е', 'ж', 'з', 'и', 'й', 'к', 'л', 'м', 'н', 'о', 'п', //
    'р', 'с', 'т', 'у', 'ф', 'х', 'ц', 'ч', 'ш', 'щ', 'ъ', 'ы', 'ь', 'э', 'ю', 'я',
];

/// Decodes Windows-1251 bytes.
pub fn cp1251(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| if b < 0x80 { b as char } else { CP1251_HIGH[(b - 0x80) as usize] })
        .collect()
}

/// A plugin string up to its first NUL: UTF-8 when the bytes are valid UTF-8, else Windows-1251.
pub fn decode(bytes: &[u8]) -> Cow<'_, str> {
    let b = bytes.split(|&x| x == 0).next().unwrap_or(bytes);
    match std::str::from_utf8(b) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => Cow::Owned(cp1251(b)),
    }
}

/// The first `max` characters of a text, whitespace runs folded into one space.
pub fn clip(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut n = 0;
    let mut space = false;
    for ch in s.trim().chars() {
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if n >= max {
            out.push('…');
            break;
        }
        if space && !out.is_empty() {
            out.push(' ');
            n += 1;
        }
        space = false;
        out.push(ch);
        n += 1;
    }
    out
}

/// The class of a set of strings (§3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuTextClass {
    /// ≥ 90 % Cyrillic.
    Ru,
    Mixed,
    /// Some Cyrillic, below 10 %.
    MostlyEn,
    /// No Cyrillic.
    En,
    /// Nothing classified.
    NoText,
}

impl RuTextClass {
    /// English for the player: `en` or `mostly-en`.
    pub fn english(self) -> bool {
        matches!(self, RuTextClass::En | RuTextClass::MostlyEn)
    }

    /// Has Russian text: `ru` or `mixed`.
    pub fn russian(self) -> bool {
        matches!(self, RuTextClass::Ru | RuTextClass::Mixed)
    }
}

/// The class of `cyr` Cyrillic and `lat` Latin strings.
pub fn text_class(cyr: u32, lat: u32) -> RuTextClass {
    let (c, n) = (u64::from(cyr), u64::from(cyr) + u64::from(lat));
    if n == 0 {
        RuTextClass::NoText
    } else if c * 10 >= n * 9 {
        RuTextClass::Ru
    } else if c == 0 {
        RuTextClass::En
    } else if c * 10 < n {
        RuTextClass::MostlyEn
    } else {
        RuTextClass::Mixed
    }
}

/// Record types never walked: navigation, landscape and placed references.
pub const SKIP: [&[u8; 4]; 12] = [
    b"NAVM", b"LAND", b"REFR", b"ACHR", b"PGRE", b"PHZD", b"NAVI", b"PARW", b"PBAR", b"PBEA", b"PCON", b"PFLA",
];

/// Record types whose names the player does not see (53).
pub const HIDDEN: [&[u8; 4]; 53] = [
    b"FACT", b"CLAS", b"PROJ", b"EXPL", b"HAZD", b"SCEN", b"ARMA", b"EFSH", b"WTHR", b"CLMT", b"REGN", b"OTFT",
    b"COBJ", b"IDLE", b"PACK", b"SNDR", b"SOUN", b"ASPC", b"MUSC", b"MUST", b"EQUP", b"RELA", b"SMQN", b"SMBN",
    b"SMEN", b"DLBR", b"DLVW", b"VTYP", b"MATT", b"IPCT", b"IPDS", b"ECZN", b"LGTM", b"MOVT", b"SNCT", b"SOPM",
    b"COLL", b"CLFM", b"REVB", b"ANIO", b"ADDN", b"ARTO", b"MATO", b"LENS", b"VOLI", b"KYWD", b"LCRT", b"AACT",
    b"TXST", b"GLOB", b"GMST", b"FSTP", b"FSTS",
];

/// Character creation only (RaceMenu): counted apart, never «weight».
pub const CHARGEN: [&[u8; 4]; 2] = [b"HDPT", b"EYES"];

pub fn is_skipped(ty: &[u8; 4]) -> bool {
    SKIP.contains(&ty)
}

pub fn is_hidden(ty: &[u8; 4]) -> bool {
    HIDDEN.contains(&ty)
}

pub fn is_chargen(ty: &[u8; 4]) -> bool {
    CHARGEN.contains(&ty)
}

/// Seen in game outside character creation.
pub fn is_visible(ty: &[u8; 4]) -> bool {
    !is_hidden(ty) && !is_chargen(ty) && !is_skipped(ty) && ty != b"TES4"
}

/// Which strings table an lstring of a subrecord lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableKind {
    Strings,
    DlStrings,
    IlStrings,
}

impl TableKind {
    pub const ALL: [TableKind; 3] = [TableKind::Strings, TableKind::DlStrings, TableKind::IlStrings];

    pub fn ext(self) -> &'static str {
        match self {
            TableKind::Strings => "strings",
            TableKind::DlStrings => "dlstrings",
            TableKind::IlStrings => "ilstrings",
        }
    }

    pub fn index(self) -> usize {
        match self {
            TableKind::Strings => 0,
            TableKind::DlStrings => 1,
            TableKind::IlStrings => 2,
        }
    }
}

/// The player-visible text subrecords of a record type (§3.1 #3) with their strings table:
/// `FULL` and `DESC` of every record, `INFO NAM1/RNAM`, `QUST CNAM/NNAM`, `MESG ITXT`,
/// `MGEF DNAM`, `BOOK CNAM`, `ACTI/FLOR RNAM`, `NPC_ SHRT`.
pub fn text_sub(ty: &[u8; 4], sub: &[u8; 4]) -> Option<TableKind> {
    match sub {
        b"FULL" => return Some(TableKind::Strings),
        b"DESC" => return Some(TableKind::DlStrings),
        _ => {}
    }
    match (ty, sub) {
        (b"INFO", b"NAM1") => Some(TableKind::IlStrings),
        (b"INFO", b"RNAM") => Some(TableKind::Strings),
        (b"QUST", b"CNAM") => Some(TableKind::DlStrings),
        (b"QUST", b"NNAM") => Some(TableKind::Strings),
        (b"MESG", b"ITXT") => Some(TableKind::Strings),
        (b"MGEF", b"DNAM") => Some(TableKind::DlStrings),
        (b"BOOK", b"CNAM") => Some(TableKind::DlStrings),
        (b"ACTI", b"RNAM") | (b"FLOR", b"RNAM") => Some(TableKind::Strings),
        (b"NPC_", b"SHRT") => Some(TableKind::Strings),
        _ => None,
    }
}

/// A record type as text (`NPC_`).
pub fn type_str(ty: &[u8; 4]) -> String {
    ty.iter().map(|&c| if c.is_ascii_graphic() { c as char } else { '?' }).collect()
}

/// Russian label of a record type («оружие», «броня», «реплики», …); the type itself when
/// there is none.
pub fn type_label(ty: &str) -> String {
    let l = match ty {
        "WEAP" => "оружие",
        "ARMO" => "броня",
        "AMMO" => "боеприпасы",
        "BOOK" => "книги",
        "MISC" => "предметы",
        "ALCH" => "зелья и еда",
        "INGR" => "ингредиенты",
        "KEYM" => "ключи",
        "SLGM" => "камни душ",
        "APPA" => "алхимические приборы",
        "SCRL" => "свитки",
        "SPEL" => "заклинания",
        "SHOU" => "крики",
        "WOOP" => "слова силы",
        "MGEF" => "магические эффекты",
        "ENCH" => "зачарования",
        "PERK" => "перки",
        "AVIF" => "навыки",
        "NPC_" => "персонажи",
        "RACE" => "расы",
        "INFO" => "реплики",
        "DIAL" => "темы диалогов",
        "QUST" => "задания",
        "MESG" => "сообщения",
        "LSCR" => "экраны загрузки",
        "CELL" => "места",
        "WRLD" => "миры",
        "LCTN" => "локации",
        "ACTI" => "активаторы",
        "TACT" => "говорящие активаторы",
        "FLOR" => "растения",
        "FURN" => "мебель",
        "CONT" => "контейнеры",
        "DOOR" => "двери",
        "LIGH" => "источники света",
        "TREE" => "деревья",
        "STAT" | "MSTT" => "объекты",
        "HDPT" => "части головы",
        "EYES" => "глаза",
        _ => return ty.to_string(),
    };
    l.to_string()
}

/// The form of a Russian noun that agrees with `n` (`forms`: 1, 2–4, 5+; 11–14 take the third).
pub fn plural(n: u64, forms: [&'static str; 3]) -> &'static str {
    let (d, h) = (n % 10, n % 100);
    if d == 1 && h != 11 {
        forms[0]
    } else if (2..=4).contains(&d) && !(12..=14).contains(&h) {
        forms[1]
    } else {
        forms[2]
    }
}

/// `1 152` (a no-break space between thousands).
pub fn num(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3 * 2);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('\u{A0}');
        }
        out.push(ch);
    }
    out
}

/// `1 152 строки`.
pub fn count(n: u64, forms: [&'static str; 3]) -> String {
    format!("{}\u{A0}{}", num(n), plural(n, forms))
}

pub const STRINGS: [&str; 3] = ["строка", "строки", "строк"];
