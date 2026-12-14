//! Key bootstrapping and migration from the things that already exist.
//!
//! Three sources are understood, in this order, and the first non-empty one
//! wins on a fresh store:
//!
//! 1. `DEEPAI_API_KEY` in the environment
//! 2. a keyring JSON file - the format the old Python proxy and `auth.py`
//!    write (`{"keys":[{"label","api_key","username","is_pro"}]}`)
//! 3. the DeepAI Code desktop app's own store, which is plain JSON
//!    (`{"apiKey","username","isPro"}`)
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

fn read_app_account(homes: &[PathBuf]) -> Option<(PathBuf, KeyRecord)> {
    for home in homes {
        for name in ["deepai-account.bin", "deepai-account.json"] {
            let path = home.join("userdata").join("secrets").join(name);
            if !path.is_file() {
                continue;
            }
            let text = std::fs::read_to_string(&path).ok()?;
            let account: AppAccount = serde_json::from_str(&text).ok()?;
            let api_key = account.api_key?.trim().to_string();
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
