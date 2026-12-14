//! The upstream model catalog.
//!
//! Two facts drive every decision here. The cards are the only source of truth
//! about which ids are free (0 Theos) and which are premier, so nothing is
//! hardcoded; and the `contextWindow` they advertise is fiction, so it is
//! clamped to what the guard can actually deliver before any client sees it.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::config::Config;
use crate::prefs::ModelPrefs;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModelCard {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub premier: bool,
    #[serde(default, rename = "theosPerRequest")]
    pub theos_per_request: Option<Value>,
    #[serde(default, rename = "contextWindow")]
    pub context_window: Option<i64>,
    #[serde(default, rename = "maxTokens")]
    pub max_tokens: Option<i64>,
    #[serde(default)]
    pub input: Option<Vec<String>>,
    #[serde(default)]
    pub reasoning: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ModelCard {
    /// Free means not premier and zero Theos. Older cards carry only the
    /// premier flag, and those are taken at their word.
    pub fn is_free(&self) -> bool {
        if self.premier {
            return false;
        }
        match &self.theos_per_request {
            None => true,
            Some(Value::Null) => true,
            Some(value) => {
                let text = match value {
                    Value::String(s) => s.trim().to_string(),
                    other => other.to_string(),
                };
                text.parse::<f64>().map(|n| n == 0.0).unwrap_or(false)
            }
        }
    }

    /// What the client is told the context is: the smaller of what the lane
    /// claims and what it has been measured to deliver. `cap` is the effective
    /// ceiling, where 0 means the guard is disabled and the claim stands.
    pub fn advertised_context(&self, cap: u32) -> Option<i64> {
        let claimed = self.context_window?;
        if claimed <= 0 {
            return None;
        }
        if cap == 0 {
            return Some(claimed);
        }
        Some(claimed.min(cap as i64))
    }

    pub fn advertised_output(&self, cap: u32) -> Option<i64> {
        let claimed = self.max_tokens?;
        if claimed <= 0 {
            return None;
        }
        if cap == 0 {
            return Some(claimed);
        }
        Some(claimed.min(cap as i64))
    }

    /// Compaction policy mirroring the desktop app's `resolveCompactionPolicy`
    /// for a free (non-Pro) account: effective window is the claimed window
    /// capped at 320k (Haiku at 100k), trigger is the per-model free trigger
    /// (or 75% of the effective window, capped at 260k) clamped to
    /// `effectiveWindow - 16384`. A server-supplied policy in the card's
    /// extra fields wins, clamped the same way (Haiku trigger ≤ 68k).
    /// Returned as the JSON object clients like pi/opencode consume.
    pub fn compaction_policy(&self) -> Option<Value> {
        let claimed = self.context_window.filter(|n| *n > 0).unwrap_or(320_000);
        let effective = if self.id == "claude-haiku-5-5" {
            claimed.min(100_000)
        } else {
            claimed.min(320_000)
        };
        let trigger_cap = (effective - 16_384).max(16_384);

        let num = |v: &Value| -> Option<i64> { v.as_f64().map(|f| f.floor() as i64) };
        if let Some(server) = self.extra.get("compaction").filter(|v| v.is_object()) {
            let raw = num(server.get("triggerTokens")?)?;
            let capped = if self.id == "claude-haiku-5-5" {
                raw.min(68_000)
            } else {
                raw
            }
            .min(trigger_cap);
            let mut policy = Map::new();
            policy.insert("triggerTokens".into(), Value::from(capped));
            for key in ["keepRecentTokens", "summaryMaxTokens", "toolMaxBytes", "maxBodyBytes", "coldIdleSeconds"] {
                if let Some(v) = server.get(key).and_then(num) {
                    policy.insert(key.into(), Value::from(v));
                }
            }
            if let Some(bpt) = server.get("bytesPerToken") {
                policy.insert("bytesPerToken".into(), bpt.clone());
            }
            return Some(Value::Object(policy));
        }

        // (freeTrigger, keepRecent, summaryMax, toolMaxBytes, maxBodyBytes, coldIdleSecs, bytesPerToken)
        let row: Option<(i64, i64, i64, i64, i64, i64, f64)> = match self.id.as_str() {
            "deepseek-v4.1-flash" => Some((260_000, 24_000, 8_000, 65_536, 3_800_000, 600, 4.0)),
            "glm-5.3-flash" | "mimo-2.6-flash" | "qwen-3.8-flash" | "minimax-m3.1-flash" => {
                Some((260_000, 20_000, 8_000, 65_536, 3_800_000, 600, 4.0))
            }
            "glyph-cluster" => Some((195_000, 16_000, 6_000, 32_768, 16_777_216, 600, 4.0)),
            "claude-haiku-5-5" => Some((68_000, 8_000, 3_000, 14_336, 245_000, 310, 2.5)),
            _ => None,
        };
        let (trigger, keep, summary, tool_bytes, max_body, cold_idle, bytes_per_token) = match row {
            Some((free_trigger, keep, summary, tool_bytes, max_body, cold_idle, bpt)) => {
                (free_trigger.min(trigger_cap), keep, summary, tool_bytes, max_body, cold_idle, bpt)
            }
            None => {
                let fallback = ((effective as f64 * 0.75).floor() as i64).min(260_000);
                // Marketplace-only unlisted models get the smaller body cap.
                let max_body = if self.id == "inkling-2-mini" { 3_800_000 } else { 16_777_216 };
                (fallback.min(trigger_cap), 20_000, 6_000, 49_152, max_body, 600, 4.0)
            }
        };
        let bpt_value = if bytes_per_token.fract() == 0.0 {
            Value::from(bytes_per_token as i64)
        } else {
            json!(bytes_per_token)
        };
        Some(json!({
            "triggerTokens": trigger,
            "keepRecentTokens": keep,
            "summaryMaxTokens": summary,
            "toolMaxBytes": tool_bytes,
            "maxBodyBytes": max_body,
            "coldIdleSeconds": cold_idle,
            "bytesPerToken": bpt_value,
        }))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub cards: Vec<ModelCard>,
    pub fetched_at: i64,
    pub error: Option<String>,
    pub source: &'static str,
}

impl Catalog {
    pub fn free(&self) -> Vec<&ModelCard> {
        self.cards.iter().filter(|c| c.is_free()).collect()
    }

    pub fn by_id(&self, id: &str) -> Option<&ModelCard> {
        self.cards.iter().find(|c| c.id == id)
    }

    pub fn is_free(&self, id: &str) -> bool {
        self.by_id(id).map(ModelCard::is_free).unwrap_or(false)
    }

    /// Is this id served right now?
    ///
    /// This fork is free-only, unconditionally: a non-free (Theos/premier)
    /// card is never served, whatever a stored preference or a pinned list
    /// says. Pinning and preferences can only narrow the free set further
    /// (hide a free model); they can never widen it to a paid one.
    pub fn served(&self, id: &str, cfg: &Config, prefs: &ModelPrefs) -> bool {
        let Some(card) = self.by_id(id) else {
            return false;
        };
        if !card.is_free() {
            return false;
        }
        if let Some(pinned) = &cfg.lane.pinned_models {
            if !pinned.iter().any(|m| m == id) {
                return false;
            }
        }
        prefs.is_enabled(id, true)
    }

    /// Tier-only view, kept for callers with no preferences to consult.
    pub fn allowed(&self, id: &str, cfg: &Config) -> bool {
        self.served(id, cfg, &ModelPrefs::default())
    }

    pub fn visible_with(&self, cfg: &Config, prefs: &ModelPrefs) -> Vec<&ModelCard> {
        self.cards
            .iter()
            .filter(|card| self.served(&card.id, cfg, prefs))
            .collect()
    }

    pub fn first_served(&self, cfg: &Config, prefs: &ModelPrefs) -> Option<String> {
        self.visible_with(cfg, prefs)
            .first()
            .map(|card| card.id.clone())
    }

    /// The id to use when a client asks for something it cannot have.
    /// Always a free model: a pinned paid id is skipped, never substituted in.
    pub fn first_allowed(&self, cfg: &Config) -> Option<String> {
        if let Some(pinned) = &cfg.lane.pinned_models {
            if let Some(id) = pinned
                .iter()
                .find(|id| self.by_id(id).map(ModelCard::is_free).unwrap_or(false))
            {
                return Some(id.clone());
            }
        }
        self.free().first().map(|c| c.id.clone())
    }

    pub fn visible(&self, cfg: &Config) -> Vec<&ModelCard> {
        self.cards
            .iter()
            .filter(|card| self.allowed(&card.id, cfg))
            .collect()
    }

    pub fn age_secs(&self) -> i64 {
        if self.fetched_at == 0 {
            i64::MAX
        } else {
            crate::store::now_secs() - self.fetched_at
        }
    }

    pub fn is_fresh(&self, ttl_secs: u64) -> bool {
        self.fetched_at > 0 && self.age_secs() < ttl_secs as i64
    }

    /// OpenAI-shaped `/v1/models` entry, with the honest numbers.
    pub fn openai_entry(card: &ModelCard, context_cap: u32, output_cap: u32) -> Value {
        let mut entry = Map::new();
        entry.insert("id".into(), Value::String(card.id.clone()));
        entry.insert("object".into(), Value::String("model".into()));
        entry.insert("created".into(), Value::from(1_700_000_000));
        entry.insert("owned_by".into(), Value::String("deepai".into()));

        // Delivered (usable here, after the guard) under the limit names
        // clients plan compaction around; the catalog's claimed amounts
        // under their raw names (contextWindow/maxTokens) plus explicit
        // claimed_* fields. Measured on the live lane: verbatim context
        // survives to ~40k tokens before the lane compacts the middle
        // away, and completion is hard-capped at 8192 — so claimed (320k /
        // 131072) must never be advertised as the usable limit, but the
        // actual numbers are proxied faithfully alongside it.
        if let Some(ctx) = card.advertised_context(context_cap) {
            for key in [
                "context_length",
                "context_window",
                "max_context_length",
                "max_input_tokens",
            ] {
                entry.insert(key.into(), Value::from(ctx));
            }
        }
        if let Some(claimed) = card.context_window.filter(|n| *n > 0) {
            entry.insert("contextWindow".into(), Value::from(claimed));
            entry.insert("claimed_context_window".into(), Value::from(claimed));
        }
        if let Some(out) = card.advertised_output(output_cap) {
            for key in ["max_output_tokens", "max_completion_tokens"] {
                entry.insert(key.into(), Value::from(out));
            }
        }
        if let Some(claimed) = card.max_tokens.filter(|n| *n > 0) {
            entry.insert("maxTokens".into(), Value::from(claimed));
            entry.insert("claimed_max_tokens".into(), Value::from(claimed));
        }
        if let Some(policy) = card.compaction_policy() {
            entry.insert("compaction".into(), policy);
        }
        if card.advertised_context(context_cap).is_some() || card.advertised_output(output_cap).is_some() {
            let mut top = Map::new();
            if let Some(ctx) = card.advertised_context(context_cap) {
                top.insert("context_length".into(), Value::from(ctx));
            }
            if let Some(out) = card.advertised_output(output_cap) {
                top.insert("max_completion_tokens".into(), Value::from(out));
            }
            entry.insert("top_provider".into(), Value::Object(top));
        }
        if let Some(input) = &card.input {
            entry.insert("input_modalities".into(), Value::from(input.clone()));
            let mut arch = Map::new();
            arch.insert("input_modalities".into(), Value::from(input.clone()));
            arch.insert(
                "output_modalities".into(),
                Value::from(vec!["text".to_string()]),
            );
            entry.insert("architecture".into(), Value::Object(arch));
        }
        entry.insert(
            "name".into(),
            Value::String(card.name.clone().unwrap_or_else(|| card.id.clone())),
        );
        entry.insert(
            "reasoning".into(),
            Value::Bool(card.reasoning.unwrap_or(false)),
        );
        entry.insert("premier".into(), Value::Bool(card.premier));
        // Keep every field this build does not understand, so a client reading
        // a provider extension still sees it.
        for (key, value) in &card.extra {
            entry.entry(key.clone()).or_insert_with(|| value.clone());
        }
        Value::Object(entry)
    }

    pub fn anthropic_entry(card: &ModelCard, context_cap: u32, output_cap: u32) -> Value {
        let mut entry = Map::new();
        entry.insert("type".into(), Value::String("model".into()));
        entry.insert("id".into(), Value::String(card.id.clone()));
        entry.insert(
            "display_name".into(),
            Value::String(card.name.clone().unwrap_or_else(|| card.id.clone())),
        );
        entry.insert(
            "created_at".into(),
            Value::String("2025-01-01T00:00:00Z".into()),
        );
        if let Some(ctx) = card.advertised_context(context_cap) {
            entry.insert("context_window".into(), Value::from(ctx));
        }
        if let Some(claimed) = card.context_window.filter(|n| *n > 0) {
            entry.insert("claimed_context_window".into(), Value::from(claimed));
        }
        if let Some(out) = card.advertised_output(output_cap) {
            entry.insert("max_tokens".into(), Value::from(out));
        }
        if let Some(claimed) = card.max_tokens.filter(|n| *n > 0) {
            entry.insert("claimed_max_tokens".into(), Value::from(claimed));
        }
        if let Some(policy) = card.compaction_policy() {
            entry.insert("compaction".into(), policy);
        }
        Value::Object(entry)
    }
}

/// Parse the lane's catalog payload into cards.
pub fn parse(payload: &[u8]) -> crate::Result<Vec<ModelCard>> {
    let value: Value = serde_json::from_slice(payload)?;
    let models = value
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| crate::Error::other("catalog has no `models` array"))?;
    let mut cards = Vec::with_capacity(models.len());
    for entry in models {
        match serde_json::from_value::<ModelCard>(entry.clone()) {
            Ok(card) if !card.id.is_empty() => cards.push(card),
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(error = %err, "skipping a model card that does not parse");
            }
        }
    }
    Ok(cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str) -> ModelCard {
        ModelCard {
            id: id.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn free_requires_not_premier_and_zero_theos() {
        let mut free = card("a");
        free.premier = false;
        free.theos_per_request = Some(Value::String("0".into()));
        assert!(free.is_free());

        let mut paid = card("b");
        paid.theos_per_request = Some(Value::String("2".into()));
        assert!(!paid.is_free());

        let mut premier = card("c");
        premier.premier = true;
        premier.theos_per_request = Some(Value::String("0".into()));
        assert!(!premier.is_free());

        // older cards carry neither field beyond the premier flag
        let legacy = card("d");
        assert!(legacy.is_free());
    }

    #[test]
    fn the_advertised_context_is_the_smaller_number() {
        let mut model = card("m");
        model.context_window = Some(320_000);
        model.max_tokens = Some(131_072);
        assert_eq!(model.advertised_context(40_000), Some(40_000));
        assert_eq!(model.advertised_output(8_192), Some(8_192));

        model.context_window = Some(95_000);
        assert_eq!(model.advertised_context(40_000), Some(40_000));

        let mut small = card("s");
        small.context_window = Some(16_000);
        assert_eq!(small.advertised_context(40_000), Some(16_000));
    }

    #[test]
    fn a_disabled_guard_advertises_what_the_lane_claims() {
        let mut model = card("m");
        model.context_window = Some(320_000);
        assert_eq!(model.advertised_context(0), Some(320_000));
    }

    #[test]
    fn pinned_models_can_narrow_but_never_widen_past_free() {
        let mut cfg = Config::default();
        let mut catalog = Catalog::default();
        let mut paid = card("paid-one");
        paid.theos_per_request = Some(Value::String("2".into()));
        catalog.cards = vec![card("free-one"), paid];
        assert!(catalog.allowed("free-one", &cfg));
        assert!(!catalog.allowed("paid-one", &cfg));

        // Pinning a paid model must not make it usable in this fork.
        cfg.lane.pinned_models = Some(vec!["paid-one".into()]);
        assert!(!catalog.allowed("paid-one", &cfg));
        assert!(!catalog.allowed("free-one", &cfg));
        assert_eq!(catalog.first_allowed(&cfg).as_deref(), Some("free-one"));

        // Pinning a free model serves exactly that free model.
        cfg.lane.pinned_models = Some(vec!["free-one".into(), "paid-one".into()]);
        assert!(catalog.allowed("free-one", &cfg));
        assert!(!catalog.allowed("paid-one", &cfg));
        assert_eq!(catalog.first_allowed(&cfg).as_deref(), Some("free-one"));
    }

    #[test]
    fn a_stored_preference_cannot_enable_a_paid_model() {
        let cfg = Config::default();
        let mut catalog = Catalog::default();
        let mut paid = card("paid-one");
        paid.theos_per_request = Some(Value::String("2".into()));
        paid.premier = true;
        catalog.cards = vec![card("free-one"), paid];
        let mut prefs = ModelPrefs::default();
        prefs.set("paid-one", true);
        assert!(!catalog.served("paid-one", &cfg, &prefs));
        assert!(catalog.served("free-one", &cfg, &prefs));
        assert_eq!(
            catalog.visible_with(&cfg, &prefs).iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            vec!["free-one"]
        );
    }

    #[test]
    fn entries_proxy_claimed_amounts_alongside_delivered_limits() {
        let mut model = card("glm-5.3-flash");
        model.context_window = Some(320_000);
        model.max_tokens = Some(131_072);
        let entry = Catalog::openai_entry(&model, 40_000, 8_192);
        // Usable limits are the guard's honest numbers...
        assert_eq!(entry["context_length"], 40_000);
        assert_eq!(entry["max_output_tokens"], 8_192);
        // ...and the catalog's actual amounts ride along under their raw names.
        assert_eq!(entry["contextWindow"], 320_000);
        assert_eq!(entry["claimed_context_window"], 320_000);
        assert_eq!(entry["maxTokens"], 131_072);
        assert_eq!(entry["claimed_max_tokens"], 131_072);
        // Desktop-style compaction policy for this model (free trigger).
        assert_eq!(entry["compaction"]["triggerTokens"], 260_000);
        assert_eq!(entry["compaction"]["keepRecentTokens"], 20_000);
        assert_eq!(entry["compaction"]["bytesPerToken"], 4);
    }

    #[test]
    fn compaction_policy_mirrors_the_desktop_free_tier_formula() {
        let mut haiku = card("claude-haiku-5-5");
        haiku.context_window = Some(95_000);
        let policy = haiku.compaction_policy().unwrap();
        assert_eq!(policy["triggerTokens"], 68_000);
        assert_eq!(policy["bytesPerToken"], 2.5);

        // Unlisted model: 75% of the effective window (claimed capped at
        // 320k for free), fallback defaults.
        let mut big = card("muse-ember");
        big.context_window = Some(1_048_576);
        let policy = big.compaction_policy().unwrap();
        assert_eq!(policy["triggerTokens"], 240_000);
        assert_eq!(policy["maxBodyBytes"], 16_777_216);

        let mut inkling = card("inkling-2-mini");
        inkling.context_window = Some(320_000);
        assert_eq!(inkling.compaction_policy().unwrap()["maxBodyBytes"], 3_800_000);
    }

    #[test]
    fn parsing_skips_junk_entries_instead_of_failing_the_list() {
        let payload = br#"{"models":[
            {"id":"glm-5.3-flash","premier":false,"theosPerRequest":"0","contextWindow":320000,"maxTokens":131072},
            {"name":"no id here"},
            {"id":"minimax-m3","premier":true,"theosPerRequest":"2"}
        ]}"#;
        let cards = parse(payload).unwrap();
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].id, "glm-5.3-flash");
        assert!(cards[0].is_free());
        assert!(!cards[1].is_free());
    }
}
