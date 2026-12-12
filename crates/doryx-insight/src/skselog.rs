//! `skse64.log` (Documents\My Games\Skyrim Special Edition\SKSE): what SKSE64 did with each
//! plugin on the last start. Lines of SKSE 2.2 (`PluginManager.cpp`):
//!
//! ```text
//! SKSE64 runtime: initialize (version = 2.2.6 01064920 01DD7414300B1622, os = 6.2 (9200))
//! checking plugin ActorLimitFix.dll
//! plugin msdia140.dll (00000000  00000000) no version data 0 (handle 0)
//! plugin Foo.dll (00000001 Foo 01000000) disabled, incompatible with current version of the game 0 (handle 0)
//! plugin Bar.dll (00000000  00000000) couldn't load plugin 126 (handle 0)
//! plugin DisabledReferenceIntegrityFix.dll (00000001 DisabledReferenceIntegrityFix 01050000) loaded correctly (handle 61)
//! ```

/// One plugin status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginStatus {
    /// DLL file name as logged (`Foo.dll`).
    pub dll: String,
    /// The status text (`loaded correctly`, `no version data`, `disabled, ...`).
    pub status: String,
}

impl PluginStatus {
    /// SKSE did not load the plugin.
    pub fn failed(&self) -> bool {
        self.status != "loaded correctly"
    }
}

/// What the log says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkseLog {
    /// SKSE version (`2.2.6`).
    pub skse_version: Option<String>,
    /// Packed runtime (`01064920`).
    pub runtime: Option<u32>,
    /// The last status of each DLL (lower-case file name order of appearance).
    pub plugins: Vec<PluginStatus>,
}

impl SkseLog {
    /// The last status logged for `dll` (case-insensitive).
    pub fn status(&self, dll: &str) -> Option<&PluginStatus> {
        self.plugins
            .iter()
            .rev()
            .find(|p| p.dll.eq_ignore_ascii_case(dll))
    }
}

/// Parses the text of `skse64.log`.
pub fn parse(text: &str) -> SkseLog {
    let mut out = SkseLog::default();
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix("SKSE64 runtime: initialize (version = ") {
            let mut parts = rest.split_whitespace();
            out.skse_version = parts.next().map(str::to_owned);
            out.runtime = parts.next().and_then(|h| u32::from_str_radix(h, 16).ok());
            continue;
        }
        let Some(rest) = line.strip_prefix("plugin ") else {
            continue;
        };
        let lower = rest.to_ascii_lowercase();
        let Some(dll_end) = lower.find(".dll (") else {
            continue;
        };
        let dll = rest[..dll_end + 4].to_string();
        let tuple = &rest[dll_end + 6..];
        // The tuple ends with the 8-digit plugin version and ") ".
        let bytes = tuple.as_bytes();
        let mut status_at = None;
        for i in 8..bytes.len().saturating_sub(1) {
            if bytes[i] == b')'
                && bytes[i + 1] == b' '
                && bytes[i - 8..i].iter().all(|c| c.is_ascii_hexdigit())
            {
                status_at = Some(i + 2);
                break;
            }
        }
        let Some(at) = status_at else { continue };
        let mut status = &tuple[at..];
        if let Some(h) = status.rfind(" (handle ") {
            status = &status[..h];
        }
        // Scan errors end with the error code: «no version data 0».
        if let Some((head, code)) = status.rsplit_once(' ')
            && !code.is_empty()
            && code
                .trim_start_matches('-')
                .bytes()
                .all(|c| c.is_ascii_digit())
        {
            status = head;
        }
        out.plugins.push(PluginStatus {
            dll,
            status: status.trim().to_string(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses() {
        let log = parse(
            "SKSE64 runtime: initialize (version = 2.2.6 01064920 01DD7414300B1622, os = 6.2 (9200))\r\n\
             checking plugin msdia140.dll\r\n\
             plugin msdia140.dll (00000000  00000000) no version data 0 (handle 0)\r\n\
             plugin po3_ENBLightForEffectShaders.dll (00000000  00000000) no version data 0 (handle 0)\r\n\
             plugin Fuz Ro D'oh.dll (00000001 Fuz Ro D'oh (AE) 01020300) disabled, incompatible with current version of the game 0 (handle 0)\r\n\
             plugin Bar.dll (00000000  00000000) couldn't load plugin 126 (handle 0)\r\n\
             plugin Fuz Ro D'oh.dll allocated 14 bytes from branch pool\r\n\
             plugin DisabledReferenceIntegrityFix.dll (00000001 DisabledReferenceIntegrityFix 01050000) loaded correctly (handle 61)\r\n",
        );
        assert_eq!(log.skse_version.as_deref(), Some("2.2.6"));
        assert_eq!(log.runtime, Some(0x0106_4920));
        assert_eq!(log.plugins.len(), 5);
        assert_eq!(
            log.status("MSDIA140.DLL").unwrap().status,
            "no version data"
        );
        let fuz = log.status("Fuz Ro D'oh.dll").unwrap();
        assert_eq!(
            fuz.status,
            "disabled, incompatible with current version of the game"
        );
        assert!(fuz.failed());
        assert_eq!(
            log.status("Bar.dll").unwrap().status,
            "couldn't load plugin"
        );
        let ok = log.status("DisabledReferenceIntegrityFix.dll").unwrap();
        assert!(!ok.failed());
        assert!(log.status("nope.dll").is_none());
    }
}
