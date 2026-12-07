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
fn app_homes() -> Vec<PathBuf> {
    let mut homes = Vec::new();
    if let Ok(home) = std::env::var("DEEPAI_CODE_HOME") {
        homes.push(PathBuf::from(home));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        homes.push(PathBuf::from(profile).join(".deepai-code"));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        homes.push(PathBuf::from(appdata).join("deepai-code-v2"));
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

/// Import whatever exists when the store is empty.
///
/// Returns human-readable notes for the startup banner.
pub async fn bootstrap(cfg: &Config, store: &Store) -> Result<Vec<String>> {
    let existing = store.list_keys().await?;
    if !existing.is_empty() {
        return Ok(vec![format!(
            "{} key(s) already stored; legacy import skipped",
            existing.len()
        )]);
    }

    let mut notes = Vec::new();

    if let Ok(api_key) = std::env::var("DEEPAI_API_KEY") {
        let api_key = api_key.trim().to_string();
        if !api_key.is_empty() {
            let mut record = KeyRecord::new("env", api_key);
            record.username = None;
            store.upsert_key(record).await?;
            notes.push("imported 1 key from DEEPAI_API_KEY".to_string());
            return Ok(notes);
        }
    }

    if let Some((path, imported)) = read_keyring(&keyring_candidates()).await? {
        notes.push(format!(
            "imported {} key(s) from {}",
            imported.len(),
            path.display()
        ));
        return Ok(notes);
    }

    if let Some((path, record)) = read_app_account(&app_homes()) {
        store.upsert_key(record).await?;
        notes.push(format!(
            "imported the desktop app's stored account from {}",
            path.display()
        ));
        return Ok(notes);
    }

    notes.push(format!(
        "no key found; add one in the control room or set DEEPAI_API_KEY (looked for: {})",
        keyring_candidates()
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    let _ = cfg;
    Ok(notes)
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
