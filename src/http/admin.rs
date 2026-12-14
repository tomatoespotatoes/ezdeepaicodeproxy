//! Admin API: everything the control room reads or writes.
//!
//! Loopback-only by default, and never a place where a raw key comes back out:
//! keys are listed by label with a mask, and the only write path accepts a key
//! in, never out.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::stream::Stream;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::config::Estimator;
use crate::http::{authorized, truncate, AppState};
use crate::store::{now_secs, KeyRecord};
use crate::tokens;

fn gate(state: &AppState, headers: &HeaderMap, uri: &Uri) -> Option<Response> {
    if authorized(state, headers, uri) {
        None
    } else {
        Some(
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "invalid gateway token"})),
            )
                .into_response(),
        )
    }
}

pub async fn status(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let catalog = state.catalog.read().await.clone();
    let keys = state.store.list_keys().await.unwrap_or_default();
    let stats = state.store.stats().await.unwrap_or_default();
    let runtime = state.runtime.read().await.clone();
    let (context_cap, output_cap) = state.effective_caps().await;
    let guard = state.guard_settings().await;
    // The socket is the truth: the configured port is only a wish until it
    // binds, and a move made from the control room changes the answer while
    // the process is running.
    let base_url = state
        .server
        .addr()
        .await
        .map(|addr| format!("http://{addr}"))
        .unwrap_or_else(|| state.cfg.base_url());

    Json(json!({
        "version": crate::VERSION,
        "uptime_secs": state.started.elapsed().as_secs(),
        "origin": state.lane.origin(),
        "lane_version": state.lane.lane_version(),
        "machine_known": state.lane.machine().is_some(),
        "base_url": base_url,
        "caps": {
            "context": context_cap,
            "output": output_cap,
            "config_context": state.cfg.guard.context_cap,
            "config_output": state.cfg.guard.output_cap,
            "overrides": runtime,
        },
        "guard": {
            "estimator": match guard.estimator {
                Estimator::Bpe => "bpe",
                Estimator::Heuristic => "heuristic",
            },
            "bpe_loaded": tokens::bpe_available(),
            "calibrate": state.cfg.guard.calibrate,
            "memory_turns": state.cfg.guard.memory_turns,
            "memory_sessions": state.cfg.guard.memory_sessions,
        },
        "catalog": {
            "models": catalog.cards.len(),
            "free": catalog.free().len(),
            "age_secs": if catalog.fetched_at == 0 { Value::Null } else { json!(catalog.age_secs()) },
            "error": catalog.error,
        },
        "keys": keys.iter().map(|k| json!({
            "label": k.label,
            "mask": k.mask,
            "username": k.username,
            "state": k.state,
            "balance": k.balance,
            "cooling_down": k.cooling_down(),
            "ok_count": k.ok_count,
            "fail_count": k.fail_count,
        })).collect::<Vec<_>>(),
        "stats": stats,
        "ratios": state.store.model_ratios().await.unwrap_or_default()
            .into_iter()
            .map(|(model, samples, ratio)| json!({"model": model, "samples": samples, "ratio": ratio}))
            .collect::<Vec<_>>(),
    }))
    .into_response()
}

pub async fn stats(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    Json(state.store.stats().await.unwrap_or_default()).into_response()
}

