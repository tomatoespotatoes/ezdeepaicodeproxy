//! The client-facing routes: OpenAI, Anthropic, and the native passthrough.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use bytes::Bytes;
use futures::StreamExt;
use serde_json::{json, Value};

use crate::catalog::Catalog;
use crate::config::Estimator;
use crate::guard::{self, GuardPlan};
use crate::http::{authorized, chat_upstream, truncate, AppState, Upstream};
use crate::message::Message;
use crate::proto::anthropic::MessagesRequest;
use crate::proto::openai::{self, ChatRequest};
use crate::proto::sse::{Completion, SseParser};
use crate::proto::translate::{self, AnthropicStream};
use crate::store::{now_secs, ConversationSummary, RequestRecord};
use crate::tokens;

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(openai::error_body(
            "Invalid API key for this gateway.",
            "invalid_request_error",
            "invalid_api_key",
        )),
    )
        .into_response()
}

fn gate(state: &AppState, headers: &HeaderMap, uri: &Uri) -> Option<Response> {
    if authorized(state, headers, uri) {
        None
    } else {
        Some(unauthorized())
    }
}

fn wants_anthropic_shape(headers: &HeaderMap) -> bool {
    headers.contains_key("anthropic-version")
        || headers
            .get("anthropic-beta")
            .map(|_| true)
            .unwrap_or(false)
}

pub async fn healthz(State(state): State<Arc<AppState>>) -> Response {
    let models = state.catalog.read().await.cards.len();
    let keys = state.store.list_keys().await.map(|k| k.len()).unwrap_or(0);
    Json(json!({
        "ok": true,
        "version": crate::VERSION,
        "uptime_secs": state.started.elapsed().as_secs(),
        "models": models,
        "keys": keys,
        "context_cap": state.cfg.guard.context_cap,
        "output_cap": state.cfg.guard.output_cap,
    }))
    .into_response()
}

pub async fn models(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let catalog = state.catalog().await;
    if catalog.cards.is_empty() {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({
                "error": "upstream model catalog unavailable",
                "detail": catalog.error,
            })),
        )
            .into_response();
    }
    let (context_cap, output_cap) = state.effective_caps().await;
    let visible = {
        let prefs = state.prefs.read().await;
        catalog.visible_with(&state.cfg, &prefs)
    };
    if wants_anthropic_shape(&headers) {
        Json(openai::anthropic_models_response(
            &visible,
            context_cap,
            output_cap,
        ))
        .into_response()
    } else {
        Json(openai::models_response(&visible, context_cap, output_cap)).into_response()
    }
}

pub async fn model_by_id(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let catalog = state.catalog().await;
    let trimmed = id.trim_matches('/');
    let served = state.serves(&catalog, trimmed).await;
    let card = catalog.by_id(trimmed).filter(|_| served);
    let Some(card) = card else {
        return (
            StatusCode::NOT_FOUND,
            Json(openai::error_body(
                "The model does not exist or is not exposed by this gateway.",
                "invalid_request_error",
                "model_not_found",
            )),
        )
            .into_response();
    };
    let (context_cap, output_cap) = state.effective_caps().await;
    if wants_anthropic_shape(&headers) {
        Json(Catalog::anthropic_entry(card, context_cap, output_cap)).into_response()
    } else {
        Json(Catalog::openai_entry(card, context_cap, output_cap)).into_response()
    }
}

/// Everything about one call, kept together so the finalisation path is shared
/// by the streaming and non-streaming routes.
struct Call {
    started: Instant,
    route: &'static str,
    model: String,
    conv_id: Option<String>,
    plan: GuardPlan,
    key_label: String,
    stream: bool,
    client: Option<String>,
    messages: Vec<Message>,
    message_tokens: Vec<u32>,
}

