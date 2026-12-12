//! SKSE plugin DLLs read the way SKSE64 reads them (preflight checks of DXMod).
//!
//! * [`parse_pe`]: the PE headers and export table of a DLL: 32/64 bit, the exports
//!   `SKSEPlugin_Load` / `SKSEPlugin_Query` / `SKSEPlugin_Version` / `SKSEPlugin_Preload`, and
//!   the `SKSEPluginVersionData` struct the `SKSEPlugin_Version` export points to.
//! * [`load_verdict`]: whether SKSE loads the plugin on a runtime, following SKSE64's
//!   `PluginManager::ScanPlugins` / `CheckPluginCompatibility` (2.2.x, the 1.6.1170 line; source
//!   <https://github.com/ianpatt/skse64/blob/v2.2.6/skse64/PluginManager.cpp> and `PluginAPI.h`):
//!   1. a 32-bit DLL: «LE plugin cannot be used with SE»;
//!   2. on 1.6+ no `SKSEPlugin_Version` export: «no version data» (never loaded; old SE-only
//!      plugins only have `SKSEPlugin_Query`); on 1.5.x SKSE 2.0 calls `SKSEPlugin_Query`, so a
//!      DLL without it is not loaded;
//!   3. `dataVersion == 0`, empty name, unknown `versionIndependence` bits;
//!   4. `AddressLibraryPostAE` needs `Data\SKSE\Plugins\versionlib-<runtime>-0.bin`;
//!   5. version independent (`AddressLibraryPostAE | Signatures`) on 1.6.629+ also needs
//!      `StructsPost629` or `versionIndependenceEx & NoStructUse`;
//!   6. otherwise the runtime must be in `compatibleVersions` (zero-terminated, 16 entries);
//!   7. `seVersionRequired` must not exceed the installed SKSE (`PACKED_SKSE_VERSION`).
//!
//!   SKSE 2.3 (game 1.7) also refuses Address Library plugins built before 2025-05-26 without
//!   `kVersionIndependentEx_AddressLibraryV5`; that rule needs the build time of the DLL, which
//!   is not reliable in the PE header (reproducible builds store a hash), so it is left to the
//!   `skse64.log` cross-check.
//! * [`identifiers`]: the identifier-like ASCII words of a DLL that are in a wanted set
//!   (CommonLib registers Papyrus natives with the script class name as a plain string).

use std::collections::HashSet;

/// `SKSEPluginVersionData::kVersionIndependent_AddressLibraryPostAE`.
pub const INDEPENDENT_ADDRESS_LIBRARY: u32 = 1 << 0;
/// `kVersionIndependent_Signatures`.
pub const INDEPENDENT_SIGNATURES: u32 = 1 << 1;
/// `kVersionIndependent_StructsPost629`.
pub const INDEPENDENT_STRUCTS_POST629: u32 = 1 << 2;
/// `kVersionIndependentEx_NoStructUse`.
pub const INDEPENDENT_EX_NO_STRUCT_USE: u32 = 1 << 0;
/// `sizeof(SKSEPluginVersionData)`.
pub const VERSION_DATA_SIZE: usize = 4 + 4 + 256 + 256 + 252 + 4 + 4 + 16 * 4 + 4;

/// `MAKE_EXE_VERSION_EX(major, minor, build, sub)` of SKSE64.
pub const fn pack_version(major: u32, minor: u32, build: u32, sub: u32) -> u32 {
    ((major & 0xFF) << 24) | ((minor & 0xFF) << 16) | ((build & 0xFFF) << 4) | (sub & 0xF)
}

/// `RUNTIME_VERSION_1_6_629`.
pub const RUNTIME_1_6_629: u32 = pack_version(1, 6, 629, 0);

/// A packed version from `1.6.1170.0` / `2.2.6` text.
pub fn pack_text(version: &str) -> Option<u32> {
    let p: Vec<u32> = version
        .trim()
        .split('.')
        .map(|x| x.trim().parse::<u32>().ok())
        .collect::<Option<Vec<u32>>>()?;
    match p.as_slice() {
        [a, b, c] => Some(pack_version(*a, *b, *c, 0)),
        [a, b, c, d, ..] => Some(pack_version(*a, *b, *c, *d)),
        _ => None,
    }
}

