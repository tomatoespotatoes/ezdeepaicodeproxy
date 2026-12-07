//! Server-sent-event parsing.
//!
//! The lane answers with `text/event-stream` even when `stream: false` was
//! requested, so every response path goes through here: the non-streaming
//! route aggregates the events back into one completion, and the Anthropic
//! route translates them as they arrive.

use serde_json::Value;

/// Incremental SSE parser: feed it bytes, get complete `data:` payloads.
#[derive(Default)]
pub struct SseParser {
    buf: Vec<u8>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(chunk);
        let mut payloads = Vec::new();
        while let Some((block_end, drain_to)) = next_block(&self.buf) {
            let block: Vec<u8> = self.buf[..block_end].to_vec();
            self.buf.drain(..drain_to);
            if let Some(payload) = extract_data(&block) {
                payloads.push(payload);
            }
        }
        payloads
    }

    /// Anything left after the stream ends, for lanes that omit the final
    /// blank line.
    pub fn flush(&mut self) -> Vec<String> {
        if self.buf.is_empty() {
            return Vec::new();
        }
        let block = std::mem::take(&mut self.buf);
        extract_data(&block).into_iter().collect()
    }
}

/// Find the end of the next event block: `\n\n` or `\r\n\r\n`.
fn next_block(buf: &[u8]) -> Option<(usize, usize)> {
    let mut index = 0;
    while index + 1 < buf.len() {
        if buf[index] == b'\n' && buf[index + 1] == b'\n' {
            return Some((index, index + 2));
        }
        if index + 3 < buf.len()
            && buf[index] == b'\r'
            && buf[index + 1] == b'\n'
            && buf[index + 2] == b'\r'
            && buf[index + 3] == b'\n'
        {
            return Some((index, index + 4));
        }
        index += 1;
    }
    None
}