impl Call {
    async fn finish(
        self,
        state: &AppState,
        status: u16,
        usage: Option<Value>,
        finish_reason: Option<String>,
        error: Option<String>,
        upstream_ms: i64,
    ) {
        let prompt_tokens = usage
            .as_ref()
            .and_then(|u| u.get("prompt_tokens"))
            .and_then(Value::as_i64);
        let completion_tokens = usage
            .as_ref()
            .and_then(|u| u.get("completion_tokens"))
            .and_then(Value::as_i64);

        if let (Some(prompt), true) = (prompt_tokens, state.cfg.guard.calibrate) {
            let _ = state
                .store
                .note_model_ratio(&self.model, prompt, self.plan.est_tokens as i64)
                .await;
        }

        if let Some(conv_id) = &self.conv_id {
            let _ = state
                .store
                .save_conversation(
                    conv_id,
                    Some(&self.model),
                    &self.messages,
                    &self.message_tokens,
                    state.memory_turns().await,
                    self.plan.ratio,
                )
                .await;
            let _ = state
                .store
                .prune_conversations(state.memory_sessions().await)
                .await;
        }

        let record = RequestRecord {
            id: uuid::Uuid::new_v4().simple().to_string(),
            at: now_secs(),
            route: self.route.to_string(),
            model: Some(self.model.clone()),
            conv_id: self.conv_id.clone(),
            key_label: Some(self.key_label.clone()),
            status,
            upstream_ms,
            total_ms: self.started.elapsed().as_millis() as i64,
            est_tokens: self.plan.est_tokens as i64,
            prompt_tokens,
            completion_tokens,
            restored: self.plan.restored as i64,
            trimmed: self.plan.trimmed as i64,
            truncated: self.plan.truncated as i64,
            ratio: self.plan.ratio,
            cap: self.plan.cap as i64,
            stream: self.stream,
            finish_reason,
            error: error.clone(),
            client: self.client.clone(),
        };
        let payload = serde_json::to_value(&record).unwrap_or(Value::Null);
        state.telemetry.emit("request", payload);
        let _ = state.store.insert_request(record).await;
        let _ = state
            .store
            .prune_requests(state.cfg.store.request_retention)
            .await;
    }
}

/// A stable conversation id, in the order the common clients supply it.
fn conversation_key(headers: &HeaderMap, model: &str, messages: &[Message]) -> Option<String> {
    for name in [
        "x-conversation-id",
        "x-session-affinity",
        "x-claude-code-session-id",
        "x-session-id",
    ] {
        if let Some(value) = headers.get(name).and_then(|v| v.to_str().ok()) {
            let value = value.trim();
            if !value.is_empty() {
                return Some(format!("h:{}", truncate(value, 128)));
            }
        }
    }
    messages
        .iter()
        .find(|m| m.role == "user")
        .map(|m| {
            let seed: String = m.text().chars().take(400).collect();
            format!(
                "s:{}",
                &crate::config::sha256_hex(&format!("{model}\u{0}{seed}"))[..32]
            )
        })
}

fn client_of(headers: &HeaderMap) -> Option<String> {
    // The window labels its own calls, so Traffic says "chat" instead of a
    // WebView2 user-agent paragraph. Outside clients keep their user-agent.
    if let Some(value) = headers.get("x-client").and_then(|v| v.to_str().ok()) {
        let value = value.trim();
        if !value.is_empty() {
            return Some(truncate(value, 120));
        }
    }
    headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(|v| truncate(v, 120))
}

async fn pick_model(
    state: &AppState,
    catalog: &Catalog,
    requested: Option<&str>,
) -> (String, Option<String>) {
    let prefs = state.prefs.read().await;
    let requested = requested.unwrap_or_default().trim();
    if !requested.is_empty() && catalog.served(requested, &state.cfg, &prefs) {
        return (requested.to_string(), None);
    }
    let fallback = catalog
        .first_served(&state.cfg, &prefs)
        .unwrap_or_else(|| requested.to_string());
    let note = if requested.is_empty() {
        None
    } else {
        Some(format!(
            "model '{requested}' is not enabled here; served with '{fallback}'"
        ))
    };
    (fallback, note)
}

fn estimate_each(estimator: Estimator, messages: &[Message]) -> Vec<u32> {
    messages
        .iter()
        .map(|m| tokens::estimate_message(estimator, m))
        .collect()
}

