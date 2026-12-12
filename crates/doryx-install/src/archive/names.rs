//! File names of zip entries stored without the UTF-8 flag.
//!
//! The zip format says such names are CP437, but archivers write the OEM code page of the
//! machine that made them: Russian mods are usually CP866 (Explorer, WinRAR, 7-Zip on a Russian
//! Windows) and sometimes CP1251. The encoding is chosen once per archive from all its legacy
//! names:
//! - valid UTF-8 (tools that forget the flag) stays UTF-8;
//! - Cyrillic: high bytes come in runs (words); CP866 letters are `0x80-0xAF`, `0xE0-0xF1`
//!   and its `0xB0-0xDF` are box-drawing characters nobody puts in a file name, while CP1251
//!   letters are `0xC0-0xFF` (+ `Ё/ё`) and its `0x80-0xBF` are mostly punctuation;
//! - isolated high bytes between Latin letters (`Pokémon`, `Æther`) are CP437 accents.
//!
//! Entries with the UTF-8 flag (or an Info-ZIP Unicode Path field, which the zip crate applies
//! and flags) are UTF-8 as they are.

/// Encoding chosen for the legacy names of one archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyEncoding {
    Utf8,
    Cp866,
    Cp1251,
    Cp437,
}

/// CP437 `0x80..=0xFF`.
const CP437_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', //
    'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', //
    'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', //
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', //
    '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', //
    '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀', //
    'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', //
    '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{a0}',
];

fn cp437(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| if b < 0x80 { b as char } else { CP437_HIGH[(b - 0x80) as usize] })
        .collect()
}

/// Picks the encoding for `names` (raw bytes of the entries without the UTF-8 flag).
pub fn detect(names: &[&[u8]]) -> LegacyEncoding {
    let non_ascii: Vec<&[u8]> = names.iter().copied().filter(|n| !n.is_ascii()).collect();
    if non_ascii.is_empty() || non_ascii.iter().all(|n| std::str::from_utf8(n).is_ok()) {
        return LegacyEncoding::Utf8;
    }
    let (mut high, mut in_runs) = (0usize, 0usize);
    let (mut s866, mut s1251) = (0i64, 0i64);
    for n in &non_ascii {
        for (i, &b) in n.iter().enumerate() {
            if b < 0x80 {
                continue;
            }
            high += 1;
            let prev = i > 0 && n[i - 1] >= 0x80;
            let next = n.get(i + 1).is_some_and(|&c| c >= 0x80);
            if prev || next {
                in_runs += 1;
            }
            match b {
                0x80..=0xAF => s866 += 2,
                0xB0..=0xDF => s866 -= 4,
                0xE0..=0xF1 => s866 += 2,
                _ => s866 -= 1,
            }
            match b {
                0xC0..=0xFF | 0xA8 | 0xB8 => s1251 += 2,
                // « » № – — and friends are possible in a name, but rare.
                0xAB | 0xBB | 0xB9 | 0x96 | 0x97 => {}
                _ => s1251 -= 1,
            }
        }
    }
    // Accented Latin letters stand alone between ASCII letters; Cyrillic words are runs.
    if in_runs * 10 < high * 3 {
        return LegacyEncoding::Cp437;
    }
    if s1251 > s866 {
        LegacyEncoding::Cp1251
    } else {
        LegacyEncoding::Cp866
    }
}

/// Decodes one name with the archive's encoding (`utf8_flag`: the entry says it is UTF-8).
pub fn decode(raw: &[u8], utf8_flag: bool, enc: LegacyEncoding) -> String {
    if utf8_flag || raw.is_ascii() {
        return String::from_utf8_lossy(raw).into_owned();
    }
    match enc {
        LegacyEncoding::Utf8 => String::from_utf8_lossy(raw).into_owned(),
        LegacyEncoding::Cp866 => encoding_rs::IBM866.decode_without_bom_handling(raw).0.into_owned(),
        LegacyEncoding::Cp1251 => {
            encoding_rs::WINDOWS_1251.decode_without_bom_handling(raw).0.into_owned()
        }
        LegacyEncoding::Cp437 => cp437(raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc866(s: &str) -> Vec<u8> {
        encoding_rs::IBM866.encode(s).0.into_owned()
    }

    fn enc1251(s: &str) -> Vec<u8> {
        encoding_rs::WINDOWS_1251.encode(s).0.into_owned()
    }

    #[test]
    fn cyrillic_code_pages() {
        let names = ["Текстуры/Броня Ёжика.dds", "Мой мод/readme.txt", "meshes/щит.nif"];
        let raw866: Vec<Vec<u8>> = names.iter().map(|n| enc866(n)).collect();
        let refs: Vec<&[u8]> = raw866.iter().map(Vec::as_slice).collect();
        assert_eq!(detect(&refs), LegacyEncoding::Cp866);
        for (r, n) in raw866.iter().zip(names) {
            assert_eq!(decode(r, false, LegacyEncoding::Cp866), n);
        }
        let raw1251: Vec<Vec<u8>> = names.iter().map(|n| enc1251(n)).collect();
        let refs: Vec<&[u8]> = raw1251.iter().map(Vec::as_slice).collect();
        assert_eq!(detect(&refs), LegacyEncoding::Cp1251);
        for (r, n) in raw1251.iter().zip(names) {
            assert_eq!(decode(r, false, LegacyEncoding::Cp1251), n);
        }
    }

    #[test]
    fn utf8_without_flag_and_latin_accents() {
        let utf8 = "Текстуры/броня.dds".as_bytes();
        assert_eq!(detect(&[utf8]), LegacyEncoding::Utf8);
        assert_eq!(decode(utf8, false, LegacyEncoding::Utf8), "Текстуры/броня.dds");
        // "Pokémon Æther.esp" in CP437.
        let latin = b"Pok\x82mon \x92ther.esp".to_vec();
        assert_eq!(detect(&[&latin]), LegacyEncoding::Cp437);
        assert_eq!(decode(&latin, false, LegacyEncoding::Cp437), "Pokémon Æther.esp");
        assert_eq!(detect(&[b"plain.txt"]), LegacyEncoding::Utf8);
        // The UTF-8 flag wins over the archive guess.
        assert_eq!(decode("щит".as_bytes(), true, LegacyEncoding::Cp866), "щит");
    }
}
