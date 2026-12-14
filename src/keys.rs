//! Key bootstrapping and migration from the things that already exist.
//!
//! Three sources are understood, in this order, and the first non-empty one
//! wins on a fresh store:
//!
//! 1. `DEEPAI_API_KEY` in the environment
//! 2. a keyring JSON file - the format the old Python proxy and `auth.py`
//!    write (`{"keys":[{"label","api_key","username","is_pro"}]}`)
//! 3. the DeepAI Code desktop app's own store (`{"apiKey","username","isPro"}`),
//!    plain JSON in old builds and DAS1-sealed in current ones (see
//!    `unseal_das1`); looked for in every Windows user profile, because the
//!    service runs as LocalSystem and its own profile has no desktop app
//!
//! Migration is one-way and idempotent: once the store has a key, nothing is
//! re-imported, so a key deleted in the UI does not come back on next start.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::Config;
use crate::error::Result;
use crate::store::{now_secs, KeyRecord, Store};

#[derive(Debug, Deserialize)]
struct KeyringFile {
    #[serde(default)]
    keys: Vec<KeyringEntry>,
}

#[derive(Debug, Deserialize)]
struct KeyringEntry {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    is_pro: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct AppAccount {
    // The app's file uses camelCase; the aliases keep the snake_case spellings
    // working for anyone who normalised it.
    #[serde(default, rename = "apiKey", alias = "api_key")]
    api_key: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default, rename = "isPro", alias = "is_pro")]
    is_pro: Option<bool>,
}

/// Directories the desktop app may keep its account in.
///
/// The shipped service runs as LocalSystem, whose `USERPROFILE` is the
/// systemprofile directory — never the interactive user's home. So in
/// addition to the environment-based homes, every profile under
/// `<SystemDrive>\Users` that has a DeepAI Code folder is checked. That is
/// what makes "import my existing DeepAI sign-in" work with no window open.
fn app_homes() -> Vec<PathBuf> {
    let mut homes: Vec<PathBuf> = Vec::new();
    let mut push_unique = |path: PathBuf| {
        if !homes.contains(&path) {
            homes.push(path);
        }
    };
    if let Ok(home) = std::env::var("DEEPAI_CODE_HOME") {
        push_unique(PathBuf::from(home));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        push_unique(PathBuf::from(profile).join(".deepai-code"));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        push_unique(PathBuf::from(appdata).join("deepai-code-v2"));
    }
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    if let Ok(entries) = std::fs::read_dir(PathBuf::from(format!(r"{drive}\Users"))) {
        let mut profiles: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        profiles.sort();
        for profile in profiles {
            let code_home = profile.join(".deepai-code");
            if code_home.is_dir() {
                push_unique(code_home);
            }
            let roaming = profile.join("AppData").join("Roaming").join("deepai-code-v2");
            if roaming.is_dir() {
                push_unique(roaming);
            }
        }
    }
    homes
}

fn keyring_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(path) = std::env::var("DEEPAI_KEYRING") {
        out.push(PathBuf::from(path));
    }
    if let Ok(legacy) = std::env::var("DEEPLANE_LEGACY_KEYRING") {
        out.push(PathBuf::from(legacy));
    }
    // The old proxy lives next door in most setups.
    out.push(PathBuf::from("deepai-keyring.json"));
    out.push(PathBuf::from("../deepai-code-reverse/deepai-keyring.json"));
    out
}

/// Every key discoverable on this machine without asking the operator:
/// `DEEPAI_API_KEY`, legacy keyring files, then the DeepAI Code desktop
/// app's stored account (plain-JSON builds) in any user profile.
///
/// Used both at boot (`bootstrap`, empty store only) and by
/// `POST /api/keys/import-local`, which the Keys page calls automatically
/// when opened with no key stored — so the common case is "open the page,
/// the key is already there", not "paste and click".
pub async fn find_local_keys() -> Vec<KeyRecord> {
    let mut found: Vec<KeyRecord> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut take = |record: KeyRecord, found: &mut Vec<KeyRecord>| {
        if !record.api_key.is_empty() && !seen.contains(&record.api_key) {
            seen.push(record.api_key.clone());
            found.push(record);
        }
    };

    if let Ok(api_key) = std::env::var("DEEPAI_API_KEY") {
        let api_key = api_key.trim().to_string();
        if !api_key.is_empty() {
            let mut record = KeyRecord::new("env", api_key);
            record.username = None;
            take(record, &mut found);
            return found;
        }
    }

    if let Ok(Some((_, imported))) = read_keyring(&keyring_candidates()).await {
        for record in imported {
            take(record, &mut found);
        }
        if !found.is_empty() {
            return found;
        }
    }

    if let Some((_, record)) = read_app_account(&app_homes()) {
        take(record, &mut found);
    }

    found
}

