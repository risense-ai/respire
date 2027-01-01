use super::*;
use crate::transport::protocol::*;
use std::cell::{Cell, RefCell};

struct WireRemote {
    v2: bool,
    fail: Cell<bool>,
    bodies: RefCell<Vec<String>>,
}

impl MemoryTransport for WireRemote {
    fn capabilities(&self) -> Result<Option<Capabilities>> {
        Ok(self.v2.then(|| Capabilities {
            protocols: vec![2], epoch: "test-epoch".into(), push_items: PUSH_ITEMS,
            push_bytes: BATCH_BYTES, conflict_resolution: false,
        }))
    }

    fn pull_v2(&self, epoch: &str, after: i64, _until: Option<i64>, _snapshot: bool) -> Result<Page> {
        Ok(Page { epoch: epoch.into(), cursor: after, until: after, has_more: false,
            changes: vec![], total: 0, alive: 0 })
    }

    fn push_v2(&self, request: &PushRequest) -> Result<PushReply> {
        self.bodies.borrow_mut().push(serde_json::to_string(request)?);
        if self.fail.replace(false) { anyhow::bail!("injected lost push response"); }
        Ok(PushReply { results: request.items.iter().map(|op| Receipt {
            op_id: op.op_id.clone(), status: "applied".into(), stored_rev: 1, head_rev: 1,
        }).collect() })
    }

    fn put_batch(&self, memories: &[StoredMemory]) -> Result<Vec<bool>> {
        self.bodies.borrow_mut().push(serde_json::to_string(&serde_json::json!({"items": memories}))?);
        if self.fail.replace(false) { anyhow::bail!("injected lost push response"); }
        Ok(vec![true; memories.len()])
    }

    fn put(&self, _memory: &StoredMemory) -> Result<bool> { anyhow::bail!("unexpected individual push") }
    fn all(&self, _deleted: bool) -> Result<Vec<StoredMemory>> { Ok(vec![]) }
    fn max_updated_at(&self) -> Result<Option<String>> { Ok(None) }
    fn forget(&self, _id: &str) -> Result<bool> { anyhow::bail!("unexpected remote forget") }
    fn count(&self) -> Result<i64> { Ok(0) }
}

#[test]
fn plaintext_v1_v2_sync_seals_before_push_and_retries_identical_bytes() -> Result<()> {
    for v2 in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("local.db");
        let store = LocalStore::open(&path)?;
        let local_keys = SessionKeys::local_only();
        let secret = "private offline payload never on wire";
        let memory = MemoryEngine::seal(&local_keys, &HashingEmbedder::default(),
            &entry("offline", secret), "u")?;
        assert!(memory.ciphertext.is_empty());
        store.put(&memory)?;
        let remote = WireRemote { v2, fail: Cell::new(true), bodies: RefCell::new(vec![]) };
        assert!(sync_all(&local_keys, &store, &remote).is_err());
        assert!(remote.bodies.borrow().is_empty(), "keyless sync must fail before push");
        let keys = SessionKeys::from_urk([26; 32])?;
        assert!(sync_all(&keys, &store, &remote).is_err());
        let saved = serde_json::to_vec(&store.outgoing()?)?;
        drop(store);
        let store = LocalStore::open(&path)?;
        assert_eq!(serde_json::to_vec(&store.outgoing()?)?, saved);
        let stats = sync_all(&keys, &store, &remote)?;
        assert_eq!(stats.pushed, 1);
        assert_eq!(stats.pending, 0);
        assert!(store.all_dirty()?.is_empty());
        let bodies = remote.bodies.borrow();
        assert_eq!(bodies.len(), 2);
        assert_eq!(bodies[0], bodies[1]);
        for body in bodies.iter() {
            for field in [secret, "payload_json", "source_token", "local_plain", "title", "content"] {
                assert!(!body.contains(field), "plaintext field leaked: {field}");
            }
            let json: serde_json::Value = serde_json::from_str(body)?;
            let blob = if v2 { &json["items"][0]["blob"] } else { &json["items"][0] };
            let blob: StoredMemory = serde_json::from_value(blob.clone())?;
            assert!(!blob.ciphertext.is_empty());
            assert!(!blob.nonce.is_empty());
            assert_eq!(MemoryEngine::open(&keys, &blob)?.content, secret);
        }
    }
    Ok(())
}
