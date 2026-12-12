//! Endorsements and tracked mods (MO2 parity part 3, stage 1): the requests MO2 2.5 sends
//! (`nexusinterface.cpp`), only on a click of the user (the app never calls them in the background).
//!
//! - endorse / abstain: `POST games/<domain>/mods/<id>/endorse.json` or `abstain.json` with the JSON
//!   body `{"Version": "<meta.ini version>"}`; the answer's `status` (`Endorsed`, `Abstained`…) is the
//!   new state, as MO2's `nxmEndorsementToggled` reads it;
//! - track / untrack: `POST` / `DELETE user/tracked_mods.json?domain_name=<domain>` with
//!   `{"mod_id": <id>}`; the answer's `message` says the state, read as MO2 reads it
//!   ([`tracking_of`]);
//! - the account's lists: `GET user/endorsements.json` (`mod_id`, `domain_name`, `status`) and
//!   `GET user/tracked_mods.json` (`mod_id`, `domain_name`).
//!
//! Paths end with `.json` like every other v1 path of [`NexusClient`] (and the Nexus API reference);
//! MO2 leaves the suffix out, Nexus answers both. Errors: a 401 is the key, a 429 the limit (the
//! client pauses), network errors as everywhere; Nexus's refusals of one mod are
//! [`NexusError::MarkRefused`] ([`refusal_of`]: `NOT_DOWNLOADED_MOD`, `TOO_SOON_AFTER_DOWNLOAD`,
//! `IS_OWN_MOD`, «You must provide a version»). [`stops_the_rest`] says which errors end a batch.

use serde_json::{Value, json};

use crate::client::Method;
use crate::error::MarkRefusal;
use crate::{GAME_DOMAIN, NexusClient, NexusError, Result};

/// The `status` Nexus gives an endorsed mod.
pub const ENDORSED: &str = "Endorsed";
/// The `status` Nexus gives a mod after `abstain` (MO2: «Won't endorse», `endorsed=3`).
pub const ABSTAINED: &str = "Abstained";

/// One entry of `user/endorsements.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserEndorsement {
    /// Nexus game domain (`skyrimspecialedition`).
    pub domain: String,
    pub mod_id: i64,
    /// `Endorsed`, `Abstained`, `Undecided`…
    pub status: String,
}

/// One entry of `user/tracked_mods.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedMod {
    pub domain: String,
    pub mod_id: i64,
}

