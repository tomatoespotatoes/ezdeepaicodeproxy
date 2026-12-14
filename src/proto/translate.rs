//! Anthropic <-> OpenAI translation.
//!
//! The old proxy flattened content blocks to text and dropped `tool_use` and
//! `tool_result` entirely, which silently breaks every agent that uses tools:
//! Claude Code asks for a file read, the tool call vanishes, and the model
//! answers as if it had already looked. Here tool blocks become real OpenAI
//! tool calls and tool results, in both directions, including streaming.

use serde_json::{json, Map, Value};

use crate::message::{Content, Message};
use crate::proto::anthropic::{AnthropicMessage, MessagesRequest};
use crate::proto::openai::ChatRequest;

/// Convert an Anthropic request into the OpenAI body the lane accepts.
pub fn request_to_openai(request: &MessagesRequest, fallback_model: &str) -> ChatRequest {
    let mut messages: Vec<Message> = Vec::new();

    if let Some(system) = request.system_text() {
        messages.push(Message::new("system", system));
    }
    for message in &request.messages {
        messages.extend(convert_message(message));
    }

    let mut extra = Map::new();
    if let Some(temperature) = request.temperature {
        extra.insert("temperature".into(), json!(temperature));
    }
    if let Some(top_p) = request.top_p {
        extra.insert("top_p".into(), json!(top_p));
    }
    if let Some(stop) = &request.stop_sequences {
        if !stop.is_empty() {
            extra.insert("stop".into(), json!(stop));
        }
    }
    if let Some(tools) = &request.tools {
        let converted = tools_to_openai(tools);
        if !converted.is_empty() {
            extra.insert("tools".into(), Value::Array(converted));
            if let Some(choice) = &request.tool_choice {
                extra.insert("tool_choice".into(), tool_choice_to_openai(choice));
            }
        }
    }
    // Pass through provider extensions this build does not interpret, except
    // the ones already mapped above.
    for (key, value) in &request.extra {
        if matches!(
            key.as_str(),
            "model" | "messages" | "system" | "max_tokens" | "stream" | "temperature"
                | "top_p" | "stop_sequences" | "tools" | "tool_choice"
        ) {
            continue;
        }
        extra.entry(key.clone()).or_insert_with(|| value.clone());
    }
    // Anthropic's `thinking: {type: "enabled", budget_tokens: N}` (or
    // "adaptive") has no OpenAI name; the lane reads `reasoning_effort`.
    // Derive it when the client did not already send one. The original
    // `thinking` object still passes through in `extra` above.
    if !extra.contains_key("reasoning_effort") {
        if let Some(thinking) = extra.get("thinking") {
            let effort = match thinking.get("type").and_then(Value::as_str) {
                Some("enabled") => {
                    let budget = thinking.get("budget_tokens").and_then(Value::as_i64).unwrap_or(0);
                    if budget > 8192 {
                        "high"
                    } else if budget > 2048 {
                        "medium"
                    } else {
                        "low"
                    }
                }
                Some("adaptive") => "high",
                _ => "",
            };
            if !effort.is_empty() {
                extra.insert("reasoning_effort".into(), json!(effort));
            }
        }
    }

    ChatRequest {
        model: Some(
            request
                .model
                .clone()
                .unwrap_or_else(|| fallback_model.to_string()),
        ),
        messages,
        stream: request.wants_stream(),
        max_tokens: request.max_tokens,
        extra,
    }
}

/// One Anthropic turn may become several OpenAI turns: tool results are their
/// own `role: tool` messages, and they must come before the user's text.
fn convert_message(message: &AnthropicMessage) -> Vec<Message> {
    match (&message.role[..], &message.content) {
        ("user", Value::String(text)) => vec![Message::new("user", text.clone())],
        ("assistant", Value::String(text)) => vec![Message::new("assistant", text.clone())],
        ("system", Value::String(text)) => vec![Message::new("system", text.clone())],
        (role, Value::Array(blocks)) if role == "user" => convert_user_blocks(blocks),
        (role, Value::Array(blocks)) if role == "assistant" => convert_assistant_blocks(blocks),
        (role, other) => vec![Message::new(role, other.to_string())],
    }
}

