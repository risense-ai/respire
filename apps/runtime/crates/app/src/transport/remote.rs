//! transport::remote — cloud backup store client (sync protocol)
//!
//! local-first: server = dumb ciphertext store. The client only moves two ways:
//!   push (local → cloud upsert, LWW), pull (cloud → local full, LWW).
//! Search / decrypt are all local; the server does not take part.

use anyhow::{anyhow, bail, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Read as _;
use std::time::Duration;
use ureq::OrAnyStatus;

use super::{FetchReply, MemoryTransport};
use crate::memory::model::StoredMemory;

/// When the server revokes the session (401), switch this machine to read-only — write commands then hit the local gate,
/// the user sees a clear reason, not a silent "local writes work, cloud never accepts" failure.
///
/// Idempotent and conservative: already read-only does not rewrite; a write fail only warns, does not block (401 itself is the main error).
/// Where: a kicked member's profile had no agent.json, so the local gate did not fire (gap measured 2026-09-21).
fn mark_session_revoked_readonly() {
    use crate::service::{off_mode, readonly_mode, write_agent_config_key};
    if readonly_mode() || off_mode() {
        return; // Read-only members already carry the marker.
    }
    if write_agent_config_key("readonly", &json!(true)).is_err() {
        eprintln!("warning: session invalid, but failed to switch local library to read-only \u{2014} run rsrs space use <other> by hand");
    }
}

#[derive(Clone)]
pub struct RemoteConfig {
    /// e.g. http://127.0.0.1:8787
    pub address: String,
    pub token: String,
}

impl std::fmt::Debug for RemoteConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteConfig").finish_non_exhaustive()
    }
}

// Both serde errors and the original I/O sources may quote external input.
fn decode<T: DeserializeOwned>(response: ureq::Response) -> Result<T> {
    // Full pulls can exceed ureq's into_string limit.
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|error| std::io::Error::from(error.kind()))?;
    serde_json::from_slice(&bytes).map_err(|_| anyhow!("invalid remote sync response"))
}

#[derive(Serialize)]
struct PushReq<'a> {
    id: &'a str,
    ciphertext: &'a str,
    nonce: &'a str,
    embedding_enc: &'a str,
    updated_at: &'a str,
    deleted: bool,
}

#[derive(Deserialize)]
struct PushReply {
    replaced: bool,
}

#[derive(Deserialize)]
struct BatchPushReply {
    replaced: Vec<bool>,
}

#[derive(Deserialize)]
struct PullReply {
    blobs: Vec<StoredMemory>,
    #[serde(default)]
    cursor: u64,
    #[serde(default)]
    total: u64,
    #[serde(default)]
    alive: u64,
}

#[derive(Deserialize)]
struct BoolReply {
    deleted: bool,
}

#[derive(Deserialize)]
struct MaxReply {
    max: Option<String>,
}

#[derive(Deserialize)]
struct CountReply {
    count: i64,
}

#[derive(Debug)]
pub struct SyncExpired;

impl std::fmt::Display for SyncExpired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("scoped sync session expired")
    }
}

impl std::error::Error for SyncExpired {}

pub struct RemoteTransport {
    config: RemoteConfig,
    scoped: bool,
    /// Persistent Agent: ureq's top-level helpers build a new agent each time (a fresh TLS handshake per request),
    /// a full push of thousands of rows was ~0.7 rows/s; reusing the connection drops the per-row handshake.
    agent: ureq::Agent,
}

impl RemoteTransport {
    pub fn new(config: RemoteConfig) -> Self {
        // ureq's default read timeout is unlimited. A stalled proxy then pins
        // the caller until something outside kills it. Bound each call instead
        // of the whole multi-page sync: a finished page is already committed.
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .timeout_write(Duration::from_secs(30))
            .build();
        Self {
            config,
            agent,
            scoped: false,
        }
    }

    /// A detached response may outlive its selected account. Only the original
    /// worker can handle expiry after revalidating its publication.
    pub(crate) fn scoped(config: RemoteConfig) -> Self {
        Self {
            scoped: true,
            ..Self::new(config)
        }
    }

    fn base(&self) -> String {
        self.config.address.trim().trim_end_matches('/').to_owned()
    }

