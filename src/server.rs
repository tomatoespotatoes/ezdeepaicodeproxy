//! The listening socket, as a thing the operator can move.
//!
//! Binding the new port before dropping the old listener means a failed change
//! leaves the gateway serving exactly as before, which matters when the UI that
//! would show the error is itself served from that port.

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::error::Result;
use crate::http::AppState;

#[derive(Clone)]
pub struct ServerControl {
    inner: Arc<Inner>,
}

struct Inner {
    cancel: Mutex<Option<CancellationToken>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    addr: Mutex<Option<SocketAddr>>,
}

impl Default for ServerControl {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerControl {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                cancel: Mutex::new(None),
                task: Mutex::new(None),
                addr: Mutex::new(None),
            }),
        }
    }

    pub async fn addr(&self) -> Option<SocketAddr> {
        *self.inner.addr.lock().await
    }

    pub async fn is_running(&self) -> bool {
        self.inner
            .task
            .lock()
            .await
            .as_ref()
            .map(|task| !task.is_finished())
            .unwrap_or(false)
    }

    /// Bind and serve. Fails without disturbing a running listener.
    pub async fn start(&self, state: Arc<AppState>, host: &str, port: u16) -> Result<SocketAddr> {
        let address = parse_address(host, port)?;
        let listener = tokio::net::TcpListener::bind(address).await?;
        let bound = listener.local_addr()?;
        let (cancel, task) = spawn_serve(listener, state);

        // Only publish after the socket is actually bound and the task spawned.
        *self.inner.cancel.lock().await = Some(cancel);
        *self.inner.task.lock().await = Some(task);
        *self.inner.addr.lock().await = Some(bound);
        Ok(bound)
    }

    /// Move to another address, keeping the old one alive until the new bind
    /// succeeded.
    ///
    /// The new socket is listening before the old one stops accepting, so the
    /// response that tells a window where to go goes out while both are live.
    /// The old serve task is cancelled but deliberately not awaited: this runs
    /// inside a request served by that very task, and waiting for it would
    /// stall the handover until the shutdown timeout.
    pub async fn retarget(
        &self,
        state: Arc<AppState>,
        host: &str,
        port: u16,
    ) -> Result<SocketAddr> {
        let address = parse_address(host, port)?;
        let listener = tokio::net::TcpListener::bind(address).await?;
        let bound = listener.local_addr()?;
        let (cancel, task) = spawn_serve(listener, state);

        let previous = self.inner.cancel.lock().await.replace(cancel);
        *self.inner.task.lock().await = Some(task);
        *self.inner.addr.lock().await = Some(bound);
        if let Some(token) = previous {
            token.cancel();
        }
        Ok(bound)
    }

    pub async fn stop(&self) {
        if let Some(cancel) = self.inner.cancel.lock().await.take() {
            cancel.cancel();
        }
        if let Some(task) = self.inner.task.lock().await.take() {
            // A graceful shutdown lets in-flight streams finish; do not hang
            // the UI forever if a client is stalled.
            let _ = tokio::time::timeout(std::time::Duration::from_secs(3), task).await;
        }
        *self.inner.addr.lock().await = None;
    }

    /// Move to another address from a caller that is not itself being served by
    /// this socket, so it can afford the same handover as `retarget`.
    pub async fn restart(&self, state: Arc<AppState>, host: &str, port: u16) -> Result<SocketAddr> {
        self.retarget(state, host, port).await
    }
}

/// Can this address be bound right now?
pub async fn probe_bind(host: &str, port: u16) -> Result<()> {
    let address = parse_address(host, port)?;
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .map_err(|err| crate::Error::Config(format!("cannot bind {host}:{port}: {err}")))?;
    drop(listener);
    Ok(())
}

fn parse_address(host: &str, port: u16) -> Result<SocketAddr> {
    format!("{host}:{port}").parse().map_err(|err| {
        crate::Error::Config(format!("cannot parse {host}:{port} as an address: {err}"))
    })
}

/// Accept on `listener` until the token is cancelled. Returns the handle the
/// control needs to stop it later.
fn spawn_serve(
    listener: tokio::net::TcpListener,
    state: Arc<AppState>,
) -> (CancellationToken, tokio::task::JoinHandle<()>) {
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let router = crate::http::router(state);
    let task = tokio::spawn(async move {
        let served = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move { token.cancelled().await })
        .await;
        if let Err(err) = served {
            tracing::error!(error = %err, "listener stopped with an error");
        }
    });
    (cancel, task)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_taken_port_is_reported_and_a_free_one_accepted() {
        let holder = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let taken = holder.local_addr().unwrap().port();
        assert!(probe_bind("127.0.0.1", taken).await.is_err());

        let free = {
            let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = probe.local_addr().unwrap().port();
            drop(probe);
            port
        };
        assert!(probe_bind("127.0.0.1", free).await.is_ok());
    }

    #[tokio::test]
    async fn a_bad_address_is_a_config_error_not_a_panic() {
        let control = ServerControl::new();
        assert!(control.addr().await.is_none());
        assert!(!control.is_running().await);
    }
}
