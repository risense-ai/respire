#![cfg(test)]

use super::*;
use crate::memory::{MemoryEngine, MemoryEntry};
use crate::transport::protocol::*;
use std::cell::{Cell, RefCell};

const STAMP: &str = "2026-01-01T00:00:00Z";

fn entry(id: &str) -> Result<MemoryEntry> {
    Ok(serde_json::from_value(serde_json::json!({
        "id":id,"kind":"Context","tags":["one","two"],"title":"wire-title-marker",
        "content":format!("wire-body-marker-{id}"),"user":"author","computer":"host","project":"project",
        "created_at":STAMP,"updated_at":STAMP,"emotion":0.25,"parent_id":"root",
        "importance":"important","memory_contract":1,"summary":"wire-summary-marker",
        "future":{"nested":[null,"wire-extension-marker"]}
    }))?)
}

// A serialized transport fixture, not an old-client interoperability certificate.
struct WirePeer {
    v2: bool,
    inbound: StoredMemory,
    requests: RefCell<Vec<String>>,
    lose_reply: Cell<bool>,
}

impl WirePeer {
    fn capture<T: serde::Serialize>(&self, request: &T) -> Result<()> {
        let wire = serde_json::to_string(request)?;
        for marker in ["wire-title-marker","wire-body-marker","wire-summary-marker","wire-extension-marker"] {
            assert!(!wire.contains(marker));
        }
        self.requests.borrow_mut().push(wire);
        if self.lose_reply.replace(false) { anyhow::bail!("injected lost reply"); }
        Ok(())
    }
}

impl MemoryTransport for WirePeer {
    fn cloud_target(&self) -> Result<Option<(String, String)>> { Ok(None) }
    fn capabilities(&self) -> Result<Option<Capabilities>> {
        Ok(self.v2.then(|| Capabilities { protocols: vec![2], epoch: "e".into(),
            push_items: PUSH_ITEMS, push_bytes: BATCH_BYTES, conflict_resolution: false }))
    }
    fn push_v2(&self, request: &PushRequest) -> Result<PushReply> {
        self.capture(request)?;
        let decoded: PushRequest = serde_json::from_str(self.requests.borrow().last().unwrap())?;
        Ok(PushReply { results: decoded.items.iter().map(|op| Receipt {
            op_id: op.op_id.clone(), status: "applied".into(), stored_rev: 2, head_rev: 2 }).collect() })
    }
    fn pull_v2(&self, _epoch: &str, after: i64, _until: Option<i64>, _snapshot: bool) -> Result<Page> {
        let changes = if after < 1 { vec![Change { rev: 1, status: "applied".into(), op_id: None,
            blob: serde_json::from_str(&serde_json::to_string(&self.inbound)?)? }] } else { vec![] };
        Ok(Page { epoch: "e".into(), until: 1, cursor: 1, has_more: false, changes, total: 1, alive: 1 })
    }
    fn put(&self, _memory: &StoredMemory) -> Result<bool> { anyhow::bail!("batch path required") }
    fn put_batch(&self, memories: &[StoredMemory]) -> Result<Vec<bool>> {
        self.capture(&memories)?;
        Ok(vec![true; memories.len()])
    }
    fn all(&self, _include_deleted: bool) -> Result<Vec<StoredMemory>> {
        Ok(serde_json::from_str(&serde_json::to_string(&vec![self.inbound.clone()])?)?)
    }
    fn max_updated_at(&self) -> Result<Option<String>> { Ok(Some(STAMP.into())) }
    fn forget(&self, _id: &str) -> Result<bool> { anyhow::bail!("unexpected remote delete") }
    fn count(&self) -> Result<i64> { Ok(1) }
}