fn streaming_response(
    plan: &GuardPlan,
    label: &str,
    content_type: &str,
    body: Body,
) -> Response {
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header("content-type", content_type)
        .header("cache-control", "no-cache")
        .header("x-context-guard", plan.header())
        .header("x-deeplane-key", label);
    if plan.trimmed > 0 || plan.truncated > 0 {
        builder = builder.header("x-context-trimmed", plan.trimmed.to_string());
    }
    builder
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

// ---------------------------------------------------------------------------
// OpenAI chat
// ---------------------------------------------------------------------------
pub async fn chat(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    chat_impl(state, peer, headers, uri, body, "/v1/chat/completions", true).await
}

/// The window's own door to the same handler.
///
/// The public v1 routes can be gated by a gateway token; the window is served
/// by this same process and never holds that token, so `/api/chat` skips only
/// the gate. Guard, key failover, Traffic and Sessions are unchanged.
pub async fn ui_chat(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    chat_impl(state, peer, headers, uri, body, "/chat", false).await
}

async fn chat_impl(
    state: Arc<AppState>,
    peer: SocketAddr,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
    route: &'static str,
    gated: bool,
) -> Response {
    if gated {
        if let Some(response) = gate(&state, &headers, &uri) {
            return response;
        }
    }
    let mut request = match ChatRequest::parse(&body) {
        Ok(request) => request,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(openai::error_body(
                    &format!("request body is not valid JSON: {err}"),
                    "invalid_request_error",
                    "invalid_json",
                )),
            )
                .into_response()
        }
    };

    let catalog = state.catalog().await;
    let (model, note) = pick_model(&state, &catalog, request.model.as_deref()).await;
    if let Some(note) = note {
        tracing::info!(%note, client = %peer, "model substituted");
    }
    request.model = Some(model.clone());

    let conv_id = conversation_key(&headers, &model, &request.messages);
    let remembered = match &conv_id {
        Some(id) => state
            .store
            .load_conversation(id)
            .await
            .ok()
            .flatten()
            .map(|(messages, summary)| (messages, summary)),
        None => None,
    };
    let ratio = match &remembered {
        Some((_, summary)) => state.ratio_for(&model, summary.ratio).await,
        None => state.ratio_for(&model, None).await,
    };

    let plan = guard::plan(
        &state.guard_settings().await,
        request.messages.clone(),
        remembered.as_ref().map(|(messages, _)| messages.as_slice()),
        ratio,
        request.max_tokens,
    );
    request.set_messages(plan.messages.clone());
    *request.max_tokens_mut() = plan.max_tokens;

    let messages = plan.messages.clone();
    let message_tokens = plan.tokens_each(state.cfg.guard.estimator);
    let payload = serde_json::to_vec(&request.to_value()).unwrap_or_default();
    let stream = request.stream;

    let started = Instant::now();
    match chat_upstream(&state, payload).await {
        Upstream::Failed {
            status,
            body,
            tried,
        } => {
            Json(json!({
                "error": {
                    "message": truncate(&body, 800),
                    "type": "upstream_error",
                    "code": status,
                },
                "tried": tried,
            }))
            .into_response()
        }
        Upstream::Ok {
            response,
            label,
            waited_ms,
        } => {
            let call = Call {
                started,
                route,
                model: model.clone(),
                conv_id,
                plan: plan.clone(),
                key_label: label.clone(),
                stream,
                client: client_of(&headers),
                messages,
                message_tokens,
            };

            if stream {
                let state = state.clone();
                let guard = plan.clone();
                let content = response.bytes_stream();
                let body = Body::from_stream(async_stream::stream! {
                    let mut parser = SseParser::new();
                    let mut completion = Completion::default();
                    let mut finished = false;
                    let mut pin = content;
                    while let Some(chunk) = pin.next().await {
                        match chunk {
                            Ok(bytes) => {
                                for payload in parser.push(&bytes) {
                                    if !completion.observe(&payload) {
                                        finished = true;
                                    }
                                }
                                yield Ok::<Bytes, std::io::Error>(bytes);
                            }
                            Err(err) => {
                                yield Err(std::io::Error::other(err.to_string()));
                                break;
                            }
                        }
                    }
                    for payload in parser.flush() {
                        if !completion.observe(&payload) {
                            finished = true;
                        }
                    }
                    let usage = completion.usage.clone();
                    let finish_reason = completion.finish_reason.clone();
                    // A stream that ended without [DONE] is still a completed
                    // transfer; the finish_reason tells the client how it ended.
                    let _ = finished;
                    call.finish(&state, 200, usage, finish_reason, None, waited_ms).await;
                    let _ = guard;
                });
                streaming_response(&plan, &label, "text/event-stream", body)
            } else {
                let raw = match response.bytes().await {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        return (
                            StatusCode::BAD_GATEWAY,
                            Json(openai::error_body(
                                &format!("upstream read failed: {err}"),
                                "upstream_error",
                                "upstream_read",
                            )),
                        )
                            .into_response()
                    }
                };
                let completion = match serde_json::from_slice::<Value>(&raw) {
                    Ok(value) if value.get("choices").is_some() => value,
                    _ => {
                        let mut parser = SseParser::new();
                        let mut collected = Completion::default();
                        for payload in parser.push(&raw) {
                            collected.observe(&payload);
                        }
                        for payload in parser.flush() {
                            collected.observe(&payload);
                        }
                        collected.into_completion()
                    }
                };
                let usage = completion.get("usage").cloned();
                let finish_reason = completion
                    .get("choices")
                    .and_then(Value::as_array)
                    .and_then(|c| c.first())
                    .and_then(|c| c.get("finish_reason"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                call.finish(&state, 200, usage, finish_reason, None, waited_ms)
                    .await;

                let payload = serde_json::to_vec(&completion).unwrap_or_default();
                let mut builder = Response::builder()
                    .status(StatusCode::OK)
                    .header("content-type", "application/json")
                    .header("content-length", payload.len().to_string())
                    .header("x-context-guard", plan.header())
                    .header("x-deeplane-key", label);
                if plan.trimmed > 0 || plan.truncated > 0 {
                    builder = builder.header("x-context-trimmed", plan.trimmed.to_string());
                }
                builder
                    .body(Body::from(payload))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            }
        }
    }
}

