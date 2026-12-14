//! HTTP surfaces: the three client dialects, the admin API, and the wiring
//! that decides which key a request is served by.

pub mod admin;
pub mod routes;

use std::sync::Arc;
use std::time::Instant;

use axum::http::{HeaderMap, Uri};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::RwLock;

use crate::catalog::Catalog;
use crate::config::Config;
use crate::error::Result;
use crate::lane::{self, Lane, Verdict};
use crate::prefs::ModelPrefs;
use crate::store::Store;
use crate::telemetry::Telemetry;

pub struct AppState {
    pub cfg: Arc<Config>,
    pub store: Store,
    pub lane: Lane,
    pub catalog: RwLock<Catalog>,
    /// Knobs changed from the control room, persisted so a restart keeps them.
    pub runtime: RwLock<RuntimeSettings>,
    /// Which models the operator wants exposed.
    pub prefs: RwLock<ModelPrefs>,
    /// The listening socket, so the port can be moved while running.
    pub server: crate::server::ServerControl,
    /// Window behaviour, read synchronously by the UI.
    pub ui_prefs: std::sync::RwLock<UiPreferences>,
    pub telemetry: Telemetry,
    pub started: Instant,
    /// Serialises catalog refreshes so twenty polling clients cause one fetch.
    pub refresh: tokio::sync::Mutex<()>,
}

