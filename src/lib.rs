//! deeplane - an honest gateway and control room for the DeepAI Code lane.
//!
//! The library is split so the parts that can be reasoned about without a
//! network can be tested without one:
//!
//! * [`message`] - the wire message type, lossless for unknown fields
//! * [`tokens`] - BPE estimation with a provider-measured correction
//! * [`guard`] - restore-what-the-client-forgot plus a reachable trim ceiling
//! * [`store`] - SQLite: keys, transcripts, request log, calibration
//! * [`config`] - file + environment, validated up front
//!
//! Everything above is synchronous or store-backed. The network and HTTP
//! surfaces live in [`lane`], [`proto`] and [`http`].

pub mod assets;
pub mod autostart;
pub mod catalog;
pub mod config;
pub mod error;
pub mod guard;
pub mod http;
pub mod keys;
pub mod lane;
pub mod message;
pub mod prefs;
pub mod proto;
pub mod server;
pub mod store;
pub mod telemetry;
#[cfg(feature = "egui-ui")]
pub mod ui;
pub mod tokens;

pub use config::Config;
pub use error::{Error, Result};
pub use message::Message;

/// Version reported by the admin API and the startup banner.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