/// `1.6.1170` from a packed version (the sub version only when set).
pub fn unpack(v: u32) -> String {
    let (a, b, c, d) = (v >> 24, (v >> 16) & 0xFF, (v >> 4) & 0xFFF, v & 0xF);
    if d == 0 {
        format!("{a}.{b}.{c}")
    } else {
        format!("{a}.{b}.{c}.{d}")
    }
}

/// `SKSEPluginVersionData` (PluginAPI.h).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VersionData {
    pub data_version: u32,
    pub plugin_version: u32,
    pub name: String,
    pub author: String,
    pub independence_ex: u32,
    pub independence: u32,
    /// `compatibleVersions` up to the first zero.
    pub compatible: Vec<u32>,
    pub se_required: u32,
}

impl VersionData {
    /// Parses the struct's bytes (at least [`VERSION_DATA_SIZE`]).
    pub fn parse(b: &[u8]) -> Option<VersionData> {
        if b.len() < VERSION_DATA_SIZE {
            return None;
        }
        let u = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let cstr = |o: usize, n: usize| {
            let s = &b[o..o + n];
            let end = s.iter().position(|&c| c == 0).unwrap_or(n);
            String::from_utf8_lossy(&s[..end]).into_owned()
        };
        let base = 8 + 256 + 256 + 252;
        let compatible = (0..16)
            .map(|i| u(base + 8 + i * 4))
            .take_while(|&v| v != 0)
            .collect();
        Some(VersionData {
            data_version: u(0),
            plugin_version: u(4),
            name: cstr(8, 256),
            author: cstr(264, 256),
            independence_ex: u(base),
            independence: u(base + 4),
            compatible,
            se_required: u(base + 8 + 64),
        })
    }
}

/// What a DLL is, from its PE headers and exports.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeInfo {
    /// `IMAGE_FILE_MACHINE_AMD64` / PE32+.
    pub x64: bool,
    /// `IMAGE_FILE_HEADER.TimeDateStamp`.
    pub timestamp: u32,
    pub has_load: bool,
    pub has_query: bool,
    pub has_version: bool,
    pub has_preload: bool,
    /// The struct `SKSEPlugin_Version` points to (`None` without the export or when it
    /// cannot be read).
    pub version: Option<VersionData>,
}