/// Result of a lane liveness check.
#[derive(Debug, Clone)]
pub struct KeyCheck {
    pub status: u16,
    pub state: String,
    pub balance: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UiPreferences {
    pub start_minimized: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuntimeSettings {
    pub context_cap: Option<u32>,
    pub output_cap: Option<u32>,
    pub memory_turns: Option<u32>,
    pub memory_sessions: Option<u32>,
}

impl AppState {
    pub fn new(cfg: Config, store: Store, lane: Lane) -> Arc<Self> {
        Arc::new(Self {
            lane,
            store,
            cfg: Arc::new(cfg),
            catalog: RwLock::new(Catalog::default()),
            runtime: RwLock::new(RuntimeSettings::default()),
            prefs: RwLock::new(ModelPrefs::default()),
            server: crate::server::ServerControl::new(),
            ui_prefs: std::sync::RwLock::new(UiPreferences::default()),
            telemetry: Telemetry::new(1_024),
            started: Instant::now(),
            refresh: tokio::sync::Mutex::new(()),
        })
    }

    /// Is this model served right now? Tier default plus operator choice.
    pub async fn serves(&self, catalog: &Catalog, id: &str) -> bool {
        let prefs = self.prefs.read().await;
        catalog.served(id, &self.cfg, &prefs)
    }

    pub async fn set_model_pref(&self, id: &str, enabled: Option<bool>) -> Result<()> {
        // Free-only is not a UI suggestion: enabling a known paid model is
        // refused here so no caller (UI, script, stale client) can widen it.
        if enabled == Some(true) {
            let catalog = self.catalog.read().await;
            if let Some(card) = catalog.by_id(id) {
                if !card.is_free() {
                    return Err(crate::Error::Config(format!(
                        "model '{id}' is not free; this gateway only serves free models"
                    )));
                }
            }
        }
        let mut prefs = self.prefs.write().await;
        match enabled {
            Some(enabled) => prefs.set(id, enabled),
            None => prefs.reset(id),
        }
        prefs.save(&self.store).await?;
        drop(prefs);
        self.telemetry
            .emit("model", serde_json::json!({"id": id, "enabled": enabled}));
        Ok(())
    }

    /// Apply a choice to every model of a tier at once.
    ///
    /// Enabling the paid tier is a no-op by design in this fork (it records
    /// explicit disables only when asked to disable); free models are the
    /// only ones that can be switched on.
    pub async fn set_tier_prefs(&self, catalog: &Catalog, free: bool, enabled: bool) -> Result<usize> {
        if !free && enabled {
            return Ok(0);
        }
        let mut prefs = self.prefs.write().await;
        let mut changed = 0;
        for card in &catalog.cards {
            if card.is_free() == free {
                prefs.set(&card.id, enabled);
                changed += 1;
            }
        }
        prefs.save(&self.store).await?;
        drop(prefs);
        self.telemetry.emit(
            "model",
            serde_json::json!({"tier": if free {"free"} else {"paid"}, "enabled": enabled, "count": changed}),
        );
        Ok(changed)
    }

    /// Ask the lane whether a credential is live, and record the answer.
    pub async fn check_key(&self, key: &crate::store::KeyRecord) -> KeyCheck {
        let (status, payload) = self
            .lane
            .theos(&key.api_key)
            .await
            .unwrap_or((0, String::new()));
        let balance = serde_json::from_str::<serde_json::Value>(&payload)
            .ok()
            .and_then(|value| value.get("balance").cloned())
            .map(|value| match value {
                serde_json::Value::String(text) => text,
                other => other.to_string(),
            });
        let state_name = match status {
            200 => "ok",
            401 | 403 => "auth_failed",
            429 => "rate_limited",
            _ => "unknown",
        };
        self.store
            .note_key_result(&key.label, state_name, Some(status), Some(&truncate(&payload, 300)), 0)
            .await
            .ok();
        if let Some(balance) = &balance {
            self.store.set_key_balance(&key.label, balance).await.ok();
        }
        self.telemetry.emit(
            "key",
            json!({"label": key.label, "state": state_name, "status": status, "balance": balance}),
        );
        KeyCheck {
            status,
            state: state_name.to_string(),
            balance,
            detail: truncate(&payload, 300),
        }
    }

    /// Verify a credential and store it only if the lane accepts it.
    pub async fn add_key(
        &self,
        label: Option<String>,
        api_key: String,
        username: Option<String>,
        is_pro: bool,
        priority: i64,
    ) -> Result<(String, KeyCheck)> {
        let api_key = api_key.trim().to_string();
        if api_key.len() < 8 {
            return Err(crate::Error::Config(
                "api_key is too short to be real".into(),
            ));
        }
        let label = label
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| "default".to_string());

        let mut record = crate::store::KeyRecord::new(label.clone(), api_key);
        record.username = username;
        record.is_pro = is_pro;
        record.priority = priority;
        let check = self.check_key(&record).await;
        record.state = check.state.clone();
        record.last_status = Some(check.status as i64);
        record.checked_at = Some(crate::store::now_secs());
        record.balance = check.balance.clone();
        if check.status != 200 {
            record.last_error = Some(check.detail.clone());
        }
        self.store.upsert_key(record).await?;
        self.telemetry.emit(
            "key",
            json!({"label": label, "state": check.state, "status": check.status}),
        );
        Ok((label, check))
    }

    /// Restore runtime knobs saved by a previous run.
    pub async fn load_runtime(&self) -> Result<()> {
        *self.prefs.write().await = ModelPrefs::load(&self.store).await?;
        if let Some(text) = self.store.meta_get("ui_prefs").await? {
            if let Ok(prefs) = serde_json::from_str::<UiPreferences>(&text) {
                if let Ok(mut slot) = self.ui_prefs.write() {
                    *slot = prefs;
                }
            }
        }
        if let Some(text) = self.store.meta_get("runtime_settings").await? {
            match serde_json::from_str::<RuntimeSettings>(&text) {
                Ok(settings) => *self.runtime.write().await = settings,
                Err(err) => tracing::warn!(error = %err, "stored runtime settings do not parse"),
            }
        }
        Ok(())
    }

    pub async fn effective_caps(&self) -> (u32, u32) {
        let runtime = self.runtime.read().await;
        (
            runtime
                .context_cap
                .unwrap_or(self.cfg.guard.context_cap),
            runtime.output_cap.unwrap_or(self.cfg.guard.output_cap),
        )
    }

    pub async fn guard_settings(&self) -> crate::guard::GuardSettings {
        let (context_cap, output_cap) = self.effective_caps().await;
        crate::guard::GuardSettings {
            context_cap,
            output_cap,
            estimator: self.cfg.guard.estimator,
            note: self.cfg.guard.note.clone(),
        }
    }

    pub async fn memory_turns(&self) -> u32 {
        self.runtime
            .read()
            .await
            .memory_turns
            .unwrap_or(self.cfg.guard.memory_turns)
    }

    pub async fn memory_sessions(&self) -> u32 {
        self.runtime
            .read()
            .await
            .memory_sessions
            .unwrap_or(self.cfg.guard.memory_sessions)
    }

    /// Current catalog, refreshed when stale.
    pub async fn catalog(&self) -> Catalog {
        let fresh = {
            let guard = self.catalog.read().await;
            guard.is_fresh(self.cfg.lane.catalog_ttl_secs)
        };
        if fresh {
            return self.catalog.read().await.clone();
        }
        match self.refresh_catalog().await {
            Ok(catalog) => catalog,
            Err(err) => {
                let guard = self.catalog.read().await;
                tracing::warn!(error = %err, "catalog refresh failed; serving the last copy");
                guard.clone()
            }
        }
    }

    pub async fn refresh_catalog(&self) -> Result<Catalog> {
        let _guard = self.refresh.lock().await;
        // Another task may have refreshed while we waited for the lock.
        {
            let guard = self.catalog.read().await;
            if guard.is_fresh(self.cfg.lane.catalog_ttl_secs) {
                return Ok(guard.clone());
            }
        }

        let key = self.first_key().await;
        let secret = key.as_ref().map(|k| k.api_key.clone());
        let (status, body) = self.lane.catalog_raw(secret.as_deref()).await?;
        if status != 200 {
            let text = String::from_utf8_lossy(&body).chars().take(300).collect::<String>();
            self.telemetry.emit(
                "catalog",
                json!({"status": status, "error": text}),
            );
            return Err(crate::Error::Upstream { status, body: text });
        }
        let cards = crate::catalog::parse(&body)?;
        let catalog = Catalog {
            cards,
            fetched_at: crate::store::now_secs(),
            error: None,
            source: "live",
        };
        *self.catalog.write().await = catalog.clone();
        self.telemetry.emit(
            "catalog",
            json!({
                "models": catalog.cards.len(),
                "free": catalog.free().len(),
            }),
        );
        Ok(catalog)
    }

    /// The key a fresh request should start with.
    pub async fn first_key(&self) -> Option<crate::store::KeyRecord> {
        let keys = self.store.ordered_keys().await.ok()?;
        keys.into_iter().find(|k| !k.cooling_down() && k.state != "auth_failed")
    }

    pub async fn ratio_for(&self, model: &str, conversation_ratio: Option<f64>) -> f64 {
        if let Some(ratio) = conversation_ratio {
            return ratio;
        }
        self.store
            .model_ratio(model)
            .await
            .ok()
            .flatten()
            .unwrap_or(1.0)
    }
}

/// What a request is allowed to do.
pub fn authorized(state: &AppState, headers: &HeaderMap, uri: &Uri) -> bool {
    let Some(expected) = state.cfg.server.gateway_token.as_deref() else {
        // Local-only mode. Nothing to present, nothing to check.
        return true;
    };

    if let Some(value) = bearer(headers) {
        if tokens_match(state, value, expected) {
            return true;
        }
    }
    for name in ["x-api-key", "api-key", "x-gateway-token"] {
        if let Some(value) = headers.get(name).and_then(|v| v.to_str().ok()) {
            if tokens_match(state, value.trim(), expected) {
                return true;
            }
        }
    }
    // A few hosts consume Authorization for their own ingress token; a query
    // parameter is the escape hatch that works with every client.
    if let Some(query) = uri.query() {
        for (key, value) in urlencoded_pairs(query) {
            if matches!(key.as_str(), "api_key" | "token" | "key") && tokens_match(state, &value, expected)
            {
                return true;
            }
        }
    }
    false
}

fn tokens_match(state: &AppState, given: &str, expected: &str) -> bool {
    if given.is_empty() {
        return false;
    }
    // Constant-time compare keeps a local token from leaking through timing.
    if constant_time_eq(given.as_bytes(), expected.as_bytes()) {
        return true;
    }
    state
        .cfg
        .server
        .extra_tokens
        .iter()
        .any(|extra| constant_time_eq(given.as_bytes(), extra.as_bytes()))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get("authorization")?.to_str().ok()?.trim();
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("bearer ") {
        Some(value[7..].trim())
    } else {
        None
    }
}

fn urlencoded_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            Some((decode(key), decode(value)))
        })
        .collect()
}

