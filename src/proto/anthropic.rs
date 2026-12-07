//! Anthropic dialect: `/v1/messages` request shape.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessagesRequest {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub messages: Vec<AnthropicMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_sequences: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnthropicMessage {
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: Value,
}

impl MessagesRequest {
    pub fn parse(body: &[u8]) -> crate::Result<Self> {
        Ok(serde_json::from_slice(body)?)
    }

    pub fn wants_stream(&self) -> bool {
        self.stream.unwrap_or(false)
    }

    /// `system` is either a string or an array of text blocks.
    pub fn system_text(&self) -> Option<String> {
        let system = self.system.as_ref()?;
        match system {
            Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
            Value::Array(blocks) => {
                let text: String = blocks
                    .iter()
                    .filter_map(|block| {
                        if block.get("type").and_then(Value::as_str) == Some("text") {
                            block.get("text").and_then(Value::as_str).map(str::to_string)
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.trim().is_empty() {
                    None
                } else {
                    Some(text)
                }
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CountTokensRequest {
    #[serde(default)]
    pub messages: Vec<AnthropicMessage>,
    #[serde(default)]
    pub system: Option<Value>,
    #[serde(default)]
    pub tools: Option<Vec<Value>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_prompt_may_be_a_string_or_blocks() {
        let from_string: MessagesRequest =
            serde_json::from_str(r#"{"system":"be terse","messages":[]}"#).unwrap();
        assert_eq!(from_string.system_text().as_deref(), Some("be terse"));

        let from_blocks: MessagesRequest = serde_json::from_str(
            r#"{"system":[{"type":"text","text":"one"},{"type":"text","text":"two"}],"messages":[]}"#,
        )
        .unwrap();
        assert_eq!(from_blocks.system_text().as_deref(), Some("one\ntwo"));

        let none: MessagesRequest = serde_json::from_str(r#"{"messages":[]}"#).unwrap();
        assert!(none.system_text().is_none());
    }

    #[test]
    fn stream_defaults_to_false_and_is_read_from_the_body() {
        let plain: MessagesRequest = serde_json::from_str(r#"{"messages":[]}"#).unwrap();
        assert!(!plain.wants_stream());
        let streaming: MessagesRequest =
            serde_json::from_str(r#"{"messages":[],"stream":true}"#).unwrap();
        assert!(streaming.wants_stream());
    }

    #[test]
    fn tool_blocks_parse_as_opaque_json_for_the_translator() {
        let request: MessagesRequest = serde_json::from_str(
            r#"{"messages":[
                 {"role":"user","content":"read a.rs"},
                 {"role":"assistant","content":[{"type":"tool_use","id":"tu_1","name":"read","input":{"path":"a.rs"}}]},
                 {"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_1","content":"fn main(){}"}]}
               ],"tools":[{"name":"read","description":"read a file","input_schema":{"type":"object"}}]}"#,
        )
        .unwrap();
        assert_eq!(request.messages.len(), 3);
        assert!(request.tools.is_some());
    }
}