    fn request(
        &self,
        req: ureq::Request,
        body: Option<serde_json::Value>,
    ) -> Result<ureq::Response> {
        let req = req.set("Authorization", &format!("Bearer {}", self.config.token));
        let result = match body {
            Some(value) => req.send_json(value),
            None => req.call(),
        };
        // sync_flow retries typed ureq transport failures. Rebuild that variant
        // from the safe category alone: the original chain retains URLs and headers.
        Ok(result.or_any_status().map_err(|error| {
            ureq::Error::from(std::io::Error::other(format!(
                "sync transport failed ({:?})",
                error.kind()
            )))
        })?)
    }

    fn send<T: DeserializeOwned>(
        &self,
        req: ureq::Request,
        body: Option<serde_json::Value>,
    ) -> Result<T> {
        self.reply(self.request(req, body)?)
    }

    fn reply<T: DeserializeOwned>(&self, response: ureq::Response) -> Result<T> {
        match response.status() {
            401 if self.scoped => return Err(SyncExpired.into()),
            401 => {
                mark_session_revoked_readonly();
                bail!("unauthorized: token rejected (session revoked by the server \u{2014} possibly kicked by the space owner; local library is read-only, recall only)")
            }
            code @ 400.. => bail!("remote request failed ({code})"),
            _ => decode(response),
        }
    }
}

impl MemoryTransport for RemoteTransport {
    fn resolve_conflicts(
        &self,
        request: &super::protocol::ResolveRequest,
    ) -> Result<super::protocol::ResolveReply> {
        self.send(
            self.agent
                .post(&format!("{}/v2/conflicts/resolve", self.base())),
            Some(serde_json::to_value(request)?),
        )
    }

    fn fetch_resolutions(
        &self,
        epoch: &str,
        after: i64,
        until: Option<i64>,
    ) -> Result<super::protocol::ResolutionPage> {
        let mut req = self
            .agent
            .get(&format!("{}/v2/conflicts/resolutions", self.base()))
            .query("epoch", epoch)
            .query("after", &after.to_string());
        if let Some(high) = until {
            req = req.query("until", &high.to_string());
        }
        self.send(req, None)
    }

    fn capabilities(&self) -> Result<Option<super::protocol::Capabilities>> {
        let response = self.request(
            self.agent
                .get(&format!("{}/sync/capabilities", self.base())),
            None,
        )?;
        match response.status() {
            404 => Ok(None),
            _ => self.reply(response).map(Some),
        }
    }

    fn push_v2(
        &self,
        request: &super::protocol::PushRequest,
    ) -> Result<super::protocol::PushReply> {
        self.send(
            self.agent.post(&format!("{}/v2/push/batch", self.base())),
            Some(serde_json::to_value(request)?),
        )
    }

    fn pull_v2(
        &self,
        epoch: &str,
        after: i64,
        until: Option<i64>,
        snapshot: bool,
    ) -> Result<super::protocol::Page> {
        let endpoint = if snapshot { "snapshot" } else { "pull" };
        let mut req = self
            .agent
            .get(&format!("{}/v2/{endpoint}", self.base()))
            .query("epoch", epoch)
            .query("after", &after.to_string());
        if let Some(high) = until {
            req = req.query("until", &high.to_string());
        }
        let response = self.request(req, None)?;
        let code = response.status();
        if code >= 400 && code != 401 {
            // Only pull_pages consumes this fixed recovery signal. Never attach
            // the server's free-form diagnostic to a returned error.
            const COMPACTED: &str = "sync history compacted; restart snapshot";
            if response
                .into_string()
                .is_ok_and(|text| text.contains(COMPACTED))
            {
                bail!("remote request failed ({code}): {COMPACTED}");
            }
            bail!("remote request failed ({code})");
        }
        self.reply(response)
    }

    fn put(&self, memory: &StoredMemory) -> Result<bool> {
        let reply: PushReply = self.send(
            self.agent.post(&format!("{}/push", self.base())),
            Some(json!(PushReq {
                id: &memory.id,
                ciphertext: &memory.ciphertext,
                nonce: &memory.nonce,
                embedding_enc: "",
                updated_at: &memory.updated_at,
                deleted: memory.deleted,
            })),
        )?;
        Ok(reply.replaced)
    }