fn decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    None => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

pub enum Upstream {
    Ok {
        response: reqwest::Response,
        label: String,
        waited_ms: i64,
    },
    Failed {
        status: u16,
        body: String,
        tried: Vec<String>,
    },
}

/// POST the chat lane, walking the keyring when a credential is refused.
///
/// A 401/403 parks that key and tries the next; 429 cools it down; anything
/// lane-shaped (426, 5xx) is returned as-is, because another key cannot fix a
/// version gate.
pub async fn chat_upstream(state: &AppState, payload: Vec<u8>) -> Upstream {
    let keys = match state.store.ordered_keys().await {
        Ok(keys) if !keys.is_empty() => keys,
        _ => {
            return Upstream::Failed {
                status: 503,
                body: "no api key configured".into(),
                tried: Vec::new(),
            }
        }
    };

    let mut tried = Vec::new();
    let mut last: Option<(u16, String)> = None;

    for key in keys {
        if key.cooling_down() {
            tried.push(format!("{}(cooling)", key.label));
            continue;
        }
        if key.state == "auth_failed" {
            tried.push(format!("{}(rejected)", key.label));
            continue;
        }
        let started = Instant::now();
        match state
            .lane
            .post(&state.cfg.lane.chat_path, Some(&key.api_key), payload.clone())
            .await
        {
            Ok(response) => {
                let status = response.status().as_u16();
                match lane::classify(status) {
                    Verdict::Ok => {
                        state
                            .store
                            .note_key_result(&key.label, "ok", Some(status), None, 0)
                            .await
                            .ok();
                        state.telemetry.emit(
                            "key",
                            json!({"label": key.label, "state": "ok", "status": status}),
                        );
                        return Upstream::Ok {
                            response,
                            label: key.label,
                            waited_ms: started.elapsed().as_millis() as i64,
                        };
                    }
                    Verdict::Auth => {
                        let body = response.text().await.unwrap_or_default();
                        let short = truncate(&body, 300);
                        state
                            .store
                            .note_key_result(&key.label, "auth_failed", Some(status), Some(&short), 0)
                            .await
                            .ok();
                        state.telemetry.emit(
                            "key",
                            json!({"label": key.label, "state": "auth_failed", "status": status}),
                        );
                        tried.push(format!("{}(rejected)", key.label));
                        last = Some((status, short));
                    }
                    Verdict::RateLimited => {
                        let body = response.text().await.unwrap_or_default();
                        let short = truncate(&body, 300);
                        state
                            .store
                            .note_key_result(
                                &key.label,
                                "rate_limited",
                                Some(status),
                                Some(&short),
                                3_600,
                            )
                            .await
                            .ok();
                        state.telemetry.emit(
                            "key",
                            json!({"label": key.label, "state": "rate_limited", "status": status}),
                        );
                        tried.push(format!("{}(rate limited)", key.label));
                        last = Some((status, short));
                    }
                    Verdict::Lane | Verdict::Other => {
                        let body = response.text().await.unwrap_or_default();
                        tried.push(format!("{}({status})", key.label));
                        return Upstream::Failed {
                            status,
                            body: truncate(&body, 2_000),
                            tried,
                        };
                    }
                }
            }
            Err(err) => {
                state
                    .store
                    .note_key_result(&key.label, "network", None, Some(&err.to_string()), 30)
                    .await
                    .ok();
                tried.push(format!("{}(network)", key.label));
                last = Some((502, err.to_string()));
            }
        }
    }

    let (status, body) = last.unwrap_or((502, "no key could serve this request".into()));
    Upstream::Failed {
        status,
        body,
        tried,
    }
}