#[derive(Debug, Deserialize)]
pub struct Page {
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

pub async fn requests(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    Query(page): Query<Page>,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let limit = page.limit.unwrap_or(100).clamp(1, 1_000);
    let offset = page.offset.unwrap_or(0).max(0);
    match state.store.list_requests(limit, offset).await {
        Ok(rows) => Json(json!({ "rows": rows, "limit": limit, "offset": offset })).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

pub async fn conversations(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    Query(page): Query<Page>,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let limit = page.limit.unwrap_or(50).clamp(1, 500);
    match state.store.list_conversations(limit).await {
        Ok(rows) => Json(json!({"rows": rows})).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

pub async fn conversation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let Ok(Some((messages, summary))) = state.store.load_conversation(&id).await else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "no such conversation"}))).into_response();
    };
    let estimator = state.guard_settings().await.estimator;
    let turns: Vec<Value> = messages
        .iter()
        .enumerate()
        .map(|(seq, message)| {
            json!({
                "seq": seq,
                "role": message.role,
                "tokens": tokens::estimate_message(estimator, message),
                "chars": message.payload_text().chars().count(),
                "preview": truncate(&message.text(), 240),
                "has_tool_calls": message.has_tool_calls(),
                "tool_call_id": message.tool_call_id,
            })
        })
        .collect();
    Json(json!({ "summary": summary, "turns": turns })).into_response()
}

pub async fn delete_conversation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    match state.store.delete_conversation(&id).await {
        Ok(true) => {
            state
                .telemetry
                .emit("conversation", json!({"deleted": id}));
            Json(json!({"deleted": true})).into_response()
        }
        Ok(false) => Json(json!({"deleted": false})).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

pub async fn clear_conversations(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    match state.store.clear_conversations().await {
        Ok(()) => {
            state.telemetry.emit("conversation", json!({"cleared": true}));
            Json(json!({"cleared": true})).into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

pub async fn keys(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    match state.store.list_keys().await {
        Ok(rows) => Json(json!({"rows": rows})).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct NewKey {
    pub label: Option<String>,
    pub api_key: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub is_pro: bool,
    #[serde(default)]
    pub priority: i64,
}

pub async fn add_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<NewKey>,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let api_key = body.api_key.trim().to_string();
    if api_key.len() < 8 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "api_key is too short to be real"})),
        )
            .into_response();
    }
    let label = body
        .label
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| "default".to_string());

    // Verify before storing, so the UI can say "rejected" immediately instead
    // of leaving a key that will fail on the first request.
    let (status, payload) = state.lane.theos(&api_key).await.unwrap_or((0, String::new()));
    let balance = extract_balance(&payload);

    let mut record = KeyRecord::new(label.clone(), api_key);
    record.username = body.username;
    record.is_pro = body.is_pro;
    record.priority = body.priority;
    record.state = if status == 200 { "ok".into() } else { "unknown".into() };
    record.last_status = Some(status as i64);
    record.checked_at = Some(now_secs());
    record.balance = balance.clone();
    if status != 200 {
        record.last_error = Some(truncate(&payload, 300));
    }

    match state.store.upsert_key(record).await {
        Ok(()) => {
            state.telemetry.emit(
                "key",
                json!({"label": label, "state": if status == 200 {"ok"} else {"unknown"}, "status": status}),
            );
            Json(json!({
                "stored": true,
                "label": label,
                "status": status,
                "balance": balance,
                "message": if status == 200 {
                    "key accepted by the lane".to_string()
                } else {
                    truncate(&payload, 300)
                },
            }))
            .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

/// One-click (and on-open, automatic) setup: find a DeepAI key already on
/// this machine — environment, legacy keyring, or the DeepAI Code desktop
/// account in any user profile — verify it against the lane, and store it.
/// Idempotent: with a key already stored it reports that and changes nothing,
/// so the Keys page can call this every time it opens with an empty list.
pub async fn import_local_keys(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let existing = state.store.list_keys().await.unwrap_or_default();
    if !existing.is_empty() {
        let labels: Vec<String> = existing.iter().map(|k| k.label.clone()).collect();
        return Json(json!({
            "imported": 0,
            "already": true,
            "labels": labels,
            "message": "a key is already stored",
        }))
        .into_response();
    }

    let candidates = crate::keys::find_local_keys().await;
    if candidates.is_empty() {
        return Json(json!({
            "imported": 0,
            "already": false,
            "labels": [],
            "message": "no DeepAI key found on this PC (checked environment, keyring files and DeepAI Code account stores in every user profile); paste your Api-Key and it stores itself",
            "checked": crate::keys::checked_locations(),
        }))
        .into_response();
    }

    let mut imported: Vec<String> = Vec::new();
    let mut rejected: Vec<String> = Vec::new();
    for record in candidates {
        // Verify before storing (same rule as the manual form): a found
        // key the lane refuses is reported, never silently stored.
        let (status, _) = state
            .lane
            .theos(&record.api_key)
            .await
            .unwrap_or((0, String::new()));
        if status != 200 {
            rejected.push(record.label.clone());
            continue;
        }
        match state
            .add_key(
                Some(record.label.clone()),
                record.api_key.clone(),
                record.username.clone(),
                record.is_pro,
                record.priority,
            )
            .await
        {
            Ok((label, _)) => imported.push(label),
            Err(err) => tracing::warn!(error = %err, label = %record.label, "local key import failed to store"),
        }
    }
    state.telemetry.emit(
        "key",
        json!({"imported": imported.len(), "rejected": rejected.len(), "labels": imported}),
    );
    Json(json!({
        "imported": imported.len(),
        "already": false,
        "labels": imported,
        "rejected": rejected,
        "message": if imported.is_empty() {
            "found a local key, but the lane did not accept it".to_string()
        } else {
            format!("imported {} key(s) from this PC", imported.len())
        },
    }))
    .into_response()
}

pub async fn delete_key(
    State(state): State<Arc<AppState>>,
    Path(label): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    match state.store.delete_key(&label).await {
        Ok(true) => {
            state.telemetry.emit("key", json!({"label": label, "state": "removed"}));
            Json(json!({"deleted": true})).into_response()
        }
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({"error": "no such key"}))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

pub async fn verify_key(
    State(state): State<Arc<AppState>>,
    Path(label): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let keys = state.store.list_keys().await.unwrap_or_default();
    let Some(key) = keys.into_iter().find(|k| k.label == label) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "no such key"}))).into_response();
    };
    let (status, payload) = state
        .lane
        .theos(&key.api_key)
        .await
        .unwrap_or((0, String::new()));
    let balance = extract_balance(&payload);
    let state_name = match status {
        200 => "ok",
        401 | 403 => "auth_failed",
        429 => "rate_limited",
        _ => "unknown",
    };
    state
        .store
        .note_key_result(&key.label, state_name, Some(status), Some(&truncate(&payload, 300)), 0)
        .await
        .ok();
    if let Some(balance) = &balance {
        state.store.set_key_balance(&key.label, balance).await.ok();
    }
    state.telemetry.emit(
        "key",
        json!({"label": key.label, "state": state_name, "status": status}),
    );
    Json(json!({
        "label": key.label,
        "status": status,
        "state": state_name,
        "balance": balance,
        "detail": truncate(&payload, 300),
    }))
    .into_response()
}

