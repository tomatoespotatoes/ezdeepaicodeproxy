//! Which models this gateway is willing to serve.
//!
//! The catalog decides what exists and what it costs; this decides what the
//! operator wants exposed. A free model defaults to on and a Theos one to off,
//! so the safe state is the one you get by doing nothing, and enabling a paid
//! model is a deliberate act that shows up in the UI.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::store::Store;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelPrefs {
    /// model id -> enabled. Absent means "the tier default".
    #[serde(default)]
    pub enabled: BTreeMap<String, bool>,
}

impl ModelPrefs {
    pub fn is_enabled(&self, id: &str, default_enabled: bool) -> bool {
        self.enabled.get(id).copied().unwrap_or(default_enabled)
    }

    pub fn set(&mut self, id: &str, enabled: bool) {
        self.enabled.insert(id.to_string(), enabled);
    }

    /// Drop the explicit choice so the tier default applies again.
    pub fn reset(&mut self, id: &str) {
        self.enabled.remove(id);
    }

    pub fn explicit(&self, id: &str) -> Option<bool> {
        self.enabled.get(id).copied()
    }

    pub async fn load(store: &Store) -> Result<Self> {
        match store.meta_get("model_prefs").await? {
            Some(text) => Ok(serde_json::from_str(&text).unwrap_or_default()),
            None => Ok(Self::default()),
        }
    }

    pub async fn save(&self, store: &Store) -> Result<()> {
        let text = serde_json::to_string(self).unwrap_or_else(|_| "{}".into());
        store.meta_set("model_prefs", &text).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_tier() {
        let prefs = ModelPrefs::default();
        assert!(prefs.is_enabled("glm-5.3-flash", true));
        assert!(!prefs.is_enabled("minimax-m3", false));
    }

    #[test]
    fn an_explicit_choice_beats_the_default() {
        let mut prefs = ModelPrefs::default();
        prefs.set("minimax-m3", true);
        assert!(prefs.is_enabled("minimax-m3", false));
        prefs.set("glm-5.3-flash", false);
        assert!(!prefs.is_enabled("glm-5.3-flash", true));
        assert_eq!(prefs.explicit("glm-5.3-flash"), Some(false));
    }

    #[test]
    fn resetting_returns_to_the_tier_default() {
        let mut prefs = ModelPrefs::default();
        prefs.set("glm-5.3-flash", false);
        prefs.reset("glm-5.3-flash");
        assert!(prefs.is_enabled("glm-5.3-flash", true));
        assert!(prefs.explicit("glm-5.3-flash").is_none());
    }

    #[tokio::test]
    async fn preferences_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sqlite3");
        {
            let store = Store::open(path.clone()).await.unwrap();
            let mut prefs = ModelPrefs::default();
            prefs.set("mimo-2.6-pro", true);
            prefs.save(&store).await.unwrap();
        }
        let store = Store::open(path).await.unwrap();
        let loaded = ModelPrefs::load(&store).await.unwrap();
        assert_eq!(loaded.explicit("mimo-2.6-pro"), Some(true));
    }
}
