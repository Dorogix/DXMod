//! The API key in the Windows Credential Manager (a generic credential of the current user,
//! persisted on this machine only, visible in «Диспетчер учётных данных → Учётные данные
//! Windows»). Nothing else in DXMod stores the key: no files, logs or events.

use crate::secret::{ApiKey, wipe};
use crate::{NexusError, Result};

/// Credential target of DXMod's Nexus API key.
pub const KEY_TARGET: &str = "DXMod/NexusApiKey";

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredEnumerateW,
        CredFree, CredReadW, CredWriteW,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn fail(api: &str) -> NexusError {
        // SAFETY: plain thread-local error code read.
        let code = unsafe { GetLastError() };
        NexusError::Credential(format!("ошибка {api} (код {code})"))
    }

    pub fn store(target: &str, key: &ApiKey) -> Result<()> {
        let mut target_w = wide(target);
        let mut user_w = wide("DXMod");
        let mut comment_w = wide("Nexus Mods API key (DXMod)");
        let mut blob = key.expose().as_bytes().to_vec();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target_w.as_mut_ptr(),
            Comment: comment_w.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: user_w.as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: every pointer refers to a live, NUL-terminated (strings) or sized (blob)
        // buffer owned by this frame for the duration of the call.
        let ok = unsafe { CredWriteW(&cred, 0) } != 0;
        wipe(blob);
        if ok { Ok(()) } else { Err(fail("CredWriteW")) }
    }

    pub fn load(target: &str) -> Result<Option<ApiKey>> {
        let target_w = wide(target);
        let mut out: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: valid NUL-terminated target; `out` receives a buffer freed with CredFree.
        let ok = unsafe { CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut out) } != 0;
        if !ok {
            // SAFETY: plain thread-local error code read.
            let code = unsafe { GetLastError() };
            return if code == ERROR_NOT_FOUND {
                Ok(None)
            } else {
                Err(NexusError::Credential(format!("ошибка CredReadW (код {code})")))
            };
        }
        // SAFETY: CredReadW succeeded, so `out` points to a CREDENTIALW whose blob pointer and
        // size describe readable memory; the copy is made before CredFree.
        let bytes = unsafe {
            let c = &*out;
            let data = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(out as *const _);
            data
        };
        let text = String::from_utf8(bytes)
            .map_err(|e| {
                wipe(e.into_bytes());
                NexusError::Credential("сохранённый ключ повреждён".into())
            })?;
        let key = ApiKey::parse(&text);
        wipe(text.into_bytes());
        match key {
            Ok(k) => Ok(Some(k)),
            Err(_) => Err(NexusError::Credential("сохранённый ключ повреждён".into())),
        }
    }

    pub fn targets_with_prefix(prefix: &str) -> Result<Vec<String>> {
        let filter_w = wide(&format!("{prefix}*"));
        let mut count = 0u32;
        let mut list: *mut *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: valid NUL-terminated filter; `list` receives one buffer freed with CredFree.
        let ok = unsafe { CredEnumerateW(filter_w.as_ptr(), 0, &mut count, &mut list) } != 0;
        if !ok {
            // SAFETY: plain thread-local error code read.
            let code = unsafe { GetLastError() };
            return if code == ERROR_NOT_FOUND {
                Ok(Vec::new())
            } else {
                Err(NexusError::Credential(format!("ошибка CredEnumerateW (код {code})")))
            };
        }
        let mut out = Vec::new();
        // SAFETY: CredEnumerateW succeeded: `list` holds `count` pointers to CREDENTIALW whose
        // target names are NUL-terminated; only the names are read (never the blobs), and the
        // whole buffer is freed once.
        unsafe {
            for i in 0..count as usize {
                let c = &**list.add(i);
                if c.Type != CRED_TYPE_GENERIC || c.TargetName.is_null() {
                    continue;
                }
                let mut len = 0usize;
                while *c.TargetName.add(len) != 0 {
                    len += 1;
                }
                out.push(String::from_utf16_lossy(std::slice::from_raw_parts(c.TargetName, len)));
            }
            CredFree(list as *const _);
        }
        Ok(out)
    }

    pub fn delete(target: &str) -> Result<bool> {
        let target_w = wide(target);
        // SAFETY: valid NUL-terminated target.
        let ok = unsafe { CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0;
        if ok {
            return Ok(true);
        }
        // SAFETY: plain thread-local error code read.
        let code = unsafe { GetLastError() };
        if code == ERROR_NOT_FOUND {
            Ok(false)
        } else {
            Err(NexusError::Credential(format!("ошибка CredDeleteW (код {code})")))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    fn unsupported() -> NexusError {
        NexusError::Credential("доступен только в Windows".into())
    }
    pub fn store(_: &str, _: &ApiKey) -> Result<()> {
        Err(unsupported())
    }
    pub fn load(_: &str) -> Result<Option<ApiKey>> {
        Err(unsupported())
    }
    pub fn delete(_: &str) -> Result<bool> {
        Err(unsupported())
    }
    pub fn targets_with_prefix(_: &str) -> Result<Vec<String>> {
        Err(unsupported())
    }
}

/// Credential Manager writes of this process go one at a time: concurrent `CredWriteW` calls
/// for different targets can lose one of the writes (parallel tests lost 10 of 160).
static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn one_writer() -> std::sync::MutexGuard<'static, ()> {
    WRITES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Saves (or replaces) the key under `target`, then reads it back: a write that a concurrent
/// write of another process lost is repeated (up to 3 times).
pub fn store(target: &str, key: &ApiKey) -> Result<()> {
    let _one = one_writer();
    for _ in 0..3 {
        imp::store(target, key)?;
        if imp::load(target)?.is_some_and(|k| k.expose() == key.expose()) {
            return Ok(());
        }
    }
    Err(NexusError::Credential(
        "ключ не сохранился в Диспетчере учётных данных, повторите".into(),
    ))
}

/// The key stored under `target`; `None` when there is none.
pub fn load(target: &str) -> Result<Option<ApiKey>> {
    imp::load(target)
}

/// Deletes the key under `target`. Returns whether one existed.
pub fn delete(target: &str) -> Result<bool> {
    let _one = one_writer();
    imp::delete(target)
}

/// Names (never keys) of the stored targets that start with `prefix`, case as written. Only a
/// prefix that extends `DXMod/NexusApiKey-` is accepted (test copies: the real
/// `DXMod/NexusApiKey` can never be listed); anything else is an error.
pub fn targets_with_prefix(prefix: &str) -> Result<Vec<String>> {
    let tail = prefix.strip_prefix(KEY_TARGET).and_then(|t| t.strip_prefix('-'));
    if tail.is_none_or(|t| t.is_empty() || t.contains(['*', '?'])) {
        return Err(NexusError::Credential(format!("не тестовый префикс: {prefix}")));
    }
    Ok(imp::targets_with_prefix(prefix)?.into_iter().filter(|t| t.starts_with(prefix)).collect())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Round trip with a TEST target (never the real `DXMod/NexusApiKey`), deleted afterwards.
    #[test]
    fn credential_store_round_trip_with_a_test_target() {
        let target = format!("DXMod/NexusApiKey-test-{}-{}", std::process::id(), crate::now_secs());
        assert_ne!(target, KEY_TARGET);
        let key = ApiKey::parse("fake-test-key-not-real").unwrap();
        store(&target, &key).unwrap();
        let back = load(&target).unwrap();
        let deleted = delete(&target).unwrap();
        assert_eq!(back.as_ref().map(ApiKey::expose), Some("fake-test-key-not-real"));
        assert!(deleted);
        assert!(load(&target).unwrap().is_none(), "deleted");
        assert!(!delete(&target).unwrap(), "second delete finds nothing");
    }

    /// Listing by prefix: only test prefixes, only names; the real target is never listed.
    #[test]
    fn only_test_prefixes_are_listed() {
        for bad in [KEY_TARGET, "DXMod/NexusApiKey-", "DXMod/NexusApiKeyX", "", "DXMod/", "DXMod/NexusApiKey-*", "x-DXMod/NexusApiKey-a"] {
            assert!(targets_with_prefix(bad).is_err(), "{bad}");
        }
        let prefix = format!("DXMod/NexusApiKey-test-list-{}-{}-", std::process::id(), crate::now_secs());
        let key = ApiKey::parse("fake-test-key-not-real").unwrap();
        let (a, b) = (format!("{prefix}a"), format!("{prefix}b"));
        store(&a, &key).unwrap();
        store(&b, &key).unwrap();
        let mut listed = targets_with_prefix(&prefix).unwrap();
        delete(&a).unwrap();
        delete(&b).unwrap();
        listed.sort();
        assert_eq!(listed, [a, b]);
        assert!(targets_with_prefix(&prefix).unwrap().is_empty());
    }

    /// Parallel saves to different TEST targets all survive (unserialised `CredWriteW` calls
    /// lose some).
    #[test]
    fn parallel_stores_are_not_lost() {
        let key = ApiKey::parse("fake-test-key-not-real").unwrap();
        let targets: Vec<String> = (0..6)
            .map(|i| format!("DXMod/NexusApiKey-test-par-{}-{}-{i}", std::process::id(), crate::now_secs()))
            .collect();
        for _round in 0..10 {
            std::thread::scope(|s| {
                for t in &targets {
                    let k = key.clone();
                    s.spawn(move || store(t, &k).unwrap());
                }
            });
            let lost: Vec<&String> = targets.iter().filter(|t| load(t).unwrap().is_none()).collect();
            for t in &targets {
                let _ = delete(t);
            }
            assert!(lost.is_empty(), "lost: {lost:?}");
        }
        assert!(targets.iter().all(|t| load(t).unwrap().is_none()));
    }
}
