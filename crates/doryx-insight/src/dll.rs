//! SKSE plugin DLLs: is it an SKSE plugin, and does it need Address Library?
//!
//! Heuristic on the raw bytes (no PE parsing needed):
//! * **SKSE plugin**: the export name `SKSEPlugin_Load` (every SKSE64 plugin exports it;
//!   helper libraries in `SKSE/Plugins` such as `msdia140.dll` or `tbb.dll` do not).
//! * **Needs Address Library** (only ever for an SKSE plugin): the plugin carries the code that
//!   loads the database, which leaves one of these in its data, as ASCII or UTF-16LE (CommonLib
//!   builds the path as a wide string):
//!   - `versionlib` — the AE database name (`versionlib-1-6-1170-0.bin`; `versionlibdb.h`).
//!     Older CommonLibSSE-NG builds have `versionlib-`; newer ones (po3's Tweaks 1.17, KID,
//!     BOS…) keep `versionlib` and `version` apart and join them with `{}-{}.bin`;
//!   - `Plugins/version-` / `Plugins\version-` — the SE `version-1-5-97-0.bin` (`versiondb.h`);
//!   - `Plugins/{}-{}.bin` — CommonLibSSE-NG's path template (also in SE-only builds);
//!   - `REL::IDDatabase`, `Address Library file` («Failed to open Address Library file!»),
//!     `Address Library ID` («Failed to find offset for Address Library ID!») — CommonLib's
//!     database loader and its error texts.
//!
//!   A plugin that embeds its own offsets (RaceMenu's `skee64.dll`, JContainers, CBPC…) has
//!   none of them and does not need the library.

use memchr::memmem;

/// What a DLL in `SKSE/Plugins` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DllInfo {
    /// Exports `SKSEPlugin_Load`.
    pub skse_plugin: bool,
    /// Looks for the Address Library database.
    pub address_library: bool,
}

/// The strings that show the Address Library loader (see the module docs).
pub const ADDRESS_LIBRARY_MARKERS: [&str; 7] = [
    "versionlib",
    "Plugins/version-",
    "Plugins\\version-",
    "plugins/version-",
    "Plugins/{}-{}.bin",
    "REL::IDDatabase",
    "Address Library file",
];

/// `Address Library ID` is ASCII in the plugins seen so far; searched like the others.
const ADDRESS_LIBRARY_ID: &str = "Address Library ID";

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn has(data: &[u8], needle: &str) -> bool {
    memmem::find(data, needle.as_bytes()).is_some() || memmem::find(data, &utf16(needle)).is_some()
}

/// Scans a DLL's bytes.
pub fn scan(data: &[u8]) -> DllInfo {
    if data.get(0..2) != Some(b"MZ") {
        return DllInfo::default();
    }
    let skse_plugin = memmem::find(data, b"SKSEPlugin_Load").is_some();
    let address_library = skse_plugin
        && ADDRESS_LIBRARY_MARKERS
            .iter()
            .chain(std::iter::once(&ADDRESS_LIBRARY_ID))
            .any(|n| has(data, n));
    DllInfo {
        skse_plugin,
        address_library,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLUGIN: &[u8] = b"MZ\x90\0....SKSEPlugin_Load\0SKSEPlugin_Version\0";

    fn with(extra: &[u8]) -> Vec<u8> {
        let mut v = PLUGIN.to_vec();
        v.extend_from_slice(extra);
        v
    }

    #[test]
    fn markers() {
        let mut dll = PLUGIN.to_vec();
        assert_eq!(
            scan(&dll),
            DllInfo {
                skse_plugin: true,
                address_library: false
            }
        );
        dll.extend_from_slice(&utf16("Data/SKSE/Plugins/versionlib-{}.bin"));
        assert_eq!(
            scan(&dll),
            DllInfo {
                skse_plugin: true,
                address_library: true
            }
        );
        let old = b"MZ..SKSEPlugin_Load\0Data\\SKSE\\Plugins\\version-%d-%d-%d-%d.bin".to_vec();
        assert!(scan(&old).address_library);
        assert_eq!(scan(b"MZ helper library versionlib-"), DllInfo::default());
        assert_eq!(scan(b"not a dll SKSEPlugin_Load"), DllInfo::default());
    }

    #[test]
    fn newer_commonlib_builds_without_the_dash() {
        // po3's Tweaks 1.17.1 for 1.6.1170 (TrueAE): UTF-16 `versionlib` and `version` apart,
        // joined by `{}-{}.bin`, plus «Failed to open Address Library file!».
        let mut po3 = with(&utf16("Failed to open Address Library file!\0"));
        po3.extend_from_slice(&utf16("versionlib\0"));
        po3.extend_from_slice(&utf16("version\0"));
        po3.extend_from_slice(&utf16("{}-{}.bin\0"));
        po3.extend_from_slice(b"Failed to find offset for Address Library ID!\0");
        assert!(scan(&po3).address_library);
        // Each marker alone is enough, ASCII or UTF-16.
        for m in ADDRESS_LIBRARY_MARKERS.iter().chain([&ADDRESS_LIBRARY_ID]) {
            assert!(scan(&with(m.as_bytes())).address_library, "ascii {m}");
            assert!(scan(&with(&utf16(m))).address_library, "utf-16 {m}");
        }
        // Beard Mask Fix (ASCII): `REL::IDDatabase`, `versionlib`, `Data/SKSE/Plugins/{}-{}.bin`.
        assert!(scan(&with(b"class REL::IDDatabase::header_t\0versionlib\0version\0Data/SKSE/Plugins/{}-{}.bin\0")).address_library);
    }

    #[test]
    fn no_false_positives() {
        // Plugins with their own offsets and generic texts: not flagged.
        for text in [
            &b"version\0"[..],
            b"{}-{}.bin\0",
            b"Address Library\0",
            b"Game version: {}\0SKSE version mismatch\0",
            b"Data/SKSE/Plugins/skee64.ini\0",
            b"FileVersion\0ProductVersion\0",
        ] {
            assert!(!scan(&with(text)).address_library, "{}", String::from_utf8_lossy(text));
            assert!(!scan(&with(&utf16(&String::from_utf8_lossy(text)))).address_library);
        }
        // A helper DLL with the markers but no SKSEPlugin_Load: never.
        let helper = b"MZ..versionlib\0REL::IDDatabase\0Failed to open Address Library file!".to_vec();
        assert_eq!(scan(&helper), DllInfo::default());
    }
}