impl PeInfo {
    /// Exports one of SKSE's plugin entry points: an SKSE plugin rather than a helper library
    /// (`msdia140.dll`, `tbb.dll`) that only sits in `SKSE\Plugins`.
    pub fn is_skse_plugin(&self) -> bool {
        self.has_load || self.has_query || self.has_version || self.has_preload
    }
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

struct Section {
    va: u32,
    vsize: u32,
    raw: u32,
    raw_size: u32,
}

fn rva_to_offset(sections: &[Section], rva: u32) -> Option<usize> {
    sections.iter().find_map(|s| {
        let span = s.vsize.max(s.raw_size);
        (rva >= s.va && rva < s.va.saturating_add(span) && rva - s.va < s.raw_size)
            .then(|| (s.raw + (rva - s.va)) as usize)
    })
}

/// Reads the PE headers and the SKSE exports of a DLL.
pub fn parse_pe(d: &[u8]) -> Result<PeInfo, String> {
    if d.get(0..2) != Some(b"MZ") {
        return Err("не PE-файл (нет MZ)".into());
    }
    let pe = u32_at(d, 0x3C).ok_or("обрезан заголовок")? as usize;
    if d.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Err("нет подписи PE".into());
    }
    let coff = pe + 4;
    let machine = u16_at(d, coff).ok_or("обрезан заголовок")?;
    let n_sections = u16_at(d, coff + 2).ok_or("обрезан заголовок")? as usize;
    let timestamp = u32_at(d, coff + 4).ok_or("обрезан заголовок")?;
    let opt_size = u16_at(d, coff + 16).ok_or("обрезан заголовок")? as usize;
    let opt = coff + 20;
    let magic = u16_at(d, opt).ok_or("обрезан заголовок")?;
    let x64 = magic == 0x20B || machine == 0x8664;
    let (dirs_count_at, dirs_at) = if magic == 0x20B {
        (opt + 108, opt + 112)
    } else {
        (opt + 92, opt + 96)
    };
    let mut info = PeInfo {
        x64,
        timestamp,
        ..PeInfo::default()
    };
    let n_dirs = u32_at(d, dirs_count_at).unwrap_or(0);
    let sec_at = opt + opt_size;
    let sections: Vec<Section> = (0..n_sections)
        .filter_map(|i| {
            let s = sec_at + i * 40;
            Some(Section {
                vsize: u32_at(d, s + 8)?,
                va: u32_at(d, s + 12)?,
                raw_size: u32_at(d, s + 16)?,
                raw: u32_at(d, s + 20)?,
            })
        })
        .collect();
    if n_dirs == 0 {
        return Ok(info);
    }
    let exp_rva = u32_at(d, dirs_at).unwrap_or(0);
    if exp_rva == 0 {
        return Ok(info);
    }
    let Some(exp) = rva_to_offset(&sections, exp_rva) else {
        return Ok(info);
    };
    let n_names = u32_at(d, exp + 24).unwrap_or(0) as usize;
    let funcs_rva = u32_at(d, exp + 28).unwrap_or(0);
    let names_rva = u32_at(d, exp + 32).unwrap_or(0);
    let ords_rva = u32_at(d, exp + 36).unwrap_or(0);
    let (Some(funcs), Some(names), Some(ords)) = (
        rva_to_offset(&sections, funcs_rva),
        rva_to_offset(&sections, names_rva),
        rva_to_offset(&sections, ords_rva),
    ) else {
        return Ok(info);
    };
    for i in 0..n_names.min(65_536) {
        let Some(name_rva) = u32_at(d, names + i * 4) else {
            break;
        };
        let Some(at) = rva_to_offset(&sections, name_rva) else {
            continue;
        };
        let end = d[at..]
            .iter()
            .take(256)
            .position(|&c| c == 0)
            .map_or(at, |p| at + p);
        match &d[at..end] {
            b"SKSEPlugin_Load" => info.has_load = true,
            b"SKSEPlugin_Query" => info.has_query = true,
            b"SKSEPlugin_Preload" => info.has_preload = true,
            b"SKSEPlugin_Version" => {
                info.has_version = true;
                let data = u16_at(d, ords + i * 2)
                    .and_then(|o| u32_at(d, funcs + o as usize * 4))
                    .and_then(|rva| rva_to_offset(&sections, rva))
                    .and_then(|off| d.get(off..off + VERSION_DATA_SIZE))
                    .and_then(VersionData::parse);
                info.version = data;
            }
            _ => {}
        }
    }
    Ok(info)
}

/// The runtime a plugin is checked against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Runtime {
    /// Packed game version (`1.6.1170` = `0x01064920`).
    pub game: u32,
    /// Packed SKSE version (`PACKED_SKSE_VERSION`, `2.2.6`), when known.
    pub skse: Option<u32>,
    /// `Data\SKSE\Plugins\versionlib-<game>-0.bin` is in the virtual Data folder.
    pub address_library: bool,
}

/// Why SKSE does not load a plugin: the exact SKSE log text and a Russian explanation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// What `skse64.log` says (`no version data`, `disabled, incompatible with current version
    /// of the game`, ...).
    pub log: &'static str,
    /// Russian, for the preflight item note.
    pub text: String,
}

