//! OpenAI dialect: the request envelope and the model list.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::catalog::{Catalog, ModelCard};
use crate::message::Message;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub messages: Vec<Message>,
    #[serde(default)]
    pub stream: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<i64>,
    /// Everything this build does not interpret, forwarded untouched.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ChatRequest {
    pub fn parse(body: &[u8]) -> crate::Result<Self> {
        let request: ChatRequest = serde_json::from_slice(body)?;
        Ok(request.normalized())
    }

    /// Newer clients send `max_completion_tokens` and never `max_tokens`.
    ///
    /// Accepting only one of them means the answer length silently falls back
    /// to the lane's default, which is how a short answer turns into a
    /// `finish_reason: length` mystery.
    pub fn normalized(mut self) -> Self {
        if self.max_tokens.is_none() {
            if let Some(value) = self.extra.remove("max_completion_tokens") {
                self.max_tokens = match &value {
                    Value::Number(n) => n.as_i64(),
                    Value::String(s) => s.parse::<i64>().ok(),
                    _ => None,
                };
            }
        } else {
            self.extra.remove("max_completion_tokens");
        }
        self
    }

    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        if let Some(model) = &self.model {
            map.insert("model".into(), Value::String(model.clone()));
        }
        if let Ok(messages) = serde_json::to_value(&self.messages) {
            map.insert("messages".into(), messages);
        }
        map.insert("stream".into(), Value::Bool(self.stream));
        if let Some(max_tokens) = self.max_tokens {
            map.insert("max_tokens".into(), Value::from(max_tokens));
        }
        for (key, value) in &self.extra {
            map.insert(key.clone(), value.clone());
        }
        Value::Object(map)
    }

    pub fn set_messages(&mut self, messages: Vec<Message>) {
        self.messages = messages;
    }

    pub fn max_tokens_mut(&mut self) -> &mut Option<i64> {
        &mut self.max_tokens
    }
}

pub fn models_response(cards: &[&ModelCard], context_cap: u32, output_cap: u32) -> Value {
    let entries: Vec<Value> = cards
        .iter()
        .map(|card| Catalog::openai_entry(card, context_cap, output_cap))
        .collect();
    serde_json::json!({ "object": "list", "data": entries })
}

pub fn anthropic_models_response(
    cards: &[&ModelCard],
    context_cap: u32,
    output_cap: u32,
) -> Value {
    let entries: Vec<Value> = cards
        .iter()
        .map(|card| Catalog::anthropic_entry(card, context_cap, output_cap))
        .collect();
    serde_json::json!({
        "data": entries,
        "has_more": false,
        "first_id": entries.first().and_then(|e| e.get("id")).cloned().unwrap_or(Value::Null),
        "last_id": entries.last().and_then(|e| e.get("id")).cloned().unwrap_or(Value::Null),
    })
}

pub fn error_body(message: &str, kind: &str, code: &str) -> Value {
    serde_json::json!({
        "error": { "message": message, "type": kind, "param": Value::Null, "code": code }
    })
}

pub fn anthropic_error_body(message: &str, kind: &str) -> Value {
    serde_json::json!({
        "type": "error",
        "error": { "type": kind, "message": message }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_completion_tokens_is_accepted_as_a_synonym() {
        let body = br#"{"model":"m","messages":[{"role":"user","content":"hi"}],"max_completion_tokens":4096}"#;
        let request = ChatRequest::parse(body).unwrap();
        assert_eq!(request.max_tokens, Some(4096));
        let value = request.to_value();
        assert_eq!(value["max_tokens"], 4096);
        assert!(value.get("max_completion_tokens").is_none());
    }

    #[test]
    fn unknown_fields_survive_a_round_trip() {
        let body = br#"{"model":"m","messages":[{"role":"user","content":"hi","cache_control":{"type":"ephemeral"}}],"stream":true,"stream_options":{"include_usage":true},"top_k":5}"#;
        let request = ChatRequest::parse(body).unwrap();
        assert_eq!(request.messages.len(), 1);
        let value = request.to_value();
        assert_eq!(value["stream_options"]["include_usage"], true);
        assert_eq!(value["top_k"], 5);
        // the per-message extension is still there, not silently dropped
        assert_eq!(
            value["messages"][0]["cache_control"]["type"],
            "ephemeral"
        );
    }

    #[test]
    fn a_missing_model_does_not_break_parsing() {
        let body = br#"{"messages":[{"role":"user","content":"hi"}]}"#;
        let request = ChatRequest::parse(body).unwrap();
        assert!(request.model.is_none());
        assert!(!request.stream);
    }
}