#[test]
fn production_sync_all_seals_plaintext_for_v1_v2_and_both_envelopes() -> Result<()> {
    for v2 in [false,true] {
        for legacy in [false,true] {
            let root = tempfile::tempdir()?;
            let store = LocalStore::open_plaintext(&root.path().join("local.db"))?;
            store.meta_set("memory_metadata_v1_enabled","1")?;
            store.meta_set("memory_metadata_v1_mode","controlled_writers")?;
            let keys = if legacy { SessionKeys::from_legacy_urk([31;32])? }
                else { SessionKeys::from_urk([31;32])? };
            for i in 0..101 {
                store.put_entry(&entry(&format!("local-{i}"))?,"owner",STAMP,false,None)?;
            }
            let peer = WirePeer { v2, inbound: MemoryEngine::seal_sync_snapshot(&keys,&entry("remote")?,"owner")?,
                requests: RefCell::new(Vec::new()), lose_reply: Cell::new(false) };
            let stats = sync_all(&keys,&store,&peer)?;
            assert_eq!(stats.protocol,if v2 {2} else {1});
            assert_eq!(stats.pushed,101);
            assert_eq!(stats.pending,0);
            assert_eq!(serde_json::to_value(store.entry("remote")?.unwrap().0)?,serde_json::to_value(entry("remote")?)?);
            let mut seen = Vec::new();
            assert_eq!(peer.requests.borrow().len(),2);
            for wire in peer.requests.borrow().iter() {
                assert!(wire.len() <= BATCH_BYTES);
                let blobs: Vec<StoredMemory> = if v2 {
                    serde_json::from_str::<PushRequest>(wire)?.items.into_iter().map(|op|op.blob).collect()
                } else { serde_json::from_str(wire)? };
                for mut blob in blobs {
                    assert_eq!(blob.ciphertext.starts_with("rsrs:v1:"),!legacy);
                    crate::memory::engine::hydrate_local(&keys,&mut blob)?;
                    assert_eq!(serde_json::to_value(MemoryEngine::open(&keys,&blob)?)?,serde_json::to_value(entry(&blob.id)?)?);
                    seen.push(blob.id);
                }
            }
            assert_eq!(seen,(0..101).map(|i|format!("local-{i}")).collect::<Vec<_>>());
        }
    }
    Ok(())
}

#[test]
fn lost_reply_restart_reuses_identical_production_request() -> Result<()> {
    for v2 in [false,true] {
        let root = tempfile::tempdir()?;
        let path = root.path().join("local.db");
        let keys = SessionKeys::from_urk([32;32])?;
        let store = LocalStore::open_plaintext(&path)?;
        store.meta_set("memory_metadata_v1_enabled","1")?;
        store.meta_set("memory_metadata_v1_mode","controlled_writers")?;
        store.put_entry(&entry("local")?,"owner",STAMP,false,None)?;
        let peer = WirePeer { v2, inbound: MemoryEngine::seal_sync_snapshot(&keys,&entry("remote")?,"owner")?,
            requests: RefCell::new(Vec::new()), lose_reply: Cell::new(true) };
        assert!(sync_all(&keys,&store,&peer).unwrap_err().to_string().contains("injected lost reply"));
        assert_eq!(store.sync_counts()?.0,1);
        drop(store);
        let restarted = LocalStore::open_plaintext(&path)?;
        assert_eq!(sync_all(&keys,&restarted,&peer)?.pending,0);
        assert_eq!(peer.requests.borrow().len(),2);
        assert_eq!(peer.requests.borrow()[0],peer.requests.borrow()[1]);
    }
    Ok(())
}

