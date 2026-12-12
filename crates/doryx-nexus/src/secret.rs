//! The personal API key in memory: never printed, wiped on drop.

use std::fmt;

/// A Nexus API key. `Debug` / `Display` print `***`; the bytes are overwritten on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

/// Longest key accepted (Nexus keys are a few hundred characters; the Credential Manager
/// blob limit is 2560 bytes).
pub const MAX_KEY_LEN: usize = 2048;

impl ApiKey {
    /// Wraps a key typed or pasted by the user: surrounding whitespace removed; refused when
    /// empty, too long or containing whitespace / control characters.
    pub fn parse(raw: &str) -> crate::Result<ApiKey> {
        let k = raw.trim();
        if k.is_empty() || k.len() > MAX_KEY_LEN || k.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(crate::NexusError::BadKeyFormat);
        }
        Ok(ApiKey(k.to_string()))
    }

    /// The key itself (only for the `apikey` header and the credential store).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(***)")
    }
}

impl fmt::Display for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

impl Drop for ApiKey {
    fn drop(&mut self) {
        wipe(std::mem::take(&mut self.0).into_bytes());
    }
}

/// Overwrites a buffer that held a secret.
pub(crate) fn wipe(mut bytes: Vec<u8>) {
    for b in bytes.iter_mut() {
        // SAFETY: `b` is a valid, exclusive reference into the buffer.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::hint::black_box(&bytes);
}

/// Replaces every occurrence of `secret` (when not empty) in `text` with `***`.
pub fn redact(text: &str, secret: &str) -> String {
    if secret.len() < 4 {
        return text.to_string();
    }
    text.replace(secret, "***")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_never_printed() {
        let k = ApiKey::parse("  secret-key-123  ").unwrap();
        assert_eq!(k.expose(), "secret-key-123");
        assert_eq!(format!("{k:?} {k}"), "ApiKey(***) ***");
        assert!(ApiKey::parse("").is_err());
        assert!(ApiKey::parse("a b").is_err());
        assert_eq!(redact("bad key secret-key-123 here", k.expose()), "bad key *** here");
    }
}
