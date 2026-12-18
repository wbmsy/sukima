//! The sync server's HTTP API (`server/`) and a client for it.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sukima_core::Secret;

use crate::{Result, SyncError};

/// An encrypted record as the server stores it. Only `id`, `kind`,
/// `updated_at`, `deleted` and `device_id` are readable by the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireRecord {
    pub id: String,
    pub kind: String,
    pub updated_at: String,
    pub deleted: bool,
    pub device_id: String,
    /// base64, 24 bytes.
    pub nonce: String,
    /// base64.
    pub ciphertext: String,
}

/// Key derivation settings shared by all devices (set by the first one).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerMeta {
    pub kdf_salt: Option<String>,
    pub kdf: Option<String>,
    pub key_check: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PullPage {
    pub records: Vec<WireRecord>,
    /// Pass as `since` next time.
    pub next: u64,
    pub more: bool,
}

/// Most records the server takes in one push, and returns in one pull.
pub const MAX_PUSH: usize = 200;
pub const MAX_PULL: u32 = 500;

/// What the sync needs from the server. Implemented over HTTP below, and by a
/// fake in tests.
pub trait Remote {
    fn meta(&self) -> Result<ServerMeta>;
    /// Sets the meta if none is set yet; returns what is stored.
    fn init_meta(&self, meta: &ServerMeta) -> Result<ServerMeta>;
    /// Returns how many records the server accepted (newer than its copy).
    fn push(&self, records: &[WireRecord]) -> Result<usize>;
    fn pull(&self, since: u64, limit: u32) -> Result<PullPage>;
}

/// The sync server over HTTPS.
#[derive(Debug)]
pub struct HttpRemote {
    agent: ureq::Agent,
    base: String,
    token: Secret,
}

impl HttpRemote {
    /// `url` must be `https://`, except for a server on this machine
    /// (`http://localhost`, `http://127.0.0.1`), for `wrangler dev`.
    pub fn new(url: &str, token: Secret) -> Result<Self> {
        let base = check_url(url)?;
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Ok(Self {
            agent: ureq::Agent::new_with_config(config),
            base,
            token,
        })
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.token.expose())
    }

    fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T> {
        let resp = self
            .agent
            .get(format!("{}{path}", self.base))
            .header("Authorization", &self.bearer())
            .call()
            .map_err(|e| SyncError::Http(e.to_string()))?;
        read(resp)
    }

    fn post<B: Serialize, T: for<'de> Deserialize<'de>>(&self, path: &str, body: &B) -> Result<T> {
        let body = serde_json::to_string(body).map_err(|e| SyncError::Protocol(e.to_string()))?;
        let resp = self
            .agent
            .post(format!("{}{path}", self.base))
            .header("Authorization", &self.bearer())
            .content_type("application/json")
            .send(body)
            .map_err(|e| SyncError::Http(e.to_string()))?;
        read(resp)
    }
}

/// Normalizes the server URL (no trailing slash) and refuses plain HTTP to
/// anything but this machine: the token must not travel in the clear.
pub fn check_url(url: &str) -> Result<String> {
    let url = url.trim().trim_end_matches('/');
    let bad = || SyncError::BadUrl(url.to_owned());
    let rest = if let Some(rest) = url.strip_prefix("https://") {
        rest
    } else if let Some(rest) = url.strip_prefix("http://") {
        let host = rest.split(['/', ':']).next().unwrap_or_default();
        if !matches!(host, "localhost" | "127.0.0.1") {
            return Err(bad());
        }
        rest
    } else {
        return Err(bad());
    };
    if rest.is_empty() || rest.contains(['?', '#', ' ', '@']) {
        return Err(bad());
    }
    Ok(url.to_owned())
}

fn read<T: for<'de> Deserialize<'de>>(mut resp: ureq::http::Response<ureq::Body>) -> Result<T> {
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| SyncError::Http(e.to_string()))?;
    match status {
        200..=299 => serde_json::from_str(&body).map_err(|e| SyncError::Protocol(e.to_string())),
        401 => Err(SyncError::Unauthorized),
        _ => {
            let message = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_owned))
                .unwrap_or_else(|| body.chars().take(200).collect());
            Err(SyncError::Api { status, message })
        }
    }
}

#[derive(Serialize)]
struct PushBody<'a> {
    records: &'a [WireRecord],
}

#[derive(Deserialize)]
struct PushResult {
    accepted: usize,
}

impl Remote for HttpRemote {
    fn meta(&self) -> Result<ServerMeta> {
        self.get("/v1/meta")
    }

    fn init_meta(&self, meta: &ServerMeta) -> Result<ServerMeta> {
        self.post("/v1/meta", meta)
    }

    fn push(&self, records: &[WireRecord]) -> Result<usize> {
        let result: PushResult = self.post("/v1/push", &PushBody { records })?;
        Ok(result.accepted)
    }

    fn pull(&self, since: u64, limit: u32) -> Result<PullPage> {
        self.get(&format!("/v1/pull?since={since}&limit={limit}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(
            check_url(" https://sync.example.workers.dev/ ").unwrap(),
            "https://sync.example.workers.dev"
        );
        assert_eq!(
            check_url("http://localhost:8787").unwrap(),
            "http://localhost:8787"
        );
        assert_eq!(
            check_url("http://127.0.0.1:8787/").unwrap(),
            "http://127.0.0.1:8787"
        );
        for bad in [
            "",
            "sync.example.com",
            "http://sync.example.com",
            "http://localhost.example.com",
            "ftp://x",
            "https://",
            "https://a?b",
            "https://user@host",
        ] {
            assert!(check_url(bad).is_err(), "{bad:?}");
        }
    }
}