#[test]
fn sync_control_fences_before_send_and_after_reply_without_acknowledging_another_account() -> Result<()> {
    struct Switched { calls: Cell<usize>, switch_after: usize }
    impl SyncControl for Switched {
        fn local<T>(&self, action: impl FnOnce()->Result<T>) -> Result<T> {
            anyhow::ensure!(self.calls.get() < self.switch_after,"account switched");
            action()
        }
        fn remote<T>(&self, action: impl FnOnce()->Result<T>) -> Result<T> {
            anyhow::ensure!(self.calls.get() < self.switch_after,"account switched");
            let result = action();
            self.calls.set(self.calls.get()+1);
            result
        }
    }
    for v2 in [false,true] {
        for switch_after in [2,3] {
            let root = tempfile::tempdir()?;
            let store = LocalStore::open_plaintext(&root.path().join("local.db"))?;
            store.meta_set("memory_metadata_v1_enabled","1")?;
            let keys = SessionKeys::from_urk([33;32])?;
            store.put_entry(&entry("local")?,"owner",STAMP,false,None)?;
            let peer = WirePeer { v2, inbound: MemoryEngine::seal_sync_snapshot(&keys,&entry("remote")?,"owner")?,
                requests: RefCell::new(Vec::new()), lose_reply: Cell::new(false) };
            let control = Switched { calls: Cell::new(0), switch_after };
            assert!(sync_controlled(&keys,&store,&peer,&control,None).unwrap_err().to_string().contains("isolated"));
            assert_eq!(control.calls.get(),0,"metadata isolation must reject before transport");
            store.meta_set("memory_metadata_v1_mode","controlled_writers")?;
            assert!(sync_controlled(&keys,&store,&peer,&control,None).unwrap_err().to_string().contains("account switched"));
            assert_eq!(store.sync_counts()?.0,1);
            assert_eq!(peer.requests.borrow().len(),switch_after-2);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires the digest-pinned published v1.0.21-dev.17 Windows Runtime and Node"]
fn released_old_client_roundtrips_production_plaintext_sync() -> Result<()> {
    let binary=std::env::var("RSRS_TEST_OLD_RUNTIME")?;
    let repository=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let vectors:serde_json::Value=serde_json::from_slice(&std::fs::read(repository.join("test-cases/fixtures/crypto/vault-v1-v4.json"))?)?;
    for v2 in [false,true] {
        for legacy in [false,true] {
            let root=tempfile::tempdir_in(std::env::var("CARGO_TARGET_DIR")?)?;
            let domain=if legacy {"onememory"} else {"rsrs"};
            let vector=vectors["vectors"].as_array().unwrap().iter()
                .find(|v|v["version"]==4 && v["domain"]==domain).unwrap();
            let hex=vector["expected_urk_hex"].as_str().unwrap();
            let mut urk=[0;32];
            for (i,byte) in urk.iter_mut().enumerate() {*byte=u8::from_str_radix(&hex[i*2..i*2+2],16)?;}
            let keys=if legacy {SessionKeys::from_legacy_urk(urk)?} else {SessionKeys::from_urk(urk)?};
            let mut source=entry("11111111-2222-4333-8444-555555555555")?;
            source.metadata=Default::default();
            source.unknown_fields.clear();
            source.parent_id.clear();
            source.project="interop-project-marker".into();
            let mut seed=source.clone();
            seed.id="22222222-2222-4333-8444-555555555555".into();
            source.parent_id=seed.id.clone();
            let store=LocalStore::open_plaintext(&root.path().join("new.db"))?;
            store.put_entry(&source,"owner",STAMP,false,None)?;
            let peer=WirePeer {v2,inbound:MemoryEngine::seal_sync_snapshot(&keys,&seed,"owner")?,
                requests:RefCell::new(Vec::new()),lose_reply:Cell::new(false)};
            sync_all(&keys,&store,&peer)?;
            let sent:serde_json::Value=serde_json::from_str(&peer.requests.borrow()[0])?;
            let blob=if v2 {sent["items"][0]["blob"].clone()} else {sent[0].clone()};
            let input=root.path().join("input.json");
            let output=root.path().join("output.json");
            std::fs::write(&input,serde_json::to_vec(&serde_json::json!({"v2":v2,"legacy":legacy,
                "entry":source,"blob":blob,"parent_blob":peer.inbound}))?)?;
            let result=std::process::Command::new("node").arg(repository.join("test-cases/fixtures/crypto/local-plaintext-old-client.mjs"))
                .arg(&binary).arg(&input).arg(&output).output()?;
            anyhow::ensure!(result.status.success(),"old-client fixture failed: {} {}",String::from_utf8_lossy(&result.stdout),String::from_utf8_lossy(&result.stderr));
            eprint!("{}",String::from_utf8_lossy(&result.stdout));
            let result:serde_json::Value=serde_json::from_slice(&std::fs::read(output)?)?;
            assert_eq!(result["runtime_version"],"1.0.21-dev.17");
            let reverse=WirePeer {v2,inbound:serde_json::from_value(result["blob"].clone())?,
                requests:RefCell::new(Vec::new()),lose_reply:Cell::new(false)};
            let receiving=LocalStore::open_plaintext(&root.path().join("receiving.db"))?;
            sync_all(&keys,&receiving,&reverse)?;
            let restored=receiving.entry(&source.id)?.unwrap().0;
            assert_eq!(restored.content,source.content);
            assert!(restored.parent_id.is_empty());
            assert_eq!(restored.title,source.title);
            assert_eq!(restored.tags,source.tags);
            assert_eq!(restored.project,source.project);
            assert_eq!(restored.user,source.user);
        }
    }
    Ok(())
}