/// Whether SKSE loads the plugin `pe` on `rt` (see the module docs). `None` = it loads (as
/// far as static data tells; the plugin's own `SKSEPlugin_Load` may still refuse).
pub fn load_verdict(pe: &PeInfo, rt: &Runtime) -> Option<Refusal> {
    let refuse = |log: &'static str, text: String| Some(Refusal { log, text });
    if !pe.x64 {
        return refuse(
            "LE plugin cannot be used with SE",
            "DLL сделана для старой 32-битной Skyrim LE и в Skyrim SE не загрузится".into(),
        );
    }
    let game = unpack(rt.game);
    if rt.game < pack_version(1, 6, 0, 0) {
        // SKSE 2.0.x (1.5.97) asks SKSEPlugin_Query; the query itself checks the version.
        if !pe.has_query && (pe.has_load || pe.has_version) {
            return refuse(
                "does not appear to be an SKSE plugin",
                format!(
                    "DLL сделана только для новых версий Skyrim и не загрузится на вашей {game} \
                     (нет экспорта SKSEPlugin_Query)"
                ),
            );
        }
        return None;
    }
    if !pe.has_version {
        return refuse(
            "no version data",
            format!(
                "DLL сделана для Skyrim 1.5.97 и не загрузится на вашей {game} (нет экспорта \
                 SKSEPlugin_Version)"
            ),
        );
    }
    let Some(v) = &pe.version else {
        // The export exists but its data could not be read: do not guess.
        return None;
    };
    if v.data_version == 0 {
        return refuse(
            "disabled, bad version data",
            "DLL повреждена: SKSE не может прочитать, для какой версии игры она сделана \
             (SKSEPluginVersionData)"
                .into(),
        );
    }
    if v.name.is_empty() {
        return refuse(
            "disabled, no name specified",
            "в DLL не записано имя плагина, такие SKSE не загружает (SKSEPluginVersionData)".into(),
        );
    }
    let known = INDEPENDENT_ADDRESS_LIBRARY | INDEPENDENT_SIGNATURES | INDEPENDENT_STRUCTS_POST629;
    if v.independence & !known != 0 {
        return refuse(
            "disabled, unsupported version independence method",
            "DLL сделана для более новой версии SKSE, установленная её не понимает \
             (versionIndependence)"
                .into(),
        );
    }
    let independent = v.independence & (INDEPENDENT_ADDRESS_LIBRARY | INDEPENDENT_SIGNATURES) != 0;
    if v.independence & INDEPENDENT_ADDRESS_LIBRARY != 0 && !rt.address_library {
        return refuse(
            "disabled, address library needs to be updated",
            format!("DLL нужна Address Library для вашей {game}, а её нет (versionlib-…bin)"),
        );
    }
    if independent
        && rt.game >= RUNTIME_1_6_629
        && v.independence & INDEPENDENT_STRUCTS_POST629 == 0
        && v.independence_ex & INDEPENDENT_EX_NO_STRUCT_USE == 0
    {
        return refuse(
            "disabled, only compatible with versions earlier than 1.6.629",
            format!("DLL сделана для Skyrim до 1.6.629 и не загрузится на вашей {game}"),
        );
    }
    if !independent && !v.compatible.contains(&rt.game) {
        let text = if v.compatible.is_empty() {
            format!(
                "DLL не указывает, для какой версии игры она сделана, и не загрузится на вашей \
                 {game}"
            )
        } else {
            let list = v
                .compatible
                .iter()
                .map(|&c| unpack(c))
                .collect::<Vec<_>>()
                .join(", ");
            format!("DLL сделана для Skyrim {list} и не загрузится на вашей {game}")
        };
        return refuse(
            "disabled, incompatible with current version of the game",
            text,
        );
    }
    if let Some(skse) = rt.skse
        && v.se_required > skse
    {
        return refuse(
            "disabled, requires newer script extender",
            format!(
                "DLL нужен SKSE {} или новее, а установлен {}",
                unpack(v.se_required),
                unpack(skse)
            ),
        );
    }
    None
}

/// The words of `data` (maximal runs of ASCII letters, digits and `_`, 3..=96 long, compared
/// in lower case) that are in `wanted` (lower case). Each found word once, in `wanted`'s case.
pub fn identifiers(data: &[u8], wanted: &HashSet<Vec<u8>>) -> Vec<String> {
    let mut found: HashSet<&[u8]> = HashSet::new();
    let mut buf: Vec<u8> = Vec::with_capacity(96);
    let mut run = 0usize;
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    for &c in data.iter().chain(std::iter::once(&0u8)) {
        if ident(c) {
            run += 1;
            if run <= 96 {
                buf.push(c.to_ascii_lowercase());
            }
            continue;
        }
        if (3..=96).contains(&run)
            && let Some(w) = wanted.get(buf.as_slice())
        {
            found.insert(w.as_slice());
        }
        buf.clear();
        run = 0;
    }
    let mut out: Vec<String> = found
        .into_iter()
        .map(|w| String::from_utf8_lossy(w).into_owned())
        .collect();
    out.sort();
    out
}