    /// Batch push: one HTTP carries the whole batch (caller already chunks ~100 rows).
    /// If the server is not upgraded (404), fall back to per-row /push — a new CLI can still sync with an old server.
    fn put_batch(&self, memories: &[StoredMemory]) -> Result<Vec<bool>> {
        match self.put_batch_once(memories)? {
            Some(replaced) => Ok(replaced),
            None => memories.iter().map(|memory| self.put(memory)).collect(),
        }
    }

    fn put_batch_once(&self, memories: &[StoredMemory]) -> Result<Option<Vec<bool>>> {
        if memories.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let items: Vec<PushReq<'_>> = memories
            .iter()
            .map(|m| PushReq {
                id: &m.id,
                ciphertext: &m.ciphertext,
                nonce: &m.nonce,
                embedding_enc: "",
                updated_at: &m.updated_at,
                deleted: m.deleted,
            })
            .collect();
        let response = self.request(
            self.agent.post(&format!("{}/push/batch", self.base())),
            Some(json!({ "items": items })),
        )?;
        let reply: BatchPushReply = match response.status() {
            404 => return Ok(None),
            _ => self.reply(response)?,
        };
        if reply.replaced.len() != memories.len() {
            anyhow::bail!(
                "\u{6279}\u{91cf}\u{63a8}\u{9001}\u{54cd}\u{5e94}\u{957f}\u{5ea6}\u{4e0d}\u{7b26}\u{ff1a}\u{53d1} {} \u{56de} {}",
                memories.len(),
                reply.replaced.len()
            );
        }
        Ok(Some(reply.replaced))
    }

    fn all(&self, include_deleted: bool) -> Result<Vec<StoredMemory>> {
        let reply: PullReply = self.send(self.agent.get(&format!("{}/pull", self.base())), None)?;
        Ok(if include_deleted {
            reply.blobs
        } else {
            reply.blobs.into_iter().filter(|b| !b.deleted).collect()
        })
    }

    /// Incremental pull: /pull?since=<cursor> (server arrival order, see server.rs rev). No cursor → full.
    fn fetch_rev(&self, since: Option<u64>) -> Result<FetchReply> {
        let url = match since {
            Some(n) => format!("{}/pull?since={n}", self.base()),
            None => format!("{}/pull", self.base()),
        };
        let reply: PullReply = self.send(self.agent.get(&url), None)?;
        Ok(FetchReply {
            blobs: reply.blobs,
            cursor: reply.cursor,
            total: reply.total,
            alive: reply.alive,
        })
    }

    fn max_updated_at(&self) -> Result<Option<String>> {
        let reply: MaxReply = self.send(ureq::get(&format!("{}/max", self.base())), None)?;
        Ok(reply.max)
    }

    fn forget(&self, id: &str) -> Result<bool> {
        let reply: BoolReply = self.send(
            self.agent.post(&format!("{}/forget", self.base())),
            Some(json!({"id": id})),
        )?;
        Ok(reply.deleted)
    }

    fn count(&self) -> Result<i64> {
        let reply: CountReply =
            self.send(self.agent.get(&format!("{}/count", self.base())), None)?;
        Ok(reply.count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_capabilities_and_batch_report_expiry() -> Result<()> {
        let server = tiny_http::Server::http("127.0.0.1:0").map_err(|e| anyhow!("{e}"))?;
        let remote = RemoteTransport::scoped(RemoteConfig {
            address: format!("http://{}", server.server_addr()),
            token: "synthetic-expiry-387".into(),
        });
        std::thread::scope(|scope| -> Result<()> {
            let peer = scope.spawn(|| -> Result<()> {
                for path in ["/sync/capabilities", "/push/batch"] {
                    let req = server.recv_timeout(Duration::from_secs(5))?.unwrap();
                    assert_eq!(req.url(), path);
                    let response = tiny_http::Response::from_string("private echo");
                    req.respond(response.with_status_code(401))?;
                }
                Ok(())
            });
            let caps = remote.capabilities().unwrap_err();
            let mut tombstone = StoredMemory::new_pending("id".into(), "routing".into());
            tombstone.deleted = true;
            let batch = remote.put_batch(&[tombstone]).unwrap_err();
            peer.join().unwrap()?;
            for error in [caps, batch] {
                assert!(error.is::<SyncExpired>());
                assert!(!format!("{error:#}").contains("private echo"));
            }
            Ok(())
        })
    }
}
