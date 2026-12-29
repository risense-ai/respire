#![cfg(test)]
//! Actual sync-loop regressions with a frozen wire-contract fixture, not server acceptance.
use super::*;
use crate::transport::protocol::*;
use std::cell::{Cell, RefCell};
use std::path::Path;

const STAMP: &str = "2026-09-19T00:00:00.000Z";

fn tomb(id: &str) -> StoredMemory {
    let mut row = StoredMemory::new_pending(id.into(), "u".into());
    row.updated_at = STAMP.into();
    row.deleted = true;
    row
}
fn sealed(keys: &SessionKeys, id: &str) -> Result<StoredMemory> {
    MemoryEngine::seal(keys, &HashingEmbedder::default(), &entry(id, "legitimate offline content"), "u")
}
fn pending(path: &Path) -> Result<Vec<String>> {
    let db = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut query = db.prepare("SELECT json_array(seq,op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,embedding_enc,updated_at,deleted,state)
        FROM sync_outbox WHERE state='pending' ORDER BY seq")?;
    let rows = query.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}
fn affected_head(path: &Path) -> Result<String> {
    let db = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(db.query_row("SELECT json_array(id,user,ciphertext,nonce,embedding_enc,updated_at,deleted,dirty)
        FROM memories WHERE id='affected'", [], |r| r.get(0))?)
}

/// Exercises the frozen fb370b2 V1/V2 shared exact-empty rejection intersection.
/// V1 additionally trims whitespace; this fixture does not claim its full validator.
/// No live service, network, historical binary, or protocol-acceptance claim.
struct WireFixture {
    cloud: LocalStore,
    v2: bool,
    events: RefCell<Vec<Change>>,
    calls: Cell<usize>,
    late: RefCell<Vec<Change>>,
}
impl WireFixture {
    fn new(path: &Path, v2: bool) -> Result<Self> {
        let cloud = LocalStore::open(path)?;
        let deleted = tomb("affected");
        cloud.put_synced(&deleted)?;
        Ok(Self { cloud, v2, calls: Cell::new(0), late: RefCell::new(Vec::new()), events: RefCell::new(vec![Change {
            rev: 1, status: "applied".into(), op_id: None, blob: deleted,
        }]) })
    }
    fn release_late(&self) -> Result<()> {
        for mut change in self.late.borrow_mut().drain(..) {
            if change.status == "applied" { self.cloud.put_synced(&change.blob)?; }
            let mut events = self.events.borrow_mut();
            change.rev = events.len() as i64 + 1;
            events.push(change);
        }
        Ok(())
    }
    fn validate(blob: &StoredMemory) -> Result<()> {
        anyhow::ensure!(!blob.id.trim().is_empty()
            && chrono::DateTime::parse_from_rfc3339(&blob.updated_at).is_ok()
            && (blob.deleted || (!blob.ciphertext.is_empty() && !blob.nonce.is_empty())),
            "invalid operation");
        Ok(())
    }
}
impl MemoryTransport for WireFixture {
    fn capabilities(&self) -> Result<Option<Capabilities>> {
        Ok(self.v2.then(|| Capabilities { protocols: vec![1,2], epoch: "fixture".into(),
            push_items: PUSH_ITEMS, push_bytes: BATCH_BYTES, conflict_resolution: false }))
    }
    fn pull_v2(&self, _: &str, after: i64, until: Option<i64>, _: bool) -> Result<Page> {
        let events = self.events.borrow();
        let high = until.unwrap_or(events.len() as i64);
        Ok(Page { epoch: "fixture".into(), until: high, cursor: high, has_more: false,
            changes: events.iter().filter(|e| e.rev > after && e.rev <= high).cloned().collect(),
            total: self.cloud.all(true)?.len() as u64, alive: self.cloud.count()? as u64 })
    }
    fn push_v2(&self, request: &PushRequest) -> Result<PushReply> {
        for op in &request.items { Self::validate(&op.blob)?; }
        self.calls.set(self.calls.get()+1);
        let mut results = Vec::new();
        for op in &request.items {
            self.cloud.put_synced(&op.blob)?;
            let mut events = self.events.borrow_mut();
            let rev = events.len() as i64 + 1;
            events.push(Change { rev, status: "applied".into(), op_id: Some(op.op_id.clone()), blob: op.blob.clone() });
            results.push(Receipt { op_id: op.op_id.clone(), status: "applied".into(), stored_rev: rev, head_rev: rev });
        }
        self.release_late()?;
        Ok(PushReply { results })
    }
    fn put(&self, row: &StoredMemory) -> Result<bool> { Self::validate(row)?; self.cloud.put_synced(row) }
    fn put_batch(&self, rows: &[StoredMemory]) -> Result<Vec<bool>> {
        for row in rows { Self::validate(row)?; }
        self.calls.set(self.calls.get()+1);
        let result = rows.iter().map(|row| self.cloud.put_synced(row)).collect();
        self.release_late()?;
        result
    }
    fn all(&self, deleted: bool) -> Result<Vec<StoredMemory>> { self.cloud.all(deleted) }
    fn max_updated_at(&self) -> Result<Option<String>> { self.cloud.max_updated_at() }
    fn forget(&self, id: &str) -> Result<bool> { self.cloud.forget(id) }
    fn count(&self) -> Result<i64> { self.cloud.count() }
}

fn mixed_invalid_history(v2: bool) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.db");
        let path = dir.path().join("copy.db");
        let keys = SessionKeys::from_urk([47;32])?;
        {
            let local = LocalStore::open(&source)?;
            let mut invalid = tomb("affected"); invalid.deleted = false;
            local.put(&invalid)?;
            // Keep a valid descendant and a later ambiguous head in the same causal history.
            let mut child = sealed(&keys,"affected")?;
            child.updated_at = "2027-01-01T00:00:00.000Z".into(); local.put(&child)?;
            invalid.updated_at = "2028-01-01T00:00:00.000Z".into(); local.put(&invalid)?;
            // More than a push page of blocked objects must not starve later independent IDs.
            for index in 0..PUSH_ITEMS+1 {
                let mut bad = tomb(&format!("bad-{index}")); bad.deleted = false; local.put(&bad)?;
            }
        }
        let source_bytes = std::fs::read(&source)?;
        std::fs::copy(&source,&path)?;
        let local = LocalStore::open(&path)?;
        let retained = pending(&path)?;
        let head = affected_head(&path)?;
        let valid = sealed(&keys,"independent")?;
        local.put(&valid)?; local.put(&tomb("legal-empty-deletion"))?;
        let remote = WireFixture::new(&dir.path().join("remote.db"),v2)?;
        let error = sync_all(&keys,&local,&remote).unwrap_err();
        // Fail-first: the old selector sends the invalid batch; independent has no receipt.
        let delivered = remote.all(true)?.into_iter().find(|row| row.id=="independent")
            .ok_or_else(|| anyhow!("independent valid write was blocked"))?;
        assert_eq!(MemoryEngine::open(&keys,&delivered)?.content,"legitimate offline content");
        assert!(error.to_string().contains("unresolved"),"{error}");
        assert_eq!(remote.calls.get(),1);
        assert!(remote.all(true)?.iter().find(|row|row.id=="affected").unwrap().deleted);
        assert!(remote.all(true)?.iter().find(|row|row.id=="legal-empty-deletion").unwrap().deleted);
        assert_eq!(pending(&path)?,retained);
        assert_eq!(affected_head(&path)?,head);
        assert_eq!(MemoryEngine::open(&keys,&local.active_memory_exact("independent")?.unwrap())?.content,"legitimate offline content");
        assert!(!local.all_dirty()?.iter().any(|row|row.id=="independent"));
        drop(local);
        let local = LocalStore::open(&path)?;
        assert_eq!(MemoryEngine::open(&keys,&local.active_memory_exact("independent")?.unwrap())?.content,"legitimate offline content");
        assert!(sync_all(&keys,&local,&remote).unwrap_err().to_string().contains("unresolved"));
        assert_eq!(remote.calls.get(),1);
        assert_eq!(pending(&path)?,retained);
        assert_eq!(affected_head(&path)?,head);
        assert_eq!(std::fs::read(&source)?,source_bytes);
    Ok(())
}

#[test]
fn mixed_invalid_history_v1_delivers_independent_write_and_retains_ambiguity() -> Result<()> {
    mixed_invalid_history(false)
}
#[test]
fn mixed_invalid_history_v2_delivers_independent_write_and_retains_ambiguity() -> Result<()> {
    mixed_invalid_history(true)
}

#[test]
fn captured_boundary_does_not_expand_to_later_invalid_work() -> Result<()> {
    for v2 in [false,true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("local.db");
        let keys = SessionKeys::from_urk([48;32])?;
        let local = LocalStore::open(&path)?;
        local.put(&sealed(&keys,"independent")?)?;
        let boundary = local.outgoing_boundary()?;
        let mut invalid = tomb("later-invalid"); invalid.deleted=false; local.put(&invalid)?;
        assert_eq!(local.outgoing_through(boundary)?.len(),1);
        let remote = WireFixture::new(&dir.path().join("remote.db"),v2)?;
        let stats = sync_controlled(&keys,&local,&remote,&DirectSync,Some(boundary))?;
        assert_eq!(stats.pushed,1); assert_eq!(stats.pending,1);
        assert!(local.outgoing_through(boundary)?.is_empty());
        assert!(local.outgoing().unwrap_err().to_string().contains("unresolved"));
        assert_eq!(pending(&path)?.len(),1);
    }
    Ok(())
}

#[test]
fn multiple_valid_pages_drain_before_explicit_unresolved_failure() -> Result<()> {
    for v2 in [false,true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("local.db");
        let keys = SessionKeys::from_urk([49;32])?;
        let local = LocalStore::open(&path)?;
        for (id,ciphertext,nonce) in [("both-empty","",""),("cipher-empty","","nonce"),("nonce-empty","ciphertext","")] {
            let mut invalid = tomb(id); invalid.deleted=false;
            invalid.ciphertext=ciphertext.into(); invalid.nonce=nonce.into(); local.put(&invalid)?;
        }
        let retained = pending(&path)?;
        for index in 0..PUSH_ITEMS+1 {
            // Existing real source-only sealing avoids unrelated derived indexing work.
            local.put(&MemoryEngine::seal_for_indexing(&keys,&entry(&format!("valid-{index}"),"offline source"),"u")?)?;
        }
        let remote = WireFixture::new(&dir.path().join("remote.db"),v2)?;
        assert!(sync_all(&keys,&local,&remote).unwrap_err().to_string().contains("unresolved"));
        assert_eq!(remote.calls.get(),2);
        assert_eq!(remote.count()?,(PUSH_ITEMS+1) as i64);
        assert_eq!(pending(&path)?,retained);
        assert_eq!(local.all_dirty()?.len(),3);
    }
    Ok(())
}

#[test]
fn completed_invalid_history_and_later_same_id_work_do_not_expand_captured_scope() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("local.db");
    let keys = SessionKeys::from_urk([50;32])?;
    let local = LocalStore::open(&path)?;
    let mut old = tomb("completed-history"); old.deleted=false; local.put(&old)?;
    // Explicit fixture-only completed history; this is not an acknowledgment claim.
    let db = rusqlite::Connection::open(&path)?;
    crate::transport::local::register_witness_functions(&db)?;
    db.execute("UPDATE sync_outbox SET state='applied' WHERE id='completed-history'",[])?;
    let mut valid = sealed(&keys,"completed-history")?;
    valid.updated_at="2027-01-01T00:00:00Z".into(); local.put(&valid)?;
    local.put(&sealed(&keys,"same-id")?)?;
    let boundary=local.outgoing_boundary()?;
    let before=serde_json::to_value(local.outgoing_through(boundary)?)?;
    assert_eq!(before.as_array().unwrap().len(),2);
    let mut later=tomb("same-id"); later.deleted=false; later.updated_at="2029-01-01T00:00:00Z".into(); local.put(&later)?;
    let retained=pending(&path)?;
    assert_eq!(serde_json::to_value(local.outgoing_through(boundary)?)?,before);
    let full=local.outgoing()?;
    assert_eq!(full.len(),1); assert_eq!(full[0].blob.id,"completed-history");
    assert_eq!(pending(&path)?,retained);
    Ok(())
}


fn blocked_pages_finish_post_upload_progress(v2: bool) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("local.db");
    let local = LocalStore::open(&path)?;
    let keys = SessionKeys::from_urk([51;32])?;
    for index in 0..PUSH_ITEMS+1 {
        let mut invalid = tomb(if index == 0 { "affected" } else { "placeholder" });
        if index != 0 { invalid.id = format!("blocked-{index}"); }
        invalid.deleted = false;
        local.put(&invalid)?;
    }
    let retained = pending(&path)?;
    let head = affected_head(&path)?;
    for index in 0..PUSH_ITEMS*2+1 {
        local.put(&MemoryEngine::seal_for_indexing(&keys,&entry(&format!("valid-{index}"),"offline"),"u")?)?;
    }
    local.put(&tomb("legal-empty-deletion"))?;
    let remote = WireFixture::new(&dir.path().join("remote.db"),v2)?;
    let remote_blob = MemoryEngine::seal_for_indexing(&keys,&entry("late-remote","arrived during push"),"u")?;
    let conflict = MemoryEngine::seal_for_indexing(&keys,&entry("late-remote","distinct conflict"),"u")?;
    remote.late.borrow_mut().extend([
        Change { rev:0,status:"applied".into(),op_id:None,blob:remote_blob },
        Change { rev:0,status:"conflict_saved".into(),op_id:None,blob:conflict },
    ]);
    let error = sync_all(&keys,&local,&remote).unwrap_err();
    assert!(error.to_string().contains("unresolved"),"{error}");
    assert_eq!(remote.calls.get(),3);
    let arrived = local.active_memory_exact("late-remote")?
        .ok_or_else(|| anyhow!("post-upload pull was blocked by retained invalid history"))?;
    assert_eq!(MemoryEngine::open(&keys,&arrived)?.content,"arrived during push");
    if v2 {
        assert_eq!(local.meta_get("sync_v2_cursor")?,Some(remote.events.borrow().len().to_string()));
        let db = rusqlite::Connection::open_with_flags(&path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let kind:String = db.query_row("SELECT kind FROM sync_conflict_analysis WHERE epoch='fixture'",[],|r|r.get(0))?;
        assert_eq!(kind,"conflict");
    }
    assert_eq!(pending(&path)?,retained);
    assert_eq!(affected_head(&path)?,head);
    assert!(remote.all(true)?.iter().find(|row|row.id=="legal-empty-deletion").unwrap().deleted);
    drop(local);
    if v2 {
        let mut events=remote.events.borrow_mut();
        let rev=events.len() as i64+1;
        events.push(Change { rev,status:"conflict_saved".into(),op_id:None,
            blob:MemoryEngine::seal_for_indexing(&keys,&entry("late-remote","restart conflict"),"u")? });
    }
    let local = LocalStore::open(&path)?;
    assert!(sync_all(&keys,&local,&remote).unwrap_err().to_string().contains("unresolved"));
    if v2 {
        let db=rusqlite::Connection::open_with_flags(&path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let classified:i64=db.query_row("SELECT count(*) FROM sync_conflict_analysis WHERE epoch='fixture'",[],|r|r.get(0))?;
        assert_eq!(classified,2,"blocked-only restart skipped conflict processing");
    }
    assert_eq!(remote.calls.get(),3);
    assert_eq!(pending(&path)?,retained);
    assert_eq!(affected_head(&path)?,head);
    Ok(())
}
#[test]
fn blocked_pages_v1_finish_post_upload_progress_before_unresolved_error() -> Result<()> {
    blocked_pages_finish_post_upload_progress(false)
}
#[test]
fn blocked_pages_v2_finish_post_upload_progress_before_unresolved_error() -> Result<()> {
    blocked_pages_finish_post_upload_progress(true)
}