fn convert_user_blocks(blocks: &[Value]) -> Vec<Message> {
    let mut tool_messages = Vec::new();
    let mut parts: Vec<Value> = Vec::new();

    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("tool_result") => {
                let call_id = block
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let content = block.get("content").map(flatten_text).unwrap_or_default();
                let mut message = Message::new("tool", content);
                message.tool_call_id = Some(call_id);
                tool_messages.push(message);
            }
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    parts.push(json!({"type": "text", "text": text}));
                }
            }
            Some("image") => {
                if let Some(url) = image_to_data_url(block) {
                    parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                }
            }
            Some("document") => {
                // Anthropic documents have no OpenAI equivalent; the readable
                // text inside them survives as text.
                if let Some(text) = block.pointer("/source/data").and_then(Value::as_str) {
                    parts.push(json!({"type": "text", "text": text}));
                }
            }
            _ => {}
        }
    }

    let mut out = tool_messages;
    if !parts.is_empty() {
        out.push(message_from_parts("user", parts));
    }
    out
}

fn convert_assistant_blocks(blocks: &[Value]) -> Vec<Message> {
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    let mut reasoning = String::new();

    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(part) = block.get("text").and_then(Value::as_str) {
                    text.push_str(part);
                }
            }
            // Thinking blocks become reasoning_content on the OpenAI turn:
            // lanes that require reasoning replay (the desktop marks several
            // models `requiresReasoningContentOnAssistantMessages`) lose the
            // thread without it, and the text itself is the model's own.
            // Redacted thinking is encrypted blobs, not text — dropped.
            Some("thinking") => {
                if let Some(part) = block.get("thinking").and_then(Value::as_str) {
                    reasoning.push_str(part);
                }
            }
            Some("tool_use") => {
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("call_0")
                    .to_string();
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
                tool_calls.push(json!({
                    "id": id,
                    "type": "function",
                    "function": {
                        "name": name,
                        "arguments": serde_json::to_string(&input).unwrap_or_else(|_| "{}".into()),
                    }
                }));
            }
            Some("redacted_thinking") => {}
            _ => {}
        }
    }

    if text.is_empty() && tool_calls.is_empty() && reasoning.is_empty() {
        return Vec::new();
    }
    let mut message = Message::new("assistant", text);
    if !tool_calls.is_empty() {
        message.tool_calls = Some(tool_calls);
    }
    if !reasoning.is_empty() {
        message
            .extra
            .insert("reasoning_content".into(), Value::String(reasoning));
    }
    vec![message]
}

fn message_from_parts(role: &str, parts: Vec<Value>) -> Message {
    let all_text = parts
        .iter()
        .all(|part| part.get("type").and_then(Value::as_str) == Some("text"));
    if all_text {
        let text = parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        Message::new(role, text)
    } else {
        Message {
            role: role.to_string(),
            content: Some(Content::Parts(parts)),
            ..Default::default()
        }
    }
}

fn flatten_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|block| match block {
                Value::String(text) => text.clone(),
                other => other
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| other.to_string()),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.to_string(),
    }
}