/// The Nexus game domain of a `meta.ini` `gameName` (MO2's game short name): none / empty /
/// `SkyrimSE` → `skyrimspecialedition`, `Skyrim` → `skyrim`, `Fallout4` → `fallout4` (any letter
/// case); any other name in lower case. `None` when the result is not a plain word of ASCII letters
/// and digits (it goes into the request path).
pub fn game_domain(game_name: Option<&str>) -> Option<String> {
    let g = game_name.map(str::trim).unwrap_or("");
    let domain = if g.is_empty() || g.eq_ignore_ascii_case("SkyrimSE") {
        GAME_DOMAIN.to_string()
    } else if g.eq_ignore_ascii_case("Skyrim") {
        "skyrim".to_string()
    } else if g.eq_ignore_ascii_case("Fallout4") {
        "fallout4".to_string()
    } else {
        g.to_ascii_lowercase()
    };
    (!domain.is_empty() && domain.len() <= 64 && domain.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(domain)
}

/// The refusal of an error answer: a Nexus code in its `code`, `message` or `error` (or anywhere in
/// the body), or «You must provide a version».
pub fn refusal_of(body: &[u8]) -> Option<MarkRefusal> {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let mut texts: Vec<String> = ["code", "message", "error", "status"]
        .iter()
        .filter_map(|k| v.get(*k).and_then(Value::as_str).map(str::to_string))
        .collect();
    texts.push(String::from_utf8_lossy(body).into_owned());
    texts.iter().find_map(|t| {
        let up = t.to_ascii_uppercase();
        if up.contains("NOT_DOWNLOADED_MOD") {
            Some(MarkRefusal::NotDownloaded)
        } else if up.contains("TOO_SOON_AFTER_DOWNLOAD") {
            Some(MarkRefusal::TooSoon)
        } else if up.contains("IS_OWN_MOD") || up.contains("IS_OWN_CONTENT") {
            Some(MarkRefusal::OwnMod)
        } else if up.contains("MUST PROVIDE A VERSION") {
            Some(MarkRefusal::NoVersion)
        } else {
            None
        }
    })
}

/// The tracking state a `message` of `user/tracked_mods` says, as MO2 reads it
/// (`nexusinterface.cpp`): «User N is already Tracking Mod: M» / «User N is now Tracking Mod: M» →
/// tracked; «User N is no longer tracking M» / «Users is not tracking mod. Unable to untrack.» → not.
pub fn tracking_of(message: &str) -> Option<bool> {
    let m = message.to_ascii_lowercase();
    if m.contains("is already tracking mod") || m.contains("is now tracking mod") {
        Some(true)
    } else if m.contains("is no longer tracking") || m.contains("is not tracking mod") {
        Some(false)
    } else {
        None
    }
}

/// Errors that end a batch of marks (every mod not sent yet gets the same reason): the key, the
/// limit, the network, a request that cannot be built. A refusal or a missing mod is one mod's.
pub fn stops_the_rest(e: &NexusError) -> bool {
    e.is_auth() || e.is_network() || matches!(e, NexusError::RateLimited(_) | NexusError::Request(_))
}

/// An integer Nexus may send as a number or a string.
fn int_of(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn checked(domain: &str) -> Result<()> {
    if game_domain(Some(domain)).as_deref() == Some(domain) {
        Ok(())
    } else {
        Err(NexusError::Message(format!("Неизвестная игра на Nexus: «{domain}»")))
    }
}

fn bad_list(what: &str) -> NexusError {
    NexusError::BadResponse(format!("{what}: ожидался список"))
}

impl NexusClient {
    /// The error of a refused mark (not 2xx): a Nexus refusal of the mod, else the status.
    fn mark_error(&self, status: u16, body: &[u8], mod_id: i64) -> NexusError {
        if status != 401
            && let Some(r) = refusal_of(body)
        {
            return NexusError::MarkRefused(r);
        }
        self.status_error(status, body, &format!("мод {mod_id}"), NexusError::Forbidden)
    }

    /// Endorses (`endorse`) or abstains from (`!endorse`) the mod `mod_id` of `domain` with its
    /// installed `version` (as is, `""` too: Nexus decides). The answer's `status` (`Endorsed`,
    /// `Abstained`…; `""` when it has none — MO2 then counts the mod as not endorsed).
    pub fn endorse(&self, domain: &str, mod_id: i64, version: &str, endorse: bool) -> Result<String> {
        checked(domain)?;
        let verb = if endorse { "endorse" } else { "abstain" };
        let (status, body) = self.send(
            Method::Post,
            &format!("games/{domain}/mods/{mod_id}/{verb}.json"),
            Some(&json!({ "Version": version })),
        )?;
        if !(200..300).contains(&status) {
            return Err(self.mark_error(status, &body, mod_id));
        }
        let v: Value = serde_json::from_slice(&body)
            .map_err(|e| NexusError::BadResponse(format!("JSON: {}", crate::error::short(&e.to_string()))))?;
        Ok(v["status"].as_str().unwrap_or("").trim().to_string())
    }

    /// Tracks (`track`) or stops tracking the mod: `POST` / `DELETE user/tracked_mods.json`. The
    /// state the answer says ([`tracking_of`]); a 2xx answer with another message is the state asked
    /// for. «Not tracking» in an error answer to an untrack is not an error (the mod is untracked).
    pub fn set_tracked(&self, domain: &str, mod_id: i64, track: bool) -> Result<bool> {
        checked(domain)?;
        let method = if track { Method::Post } else { Method::Delete };
        let (status, body) = self.send(
            method,
            &format!("user/tracked_mods.json?domain_name={domain}"),
            Some(&json!({ "mod_id": mod_id })),
        )?;
        let message = serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|v| v["message"].as_str().map(str::to_string))
            .unwrap_or_default();
        if (200..300).contains(&status) {
            return Ok(tracking_of(&message).unwrap_or(track));
        }
        if !track && status != 401 && tracking_of(&message) == Some(false) {
            return Ok(false);
        }
        Err(self.mark_error(status, &body, mod_id))
    }

    /// `user/endorsements.json`: the account's endorsements, every game (entries without a mod id
    /// or a domain are left out).
    pub fn endorsements(&self) -> Result<Vec<UserEndorsement>> {
        let list = self.user_list("user/endorsements.json", "список одобрений")?;
        Ok(list
            .iter()
            .filter_map(|e| {
                Some(UserEndorsement {
                    domain: e["domain_name"].as_str()?.trim().to_ascii_lowercase(),
                    mod_id: int_of(&e["mod_id"]).filter(|&i| i > 0)?,
                    status: e["status"].as_str().unwrap_or("").trim().to_string(),
                })
            })
            .collect())
    }

    /// `user/tracked_mods.json`: the mods the account tracks, every game.
    pub fn tracked_mods(&self) -> Result<Vec<TrackedMod>> {
        let list = self.user_list("user/tracked_mods.json", "список отслеживаемых модов")?;
        Ok(list
            .iter()
            .filter_map(|e| {
                Some(TrackedMod {
                    domain: e["domain_name"].as_str()?.trim().to_ascii_lowercase(),
                    mod_id: int_of(&e["mod_id"]).filter(|&i| i > 0)?,
                })
            })
            .collect())
    }

    /// A GET of one of the account's lists (a JSON array).
    fn user_list(&self, path: &str, what: &str) -> Result<Vec<Value>> {
        let (status, body) = self.send(Method::Get, path, None)?;
        if !(200..300).contains(&status) {
            return Err(self.status_error(status, &body, what, NexusError::Forbidden));
        }
        match serde_json::from_slice::<Value>(&body) {
            Ok(Value::Array(a)) => Ok(a),
            Ok(_) => Err(bad_list(what)),
            Err(e) => Err(NexusError::BadResponse(format!("JSON: {}", crate::error::short(&e.to_string())))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_domains_of_meta_ini_game_names() {
        for (name, domain) in [
            (None, Some("skyrimspecialedition")),
            (Some(""), Some("skyrimspecialedition")),
            (Some("  "), Some("skyrimspecialedition")),
            (Some("SkyrimSE"), Some("skyrimspecialedition")),
            (Some("skyrimse"), Some("skyrimspecialedition")),
            (Some("SKYRIMSE"), Some("skyrimspecialedition")),
            (Some("Skyrim"), Some("skyrim")),
            (Some("skyrim"), Some("skyrim")),
            (Some("Fallout4"), Some("fallout4")),
            (Some("fallout4"), Some("fallout4")),
            (Some("skyrimspecialedition"), Some("skyrimspecialedition")),
            (Some("Enderal"), Some("enderal")),
            (Some(" Oblivion "), Some("oblivion")),
            // Not a plain word: it would change the request path.
            (Some("Skyrim Special Edition"), None),
            (Some("../users"), None),
            (Some("skyrim?x=1"), None),
            (Some("скайрим"), None),
        ] {
            assert_eq!(game_domain(name).as_deref(), domain, "{name:?}");
        }
    }

    #[test]
    fn refusals_and_tracking_messages() {
        assert_eq!(refusal_of(br#"{"code":403,"message":"NOT_DOWNLOADED_MOD"}"#), Some(MarkRefusal::NotDownloaded));
        assert_eq!(refusal_of(br#"{"code":"TOO_SOON_AFTER_DOWNLOAD","message":"wait"}"#), Some(MarkRefusal::TooSoon));
        assert_eq!(refusal_of(br#"{"error":"IS_OWN_MOD"}"#), Some(MarkRefusal::OwnMod));
        assert_eq!(refusal_of(br#"{"message":"is_own_content"}"#), Some(MarkRefusal::OwnMod));
        assert_eq!(refusal_of(b"NOT_DOWNLOADED_MOD"), Some(MarkRefusal::NotDownloaded));
        assert_eq!(refusal_of(br#"{"message":"You must provide a version"}"#), Some(MarkRefusal::NoVersion));
        assert_eq!(refusal_of(br#"{"code":404,"message":"Mod not found"}"#), None);
        assert_eq!(refusal_of(b""), None);
        assert_eq!(tracking_of("User 4242 is already Tracking Mod: 266"), Some(true));
        assert_eq!(tracking_of("User 4242 is now Tracking Mod: 266"), Some(true));
        assert_eq!(tracking_of("User 4242 is no longer tracking 266"), Some(false));
        assert_eq!(tracking_of("Users is not tracking mod. Unable to untrack."), Some(false));
        assert_eq!(tracking_of("Something else"), None);
        assert!(stops_the_rest(&NexusError::InvalidKey) && stops_the_rest(&NexusError::RateLimited(None)));
        assert!(stops_the_rest(&NexusError::Offline) && stops_the_rest(&NexusError::Server(503)));
        assert!(!stops_the_rest(&NexusError::MarkRefused(MarkRefusal::OwnMod)));
        assert!(!stops_the_rest(&NexusError::NotFound("мод 1".into())));
        assert_eq!(
            NexusError::MarkRefused(MarkRefusal::NotDownloaded).to_string(),
            "Nexus: вы ещё не скачивали этот мод с этого аккаунта"
        );
    }
}