impl GuardPlan {
    fn tokens_each(&self, estimator: Estimator) -> Vec<u32> {
        estimate_each(estimator, &self.messages)
    }
}

// ---------------------------------------------------------------------------
// Anthropic messages
// ---------------------------------------------------------------------------
pub async fn messages(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let request = match MessagesRequest::parse(&body) {
        Ok(request) => request,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(openai::anthropic_error_body(
                    &format!("request body is not valid JSON: {err}"),
                    "invalid_request_error",
                )),
            )
                .into_response()
        }
    };

    let catalog = state.catalog().await;
    let (model, note) = pick_model(&state, &catalog, request.model.as_deref()).await;
    if let Some(note) = note {
        tracing::info!(%note, %peer, "model substituted");
    }

    let mut converted = translate::request_to_openai(&request, &model);
    converted.model = Some(model.clone());

    let conv_id = conversation_key(&headers, &model, &converted.messages);
    let remembered = match &conv_id {
        Some(id) => state.store.load_conversation(id).await.ok().flatten(),
        None => None,
    };
    let ratio = match &remembered {
        Some((_, summary)) => {
            let stored: Option<ConversationSummary> = Some(summary.clone());
            state
                .ratio_for(&model, stored.and_then(|s| s.ratio))
                .await
        }
        None => state.ratio_for(&model, None).await,
    };

    let plan = guard::plan(
        &state.guard_settings().await,
        converted.messages.clone(),
        remembered.as_ref().map(|(messages, _)| messages.as_slice()),
        ratio,
        converted.max_tokens,
    );
    converted.set_messages(plan.messages.clone());
    *converted.max_tokens_mut() = plan.max_tokens;

    let messages = plan.messages.clone();
    let message_tokens = plan.tokens_each(state.cfg.guard.estimator);
    let payload = serde_json::to_vec(&converted.to_value()).unwrap_or_default();
    let stream = converted.stream;

    let started = Instant::now();
    match chat_upstream(&state, payload).await {
        Upstream::Failed {
            status,
            body,
            tried,
        } => {
            Json(json!({
                "type": "error",
                "error": {
                    "type": if status == 429 { "rate_limit_error" } else { "api_error" },
                    "message": truncate(&body, 800),
                },
                "tried": tried,
            }))
            .into_response()
        }
        Upstream::Ok {
            response,
            label,
            waited_ms,
        } => {
            let call = Call {
                started,
                route: "/v1/messages",
                model: model.clone(),
                conv_id,
                plan: plan.clone(),
                key_label: label.clone(),
                stream,
                client: client_of(&headers),
                messages,
                message_tokens,
            };

            if stream {
                let state = state.clone();
                let mut translator = AnthropicStream::new(&model);
                let content = response.bytes_stream();
                let body = Body::from_stream(async_stream::stream! {
                    let mut parser = SseParser::new();
                    let mut usage: Option<Value> = None;
                    let mut stop_reason: Option<String> = None;
                    let mut pin = content;

                    for (event, data) in translator.start() {
                        yield Ok::<Bytes, std::io::Error>(Bytes::from(format!(
                            "event: {event}\ndata: {data}\n\n"
                        )));
                    }
                    while let Some(chunk) = pin.next().await {
                        match chunk {
                            Ok(bytes) => {
                                for payload in parser.push(&bytes) {
                                    if let Ok(value) = serde_json::from_str::<Value>(&payload) {
                                        if let Some(u) = value.get("usage").filter(|u| u.is_object()) {
                                            usage = Some(u.clone());
                                        }
                                        if let Some(reason) = value
                                            .get("choices")
                                            .and_then(Value::as_array)
                                            .and_then(|c| c.first())
                                            .and_then(|c| c.get("finish_reason"))
                                            .and_then(Value::as_str)
                                        {
                                            stop_reason = Some(reason.to_string());
                                        }
                                    }
                                    for (event, data) in translator.observe(&payload) {
                                        yield Ok::<Bytes, std::io::Error>(Bytes::from(format!(
                                            "event: {event}\ndata: {data}\n\n"
                                        )));
                                    }
                                }
                            }
                            Err(err) => {
                                yield Err(std::io::Error::other(err.to_string()));
                                break;
                            }
                        }
                    }
                    for payload in parser.flush() {
                        for (event, data) in translator.observe(&payload) {
                            yield Ok::<Bytes, std::io::Error>(Bytes::from(format!(
                                "event: {event}\ndata: {data}\n\n"
                            )));
                        }
                    }
                    for (event, data) in translator.finish() {
                        yield Ok::<Bytes, std::io::Error>(Bytes::from(format!(
                            "event: {event}\ndata: {data}\n\n"
                        )));
                    }
                    call.finish(&state, 200, usage, stop_reason, None, waited_ms).await;
                });
                streaming_response(&plan, &label, "text/event-stream", body)
            } else {
                let raw = response.bytes().await.unwrap_or_default();
                let completion = match serde_json::from_slice::<Value>(&raw) {
                    Ok(value) if value.get("choices").is_some() => value,
                    _ => {
                        let mut parser = SseParser::new();
                        let mut collected = Completion::default();
                        for payload in parser.push(&raw) {
                            collected.observe(&payload);
                        }
                        for payload in parser.flush() {
                            collected.observe(&payload);
                        }
                        collected.into_completion()
                    }
                };
                let usage = completion.get("usage").cloned();
                let response_body = translate::response_to_anthropic(&completion, &model);
                let stop_reason = response_body
                    .get("stop_reason")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                call.finish(&state, 200, usage, stop_reason, None, waited_ms)
                    .await;

                let payload = serde_json::to_vec(&response_body).unwrap_or_default();
                Response::builder()
                    .status(StatusCode::OK)
                    .header("content-type", "application/json")
                    .header("content-length", payload.len().to_string())
                    .header("x-context-guard", plan.header())
                    .header("x-deeplane-key", label)
                    .body(Body::from(payload))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            }
        }
    }
}