fn image_to_data_url(block: &Value) -> Option<String> {
    let source = block.get("source")?;
    match source.get("type").and_then(Value::as_str) {
        Some("base64") => {
            let media = source
                .get("media_type")
                .and_then(Value::as_str)
                .unwrap_or("image/png");
            let data = source.get("data").and_then(Value::as_str)?;
            Some(format!("data:{media};base64,{data}"))
        }
        Some("url") => source
            .get("url")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

pub fn tools_to_openai(tools: &[Value]) -> Vec<Value> {
    tools
        .iter()
        .filter_map(|tool| {
            let name = tool.get("name").and_then(Value::as_str)?;
            let mut function = Map::new();
            function.insert("name".into(), Value::String(name.to_string()));
            if let Some(description) = tool.get("description").and_then(Value::as_str) {
                function.insert(
                    "description".into(),
                    Value::String(description.to_string()),
                );
            }
            let schema = tool
                .get("input_schema")
                .cloned()
                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
            function.insert("parameters".into(), schema);
            Some(json!({"type": "function", "function": Value::Object(function)}))
        })
        .collect()
}

pub fn tool_choice_to_openai(choice: &Value) -> Value {
    let kind = choice.get("type").and_then(Value::as_str).unwrap_or("auto");
    match kind {
        "any" => json!("required"),
        "none" => json!("none"),
        "tool" => {
            let name = choice
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            json!({"type": "function", "function": {"name": name}})
        }
        _ => json!("auto"),
    }
}

/// OpenAI completion -> Anthropic message.
pub fn response_to_anthropic(body: &Value, model: &str) -> Value {
    let choice = body
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let message = choice.get("message").cloned().unwrap_or_else(|| json!({}));

    let content = message.get("content").and_then(Value::as_str).unwrap_or("");
    let reasoning = message
        .get("reasoning_content")
        .or_else(|| message.get("reasoning"))
        .and_then(Value::as_str)
        .unwrap_or("");

    let mut blocks: Vec<Value> = Vec::new();
    if !reasoning.is_empty() {
        // Proper thinking block, first — the way Anthropic itself returns
        // reasoning — instead of dropping it whenever visible text exists.
        // No signature is invented: a made-up one would fail verification
        // anywhere it was checked, and this proxy converts thinking back
        // to reasoning_content text on the way out (see above).
        blocks.push(json!({"type": "thinking", "thinking": reasoning}));
    }
    if !content.is_empty() {
        blocks.push(json!({"type": "text", "text": content}));
    }
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("call_0")
                .to_string();
            let function = call.get("function").cloned().unwrap_or_else(|| json!({}));
            let name = function
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let arguments = function
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or("{}");
            let input: Value = serde_json::from_str(arguments).unwrap_or_else(|_| {
                json!({ "__unparsed_arguments": arguments })
            });
            blocks.push(json!({
                "type": "tool_use",
                "id": id,
                "name": name,
                "input": input,
            }));
        }
    }
    // A thinking-only answer still needs a text block for clients that
    // render `content` by type and would otherwise show an empty turn.
    if !blocks
        .iter()
        .any(|b| matches!(b.get("type").and_then(Value::as_str), Some("text") | Some("tool_use")))
    {
        blocks.push(json!({"type": "text", "text": ""}));
    }

    let finish = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .unwrap_or("stop");
    let stop_reason = match finish {
        "length" => "max_tokens",
        "tool_calls" | "function_call" => "tool_use",
        "content_filter" => "end_turn",
        _ => {
            if blocks
                .iter()
                .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
            {
                "tool_use"
            } else {
                "end_turn"
            }
        }
    };

    let usage = body.get("usage").cloned().unwrap_or_else(|| json!({}));
    json!({
        "id": body.get("id").and_then(Value::as_str).map(str::to_string)
            .unwrap_or_else(|| format!("msg_{}", uuid::Uuid::new_v4().simple())),
        "type": "message",
        "role": "assistant",
        "model": body.get("model").and_then(Value::as_str).unwrap_or(model),
        "content": blocks,
        "stop_reason": stop_reason,
        "stop_sequence": Value::Null,
        "usage": {
            "input_tokens": usage.get("prompt_tokens").and_then(Value::as_i64).unwrap_or(0),
            "output_tokens": usage.get("completion_tokens").and_then(Value::as_i64).unwrap_or(0),
        }
    })
}

/// Translates a live OpenAI SSE stream into Anthropic events.
///
/// Event order matters to Anthropic clients: `message_start`, then block
/// start/delta pairs, then `content_block_stop` for every open block, then
/// `message_delta`, then `message_stop`. Anything else and the client hangs
/// waiting for a block that never closes.
pub struct AnthropicStream {
    model: String,
    message_id: String,
    next_index: usize,
    thinking_open: bool,
    thinking_index: usize,
    text_open: bool,
    text_index: usize,
    tool_open: Option<usize>,
    pending_tool: Option<(String, String, String)>,
    stop_reason: Option<String>,
    output_tokens: Option<i64>,
    input_tokens: Option<i64>,
    started: bool,
    finished: bool,
}

type Event = (String, String);

impl AnthropicStream {
    pub fn new(model: &str) -> Self {
        Self {
            model: model.to_string(),
            message_id: format!("msg_{}", uuid::Uuid::new_v4().simple()),
            next_index: 0,
            thinking_open: false,
            thinking_index: 0,
            text_open: false,
            text_index: 0,
            tool_open: None,
            pending_tool: None,
            stop_reason: None,
            output_tokens: None,
            input_tokens: None,
            started: false,
            finished: false,
        }
    }

    fn event(name: &str, payload: Value) -> Event {
        (name.to_string(), payload.to_string())
    }