fn extract_balance(payload: &str) -> Option<String> {
    let value: Value = serde_json::from_str(payload).ok()?;
    value
        .get("balance")
        .map(|b| match b {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
}

pub async fn models(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let catalog = state.catalog().await;
    let (context_cap, output_cap) = state.effective_caps().await;
    // Exposure is tier default plus the operator's stored choice. Reading the
    // tier-only helper here made a saved toggle look like it never happened.
    let prefs = state.prefs.read().await.clone();
    let rows: Vec<Value> = catalog
        .cards
        .iter()
        .map(|card| {
            json!({
                "id": card.id,
                "name": card.name,
                "premier": card.premier,
                "theos_per_request": card.theos_per_request,
                "free": card.is_free(),
                "exposed": catalog.served(&card.id, &state.cfg, &prefs),
                "claimed_context": card.context_window,
                "delivered_context": card.advertised_context(context_cap),
                "claimed_output": card.max_tokens,
                "delivered_output": card.advertised_output(output_cap),
                "reasoning": card.reasoning,
                "input": card.input,
            })
        })
        .collect();
    Json(json!({
        "rows": rows,
        "fetched_at": if catalog.fetched_at == 0 { Value::Null } else { json!(catalog.fetched_at) },
        "error": catalog.error,
    }))
    .into_response()
}

pub async fn refresh_catalog(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    match state.refresh_catalog().await {
        Ok(catalog) => Json(json!({
            "models": catalog.cards.len(),
            "free": catalog.free().len(),
        }))
        .into_response(),
        Err(err) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

pub async fn settings(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let (context_cap, output_cap) = state.effective_caps().await;
    Json(json!({
        "context_cap": context_cap,
        "output_cap": output_cap,
        "config": {
            "context_cap": state.cfg.guard.context_cap,
            "output_cap": state.cfg.guard.output_cap,
            "memory_turns": state.cfg.guard.memory_turns,
            "memory_sessions": state.cfg.guard.memory_sessions,
            "estimator": state.cfg.guard.estimator,
            "calibrate": state.cfg.guard.calibrate,
            "catalog_ttl_secs": state.cfg.lane.catalog_ttl_secs,
            "gateway_token_set": state.cfg.server.gateway_token.is_some(),
            "pinned_models": state.cfg.lane.pinned_models,
            "data_dir": state.store.path().display().to_string(),
            "origin": state.cfg.lane.origin,
        }
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct SettingsPatch {
    #[serde(default)]
    pub context_cap: Option<u32>,
    #[serde(default)]
    pub output_cap: Option<u32>,
    #[serde(default)]
    pub memory_turns: Option<u32>,
    #[serde(default)]
    pub memory_sessions: Option<u32>,
}

pub async fn patch_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    Json(patch): Json<SettingsPatch>,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    if let Some(cap) = patch.context_cap {
        if cap != 0 && cap < 2_048 {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "context_cap must be 0 (disabled) or at least 2048"})),
            )
                .into_response();
        }
    }
    if let Some(cap) = patch.output_cap {
        if cap != 0 && cap < 256 {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "output_cap must be 0 (disabled) or at least 256"})),
            )
                .into_response();
        }
    }
    if let Some(turns) = patch.memory_turns {
        if turns < 8 {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "memory_turns must be at least 8"})),
            )
                .into_response();
        }
    }

    {
        let mut runtime = state.runtime.write().await;
        if patch.context_cap.is_some() {
            runtime.context_cap = patch.context_cap;
        }
        if patch.output_cap.is_some() {
            runtime.output_cap = patch.output_cap;
        }
        if patch.memory_turns.is_some() {
            runtime.memory_turns = patch.memory_turns;
        }
        if patch.memory_sessions.is_some() {
            runtime.memory_sessions = patch.memory_sessions;
        }
        let snapshot = runtime.clone();
        drop(runtime);
        // A runtime knob the next restart forgets would be a lie; persist it.
        if let Ok(text) = serde_json::to_string(&snapshot) {
            let _ = state.store.meta_set("runtime_settings", &text).await;
        }
    }
    let (context_cap, output_cap) = state.effective_caps().await;
    state.telemetry.emit(
        "settings",
        json!({"context_cap": context_cap, "output_cap": output_cap}),
    );
    Json(json!({"context_cap": context_cap, "output_cap": output_cap})).into_response()
}