/// Human-readable list of where a local import looked — shown when the
/// automatic import finds nothing, so "no key" is a diagnosis, not a shrug.
pub fn checked_locations() -> Vec<String> {
    let mut places: Vec<String> = vec!["DEEPAI_API_KEY (environment)".into()];
    places.extend(
        keyring_candidates()
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>(),
    );
    places.extend(
        app_homes()
            .iter()
            .flat_map(|home| {
                [
                    home.join("userdata").join("secrets").join("deepai-account.bin"),
                    home.join("userdata").join("secrets").join("deepai-account.json"),
                ]
            })
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>(),
    );
    places
}

/// Import whatever exists when the store is empty.
///
/// Returns human-readable notes for the startup banner.
pub async fn bootstrap(_cfg: &Config, store: &Store) -> Result<Vec<String>> {
    let existing = store.list_keys().await?;
    if !existing.is_empty() {
        return Ok(vec![format!(
            "{} key(s) already stored; legacy import skipped",
            existing.len()
        )]);
    }

    let found = find_local_keys().await;
    if !found.is_empty() {
        let count = found.len();
        for record in found {
            store.upsert_key(record).await?;
        }
        return Ok(vec![format!(
            "imported {count} key(s) found on this machine (environment / keyring / DeepAI Code account)"
        )]);
    }

    Ok(vec![format!(
        "no key found; add one in the control room or set DEEPAI_API_KEY (looked for: {})",
        checked_locations().join(", ")
    )])
}

async fn read_keyring(paths: &[PathBuf]) -> Result<Option<(PathBuf, Vec<KeyRecord>)>> {
    for path in paths {
        if !path.is_file() {
            continue;
        }
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(_) => continue,
        };
        let parsed: KeyringFile = match serde_json::from_str(&text) {
            Ok(parsed) => parsed,
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "keyring does not parse");
                continue;
            }
        };
        let mut records = Vec::new();
        for (index, entry) in parsed.keys.into_iter().enumerate() {
            let Some(api_key) = entry.api_key else { continue };
            let api_key = api_key.trim().to_string();
            if api_key.is_empty() {
                continue;
            }
            let label = entry
                .label
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| format!("imported-{}", index + 1));
            let mut record = KeyRecord::new(label, api_key);
            record.username = entry.username;
            record.is_pro = entry.is_pro.unwrap_or(false);
            record.added = now_secs();
            records.push(record);
        }
        if records.is_empty() {
            continue;
        }
        return Ok(Some((path.clone(), records)));
    }
    Ok(None)
}

/// Unseal one DAS1 layer exactly as the desktop app's `secretSeal.ts` does:
/// `DAS1 || iv[12] || tag[16] || ciphertext`, AES-256-GCM, key
/// `sha256("deepai-code saved secret v1")`, no AAD. (DAS2 is the Windows
/// Credential Manager variant and DAS3 the Linux service variant; neither
/// is readable from a LocalSystem service, and the shipped account files
/// checked so far are DAS1.) Returns the plaintext, or None when the bytes
/// are not DAS1 or the tag does not verify.
fn unseal_das1(bytes: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
    use aes_gcm::aead::{Aead, Payload};
    use sha2::{Digest, Sha256};

    if bytes.len() < 32 || &bytes[0..4] != b"DAS1" {
        return None;
    }
    let key = Sha256::digest(b"deepai-code saved secret v1");
    let cipher = Aes256Gcm::new(aes_gcm::Key::<Aes256Gcm>::from_slice(&key));
    let nonce = Nonce::from_slice(&bytes[4..16]);
    // aes-gcm wants tag appended to the ciphertext; on disk it sits between
    // the IV and the body, so reassemble it in memory.
    let mut ct_and_tag = Vec::with_capacity(bytes.len() - 16);
    ct_and_tag.extend_from_slice(&bytes[32..]);
    ct_and_tag.extend_from_slice(&bytes[16..32]);
    cipher
        .decrypt(nonce, Payload { msg: &ct_and_tag, aad: &[] })
        .ok()
}

