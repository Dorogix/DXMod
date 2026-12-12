//! `nxm://` links (the site's «Mod Manager Download» button) and mod ids / page URLs.

use std::fmt;

use crate::text::percent_decode;
use crate::{GAME_DOMAIN, NexusError, Result};

/// The signed part of an nxm link (free accounts need it to get a download link).
/// `Debug` hides the key.
#[derive(Clone, PartialEq, Eq)]
pub struct NxmKey {
    pub key: String,
    /// Unix seconds.
    pub expires: i64,
    pub user_id: Option<i64>,
}

impl fmt::Debug for NxmKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NxmKey")
            .field("key", &"***")
            .field("expires", &self.expires)
            .field("user_id", &self.user_id)
            .finish()
    }
}

impl NxmKey {
    /// Expired at `now` (Unix seconds).
    pub fn expired(&self, now: i64) -> bool {
        self.expires <= now
    }
}

/// A parsed `nxm://<game>/mods/<mod>/files/<file>?key=..&expires=..&user_id=..` link.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NxmLink {
    /// Game domain as written in the link.
    pub game: String,
    pub mod_id: i64,
    pub file_id: i64,
    /// `None` for links without `key` / `expires` (premium accounts can still download).
    pub key: Option<NxmKey>,
}

/// A collection link handed to the download queue.
pub const COLLECTION_LINK: &str =
    "Это ссылка на коллекцию Nexus, а не на файл: её открывает окно «Коллекция Nexus», а не очередь загрузок.";

/// Game domains accepted for Skyrim Special Edition.
fn is_our_game(game: &str) -> bool {
    game.eq_ignore_ascii_case(GAME_DOMAIN) || game.eq_ignore_ascii_case("skyrimse")
}

fn bad_link() -> NexusError {
    NexusError::BadLink(
        "Это не ссылка Nexus для менеджера модов (ожидается nxm://skyrimspecialedition/mods/…/files/…)."
            .into(),
    )
}

fn positive(s: &str) -> Option<i64> {
    s.trim().parse::<i64>().ok().filter(|&v| v > 0)
}

impl NxmLink {
    /// Parses and checks a link: another game → «Ссылка для другой игры: …», an expired one →
    /// «Ссылка устарела — нажмите Mod Manager Download на сайте ещё раз».
    pub fn parse(url: &str, now: i64) -> Result<NxmLink> {
        let link = Self::parse_unchecked(url)?;
        if !is_our_game(&link.game) {
            return Err(NexusError::WrongGame(link.game));
        }
        if link.key.as_ref().is_some_and(|k| k.expired(now)) {
            return Err(NexusError::LinkExpired);
        }
        Ok(link)
    }

    /// Parses without the game / expiry checks.
    pub fn parse_unchecked(url: &str) -> Result<NxmLink> {
        let t = url.trim();
        let rest = t
            .get(..6)
            .filter(|p| p.eq_ignore_ascii_case("nxm://"))
            .map(|_| &t[6..])
            .ok_or_else(bad_link)?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let game = segs.first().map(|g| percent_decode(g)).ok_or_else(bad_link)?;
        if segs.get(1).is_some_and(|s| s.eq_ignore_ascii_case("collections")) {
            if !is_our_game(&game) {
                return Err(NexusError::WrongGame(game));
            }
            // Not a file: the window «Коллекция Nexus» opens it (the app hands it over as it is,
            // `crate::collections::is_collection_nxm`); the download queue never takes it.
            return Err(NexusError::BadLink(COLLECTION_LINK.into()));
        }
        if segs.len() != 5
            || !segs[1].eq_ignore_ascii_case("mods")
            || !segs[3].eq_ignore_ascii_case("files")
        {
            return Err(bad_link());
        }
        let (Some(mod_id), Some(file_id)) = (positive(segs[2]), positive(segs[4])) else {
            return Err(bad_link());
        };
        let mut key = None;
        let mut expires = None;
        let mut user_id = None;
        for pair in query.split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            match k.to_ascii_lowercase().as_str() {
                "key" if !v.is_empty() => key = Some(percent_decode(v)),
                "expires" => expires = v.trim().parse::<i64>().ok(),
                "user_id" => user_id = positive(v),
                _ => {}
            }
        }
        let key = match (key, expires) {
            (Some(key), Some(expires)) => Some(NxmKey { key, expires, user_id }),
            (None, None) => None,
            _ => return Err(bad_link()),
        };
        Ok(NxmLink { game, mod_id, file_id, key })
    }
}