/// Writes a minimal PE DLL (one section) exporting `exports`; `SKSEPlugin_Version` points to
/// the serialised `version`. `extra` bytes are appended to the section (strings for
/// [`identifiers`]). Public for the tests of other crates (DXMod's preflight fixtures).
pub fn write_dll(
    x64: bool,
    exports: &[&str],
    version: Option<&VersionData>,
    extra: &[u8],
) -> Vec<u8> {
    const SECTION_RVA: u32 = 0x1000;
    const FILE_ALIGN: usize = 0x200;
    // Section layout: export directory (40) | functions | names | ordinals | name strings |
    // dll name | version data | extra.
    let n = exports.len();
    let mut sec: Vec<u8> = vec![0; 40];
    let funcs_at = sec.len();
    sec.resize(sec.len() + n * 4, 0);
    let names_at = sec.len();
    sec.resize(sec.len() + n * 4, 0);
    let ords_at = sec.len();
    sec.resize(sec.len() + n * 2, 0);
    let mut name_offsets = Vec::new();
    for e in exports {
        name_offsets.push(sec.len());
        sec.extend_from_slice(e.as_bytes());
        sec.push(0);
    }
    let dll_name_at = sec.len();
    sec.extend_from_slice(b"test.dll\0");
    while !sec.len().is_multiple_of(8) {
        sec.push(0);
    }
    let version_at = sec.len();
    if let Some(v) = version {
        let mut b = vec![0u8; VERSION_DATA_SIZE];
        b[0..4].copy_from_slice(&v.data_version.to_le_bytes());
        b[4..8].copy_from_slice(&v.plugin_version.to_le_bytes());
        let nb = v.name.as_bytes();
        b[8..8 + nb.len().min(255)].copy_from_slice(&nb[..nb.len().min(255)]);
        let ab = v.author.as_bytes();
        b[264..264 + ab.len().min(255)].copy_from_slice(&ab[..ab.len().min(255)]);
        let base = 8 + 256 + 256 + 252;
        b[base..base + 4].copy_from_slice(&v.independence_ex.to_le_bytes());
        b[base + 4..base + 8].copy_from_slice(&v.independence.to_le_bytes());
        for (i, c) in v.compatible.iter().take(16).enumerate() {
            b[base + 8 + i * 4..base + 12 + i * 4].copy_from_slice(&c.to_le_bytes());
        }
        b[base + 72..base + 76].copy_from_slice(&v.se_required.to_le_bytes());
        sec.extend_from_slice(&b);
    }
    sec.extend_from_slice(extra);
    let rva = |off: usize| SECTION_RVA + off as u32;
    // Sorted names (the loader binary-searches them; our reader does not care).
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| exports[*a].cmp(exports[*b]));
    for (slot, &i) in order.iter().enumerate() {
        let target = if exports[i] == "SKSEPlugin_Version" && version.is_some() {
            rva(version_at)
        } else {
            rva(dll_name_at) // any address inside the section
        };
        sec[funcs_at + i * 4..funcs_at + i * 4 + 4].copy_from_slice(&target.to_le_bytes());
        sec[names_at + slot * 4..names_at + slot * 4 + 4]
            .copy_from_slice(&rva(name_offsets[i]).to_le_bytes());
        sec[ords_at + slot * 2..ords_at + slot * 2 + 2].copy_from_slice(&(i as u16).to_le_bytes());
    }
    let put32 =
        |s: &mut Vec<u8>, at: usize, v: u32| s[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put32(&mut sec, 12, rva(dll_name_at));
    put32(&mut sec, 16, 1); // ordinal base
    put32(&mut sec, 20, n as u32);
    put32(&mut sec, 24, n as u32);
    put32(&mut sec, 28, rva(funcs_at));
    put32(&mut sec, 32, rva(names_at));
    put32(&mut sec, 36, rva(ords_at));
    while !sec.len().is_multiple_of(FILE_ALIGN) {
        sec.push(0);
    }

    let opt_size: usize = if x64 { 240 } else { 224 };
    let pe_at = 0x80usize;
    let headers_end = pe_at + 4 + 20 + opt_size + 40;
    let raw_at = headers_end.div_ceil(FILE_ALIGN) * FILE_ALIGN;
    let mut out = vec![0u8; raw_at];
    out[0..2].copy_from_slice(b"MZ");
    out[0x3C..0x40].copy_from_slice(&(pe_at as u32).to_le_bytes());
    out[pe_at..pe_at + 4].copy_from_slice(b"PE\0\0");
    let coff = pe_at + 4;
    let machine: u16 = if x64 { 0x8664 } else { 0x14C };
    out[coff..coff + 2].copy_from_slice(&machine.to_le_bytes());
    out[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
    out[coff + 4..coff + 8].copy_from_slice(&0x6000_0000u32.to_le_bytes());
    out[coff + 16..coff + 18].copy_from_slice(&(opt_size as u16).to_le_bytes());
    out[coff + 18..coff + 20].copy_from_slice(&0x2022u16.to_le_bytes());
    let opt = coff + 20;
    let magic: u16 = if x64 { 0x20B } else { 0x10B };
    out[opt..opt + 2].copy_from_slice(&magic.to_le_bytes());
    let (count_at, dirs_at) = if x64 {
        (opt + 108, opt + 112)
    } else {
        (opt + 92, opt + 96)
    };
    out[count_at..count_at + 4].copy_from_slice(&16u32.to_le_bytes());
    out[dirs_at..dirs_at + 4].copy_from_slice(&SECTION_RVA.to_le_bytes());
    out[dirs_at + 4..dirs_at + 8].copy_from_slice(&40u32.to_le_bytes());
    let s = opt + opt_size;
    out[s..s + 8].copy_from_slice(b".rdata\0\0");
    out[s + 8..s + 12].copy_from_slice(&(sec.len() as u32).to_le_bytes());
    out[s + 12..s + 16].copy_from_slice(&SECTION_RVA.to_le_bytes());
    out[s + 16..s + 20].copy_from_slice(&(sec.len() as u32).to_le_bytes());
    out[s + 20..s + 24].copy_from_slice(&(raw_at as u32).to_le_bytes());
    out.extend_from_slice(&sec);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dll(x64: bool, exports: &[&str], version: Option<&VersionData>, extra: &[u8]) -> Vec<u8> {
        write_dll(x64, exports, version, extra)
    }

    const RT: Runtime = Runtime {
        game: pack_version(1, 6, 1170, 0),
        skse: Some(pack_version(2, 2, 6, 0)),
        address_library: true,
    };

    fn ng() -> VersionData {
        VersionData {
            data_version: 1,
            plugin_version: 0x0102_0000,
            name: "Test Plugin".into(),
            author: "me".into(),
            independence_ex: 0,
            independence: INDEPENDENT_ADDRESS_LIBRARY | INDEPENDENT_STRUCTS_POST629,
            compatible: vec![],
            se_required: 0,
        }
    }

    #[test]
    fn versions_pack_like_skse() {
        assert_eq!(pack_version(1, 6, 1170, 0), 0x0106_4920);
        assert_eq!(pack_version(1, 5, 97, 0), 0x0105_0610);
        assert_eq!(RUNTIME_1_6_629, 0x0106_2750);
        assert_eq!(pack_text("1.6.1170.0"), Some(0x0106_4920));
        assert_eq!(pack_text("2.2.6"), Some(pack_version(2, 2, 6, 0)));
        assert_eq!(pack_text("x"), None);
        assert_eq!(unpack(0x0106_4920), "1.6.1170");
        assert_eq!(unpack(pack_version(1, 6, 640, 0)), "1.6.640");
    }

    #[test]
    fn exports_and_version_data_round_trip() {
        let v = ng();
        let data = dll(
            true,
            &["SKSEPlugin_Load", "SKSEPlugin_Version", "SKSEPlugin_Query"],
            Some(&v),
            b"\0PO3_SKSEFunctions\0",
        );
        let pe = parse_pe(&data).unwrap();
        assert!(pe.x64 && pe.has_load && pe.has_query && pe.has_version && !pe.has_preload);
        assert_eq!(pe.version.as_ref(), Some(&v));
        assert!(pe.is_skse_plugin());
        assert_eq!(
            load_verdict(&pe, &RT),
            None,
            "CommonLib-NG style plugin loads"
        );

        let helper = parse_pe(&dll(true, &["DllRegister"], None, b"")).unwrap();
        assert!(!helper.is_skse_plugin());
        assert!(parse_pe(b"MZ").is_err());
        assert!(parse_pe(b"not a dll").is_err());
    }

    #[test]
    fn se_only_and_le_plugins_are_refused() {
        // Old SE plugin (ENB Lights 2.0 / PlayerBlink 1.3 in the TrueAE audit).
        let se = parse_pe(&dll(
            true,
            &["SKSEPlugin_Load", "SKSEPlugin_Query"],
            None,
            b"",
        ))
        .unwrap();
        let r = load_verdict(&se, &RT).unwrap();
        assert_eq!(r.log, "no version data");
        assert!(r.text.contains("1.5.97"), "{}", r.text);
        // On 1.5.97 the same DLL loads (SKSE 2.0 calls SKSEPlugin_Query).
        let se_rt = Runtime {
            game: pack_version(1, 5, 97, 0),
            skse: None,
            address_library: true,
        };
        assert_eq!(load_verdict(&se, &se_rt), None);
        // An AE-only plugin on 1.5.97.
        let ae = parse_pe(&dll(
            true,
            &["SKSEPlugin_Load", "SKSEPlugin_Version"],
            Some(&ng()),
            b"",
        ))
        .unwrap();
        assert!(load_verdict(&ae, &se_rt).is_some());
        // 32-bit (Oldrim) plugin.
        let le = parse_pe(&dll(
            false,
            &["SKSEPlugin_Load", "SKSEPlugin_Query"],
            None,
            b"",
        ))
        .unwrap();
        assert!(!le.x64);
        assert_eq!(
            load_verdict(&le, &RT).unwrap().log,
            "LE plugin cannot be used with SE"
        );
    }

    #[test]
    fn version_data_rules() {
        let check = |v: VersionData, rt: &Runtime| {
            let pe = parse_pe(&dll(
                true,
                &["SKSEPlugin_Load", "SKSEPlugin_Version"],
                Some(&v),
                b"",
            ))
            .unwrap();
            load_verdict(&pe, rt).map(|r| r.log)
        };
        // Built for 1.6.640 only.
        let mut old = ng();
        old.independence = 0;
        old.compatible = vec![pack_version(1, 6, 640, 0), pack_version(1, 6, 659, 0)];
        assert_eq!(
            check(old.clone(), &RT),
            Some("disabled, incompatible with current version of the game")
        );
        old.compatible.push(pack_version(1, 6, 1170, 0));
        assert_eq!(check(old, &RT), None);
        // Address Library independent but pre-629 structures.
        let mut pre = ng();
        pre.independence = INDEPENDENT_ADDRESS_LIBRARY;
        assert_eq!(
            check(pre.clone(), &RT),
            Some("disabled, only compatible with versions earlier than 1.6.629")
        );
        pre.independence_ex = INDEPENDENT_EX_NO_STRUCT_USE;
        assert_eq!(check(pre, &RT), None);
        // Address Library missing.
        let no_al = Runtime {
            address_library: false,
            ..RT
        };
        assert_eq!(
            check(ng(), &no_al),
            Some("disabled, address library needs to be updated")
        );
        // Signatures only: no Address Library needed.
        let mut sig = ng();
        sig.independence = INDEPENDENT_SIGNATURES | INDEPENDENT_STRUCTS_POST629;
        assert_eq!(check(sig, &no_al), None);
        // Newer SKSE required (S.L.A.C.K. 1.5 wants 2.2.8, the build has 2.2.6).
        let mut newer = ng();
        newer.se_required = pack_version(2, 2, 8, 0);
        assert_eq!(
            check(newer.clone(), &RT),
            Some("disabled, requires newer script extender")
        );
        let unknown_skse = Runtime { skse: None, ..RT };
        assert_eq!(check(newer, &unknown_skse), None);
        // Bad data.
        let mut bad = ng();
        bad.data_version = 0;
        assert_eq!(check(bad, &RT), Some("disabled, bad version data"));
        let mut noname = ng();
        noname.name.clear();
        assert_eq!(check(noname, &RT), Some("disabled, no name specified"));
        let mut future = ng();
        future.independence |= 1 << 5;
        assert_eq!(
            check(future, &RT),
            Some("disabled, unsupported version independence method")
        );
    }

    #[test]
    fn identifier_words() {
        let wanted: HashSet<Vec<u8>> = ["po3_sksefunctions", "storageutil", "jmap"]
            .iter()
            .map(|s| s.as_bytes().to_vec())
            .collect();
        let data = b"\0PO3_SKSEFunctions\0xStorageUtilX\0JMap:set\0jmap2\0";
        assert_eq!(identifiers(data, &wanted), ["jmap", "po3_sksefunctions"]);
        assert!(identifiers(b"StorageUtil", &wanted).contains(&"storageutil".to_string()));
    }
}