pub async fn count_tokens(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let request = match MessagesRequest::parse(&body) {
        Ok(request) => request,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(openai::anthropic_error_body(
                    &format!("request body is not valid JSON: {err}"),
                    "invalid_request_error",
                )),
            )
                .into_response()
        }
    };
    // Convert first so tool schemas and tool results are counted the way the
    // guard will count them, not the way the raw body looks.
    let converted = translate::request_to_openai(&request, "estimate");
    let total = tokens::estimate_messages(state.cfg.guard.estimator, &converted.messages);
    Json(json!({ "input_tokens": total.max(1) })).into_response()
}

// ---------------------------------------------------------------------------
// Native passthrough
// ---------------------------------------------------------------------------
pub async fn passthrough(
    State(state): State<Arc<AppState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(response) = gate(&state, &headers, &uri) {
        return response;
    }
    let path = uri.path().to_string();
    // The native passthrough must not become a back door around the free-only
    // rule: a chat completion naming a paid (or, when the catalog is loaded,
    // unknown) model is refused before anything is forwarded upstream.
    if path.ends_with("chat/completions") && !body.is_empty() {
        if let Ok(value) = serde_json::from_slice::<Value>(&body) {
            if let Some(model) = value.get("model").and_then(Value::as_str) {
                let catalog = state.catalog().await;
                if !catalog.cards.is_empty() {
                    let usable = catalog
                        .by_id(model.trim())
                        .map(|card| card.is_free())
                        .unwrap_or(false);
                    if !usable {
                        return (
                            StatusCode::FORBIDDEN,
                            Json(json!({
                                "error": {
                                    "message": format!("model '{model}' is not a free model served by this gateway"),
                                    "type": "invalid_request_error",
                                    "code": "model_not_free",
                                }
                            })),
                        )
                            .into_response();
                    }
                }
            }
        }
    }
    let key = state.first_key().await;
    let payload = if body.is_empty() {
        None
    } else {
        Some(body.to_vec())
    };
    let result = match method {
        Method::GET => state.lane.get(&path, key.as_ref().map(|k| k.api_key.as_str())).await,
        _ => match payload {
            Some(payload) => {
                state
                    .lane
                    .post(&path, key.as_ref().map(|k| k.api_key.as_str()), payload)
                    .await
            }
            None => state.lane.post(&path, key.as_ref().map(|k| k.api_key.as_str()), Vec::new()).await,
        },
    };
    match result {
        Ok(response) => {
            let status = response.status();
            let content_type = response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/json")
                .to_string();
            let bytes = response.bytes().await.unwrap_or_default();
            let streaming = content_type.starts_with("text/event-stream");
            let mut builder = Response::builder()
                .status(status)
                .header("content-type", content_type);
            if streaming {
                builder = builder.header("cache-control", "no-cache");
            }
            builder
                .body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
        }
        Err(err) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({"error": err.to_string()})),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use crate::config::Config;

    fn catalog() -> Catalog {
        let payload = br#"{"models":[
            {"id":"glm-5.3-flash","premier":false,"theosPerRequest":"0","contextWindow":320000,"maxTokens":131072},
            {"id":"minimax-m3","premier":true,"theosPerRequest":"2"}
        ]}"#;
        Catalog {
            cards: crate::catalog::parse(payload).unwrap(),
            fetched_at: now_secs(),
            error: None,
            source: "test",
        }
    }

    #[test]
    fn a_premier_model_is_never_served_in_this_fork() {
        let cfg = Config::default();
        let catalog = catalog();
        let prefs = crate::prefs::ModelPrefs::default();
        assert!(!catalog.served("minimax-m3", &cfg, &prefs));
        assert!(catalog.served("glm-5.3-flash", &cfg, &prefs));

        // Even an explicit stored preference to enable it changes nothing.
        let mut enabled = crate::prefs::ModelPrefs::default();
        enabled.set("minimax-m3", true);
        assert!(!catalog.served("minimax-m3", &cfg, &enabled));
        assert_eq!(catalog.first_served(&cfg, &enabled).as_deref(), Some("glm-5.3-flash"));
    }

    #[test]
    fn a_disabled_free_model_is_not_served() {
        let cfg = Config::default();
        let catalog = catalog();
        let mut prefs = crate::prefs::ModelPrefs::default();
        prefs.set("glm-5.3-flash", false);
        assert!(!catalog.served("glm-5.3-flash", &cfg, &prefs));
        assert!(catalog.visible_with(&cfg, &prefs).is_empty());
    }

    #[test]
    fn a_client_conversation_header_wins_over_the_content_hash() {
        let mut headers = HeaderMap::new();
        headers.insert("x-conversation-id", HeaderValue::from_static("abc123"));
        let messages = vec![Message::new("user", "hello")];
        let key = conversation_key(&headers, "m", &messages).unwrap();
        assert_eq!(key, "h:abc123");
    }

    #[test]
    fn without_a_header_the_first_user_turn_is_the_anchor() {
        let headers = HeaderMap::new();
        let messages = vec![
            Message::new("system", "sys"),
            Message::new("user", "my project is a rust webserver"),
        ];
        let a = conversation_key(&headers, "m", &messages).unwrap();
        let b = conversation_key(&headers, "m", &messages).unwrap();
        assert_eq!(a, b);
        assert!(a.starts_with("s:"));
        let other = conversation_key(&headers, "m", &[Message::new("user", "different")]).unwrap();
        assert_ne!(a, other);
    }
}
