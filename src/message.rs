//! The wire message type.
//!
//! It is deliberately lossy-free: anything the client sends that this struct
//! does not name is carried in `extra` and serialised back untouched, so an
//! unknown field (a provider extension, `cache_control`, an image part) is
//! never silently dropped on the way to the lane.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::sha256_hex;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Content {
    Text(String),
    Parts(Vec<Value>),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Content>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Message {
    pub fn new(role: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: Some(Content::Text(text.into())),
            ..Default::default()
        }
    }

    pub fn is_tool_result(&self) -> bool {
        self.role == "tool"
    }

    pub fn has_tool_calls(&self) -> bool {
        self.tool_calls
            .as_ref()
            .map(|calls| !calls.is_empty())
            .unwrap_or(false)
    }

    /// Flattened text, used for measuring, fingerprinting and trimming.
    ///
    /// Image parts become a placeholder rather than nothing, because a vision
    /// request's cost is real even when the bytes are not text.
    pub fn text(&self) -> String {
        let mut out = String::new();
        match &self.content {
            Some(Content::Text(text)) => out.push_str(text),
            Some(Content::Parts(parts)) => {
                for part in parts {
                    match part {
                        Value::String(s) => out.push_str(s),
                        Value::Object(map) => {
                            if let Some(Value::String(t)) = map.get("text") {
                                out.push_str(t);
                            } else if let Some(Value::String(t)) = map.get("thinking") {
                                out.push_str(t);
                            } else if let Some(Value::String(t)) = map.get("content") {
                                out.push_str(t);
                            } else if map.get("type").and_then(Value::as_str) == Some("image_url") {
                                out.push_str(" [image] ");
                            }
                        }
                        _ => {}
                    }
                }
            }
            None => {}
        }
        out
    }

    /// Full payload as the lane sees it, including tool call arguments.
    pub fn payload_text(&self) -> String {
        let mut text = self.text();
        if let Some(calls) = &self.tool_calls {
            if let Ok(json) = serde_json::to_string(calls) {
                text.push_str(&json);
            }
        }
        text
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.content = Some(Content::Text(text.into()));
        self
    }

    /// Stable identity for the restore anchor: role plus the opening text.
    ///
    /// Bounded to 256 characters so a reworded system preamble does not stop
    /// a match, while two different turns still separate.
    pub fn fingerprint(&self) -> String {
        let text: String = self.text().chars().take(256).collect();
        sha256_hex(&format!("{}\u{0}{}", self.role, text))[..16].to_string()
    }
}
