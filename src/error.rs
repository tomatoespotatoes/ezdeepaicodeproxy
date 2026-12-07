//! Error type shared by the whole crate.

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("config: {0}")]
    Config(String),

    #[error("store: {0}")]
    Store(#[from] rusqlite::Error),

    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    #[error("json: {0}")]
    Json(#[from] serde_json::Error),

    #[error("toml: {0}")]
    Toml(#[from] toml::de::Error),

    #[error("http: {0}")]
    Http(#[from] reqwest::Error),

    /// Upstream answered with a non-2xx status; body is already truncated.
    #[error("upstream {status}: {body}")]
    Upstream { status: u16, body: String },

    #[error("no usable api key for the lane")]
    NoKey,

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn other(msg: impl Into<String>) -> Self {
        Error::Other(msg.into())
    }

    pub fn missing(path: &PathBuf, what: &str) -> Self {
        Error::Config(format!("{what} not found at {}", path.display()))
    }
}

/// Convert a panicked or cancelled blocking task into our error type.
pub fn join_err(err: tokio::task::JoinError) -> Error {
    Error::Other(format!("blocking task failed: {err}"))
}
