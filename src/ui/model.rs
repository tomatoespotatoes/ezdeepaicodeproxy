//! The snapshot the UI renders.
//!
//! Built in-process from the same `AppState` the gateway serves from, so the
//! window can never show a stale number that the API would contradict.

use std::sync::Arc;
use std::time::Instant;

use crate::http::AppState;
use crate::store::{ConversationSummary, KeyRecord, RequestRecord, Stats};
use crate::tokens;

#[derive(Clone, Debug)]
pub struct KeyRow {
    pub key: KeyRecord,
    pub tokens_prompt: i64,
    pub tokens_completion: i64,
}

#[derive(Clone, Debug)]
pub struct ModelRow {
    pub id: String,
    pub free: bool,
    pub premier: bool,
    pub enabled: bool,
    pub explicit: Option<bool>,
    pub claimed_context: Option<i64>,
    pub delivered_context: Option<i64>,
    pub claimed_output: Option<i64>,
    pub delivered_output: Option<i64>,
    pub reasoning: bool,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub at: Instant,
    pub running: bool,
    pub addr: Option<std::net::SocketAddr>,
    pub stats: Stats,
    pub keys: Vec<KeyRow>,
    pub models: Vec<ModelRow>,
    pub conversations: Vec<ConversationSummary>,
    pub requests: Vec<RequestRecord>,
    pub ratios: Vec<(String, i64, f64)>,
    pub catalog_models: usize,
    pub catalog_free: usize,
    pub catalog_age: Option<i64>,
    pub catalog_error: Option<String>,
    pub context_cap: u32,
    pub output_cap: u32,
    pub config_context_cap: u32,
    pub config_output_cap: u32,
    pub memory_turns: u32,
    pub memory_sessions: u32,
    pub estimator_bpe: bool,
    pub calibrate: bool,
    pub origin: String,
    pub lane_version: String,
    pub machine_known: bool,
    pub gateway_token_set: bool,
    pub pinned: Option<Vec<String>>,
    pub data_path: String,
    pub binds_to: String,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            at: Instant::now(),
            running: false,
            addr: None,
            stats: Stats::default(),
            keys: Vec::new(),
            models: Vec::new(),
            conversations: Vec::new(),
            requests: Vec::new(),
            ratios: Vec::new(),
            catalog_models: 0,
            catalog_free: 0,
            catalog_age: None,
            catalog_error: None,
            context_cap: 0,
            output_cap: 0,
            config_context_cap: 0,
            config_output_cap: 0,
            memory_turns: 0,
            memory_sessions: 0,
            estimator_bpe: false,
            calibrate: true,
            origin: String::new(),
            lane_version: String::new(),
            machine_known: false,
            gateway_token_set: false,
            pinned: None,
            data_path: String::new(),
            binds_to: String::new(),
        }
    }
}

impl Snapshot {
    pub async fn collect(state: &Arc<AppState>) -> Self {
        let (context_cap, output_cap) = state.effective_caps().await;
        let catalog = state.catalog.read().await.clone();
        let prefs = state.prefs.read().await.clone();

        let models = catalog
            .cards
            .iter()
            .map(|card| ModelRow {
                id: card.id.clone(),
                free: card.is_free(),
                premier: card.premier,
                enabled: catalog.served(&card.id, &state.cfg, &prefs),
                explicit: prefs.explicit(&card.id),
                claimed_context: card.context_window,
                delivered_context: card.advertised_context(context_cap),
                claimed_output: card.max_tokens,
                delivered_output: card.advertised_output(output_cap),
                reasoning: card.reasoning.unwrap_or(false),
            })
            .collect();

        let keys = state
            .store
            .list_keys()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|key| KeyRow {
                key,
                tokens_prompt: 0,
                tokens_completion: 0,
            })
            .collect();

        Self {
            at: Instant::now(),
            running: state.server.is_running().await,
            addr: state.server.addr().await,
            stats: state.store.stats().await.unwrap_or_default(),
            keys,
            models,
            conversations: state.store.list_conversations(80).await.unwrap_or_default(),
            requests: state.store.list_requests(120, 0).await.unwrap_or_default(),
            ratios: state.store.model_ratios().await.unwrap_or_default(),
            catalog_models: catalog.cards.len(),
            catalog_free: catalog.free().len(),
            catalog_age: if catalog.fetched_at == 0 {
                None
            } else {
                Some(catalog.age_secs())
            },
            catalog_error: catalog.error.clone(),
            context_cap,
            output_cap,
            config_context_cap: state.cfg.guard.context_cap,
            config_output_cap: state.cfg.guard.output_cap,
            memory_turns: state.memory_turns().await,
            memory_sessions: state.memory_sessions().await,
            estimator_bpe: tokens::bpe_available(),
            calibrate: state.cfg.guard.calibrate,
            origin: state.cfg.lane.origin.clone(),
            lane_version: state.cfg.lane.lane_version.clone(),
            machine_known: state.lane.machine().is_some(),
            gateway_token_set: state.cfg.server.gateway_token.is_some(),
            pinned: state.cfg.lane.pinned_models.clone(),
            data_path: state.store.path().display().to_string(),
            binds_to: format!("{}:{}", state.cfg.server.host, state.cfg.server.port),
        }
    }
}

/// One stored turn, as the sessions view shows it.
#[derive(Clone, Debug)]
pub struct TurnRow {
    pub seq: usize,
    pub role: String,
    pub tokens: u32,
    pub chars: usize,
    pub preview: String,
    pub tool_calls: bool,
}