fn extract_data(block: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(block);
    let mut data: Vec<&str> = Vec::new();
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(rest) = line.strip_prefix("data:") {
            data.push(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    if data.is_empty() {
        return None;
    }
    Some(data.join("\n"))
}

/// One streaming completion, reassembled.
#[derive(Debug, Default)]
pub struct Completion {
    pub id: Option<String>,
    pub model: Option<String>,
    pub created: Option<i64>,
    pub content: String,
    pub reasoning: String,
    /// tool call index -> accumulated call
    pub tool_calls: Vec<ToolCallDraft>,
    pub finish_reason: Option<String>,
    pub usage: Option<Value>,
    pub saw_done: bool,
}

#[derive(Debug, Default, Clone)]
pub struct ToolCallDraft {
    pub index: usize,
    pub id: String,
    pub name: String,
    pub arguments: String,
}

impl Completion {
    /// Fold one SSE payload in. Returns false when the stream is finished.
    pub fn observe(&mut self, payload: &str) -> bool {
        let payload = payload.trim();
        if payload.is_empty() {
            return true;
        }
        if payload == "[DONE]" {
            self.saw_done = true;
            return false;
        }
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            return true;
        };
        if let Some(id) = value.get("id").and_then(Value::as_str) {
            self.id = Some(id.to_string());
        }
        if let Some(model) = value.get("model").and_then(Value::as_str) {
            self.model = Some(model.to_string());
        }
        if let Some(created) = value.get("created").and_then(Value::as_i64) {
            self.created = Some(created);
        }
        if let Some(usage) = value.get("usage").filter(|u| u.is_object()) {
            self.usage = Some(usage.clone());
        }
        let Some(choices) = value.get("choices").and_then(Value::as_array) else {
            return true;
        };
        for choice in choices {
            let delta = choice.get("delta").or_else(|| choice.get("message"));
            if let Some(delta) = delta {
                if let Some(text) = delta.get("content").and_then(Value::as_str) {
                    self.content.push_str(text);
                }
                for key in ["reasoning_content", "reasoning"] {
                    if let Some(text) = delta.get(key).and_then(Value::as_str) {
                        self.reasoning.push_str(text);
                    }
                }
                if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                    for call in calls {
                        self.absorb_tool_call(call);
                    }
                }
            }
            if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                self.finish_reason = Some(reason.to_string());
            }
        }
        true
    }

    fn absorb_tool_call(&mut self, call: &Value) {
        let index = call
            .get("index")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        if self.tool_calls.len() <= index {
            self.tool_calls.resize(index + 1, ToolCallDraft::default());
            self.tool_calls[index].index = index;
        }
        let slot = &mut self.tool_calls[index];
        if let Some(id) = call.get("id").and_then(Value::as_str) {
            if !id.is_empty() {
                slot.id = id.to_string();
            }
        }
        if let Some(function) = call.get("function") {
            if let Some(name) = function.get("name").and_then(Value::as_str) {
                if !name.is_empty() {
                    slot.name = name.to_string();
                }
            }
            if let Some(args) = function.get("arguments").and_then(Value::as_str) {
                slot.arguments.push_str(args);
            }
        }
    }

    /// Assemble the OpenAI `chat.completion` object.
    ///
    /// A reasoning lane sometimes emits only `reasoning_content`; it is exposed
    /// as content as well so a client that never reads the reasoning field still
    /// receives an answer instead of an empty string.
    pub fn into_completion(self) -> Value {
        let mut message = serde_json::Map::new();
        message.insert("role".into(), Value::String("assistant".into()));
        let content = if self.content.is_empty() {
            self.reasoning.clone()
        } else {
            self.content.clone()
        };
        message.insert("content".into(), Value::String(content));
        if !self.reasoning.is_empty() {
            message.insert("reasoning_content".into(), Value::String(self.reasoning));
        }
        if !self.tool_calls.is_empty() {
            let calls: Vec<Value> = self
                .tool_calls
                .iter()
                .map(|call| {
                    serde_json::json!({
                        "id": if call.id.is_empty() { format!("call_{}", call.index) } else { call.id.clone() },
                        "type": "function",
                        "function": {
                            "name": call.name,
                            "arguments": if call.arguments.is_empty() { "{}" } else { call.arguments.as_str() },
                        }
                    })
                })
                .collect();
            message.insert("tool_calls".into(), Value::Array(calls));
        }
        serde_json::json!({
            "id": self.id.unwrap_or_else(|| format!("chatcmpl-{}", uuid::Uuid::new_v4().simple())),
            "object": "chat.completion",
            "created": self.created.unwrap_or_else(crate::store::now_secs),
            "model": self.model.unwrap_or_default(),
            "choices": [{
                "index": 0,
                "message": Value::Object(message),
                "logprobs": Value::Null,
                "finish_reason": self.finish_reason.unwrap_or_else(|| "stop".into()),
            }],
            "usage": self.usage.unwrap_or_else(|| serde_json::json!({})),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payload_split_across_chunks_is_reassembled() {
        let mut parser = SseParser::new();
        assert!(parser.push(b"data: {\"choices\":[{\"del").is_empty());
        let out = parser.push(b"ta\":{\"content\":\"hi\"}}]}\n\ndata: [DONE]\n\n");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], "{\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}");
        assert_eq!(out[1], "[DONE]");
    }

    #[test]
    fn crlf_event_boundaries_are_understood() {
        let mut parser = SseParser::new();
        let out = parser.push(b"data: {\"a\":1}\r\n\r\n");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0], "{\"a\":1}");
    }

    #[test]
    fn comments_and_event_names_do_not_become_payloads() {
        let mut parser = SseParser::new();
        let out = parser.push(b": keepalive\n\nevent: ping\ndata: {}\n\n");
        assert_eq!(out, vec!["{}".to_string()]);
    }

    #[test]
    fn deltas_accumulate_into_one_completion() {
        let mut completion = Completion::default();
        completion.observe("{\"id\":\"x\",\"model\":\"m\",\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}");
        completion.observe("{\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}");
        completion.observe("{\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}");
        completion.observe("{\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":2}}");
        completion.observe("[DONE]");
        let built = completion.into_completion();
        assert_eq!(built["choices"][0]["message"]["content"], "Hello");
        assert_eq!(built["choices"][0]["finish_reason"], "stop");
        assert_eq!(built["usage"]["prompt_tokens"], 11);
        assert_eq!(built["model"], "m");
    }

    #[test]
    fn tool_call_arguments_are_concatenated_by_index() {
        let mut completion = Completion::default();
        completion.observe(
            "{\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"pa\"}}]}}]}",
        );
        completion.observe(
            "{\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"th\\\":\\\"a.rs\\\"}\"}}]}}]}",
        );
        let built = completion.into_completion();
        let call = &built["choices"][0]["message"]["tool_calls"][0];
        assert_eq!(call["id"], "call_1");
        assert_eq!(call["function"]["name"], "read");
        assert_eq!(call["function"]["arguments"], "{\"path\":\"a.rs\"}");
        assert_eq!(built["choices"][0]["finish_reason"], "stop");
    }

    #[test]
    fn a_reasoning_only_lane_still_returns_text() {
        let mut completion = Completion::default();
        completion.observe("{\"choices\":[{\"delta\":{\"reasoning_content\":\"thinking out loud\"}}]}");
        let built = completion.into_completion();
        assert_eq!(built["choices"][0]["message"]["content"], "thinking out loud");
        assert_eq!(
            built["choices"][0]["message"]["reasoning_content"],
            "thinking out loud"
        );
    }
}
