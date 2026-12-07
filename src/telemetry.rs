//! Live telemetry: a broadcast channel the control room subscribes to.
//!
//! Every request, key change and catalog refresh becomes one event. Nothing is
//! only-in-a-log: if the UI shows it, it came through here.

use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::store::now_secs;

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub seq: u64,
    pub kind: String,
    pub at: i64,
    pub payload: Value,
}

#[derive(Clone)]
pub struct Telemetry {
    tx: broadcast::Sender<Event>,
    seq: std::sync::Arc<AtomicU64>,
}

impl Telemetry {
    pub fn new(capacity: usize) -> Self {
        let (tx, _rx) = broadcast::channel(capacity.max(16));
        Self {
            tx,
            seq: std::sync::Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    pub fn emit(&self, kind: &str, payload: Value) {
        let event = Event {
            seq: self.seq.fetch_add(1, Ordering::Relaxed),
            kind: kind.to_string(),
            at: now_secs(),
            payload,
        };
        // No subscribers is the normal case before the UI connects.
        let _ = self.tx.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn events_are_numbered_and_delivered() {
        let telemetry = Telemetry::new(8);
        let mut rx = telemetry.subscribe();
        telemetry.emit("request", serde_json::json!({"status": 200}));
        telemetry.emit("key", serde_json::json!({"label": "default"}));
        let first = rx.recv().await.unwrap();
        let second = rx.recv().await.unwrap();
        assert_eq!(first.seq, 1);
        assert_eq!(second.seq, 2);
        assert_eq!(first.kind, "request");
        assert_eq!(second.payload["label"], "default");
    }
}