pub fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    text.chars().take(limit).collect::<String>() + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decoding_handles_the_shapes_clients_send() {
        assert_eq!(decode("a%2Fb"), "a/b");
        assert_eq!(decode("a+b"), "a b");
        assert_eq!(decode("plain"), "plain");
        assert_eq!(decode("bad%zz"), "bad%zz");
    }

    #[test]
    fn constant_time_comparison_is_length_safe() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
    }

    #[test]
    fn query_pairs_are_parsed_for_token_auth() {
        let pairs = urlencoded_pairs("api_key=a%2Bb&other=1");
        assert_eq!(pairs[0], ("api_key".to_string(), "a+b".to_string()));
        assert_eq!(pairs[1], ("other".to_string(), "1".to_string()));
    }
}

/// The whole HTTP surface, built once so the server control can rebind it.
pub fn router(state: Arc<AppState>) -> axum::Router {
    use axum::extract::DefaultBodyLimit;
    use axum::routing::{any, delete, get, post};
    use tower_http::services::{ServeDir, ServeFile};

    let cfg = state.cfg.clone();
    let api = axum::Router::new()
        .route("/healthz", get(routes::healthz))
        .route("/v1/models", get(routes::models))
        .route("/models", get(routes::models))
        .route("/v1/models/{id}", get(routes::model_by_id))
        .route("/models/{id}", get(routes::model_by_id))
        .route("/v1/chat/completions", post(routes::chat))
        .route("/api/chat", post(routes::ui_chat))
        .route("/v1/messages", post(routes::messages))
        .route("/v1/messages/count_tokens", post(routes::count_tokens))
        .route("/api/status", get(admin::status))
        .route("/api/stats", get(admin::stats))
        .route("/api/requests", get(admin::requests))
        .route(
            "/api/conversations",
            get(admin::conversations).delete(admin::clear_conversations),
        )
        .route(
            "/api/conversations/{id}",
            get(admin::conversation).delete(admin::delete_conversation),
        )
        .route("/api/keys", get(admin::keys).post(admin::add_key))
        .route("/api/keys/import-local", post(admin::import_local_keys))
        .route("/api/keys/{label}", delete(admin::delete_key))
        .route("/api/keys/{label}/verify", post(admin::verify_key))
        .route("/api/models", get(admin::models))
        .route("/api/models/pref", post(admin::set_model_pref))
        .route("/api/models/tier", post(admin::set_tier))
        .route("/api/catalog/refresh", post(admin::refresh_catalog))
        .route("/api/server", get(admin::server_info).post(admin::server_move))
        .route(
            "/api/settings",
            get(admin::settings).patch(admin::patch_settings),
        )
        .route("/api/diag", get(admin::diag))
        .route("/api/events", get(admin::events))
        .route("/deepai_code/{*rest}", any(routes::passthrough))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(tower_http::cors::CorsLayer::permissive());

    let ui_dir = cfg.static_dir();
    let index = ui_dir.join("index.html");
    let router = if index.is_file() {
        api.fallback_service(
            ServeDir::new(&ui_dir)
                .append_index_html_on_directories(true)
                .not_found_service(ServeFile::new(&index)),
        )
    } else {
        api.fallback(get(crate::assets::serve))
    };
    router.with_state(state)
}