    pub fn start(&mut self) -> Vec<Event> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        vec![Self::event(
            "message_start",
            json!({
                "type": "message_start",
                "message": {
                    "id": self.message_id,
                    "type": "message",
                    "role": "assistant",
                    "content": [],
                    "model": self.model,
                    "stop_reason": Value::Null,
                    "stop_sequence": Value::Null,
                    "usage": {"input_tokens": 0, "output_tokens": 0},
                }
            }),
        )]
    }

    fn open_thinking_block(&mut self, out: &mut Vec<Event>) {
        if self.thinking_open {
            return;
        }
        // Thinking precedes text/tool blocks; opening it ends any text.
        self.close_text_block(out);
        let index = self.next_index;
        self.next_index += 1;
        self.thinking_index = index;
        self.thinking_open = true;
        out.push(Self::event(
            "content_block_start",
            json!({
                "type": "content_block_start",
                "index": index,
                "content_block": {"type": "thinking", "thinking": ""},
            }),
        ));
    }

    fn close_thinking_block(&mut self, out: &mut Vec<Event>) {
        if !self.thinking_open {
            return;
        }
        self.thinking_open = false;
        out.push(Self::event(
            "content_block_stop",
            json!({"type": "content_block_stop", "index": self.thinking_index}),
        ));
    }

    fn open_text_block(&mut self, out: &mut Vec<Event>) {
        if self.text_open {
            return;
        }
        self.close_thinking_block(out);
        let index = self.next_index;
        self.next_index += 1;
        self.text_index = index;
        self.text_open = true;
        out.push(Self::event(
            "content_block_start",
            json!({
                "type": "content_block_start",
                "index": index,
                "content_block": {"type": "text", "text": ""},
            }),
        ));
    }

    fn close_text_block(&mut self, out: &mut Vec<Event>) {
        if !self.text_open {
            return;
        }
        self.text_open = false;
        out.push(Self::event(
            "content_block_stop",
            json!({"type": "content_block_stop", "index": self.text_index}),
        ));
    }

    fn close_tool_block(&mut self, out: &mut Vec<Event>) {
        if let Some(index) = self.tool_open.take() {
            out.push(Self::event(
                "content_block_stop",
                json!({"type": "content_block_stop", "index": index}),
            ));
        }
    }

    fn open_tool_block(&mut self, out: &mut Vec<Event>, id: &str, name: &str, buffered: &str) {
        self.close_thinking_block(out);
        self.close_text_block(out);
        self.close_tool_block(out);
        let index = self.next_index;
        self.next_index += 1;
        self.tool_open = Some(index);
        out.push(Self::event(
            "content_block_start",
            json!({
                "type": "content_block_start",
                "index": index,
                "content_block": {
                    "type": "tool_use",
                    "id": if id.is_empty() { "call_0" } else { id },
                    "name": name,
                    "input": {},
                },
            }),
        ));
        if !buffered.is_empty() {
            out.push(Self::event(
                "content_block_delta",
                json!({
                    "type": "content_block_delta",
                    "index": index,
                    "delta": {"type": "input_json_delta", "partial_json": buffered},
                }),
            ));
        }
    }

    pub fn observe(&mut self, payload: &str) -> Vec<Event> {
        let mut out = Vec::new();
        if !self.started {
            out.extend(self.start());
        }
        let payload = payload.trim();
        if payload.is_empty() {
            return out;
        }
        if payload == "[DONE]" {
            out.extend(self.finish());
            return out;
        }
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            return out;
        };

        if let Some(usage) = value.get("usage").filter(|u| u.is_object()) {
            self.input_tokens = usage.get("prompt_tokens").and_then(Value::as_i64);
            self.output_tokens = usage.get("completion_tokens").and_then(Value::as_i64);
        }

        let Some(choices) = value.get("choices").and_then(Value::as_array) else {
            return out;
        };
        for choice in choices {
            if let Some(delta) = choice.get("delta") {
                // Reasoning arrives as reasoning_content (DeepAI/OpenAI
                // lanes), reasoning, or thinking depending on the model.
                // Surface it as an Anthropic thinking block instead of
                // dropping it — that dropping is why Anthropic clients
                // used to see no thinking at all from this proxy.
                let reasoning_text = delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("reasoning"))
                    .or_else(|| delta.get("thinking"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !reasoning_text.is_empty() {
                    self.open_thinking_block(&mut out);
                    out.push(Self::event(
                        "content_block_delta",
                        json!({
                            "type": "content_block_delta",
                            "index": self.thinking_index,
                            "delta": {"type": "thinking_delta", "thinking": reasoning_text},
                        }),
                    ));
                }
                if let Some(text) = delta.get("content").and_then(Value::as_str) {
                    if !text.is_empty() {
                        self.open_text_block(&mut out);
                        out.push(Self::event(
                            "content_block_delta",
                            json!({
                                "type": "content_block_delta",
                                "index": self.text_index,
                                "delta": {"type": "text_delta", "text": text},
                            }),
                        ));
                    }
                }
                if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                    for call in calls {
                        self.absorb_tool_call(&mut out, call);
                    }
                }
            }
            if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                self.stop_reason = Some(map_stop_reason(reason).to_string());
            }
        }
        out
    }

    fn absorb_tool_call(&mut self, out: &mut Vec<Event>, call: &Value) {
        let id = call
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let function = call.get("function").cloned().unwrap_or_else(|| json!({}));
        let name = function
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let args = function
            .get("arguments")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();

        match self.pending_tool.take() {
            // A tool block is already open: stream the arguments straight in.
            None if self.tool_open.is_some() => {
                if let Some(index) = self.tool_open {
                    if !args.is_empty() {
                        out.push(Self::event(
                            "content_block_delta",
                            json!({
                                "type": "content_block_delta",
                                "index": index,
                                "delta": {"type": "input_json_delta", "partial_json": args},
                            }),
                        ));
                    }
                }
            }
            // Nothing open yet: wait for a name before advertising the block,
            // but keep the arguments that already arrived.
            pending => {
                let (mut pid, mut pname, mut pargs) = pending.unwrap_or_default();
                if !id.is_empty() {
                    pid = id;
                }
                if !name.is_empty() {
                    pname = name;
                }
                pargs.push_str(&args);
                if pname.is_empty() {
                    self.pending_tool = Some((pid, pname, pargs.clone()));
                    return;
                }
                self.open_tool_block(out, &pid, &pname, &pargs);
            }
        }
    }

    pub fn finish(&mut self) -> Vec<Event> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let mut out = Vec::new();
        if !self.started {
            out.extend(self.start());
        }
        self.close_thinking_block(&mut out);
        self.close_text_block(&mut out);
        self.close_tool_block(&mut out);

        let stop_reason = self.stop_reason.clone().unwrap_or_else(|| {
            if self.tool_open.is_some() {
                "tool_use".to_string()
            } else {
                "end_turn".to_string()
            }
        });
        out.push(Self::event(
            "message_delta",
            json!({
                "type": "message_delta",
                "delta": {"stop_reason": stop_reason, "stop_sequence": Value::Null},
                "usage": {
                    "input_tokens": self.input_tokens.unwrap_or(0),
                    "output_tokens": self.output_tokens.unwrap_or(0),
                },
            }),
        ));
        out.push(Self::event("message_stop", json!({"type": "message_stop"})));
        out
    }
}