pub async fn diag(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let key = state.first_key().await;
    let started = std::time::Instant::now();
    let probe = state
        .lane
        .catalog_raw(key.as_ref().map(|k| k.api_key.as_str()))
        .await;
    let (status, bytes, error) = match probe {
        Ok((status, body)) => (status, body.len(), None),
        Err(err) => (0u16, 0usize, Some(err.to_string())),
    };
    Json(json!({
        "origin": state.lane.origin(),
        "lane_version": state.lane.lane_version(),
        "machine_known": state.lane.machine().is_some(),
        "key_label": key.as_ref().map(|k| k.label.clone()),
        "catalog_status": status,
        "catalog_bytes": bytes,
        "latency_ms": started.elapsed().as_millis() as i64,
        "error": error,
        "hints": match status {
            200 => Vec::<String>::new(),
            0 => vec!["no network path to the lane".to_string()],
            401 | 403 => vec!["the key is refused or the machine fingerprint is missing".to_string()],
            426 => vec!["the lane wants a newer client; check lane_version".to_string()],
            _ => vec![format!("upstream answered {status}")],
        }
    }))
    .into_response()
}

/// Live event feed for the control room.
pub async fn events(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let mut receiver = state.telemetry.subscribe();
    let stream = async_stream::stream! {
        loop {
            match receiver.recv().await {
                Ok(event) => {
                    let data = serde_json::to_string(&event).unwrap_or_default();
                    yield Ok::<SseEvent, Infallible>(SseEvent::default().data(data));
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    let data = json!({"kind": "lagged", "skipped": skipped}).to_string();
                    yield Ok::<SseEvent, Infallible>(SseEvent::default().data(data));
                }
                Err(_) => break,
            }
        }
    };
    let stream: std::pin::Pin<Box<dyn Stream<Item = Result<SseEvent, Infallible>> + Send>> =
        Box::pin(stream);
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

#[derive(Debug, Deserialize)]
pub struct ModelPrefBody {
    pub id: String,
    /// `None` returns the model to its tier default.
    #[serde(default)]
    pub enabled: Option<bool>,
}

pub async fn set_model_pref(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<ModelPrefBody>,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    if body.enabled == Some(true) {
        let catalog = state.catalog().await;
        if let Some(card) = catalog.by_id(&body.id) {
            if !card.is_free() {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": format!("model '{}' is not free; this gateway only serves free models", body.id)})),
                )
                    .into_response();
            }
        }
    }
    match state.set_model_pref(&body.id, body.enabled).await {
        Ok(()) => Json(json!({"ok": true, "id": body.id, "enabled": body.enabled})).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct TierBody {
    pub tier: String,
    pub enabled: bool,
}

pub async fn set_tier(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<TierBody>,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let free = match body.tier.as_str() {
        "free" => true,
        "paid" | "theos" => false,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "tier must be `free` or `theos`"})),
            )
                .into_response()
        }
    };
    if !free && body.enabled {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "this gateway is free-only; paid (theos) models cannot be enabled"})),
        )
            .into_response();
    }
    let catalog = state.catalog().await;
    match state.set_tier_prefs(&catalog, free, body.enabled).await {
        Ok(count) => Json(json!({
            "changed": count,
            "tier": body.tier,
            "enabled": body.enabled
        }))
        .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

pub async fn server_info(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    Json(json!({
        "addr": state.server.addr().await.map(|addr| addr.to_string()),
        "running": state.server.is_running().await,
        "config_host": state.cfg.server.host,
        "config_port": state.cfg.server.port,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct MoveBody {
    #[serde(default)]
    pub host: Option<String>,
    pub port: u16,
}

/// Move the listener without losing the window that asked for it.
///
/// The replacement socket is bound before the old one stops accepting, and the
/// reply carries the address that now answers, so the caller can follow it.
pub async fn server_move(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<MoveBody>,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    if body.port == 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "port must be 1-65535"})),
        )
            .into_response();
    }
    let host = body
        .host
        .filter(|h| !h.trim().is_empty())
        .unwrap_or_else(|| state.cfg.server.host.clone());
    let port = body.port;

    let old = state.server.addr().await.map(|addr| addr.to_string());
    // A taken port fails here, while the old socket is still serving: nothing
    // is interrupted and the caller gets one clear error.
    match state.server.retarget(state.clone(), &host, port).await {
        Ok(addr) => Json(json!({
            "restarting": true,
            "host": host,
            "port": port,
            "was": old,
            "base_url": format!("http://{addr}"),
        }))
        .into_response(),
        Err(err) => (
            StatusCode::CONFLICT,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}
