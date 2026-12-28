#![cfg(test)]

//! Single-object loopback fixture. V1 uses timestamps, V2 retains operations.
use super::*;
use respire_app::sync::{sync_controlled, DirectSync, SyncStats};
use respire_app::transport::remote::{RemoteConfig, RemoteTransport};
use std::time::Duration;
use tiny_http::{Request, Response, Server};

#[derive(Default)]
pub struct Peer {
    pub epoch: &'static str,
    pub lose_reply: bool,
    pub events: Vec<Change>,
    pub attempts: Vec<Operation>,
    pub paths: Vec<String>,
    pub duplicate: bool,
    last_page: Value,
    pub interrupt_after: Option<i64>,
    pub receipts: Vec<Receipt>,
    pub batch_bytes: Vec<usize>,
    pub push_items: Option<usize>,
}

impl Peer {
    pub fn v2(epoch: &'static str) -> Self {
        Self {
            epoch,
            ..Self::default()
        }
    }

    pub fn sync(&mut self, db: &LocalStore, keys: &SessionKeys) -> Result<SyncStats> {
        self.run(db, keys, None)
    }

    pub fn run(
        &mut self,
        db: &LocalStore,
        keys: &SessionKeys,
        boundary: Option<i64>,
    ) -> Result<SyncStats> {
        self.controlled(db, keys, boundary, &DirectSync)
    }