/// Parse an account file's bytes: plain JSON (old builds), or DAS1-sealed
/// JSON (current builds), including a DAS1 layer wrapped around another.
fn parse_account_bytes(bytes: &[u8]) -> Option<AppAccount> {
    let mut current: Vec<u8> = bytes.to_vec();
    for _ in 0..3 {
        if let Ok(account) = serde_json::from_slice::<AppAccount>(&current) {
            return Some(account);
        }
        current = unseal_das1(&current)?;
    }
    None
}

fn read_app_account(homes: &[PathBuf]) -> Option<(PathBuf, KeyRecord)> {
    for home in homes {
        for name in ["deepai-account.bin", "deepai-account.json"] {
            let path = home.join("userdata").join("secrets").join(name);
            if !path.is_file() {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Some(account) = parse_account_bytes(&bytes) else {
                continue;
            };
            let Some(api_key) = account.api_key.map(|k| k.trim().to_string()) else {
                continue;
            };
            if api_key.is_empty() {
                continue;
            }
            let mut record = KeyRecord::new("desktop-app", api_key);
            record.username = account.username;
            record.is_pro = account.is_pro.unwrap_or(false);
            record.added = now_secs();
            return Some((path, record));
        }
    }
    None
}

/// The keyring JSON shape this tool writes when asked to export.
pub fn keyring_json(keys: &[KeyRecord]) -> String {
    let entries: Vec<serde_json::Value> = keys
        .iter()
        .map(|k| {
            serde_json::json!({
                "label": k.label,
                "api_key": k.api_key,
                "username": k.username,
                "is_pro": k.is_pro,
                "added": k.added,
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({ "keys": entries })).unwrap_or_default()
}

pub fn is_readable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_das1_sealed_account_file_unseals_to_the_same_json() {
        // Vector produced with AES-256-GCM, key sha256("deepai-code saved
        // secret v1"), iv = 00..0b, tag stored between iv and body — the
        // desktop app's secretSeal.ts layout. Plaintext is a fake account.
        let sealed = hex_bytes("44415331000102030405060708090a0b27eacd9f980274a77463e622521a4a8c1d632c538d84075066b60b2ecf2acb3c0cd5bd8d87160597e5faae4355f9c3c503b53db65ac1526cf820474d7ed2347e104e883886a761cdbe5af6f82e4d4d8e22");
        let account = parse_account_bytes(&sealed).expect("DAS1 account parses");
        assert_eq!(account.api_key.as_deref(), Some("sk-test-1234567890"));
        assert_eq!(account.username.as_deref(), Some("tester"));
        assert_eq!(account.is_pro, Some(false));

        // Plain JSON (old builds) still parses, and junk does not panic.
        let plain = parse_account_bytes(br#"{"apiKey":"sk-plain-12345678"}"#).unwrap();
        assert_eq!(plain.api_key.as_deref(), Some("sk-plain-12345678"));
        assert!(unseal_das1(b"DAS1 too short").is_none());
        assert!(parse_account_bytes(b"not json at all").is_none());
    }

    fn hex_bytes(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn the_exported_keyring_matches_the_legacy_shape() {
        let mut key = KeyRecord::new("default", "sk-test-abcdefghijkl");
        key.username = Some("someone".into());
        let json = keyring_json(&[key]);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["keys"][0]["label"], "default");
        assert_eq!(parsed["keys"][0]["api_key"], "sk-test-abcdefghijkl");
        assert_eq!(parsed["keys"][0]["is_pro"], false);
    }

    #[tokio::test]
    async fn bootstrap_is_idempotent_once_a_key_exists() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("t.sqlite3")).await.unwrap();
        store
            .upsert_key(KeyRecord::new("mine", "sk-zzzzzzzzzzzzzzzz"))
            .await
            .unwrap();
        let notes = bootstrap(&Config::default(), &store)
            .await
            .unwrap();
        assert!(notes[0].contains("already stored"));
        assert_eq!(store.list_keys().await.unwrap().len(), 1);
    }
}