/// The mod id of `12345`, `https://www.nexusmods.com/skyrimspecialedition/mods/12345?tab=files`,
/// `nexusmods.com/skyrimspecialedition/mods/12345` or an nxm link. Another game's URL →
/// «Ссылка для другой игры: …».
pub fn parse_mod_ref(input: &str) -> Result<i64> {
    let t = input.trim();
    if let Some(id) = positive(t) {
        return Ok(id);
    }
    if t.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("nxm://")) {
        let link = NxmLink::parse_unchecked(t)?;
        if !is_our_game(&link.game) {
            return Err(NexusError::WrongGame(link.game));
        }
        return Ok(link.mod_id);
    }
    let no_scheme = t
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(t);
    let (host, path) = no_scheme.split_once('/').unwrap_or((no_scheme, ""));
    let host = host.to_ascii_lowercase();
    let wrong = || {
        NexusError::BadLink(
            "Укажите номер мода или ссылку вида https://www.nexusmods.com/skyrimspecialedition/mods/12345."
                .into(),
        )
    };
    if host != "nexusmods.com" && !host.ends_with(".nexusmods.com") {
        return Err(wrong());
    }
    let path = path.split(['?', '#']).next().unwrap_or("");
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    // `/<game>/mods/<id>` (www / next.nexusmods.com).
    let Some(pos) = segs.iter().position(|s| s.eq_ignore_ascii_case("mods")) else {
        return Err(wrong());
    };
    let game = if pos >= 1 { segs[pos - 1] } else { "" };
    let id = segs.get(pos + 1).and_then(|s| positive(s)).ok_or_else(wrong)?;
    if game.is_empty() {
        return Err(wrong());
    }
    if !is_our_game(game) {
        return Err(NexusError::WrongGame(game.to_string()));
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn nxm_links() {
        let l = NxmLink::parse(
            "nxm://skyrimspecialedition/mods/266/files/12345?key=abc%2Bd&expires=1800000600&user_id=77",
            NOW,
        )
        .unwrap();
        assert_eq!((l.mod_id, l.file_id), (266, 12345));
        let k = l.key.unwrap();
        assert_eq!((k.key.as_str(), k.expires, k.user_id), ("abc+d", 1_800_000_600, Some(77)));
        assert!(!format!("{k:?}").contains("abc"), "Debug hides the key");
        // Premium-style link without a key.
        assert!(NxmLink::parse("NXM://SkyrimSpecialEdition/mods/1/files/2", NOW).unwrap().key.is_none());
        // Expired.
        let e = NxmLink::parse("nxm://skyrimspecialedition/mods/1/files/2?key=x&expires=10", NOW).unwrap_err();
        assert_eq!(e.to_string(), crate::error::LINK_EXPIRED);
        // Another game.
        let e = NxmLink::parse("nxm://fallout4/mods/1/files/2?key=x&expires=1900000000", NOW).unwrap_err();
        assert!(e.to_string().starts_with("Ссылка для другой игры: fallout4"), "{e}");
        // Collections and junk.
        assert!(matches!(
            NxmLink::parse("nxm://skyrimspecialedition/collections/abc/revisions/3", NOW),
            Err(NexusError::BadLink(_))
        ));
        assert!(NxmLink::parse("https://example.org", NOW).is_err());
        assert!(NxmLink::parse("nxm://skyrimspecialedition/mods/x/files/2", NOW).is_err());
        assert!(NxmLink::parse("nxm://skyrimspecialedition/mods/1/files/2?key=only", NOW).is_err());
    }

    #[test]
    fn mod_refs() {
        assert_eq!(parse_mod_ref(" 266 ").unwrap(), 266);
        assert_eq!(parse_mod_ref("https://www.nexusmods.com/skyrimspecialedition/mods/266?tab=files").unwrap(), 266);
        assert_eq!(parse_mod_ref("nexusmods.com/skyrimspecialedition/mods/30379/").unwrap(), 30379);
        assert_eq!(parse_mod_ref("nxm://skyrimspecialedition/mods/5/files/6").unwrap(), 5);
        let e = parse_mod_ref("https://www.nexusmods.com/skyrim/mods/1").unwrap_err();
        assert!(e.to_string().starts_with("Ссылка для другой игры: skyrim"), "{e}");
        assert!(matches!(parse_mod_ref("https://evil.example/skyrimspecialedition/mods/1"), Err(NexusError::BadLink(_))));
        assert!(parse_mod_ref("abc").is_err());
    }
}