    pub fn controlled(
        &mut self,
        db: &LocalStore,
        keys: &SessionKeys,
        boundary: Option<i64>,
        control: &impl respire_app::sync::SyncControl,
    ) -> Result<SyncStats> {
        let server = Server::http("127.0.0.1:0").map_err(|e| anyhow::anyhow!(e))?;
        let remote = RemoteTransport::new(RemoteConfig {
            address: format!("http://{}", server.server_addr()),
            token: uuid::Uuid::new_v4().to_string(),
        });
        self.paths.clear();
        let (done, stop) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let listener = &server;
            let worker = scope.spawn(move || -> Result<()> {
                while matches!(stop.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
                    if let Some(req) = listener.recv_timeout(Duration::from_millis(15))? {
                        self.handle(req)?;
                    }
                }
                Ok(())
            });
            let result = sync_controlled(keys, db, &remote, control, boundary);
            drop(done);
            worker.join().unwrap()?;
            result
        })
    }

    fn head(&self) -> Option<&Change> {
        self.events.iter().rev().find(|c| c.status == "applied")
    }

    fn push(&mut self, op: Operation) -> Receipt {
        self.attempts.push(op.clone());
        if let Some(receipt) = self.receipts.iter().find(|r| r.op_id == op.op_id) {
            let first = self.attempts.iter().find(|a| a.op_id == op.op_id).unwrap();
            assert_eq!(json!(first), json!(op));
            return receipt.clone();
        }
        let head = self.head();
        let base = head.map(|h| h.rev);
        let matches = match &op.parent_op_id {
            Some(parent) => head.and_then(|h| h.op_id.as_ref()) == Some(parent),
            None => op.base_rev == base,
        };
        let rev = self.events.len() as i64 + 1;
        let receipt = Receipt {
            op_id: op.op_id.clone(),
            stored_rev: rev,
            head_rev: if matches { rev } else { base.unwrap() },
            status: if matches { "applied" } else { "conflict_saved" }.into(),
        };
        self.events.push(Change {
            rev,
            blob: op.blob,
            op_id: Some(op.op_id),
            status: receipt.status.clone(),
        });
        self.receipts.push(receipt.clone());
        receipt
    }

    fn page(&mut self, url: &str) -> Value {
        let (route, query) = url.split_once('?').unwrap();
        let args: std::collections::HashMap<_, _> = query
            .split('&')
            .map(|s| s.split_once('=').unwrap())
            .collect();
        assert_eq!(args["epoch"], self.epoch);
        let after: i64 = args["after"].parse().unwrap();
        let until = self.events.len() as i64;
        if let Some(high) = args.get("until") {
            assert_eq!(high.parse::<i64>().unwrap(), until);
        }
        let changes: Vec<_> = if route == "/v2/snapshot" {
            self.head().filter(|h| h.rev > after).into_iter().collect()
        } else if std::mem::take(&mut self.duplicate) {
            assert_eq!(after, until);
            assert_eq!(self.last_page["cursor"], after);
            assert!(self.last_page["changes"].as_array().unwrap().len() > 1);
            return self.last_page.clone();
        } else {
            self.events
                .iter()
                .filter(|c| c.rev > after)
                .take(3)
                .collect()
        };
        let cursor = if route == "/v2/snapshot" {
            until
        } else {
            changes.last().map_or(until, |c| c.rev)
        };
        self.last_page = json!({
            "epoch": self.epoch, "cursor": cursor, "until": until, "has_more": cursor < until,
            "total": usize::from(self.head().is_some()),
            "alive": usize::from(self.head().is_some_and(|h| !h.blob.deleted)),
            "changes": changes
        });
        self.last_page.clone()
    }

    fn handle(&mut self, mut req: Request) -> Result<()> {
        let url = req.url().to_owned();
        self.paths.push(url.clone());
        let path = url.split('?').next().unwrap();
        let body = match path {
            "/sync/capabilities" if self.epoch.is_empty() => {
                return Ok(req.respond(Response::empty(404))?)
            }
            "/sync/capabilities" => {
                json!({"protocols":[2],"epoch":self.epoch,"push_items":self.push_items.unwrap_or(4),"push_bytes":1048576})
            }
            "/pull" => {
                let since = url
                    .strip_prefix("/pull?since=")
                    .unwrap_or("0")
                    .parse::<i64>()?;
                let blobs: Vec<_> = self
                    .head()
                    .filter(|h| h.rev > since)
                    .map(|h| &h.blob)
                    .into_iter()
                    .collect();
                json!({"cursor":self.events.len(),"blobs":blobs})
            }
            "/push/batch" => {
                let batch: Value = serde_json::from_reader(req.as_reader())?;
                let mut replaced = vec![];
                for mut item in batch["items"].as_array().unwrap().clone() {
                    assert!(item.get("op_id").is_none() && item.get("user").is_none());
                    item["user"] = json!("routing");
                    let blob: StoredMemory = serde_json::from_value(item)?;
                    let wins = self
                        .head()
                        .is_none_or(|h| blob.updated_at > h.blob.updated_at);
                    if wins {
                        self.events.push(Change {
                            rev: self.events.len() as i64 + 1,
                            status: "applied".into(),
                            blob,
                            op_id: None,
                        });
                    }
                    replaced.push(wins);
                }
                json!({"replaced":replaced})
            }
            "/v2/pull" | "/v2/snapshot" => {
                if self
                    .interrupt_after
                    .is_some_and(|after| url.split('&').any(|s| s == format!("after={after}")))
                {
                    self.interrupt_after = None;
                    return Ok(req.respond(Response::empty(503))?);
                }
                self.page(&url)
            }
            "/v2/push/batch" => {
                let mut bytes = Vec::new();
                req.as_reader().read_to_end(&mut bytes)?;
                self.batch_bytes.push(bytes.len());
                let batch: PushRequest = serde_json::from_slice(&bytes)?;
                assert_eq!(batch.epoch, self.epoch);
                assert!((1..=self.push_items.unwrap_or(4)).contains(&batch.items.len()));
                let results: Vec<_> = batch.items.into_iter().map(|op| self.push(op)).collect();
                json!({"results":results})
            }
            _ => panic!("unexpected route {url}"),
        };
        if path.ends_with("/push/batch") && std::mem::take(&mut self.lose_reply) {
            // Lose the entire receipt body after the peer commits the request.
            return Ok(req.respond(Response::empty(200))?);
        }
        Ok(req.respond(Response::from_string(body.to_string()))?)
    }
}
