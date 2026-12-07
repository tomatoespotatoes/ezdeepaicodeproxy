//! Talking to the DeepAI Code lane.
//!
//! Everything account-shaped goes through here: the lane headers the client
//! fingerprints, the catalog fetch, the chat POST and the balance check. Keys
//! are never logged; only labels are.

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Response};

use crate::config::LaneConfig;
use crate::error::{Error, Result};

pub struct Lane {
    client: Client,
    cfg: LaneConfig,
    machine: Option<String>,
}

impl Lane {
    pub fn new(cfg: &LaneConfig, machine: Option<String>) -> Result<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(cfg.connect_timeout_secs.max(1)))
            // A whole-request timeout would kill long reasoning streams; the
            // read timeout catches a stalled socket without capping the answer.
            .read_timeout(Duration::from_secs(cfg.request_timeout_secs.max(1)))
            .pool_idle_timeout(Duration::from_secs(90))
            .user_agent(cfg.user_agent.clone())
            .gzip(true)
            .build()?;
        Ok(Self {
            client,
            cfg: cfg.clone(),
            machine,
        })
    }

    pub fn origin(&self) -> &str {
        &self.cfg.origin
    }

    pub fn lane_version(&self) -> &str {
        &self.cfg.lane_version
    }

    pub fn machine(&self) -> Option<&str> {
        self.machine.as_deref()
    }

    /// The header set the lane expects on every account call.
    pub fn headers(&self, key: Option<&str>) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        insert(&mut headers, "x-deepai-code-theos", &self.cfg.lane_version)?;
        insert(
            &mut headers,
            "x-deepai-code-instance",
            &uuid::Uuid::new_v4().simple().to_string(),
        )?;
        if let Some(key) = key {
            insert(&mut headers, "api-key", key)?;
        }
        if let Some(machine) = &self.machine {
            insert(&mut headers, "x-deepai-code-machine", machine)?;
        }
        Ok(headers)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.cfg.origin, path)
    }

    pub async fn get(&self, path: &str, key: Option<&str>) -> Result<Response> {
        Ok(self
            .client
            .get(self.url(path))
            .headers(self.headers(key)?)
            .send()
            .await?)
    }

    pub async fn post(&self, path: &str, key: Option<&str>, body: Vec<u8>) -> Result<Response> {
        Ok(self
            .client
            .post(self.url(path))
            .headers(self.headers(key)?)
            .body(body)
            .send()
            .await?)
    }

    /// Catalog bytes plus the status they arrived with.
    pub async fn catalog_raw(&self, key: Option<&str>) -> Result<(u16, Vec<u8>)> {
        let response = self.get(&self.cfg.models_path, key).await?;
        let status = response.status().as_u16();
        let body = response.bytes().await?.to_vec();
        Ok((status, body))
    }

    /// Cheapest liveness check: `/theos` answers 200 for a key the lane accepts.
    ///
    /// It is a GET. A POST to the same path answers 405, which reads like a
    /// dead credential in a status pill if you only check for non-200, so the
    /// method is not a detail here.
    pub async fn theos(&self, key: &str) -> Result<(u16, String)> {
        let response = self.get(&self.cfg.theos_path, Some(key)).await?;
        let status = response.status().as_u16();
        let body = response.text().await.unwrap_or_default();
        Ok((status, body))
    }
}

fn insert(headers: &mut HeaderMap, name: &str, value: &str) -> Result<()> {
    let name = HeaderName::from_bytes(name.as_bytes())
        .map_err(|e| Error::other(format!("bad header name {name}: {e}")))?;
    let value = HeaderValue::from_str(value)
        .map_err(|e| Error::other(format!("bad header value for {name}: {e}")))?;
    headers.insert(name, value);
    Ok(())
}

/// How an upstream answer should be classified for key failover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    /// The credential is refused: try another key, park this one.
    Auth,
    /// Daily cap: the key is fine, there is simply no quota left today.
    RateLimited,
    /// Lane-side problem (426, 5xx): another key will not help.
    Lane,
    Other,
}

pub fn classify(status: u16) -> Verdict {
    match status {
        200..=299 => Verdict::Ok,
        401 | 403 => Verdict::Auth,
        429 => Verdict::RateLimited,
        426 => Verdict::Lane,
        500..=599 => Verdict::Lane,
        _ => Verdict::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lane_headers_carry_the_version_and_never_a_bearer() {
        let cfg = LaneConfig::default();
        let lane = Lane::new(&cfg, Some("deadbeef".into())).unwrap();
        let headers = lane.headers(Some("sk-secret")).unwrap();
        assert_eq!(headers["x-deepai-code-theos"], "4");
        assert_eq!(headers["api-key"], "sk-secret");
        assert_eq!(headers["x-deepai-code-machine"], "deadbeef");
        assert!(headers.get("authorization").is_none());
        // a fresh instance id per request, so two calls are not the same client
        let other = lane.headers(Some("sk-secret")).unwrap();
        assert_ne!(
            headers["x-deepai-code-instance"],
            other["x-deepai-code-instance"]
        );
    }

    #[test]
    fn a_key_with_newline_is_refused_rather_than_injected() {
        let cfg = LaneConfig::default();
        let lane = Lane::new(&cfg, None).unwrap();
        assert!(lane.headers(Some("sk-bad\nx-evil: 1")).is_err());
    }

    #[test]
    fn status_classification_matches_the_measured_lane() {
        assert_eq!(classify(200), Verdict::Ok);
        assert_eq!(classify(401), Verdict::Auth);
        assert_eq!(classify(403), Verdict::Auth);
        assert_eq!(classify(429), Verdict::RateLimited);
        // 426 lane_version_unsupported: a newer app is required, not another key
        assert_eq!(classify(426), Verdict::Lane);
        assert_eq!(classify(502), Verdict::Lane);
    }
}