fn map_stop_reason(reason: &str) -> &'static str {
    match reason {
        "length" => "max_tokens",
        "tool_calls" | "function_call" => "tool_use",
        _ => "end_turn",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> MessagesRequest {
        serde_json::from_str(body).unwrap()
    }

    #[test]
    fn tools_become_openai_function_schemas() {
        let tools = vec![json!({
            "name": "read",
            "description": "read a file",
            "input_schema": {"type": "object", "properties": {"path": {"type": "string"}}}
        })];
        let converted = tools_to_openai(&tools);
        assert_eq!(converted[0]["type"], "function");
        assert_eq!(converted[0]["function"]["name"], "read");
        assert_eq!(
            converted[0]["function"]["parameters"]["properties"]["path"]["type"],
            "string"
        );
    }

    #[test]
    fn tool_choice_shapes_line_up() {
        assert_eq!(tool_choice_to_openai(&json!({"type": "auto"})), json!("auto"));
        assert_eq!(tool_choice_to_openai(&json!({"type": "any"})), json!("required"));
        assert_eq!(
            tool_choice_to_openai(&json!({"type": "tool", "name": "read"})),
            json!({"type": "function", "function": {"name": "read"}})
        );
    }

    #[test]
    fn a_tool_exchange_round_trips_instead_of_vanishing() {
        let request = parse(
            r#"{
                "model": "glm-5.3-flash",
                "max_tokens": 1024,
                "system": "You are a coding agent.",
                "tools": [{"name": "read", "description": "read", "input_schema": {"type": "object"}}],
                "messages": [
                    {"role": "user", "content": "read main.rs"},
                    {"role": "assistant", "content": [
                        {"type": "text", "text": "Reading it now."},
                        {"type": "tool_use", "id": "tu_1", "name": "read", "input": {"path": "main.rs"}}
                    ]},
                    {"role": "user", "content": [
                        {"type": "tool_result", "tool_use_id": "tu_1", "content": "fn main() {}"},
                        {"type": "text", "text": "now summarise"}
                    ]}
                ]
            }"#,
        );
        let converted = request_to_openai(&request, "fallback");
        let roles: Vec<&str> = converted
            .messages
            .iter()
            .map(|m| m.role.as_str())
            .collect();
        assert_eq!(roles, vec!["system", "user", "assistant", "tool", "user"]);

        let assistant = &converted.messages[2];
        let call = &assistant.tool_calls.as_ref().unwrap()[0];
        assert_eq!(call["id"], "tu_1");
        assert_eq!(call["function"]["name"], "read");
        assert_eq!(call["function"]["arguments"], "{\"path\":\"main.rs\"}");

        let tool = &converted.messages[3];
        assert_eq!(tool.tool_call_id.as_deref(), Some("tu_1"));
        assert_eq!(tool.text(), "fn main() {}");

        assert_eq!(converted.messages[4].text(), "now summarise");
        assert!(converted.extra.contains_key("tools"));
        assert_eq!(converted.max_tokens, Some(1024));
    }

    #[test]
    fn an_image_block_becomes_a_data_url() {
        let request = parse(
            r#"{"messages":[{"role":"user","content":[
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":"AAAA"}},
                {"type":"text","text":"what is this?"}
            ]}]}"#,
        );
        let converted = request_to_openai(&request, "m");
        let parts = match &converted.messages[0].content {
            Some(Content::Parts(parts)) => parts.clone(),
            other => panic!("expected parts, got {other:?}"),
        };
        assert_eq!(parts[0]["type"], "image_url");
        assert_eq!(parts[0]["image_url"]["url"], "data:image/png;base64,AAAA");
        assert_eq!(parts[1]["text"], "what is this?");
    }

    #[test]
    fn a_plain_text_turn_stays_a_string_for_compatibility() {
        let request = parse(
            r#"{"messages":[{"role":"user","content":[{"type":"text","text":"a"},{"type":"text","text":"b"}]}]}"#,
        );
        let converted = request_to_openai(&request, "m");
        assert_eq!(converted.messages[0].text(), "a\nb");
        assert!(matches!(
            converted.messages[0].content,
            Some(Content::Text(_))
        ));
    }

    #[test]
    fn a_completion_with_tool_calls_becomes_tool_use_blocks() {
        let body = json!({
            "id": "chatcmpl-1",
            "model": "glm-5.3-flash",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {"name": "read", "arguments": "{\"path\":\"a.rs\"}"}
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {"prompt_tokens": 12, "completion_tokens": 5}
        });
        let converted = response_to_anthropic(&body, "fallback");
        assert_eq!(converted["stop_reason"], "tool_use");
        assert_eq!(converted["content"][0]["type"], "tool_use");
        assert_eq!(converted["content"][0]["input"]["path"], "a.rs");
        assert_eq!(converted["usage"]["input_tokens"], 12);
    }

    #[test]
    fn unparsable_tool_arguments_are_surfaced_not_dropped() {
        let body = json!({
            "choices": [{
                "message": {"content": "", "tool_calls": [{
                    "id": "c", "type": "function",
                    "function": {"name": "read", "arguments": "{not json"}
                }]},
                "finish_reason": "tool_calls"
            }],
            "usage": {}
        });
        let converted = response_to_anthropic(&body, "m");
        assert_eq!(
            converted["content"][0]["input"]["__unparsed_arguments"],
            "{not json"
        );
    }

    #[test]
    fn reasoning_deltas_become_thinking_blocks_in_streams() {
        let mut stream = AnthropicStream::new("m");
        let mut events = stream.start();
        events.extend(stream.observe("{\"choices\":[{\"delta\":{\"reasoning_content\":\"think \"}}]}"));
        events.extend(stream.observe("{\"choices\":[{\"delta\":{\"reasoning_content\":\"hard\"}}]}"));
        events.extend(stream.observe("{\"choices\":[{\"delta\":{\"content\":\"42\"}}]}"));
        events.extend(stream.observe("{\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}"));
        events.extend(stream.observe("[DONE]"));

        let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "message_start",
                "content_block_start", // thinking
                "content_block_delta", // thinking_delta
                "content_block_delta", // thinking_delta
                "content_block_stop",  // thinking closes when text opens
                "content_block_start", // text
                "content_block_delta", // text_delta
                "content_block_stop",
                "message_delta",
                "message_stop",
            ]
        );
        let thinking_start: Value = serde_json::from_str(&events[1].1).unwrap();
        assert_eq!(thinking_start["content_block"]["type"], "thinking");
        assert_eq!(thinking_start["index"], 0);
        let text_start: Value = serde_json::from_str(&events[5].1).unwrap();
        assert_eq!(text_start["content_block"]["type"], "text");
        assert_eq!(text_start["index"], 1);
    }

    #[test]
    fn a_nonstream_completion_keeps_reasoning_as_a_thinking_block() {
        let body = json!({
            "choices": [{
                "message": {"content": "42", "reasoning_content": "seventeen times twenty-four"},
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 10, "completion_tokens": 4}
        });
        let converted = response_to_anthropic(&body, "m");
        assert_eq!(converted["content"][0]["type"], "thinking");
        assert_eq!(converted["content"][0]["thinking"], "seventeen times twenty-four");
        assert_eq!(converted["content"][1]["type"], "text");
        assert_eq!(converted["content"][1]["text"], "42");
    }

    #[test]
    fn assistant_thinking_history_becomes_reasoning_content() {
        let request = parse(
            r#"{"model":"m","max_tokens":100,"messages":[
                {"role":"assistant","content":[
                    {"type":"thinking","thinking":"figured it out"},
                    {"type":"text","text":"the answer"}]},
                {"role":"user","content":"and why?"}
            ]}"#,
        );
        let converted = request_to_openai(&request, "fallback");
        let assistant = &converted.messages[0];
        assert_eq!(assistant.extra["reasoning_content"], "figured it out");
        assert_eq!(assistant.text(), "the answer");
    }

    #[test]
    fn anthropic_thinking_budget_maps_to_reasoning_effort() {
        let request = parse(
            r#"{"model":"m","max_tokens":100,"thinking":{"type":"enabled","budget_tokens":12000},
                "messages":[{"role":"user","content":"hi"}]}"#,
        );
        let converted = request_to_openai(&request, "fallback");
        assert_eq!(converted.extra["reasoning_effort"], "high");
        // The client's own thinking object still passes through untouched.
        assert_eq!(converted.extra["thinking"]["budget_tokens"], 12000);
    }

    #[test]
    fn streaming_events_open_and_close_every_block() {
        let mut stream = AnthropicStream::new("m");
        let mut events = stream.start();
        events.extend(stream.observe("{\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}"));
        events.extend(stream.observe("{\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}"));
        events.extend(stream.observe("[DONE]"));

        let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "message_start",
                "content_block_start",
                "content_block_delta",
                "content_block_stop",
                "message_delta",
                "message_stop",
            ]
        );
        let delta: Value = serde_json::from_str(&events[4].1).unwrap();
        assert_eq!(delta["type"], "message_delta");
        assert_eq!(delta["delta"]["stop_reason"], "end_turn");
    }

    #[test]
    fn streaming_tool_calls_become_input_json_deltas() {
        let mut stream = AnthropicStream::new("m");
        let mut events = stream.start();
        events.extend(stream.observe(
            "{\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"pa\"}}]}}]}",
        ));
        events.extend(stream.observe(
            "{\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"th\\\":\\\"b.rs\\\"}\"}}]}}]}",
        ));
        events.extend(stream.finish());

        let starts: Vec<Value> = events
            .iter()
            .filter(|(name, _)| name == "content_block_start")
            .map(|(_, payload)| serde_json::from_str(payload).unwrap())
            .collect();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0]["content_block"]["type"], "tool_use");
        assert_eq!(starts[0]["content_block"]["name"], "read");

        let partial: String = events
            .iter()
            .filter(|(name, _)| name == "content_block_delta")
            .map(|(_, payload)| {
                let value: Value = serde_json::from_str(payload).unwrap();
                value["delta"]["partial_json"].as_str().unwrap().to_string()
            })
            .collect();
        assert_eq!(partial, "{\"path\":\"b.rs\"}");

        let last: Value = serde_json::from_str(&events.last().unwrap().1).unwrap();
        assert_eq!(last["type"], "message_stop");
    }
}
