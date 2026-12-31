#![cfg(test)]

use super::*;

const STAMP: &str = "2026-01-01T00:00:00Z";

fn entry(id: &str, body: &str) -> Result<MemoryEntry> {
    Ok(serde_json::from_value(serde_json::json!({
        "id":id,"kind":"Context","tags":["one","two"],"title":"unique-title-marker",
        "content":body,"user":"payload-author","computer":"fixture-host","project":"fixture-project",
        "created_at":STAMP,"updated_at":STAMP,"emotion":0.25,"parent_id":"parent",
        "importance":"important","memory_contract":1,"summary":"unique-summary-marker",
        "future":{"items":[null,"unique-extension-marker"]},"null_extension":null
    }))?)
}

fn open(path: &std::path::Path) -> Result<LocalStore> {
    let store = LocalStore::open_plaintext(path)?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    Ok(store)
}

fn receipt(op: &Operation, status: &str, rev: i64) -> Receipt {
    Receipt { op_id: op.op_id.clone(), status: status.into(), stored_rev: rev, head_rev: rev }
}

fn page(changes: Vec<Change>) -> Page {
    let cursor = changes.last().map_or(0, |c| c.rev);
    Page { epoch: "e".into(), until: cursor, cursor, has_more: false,
        total: changes.len() as u64, alive: changes.len() as u64, changes }
}

fn change(rev: i64, blob: StoredMemory) -> Change {
    Change { rev, status: "applied".into(), op_id: None, blob }
}

#[test]
fn first_seal_is_durable_for_both_envelopes() -> Result<()> {
    for legacy in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("local.db");
        let keys = if legacy { SessionKeys::from_legacy_urk([17; 32])? }
            else { SessionKeys::from_urk([17; 32])? };
        let store = open(&path)?;
        let source = entry("entry", "unique-body-marker")?;
        store.put_entry(&source, "wire-owner", STAMP, false, None)?;
        assert!(store.outgoing().is_err(), "unsealed versions require cloud keys");
        let sent = store.outgoing_through(i64::MAX, Some(&keys))?;
        let serialized = serde_json::to_string(&sent)?;
        let raw: (String, String) = store.connection.query_row(
            "SELECT ciphertext,nonce FROM sync_outbox WHERE op_id=?1", [&sent[0].op_id], |r| Ok((r.get(0)?,r.get(1)?)))?;
        assert_eq!(raw, (sent[0].blob.ciphertext.clone(), sent[0].blob.nonce.clone()));
        drop(store);
        let restarted = open(&path)?;
        assert_eq!(serde_json::to_string(&restarted.outgoing_through(i64::MAX, Some(&keys))?)?, serialized);
    }
    Ok(())
}

#[test]
fn sealing_failure_returns_no_batch_and_keeps_unsealed_snapshot() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = open(&dir.path().join("local.db"))?;
    let keys = SessionKeys::from_urk([18; 32])?;
    store.put_entry(&entry("entry", "captured")?, "owner", STAMP, false, None)?;
    let captured:String=store.connection.query_row("SELECT entry FROM sync_outbox",[],|r|r.get(0))?;
    store.connection.execute("UPDATE sync_outbox SET entry=NULL",[])?;
    assert!(store.outgoing_through(i64::MAX,Some(&keys)).unwrap_err().to_string().contains("complete entry"));
    assert_eq!(store.sync_counts()?.0,1);
    store.connection.execute("UPDATE sync_outbox SET entry=?1",[captured])?;
    store.connection.execute_batch("CREATE TRIGGER reject_seal BEFORE UPDATE OF ciphertext ON sync_outbox BEGIN SELECT RAISE(ABORT,'injected seal failure'); END;")?;
    assert!(store.outgoing_through(i64::MAX, Some(&keys)).is_err());
    let raw: (String, String, String) = store.connection.query_row(
        "SELECT ciphertext,nonce,entry FROM sync_outbox", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    assert!(raw.0.is_empty() && raw.1.is_empty());
    assert!(raw.2.contains("captured"));
    store.connection.execute_batch("DROP TRIGGER reject_seal")?;
    assert_eq!(store.outgoing_through(i64::MAX, Some(&keys))?.len(), 1);
    Ok(())
}

#[test]
fn equal_time_aba_and_duplicate_or_replaced_ack_preserve_newer_version() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = open(&dir.path().join("local.db"))?;
    let keys = SessionKeys::from_urk([19; 32])?;
    let mut source = entry("entry", "A")?;
    store.put_entry(&source, "owner", STAMP, false, None)?;
    let first = store.outgoing_through(i64::MAX, Some(&keys))?;
    source.content = "B".into();
    store.put_entry(&source, "owner", STAMP, false, Some(1))?;
    source.content = "A".into();
    store.put_entry(&source, "owner", STAMP, false, Some(2))?;
    let ack = receipt(&first[0], "applied", 1);
    assert_eq!(store.acknowledge(&first, &[ack.clone()], false)?, 1);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT dirty FROM memories", [], |r| r.get(0))?, 1);
    assert_eq!(store.acknowledge(&first, &[ack], false)?, 0);
    let remaining = store.outgoing_through(i64::MAX, Some(&keys))?;
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[0].parent_op_id.as_ref(), Some(&first[0].op_id));
    assert_eq!(remaining[1].parent_op_id.as_ref(), Some(&remaining[0].op_id));
    assert_eq!(MemoryEngine::open(&keys, &remaining[0].blob)?.content, "B");
    assert_eq!(MemoryEngine::open(&keys, &remaining[1].blob)?.content, "A");
    let mut replaced = remaining.clone();
    replaced[1].blob.nonce.push('0');
    assert_eq!(store.acknowledge(&replaced[1..], &[receipt(&replaced[1], "applied", 3)], false)?, 0);
    assert_eq!(store.outgoing_through(i64::MAX, Some(&keys))?.len(), 2);
    store.acknowledge(&remaining, &[receipt(&remaining[0], "applied", 2),receipt(&remaining[1], "applied", 3)], false)?;
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT dirty FROM memories", [], |r| r.get(0))?, 0);
    Ok(())
}

#[test]
fn batches_obey_item_and_encrypted_byte_limits_without_losing_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let keys = SessionKeys::from_urk([20; 32])?;
    for (name, count, body_size) in [("count",101,10),("bytes",12,60_000)] {
        let store = open(&dir.path().join(format!("{name}.db")))?;
        for i in 0..count {
            store.put_entry(&entry(&format!("entry-{i}"), &"x".repeat(body_size))?, "owner", STAMP, false, None)?;
        }
        let mut seen = Vec::new();
        loop {
            let batch = store.outgoing_through(i64::MAX, Some(&keys))?;
            if batch.is_empty() { break; }
            assert!(batch.len() <= PUSH_ITEMS);
            assert!(serde_json::to_vec(&PushRequest { epoch: "e".into(), items: batch.clone() })?.len() <= BATCH_BYTES);
            if seen.is_empty() { assert!(batch.len() < count); }
            for op in &batch {
                assert_eq!(MemoryEngine::open(&keys, &op.blob)?.content.len(), body_size);
                seen.push(op.blob.id.clone());
            }
            let acks: Vec<_> = batch.iter().map(|op| receipt(op,"applied",1)).collect();
            store.acknowledge(&batch, &acks, false)?;
        }
        assert_eq!(seen, (0..count).map(|i| format!("entry-{i}")).collect::<Vec<_>>());
    }
    let oversized = open(&dir.path().join("oversized.db"))?;
    oversized.put_entry(&entry("huge", &"x".repeat(600_000))?, "owner", STAMP, false, None)?;
    assert!(oversized.outgoing_through(i64::MAX, Some(&keys)).is_err());
    assert_eq!(oversized.sync_counts()?.0, 1);
    Ok(())
}

#[test]
fn reset_keeps_sealed_bytes_and_unsealed_captures_with_new_chain() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = open(&dir.path().join("local.db"))?;
    let keys = SessionKeys::from_urk([21; 32])?;
    let mut source = entry("entry", "first")?;
    store.put_entry(&source, "owner", STAMP, false, None)?;
    let first = store.outgoing_through(i64::MAX, Some(&keys))?;
    source.content = "second".into();
    store.put_entry(&source, "owner", STAMP, false, Some(1))?;
    store.reset_sync_snapshot()?;
    let requeued = store.outgoing_through(i64::MAX, Some(&keys))?;
    assert_eq!(requeued.len(),2);
    assert_ne!(requeued[0].op_id, first[0].op_id);
    assert!(requeued[0].parent_op_id.is_none());
    assert_eq!(requeued[1].parent_op_id.as_ref(), Some(&requeued[0].op_id));
    assert_eq!(requeued[0].blob.ciphertext, first[0].blob.ciphertext);
    assert_eq!(requeued[0].blob.nonce, first[0].blob.nonce);
    assert_eq!(MemoryEngine::open(&keys,&requeued[1].blob)?.content,"second");
    assert_eq!(store.acknowledge(&first,&[receipt(&first[0],"applied",1)],false)?,0);
    store.acknowledge(&requeued[..1],&[receipt(&requeued[0],"applied",0)],true)?;
    assert!(store.begin_sync_epoch_requeued("e")?);
    let negotiated=store.outgoing_through(i64::MAX,Some(&keys))?;
    assert_eq!(negotiated.len(),1);
    assert_ne!(negotiated[0].op_id,requeued[1].op_id);
    assert!(negotiated[0].parent_op_id.is_none() && negotiated[0].base_rev.is_none());
    assert_eq!(negotiated[0].blob.ciphertext,requeued[1].blob.ciphertext);
    assert_eq!(MemoryEngine::open(&keys,&negotiated[0].blob)?.content,"second");
    Ok(())
}

#[test]
fn incoming_decode_errors_commit_raw_v2_history_but_roll_back_v1() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = open(&dir.path().join("local.db"))?;
    let keys = SessionKeys::from_urk([22; 32])?;
    let valid = MemoryEngine::seal_sync_snapshot(&keys,&entry("valid","valid marker")?,"owner")?;
    let mut invalid = valid.clone();
    invalid.id = "invalid".into();
    invalid.nonce = "invalid nonce".into();
    assert!(store.apply_legacy(&keys, vec![valid.clone(), invalid.clone()],2).is_err());
    assert!(store.entry("valid")?.is_none());
    assert!(store.meta_get("sync_cursor")?.is_none());
    store.connection.execute_batch("CREATE TRIGGER reject_incoming BEFORE INSERT ON memories BEGIN SELECT RAISE(ABORT,'injected publication failure'); END;")?;
    let incoming = page(vec![change(1,valid.clone()),change(2,invalid.clone())]);
    assert!(store.apply_page(&keys,&incoming,false).is_err());
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_inbox",[],|r|r.get(0))?,0);
    store.connection.execute_batch("DROP TRIGGER reject_incoming")?;
    store.apply_page(&keys,&incoming,false)?;
    assert_eq!(store.entry("valid")?.unwrap().0.content,"valid marker");
    assert!(store.entry("invalid")?.is_none());
    let retained: (String,String) = store.connection.query_row("SELECT wire,decode_error FROM sync_inbox WHERE rev=2",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    assert_eq!(retained.0,serde_json::to_string(&invalid)?);
    assert!(!retained.1.is_empty());
    assert_eq!(store.meta_get("sync_v2_cursor")?.as_deref(),Some("2"));
    assert_eq!(store.sync_counts()?.2,1);
    let mut stale = entry("valid","stale")?;
    stale.metadata.summary = Some("x".repeat(121));
    let mut stale_wire = MemoryEngine::seal_sync_snapshot(&keys,&stale,"owner")?;
    stale_wire.updated_at = "2025-01-01T00:00:00Z".into();
    assert_eq!(store.apply_legacy(&keys,vec![stale_wire],3)?,0);
    assert_eq!(store.meta_get("sync_cursor")?.as_deref(),Some("3"));
    Ok(())
}

#[test]
fn deleted_versions_and_unsealed_history_restore_as_new_plaintext_edits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = open(&dir.path().join("local.db"))?;
    let keys = SessionKeys::from_urk([23; 32])?;
    let source = entry("entry","recover this version")?;
    store.put_entry(&source,"owner",STAMP,false,None)?;
    let op: String = store.connection.query_row("SELECT op_id FROM sync_outbox",[],|r|r.get(0))?;
    let mut deleted = source.clone();
    deleted.content = "different current tombstone body".into();
    store.put_entry(&deleted,"owner",STAMP,true,Some(1))?;
    let before = store.sync_counts()?;
    let history = store.sync_history(Some("entry"))?;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0]["entry"], serde_json::to_value(&deleted)?);
    assert_eq!(history[1]["entry"], serde_json::to_value(&source)?);
    assert!(history.iter().all(|row| row.get("decode_error").is_none()));
    assert_eq!(store.sync_counts()?, before);
    assert_eq!(store.restore_sync_version(&keys,Some(&op),None,None)?,"entry");
    let outgoing = store.outgoing_through(i64::MAX,Some(&keys))?;
    assert_eq!(outgoing.len(),3);
    assert!(outgoing[1].blob.deleted);
    assert!(!outgoing[2].blob.deleted);
    assert_eq!(MemoryEngine::open(&keys,&outgoing[2].blob)?.content,source.content);
    let sealed = store.sync_history(Some("entry"))?;
    assert!(sealed.iter().all(|row| row.get("entry").is_none()));
    for row in sealed {
        let blob: StoredMemory = serde_json::from_value(row["blob"].clone())?;
        let expected = if blob.deleted { &deleted } else { &source };
        assert_eq!(MemoryEngine::open(&keys, &blob)?.content, expected.content);
    }
    assert_eq!(store.entry("entry")?.unwrap().1,3);
    let mut tomb = StoredMemory::new_pending("empty-tomb".into(),"owner".into());
    tomb.updated_at = STAMP.into();
    tomb.deleted = true;
    store.apply_legacy(&keys,vec![tomb],1)?;
    assert!(store.entry("empty-tomb")?.unwrap().0.content.is_empty());
    assert!(store.witness_verify()?.intact);
    Ok(())
}

#[test]
fn diary_conflict_filter_avoids_body_reads_and_preserves_branch_until_resolution() -> Result<()> {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    let root = tempfile::tempdir()?;
    let path = root.path().join("diary.db");
    let store = open(&path)?;
    let keys = SessionKeys::from_urk([24;32])?;
    let mut base = entry("diary","base")?;
    base.importance = "trivial".into();
    store.begin_sync_epoch("e")?;
    store.meta_set("sync_v2_resolution_support","1")?;
    store.apply_page(&keys,&page(vec![change(1,MemoryEngine::seal_sync_snapshot(&keys,&base,"owner")?)]),false)?;
    let mut local = base.clone();
    local.content.push_str("\nconfirmed local append");
    store.put_entry(&local,"owner","2026-01-02T00:00:00Z",false,Some(1))?;
    let sent = store.outgoing_through(i64::MAX,Some(&keys))?;
    let mut remote = base.clone();
    remote.content.push_str("\nindependent remote append");
    let mut head = MemoryEngine::seal_sync_snapshot(&keys,&remote,"owner")?;
    let decoded = store.decode_wire(&keys,&mut head)?;
    let reads = Arc::new(AtomicUsize::new(0));
    let hook_reads = reads.clone();
    store.connection.authorizer(Some(move |ctx: AuthContext<'_>| {
        if matches!(ctx.action, AuthAction::Read {table_name:"memories",column_name:"content"}) {
            hook_reads.fetch_add(1,Ordering::SeqCst);
        }
        Authorization::Allow
    }));
    for _ in 0..100 { assert!(!store.protects_diary_working_copy(&head,decoded.as_ref())?); }
    assert_eq!(reads.load(Ordering::SeqCst),0,"unconfirmed rows must not load full entries");
    store.connection.authorizer(None::<fn(AuthContext<'_>)->Authorization>);
    store.apply_page(&keys,&page(vec![change(2,head.clone())]),false)?;
    store.acknowledge(&sent,&[receipt(&sent[0],"conflict_saved",3)],false)?;
    store.materialize_received(&keys)?;
    let mut conflict = change(3,sent[0].blob.clone());
    conflict.status = "conflict_saved".into();
    conflict.op_id = Some(sent[0].op_id.clone());
    store.apply_page(&keys,&page(vec![conflict]),false)?;
    store.maintain_sync_storage()?;
    drop(store);
    let store = open(&path)?;
    store.materialize_received(&keys)?;
    assert_eq!(store.entry("diary")?.unwrap().0.content,local.content);
    store.queue_conflict_resolution(&keys,"e",3,2,"merge",Some("combined diary"))?;
    let merged = store.outgoing_through(i64::MAX,Some(&keys))?;
    assert_eq!(merged.len(),1);
    assert_eq!(MemoryEngine::open(&keys,&merged[0].blob)?.content,"combined diary");
    let mut tomb = StoredMemory::new_pending("empty".into(),"owner".into());
    tomb.deleted = true;
    tomb.updated_at = STAMP.into();
    store.apply_page(&keys,&page(vec![change(4,tomb.clone())]),false)?;
    let mut rejected = change(5,tomb);
    rejected.status = "conflict_saved".into();
    store.apply_page(&keys,&page(vec![rejected]),false)?;
    assert!(store.queue_conflict_resolution(&keys,"e",5,4,"merge",Some("cannot resurrect")).unwrap_err()
        .to_string().contains("no mergeable content"));
    store.queue_conflict_resolution(&keys,"e",5,4,"take_incoming",None)?;
    let outgoing = store.outgoing_through(i64::MAX,Some(&keys))?;
    let purge = outgoing.iter().find(|op| op.blob.id == "empty")
        .ok_or_else(|| anyhow::anyhow!("accepted purge operation missing"))?;
    assert!(purge.blob.deleted && purge.blob.ciphertext.is_empty() && purge.blob.nonce.is_empty());
    assert_eq!(store.auto_purge_old(-1)?, 0, "accepted purge must already be clear");
    Ok(())
}

#[test]
fn blocked_prefix_visits_and_encrypted_wire_reads_stay_bounded_across_batches() -> Result<()> {
    use std::sync::{Arc, atomic::{AtomicUsize,Ordering}};
    let root = tempfile::tempdir()?;
    let keys = SessionKeys::from_urk([25;32])?;
    let mut counts = Vec::new();
    for prefix in [500,5000] {
        let mut store = open(&root.path().join(format!("prefix-{prefix}.db")))?;
        store.connection.execute("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<?1)
            INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted,state)
            SELECT 'done-'||x,'done-'||x,'owner','retained','nonce',?2,0,
                CASE WHEN x%2=0 THEN 'conflict_saved' ELSE 'legacy_rejected' END FROM n",params![prefix,STAMP])?;
        for i in 0..101 { store.put_entry(&entry(&format!("pending-{i}"),"body")?,"owner",STAMP,false,None)?; }
        let steps = Arc::new(AtomicUsize::new(0));
        let hook_steps = steps.clone();
        store.connection.progress_handler(1,Some(move || {hook_steps.fetch_add(1,Ordering::Relaxed);false}));
        let mut sent = 0;
        let mut delivered = Vec::new();
        loop {
            let batch = store.outgoing_through(i64::MAX,Some(&keys))?;
            if batch.is_empty() { break; }
            sent += batch.len();
            store.acknowledge(&batch,&batch.iter().map(|op|receipt(op,"applied",1)).collect::<Vec<_>>(),false)?;
            delivered.extend(batch);
        }
        store.connection.progress_handler(0,None::<fn()->bool>);
        assert_eq!(sent,101);
        counts.push(steps.load(Ordering::Relaxed));
        store.begin_sync_epoch("e")?;
        let wire = serde_json::to_string(&delivered[0].blob)?;
        store.connection.execute("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<?1)
            INSERT INTO sync_remote_heads(id,rev,wire) SELECT '000-blocked-'||x,x,
                json_set(?2,'$.id','000-blocked-'||x) FROM n", params![prefix,wire])?;
        store.connection.execute("INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted)
            SELECT 'blocked-'||id,id,'owner',json_extract(wire,'$.ciphertext'),json_extract(wire,'$.nonce'),?1,0
            FROM sync_remote_heads", [STAMP])?;
        for (index, op) in delivered.iter().enumerate() {
            store.connection.execute("INSERT INTO sync_remote_heads(id,rev,wire) VALUES(?1,?2,?3)",
                params![op.blob.id,prefix+index as i64+1,serde_json::to_string(&op.blob)?])?;
        }
        static MATERIALIZER_SQL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
        store.connection.trace(Some(|sql| {
            if sql.starts_with("SELECT h.id,h.wire,h.rev") {
                *MATERIALIZER_SQL.lock().unwrap() = Some(sql.to_owned());
            }
        }));
        store.materialize_received_batch(&keys,"zzzz")?;
        store.connection.trace(None);
        let selected_sql = MATERIALIZER_SQL.lock().unwrap().take().unwrap();
        let plan = || -> Result<Vec<String>> {
            Ok(store.connection.prepare(&format!("EXPLAIN QUERY PLAN {selected_sql}"))?
                .query_map([],|r|r.get::<_,String>(3))?.collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter().map(|detail|detail.replace("measured_heads","h").replace("sync_remote_heads","h")).collect())
        };
        let original_plan = plan()?;
        let reads = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
        let wire_reads = reads.clone();
        store.connection.create_scalar_function("count_wire", 2,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8, move |ctx| {
                let id: String = ctx.get(0)?;
                wire_reads[usize::from(!id.starts_with("000-blocked-"))].fetch_add(1,Ordering::Relaxed);
                ctx.get::<String>(1)
            })?;
        // Instrument only a data projection. The real materializer selects and
        // advances its own batches; no eligibility or cursor rule is copied here.
        store.connection.execute_batch("ALTER TABLE sync_remote_heads RENAME TO measured_heads;
            CREATE VIEW sync_remote_heads AS SELECT id,rev,count_wire(id,wire) AS wire,op_id,decode_error FROM measured_heads;")?;
        let measured_plan = plan()?;
        assert_eq!(original_plan,measured_plan,"wire instrumentation must preserve the production query plan");
        eprintln!("Original/instrumented materializer plan (normalized aliases): {original_plan:?}");
        store.materialize_received(&keys)?;
        let blocked = reads[0].load(Ordering::Relaxed);
        let eligible = reads[1].load(Ordering::Relaxed);
        eprintln!("Pending head prefix {prefix}: blocked wire visits={blocked}, eligible wire reads={eligible}");
        assert!(blocked <= prefix as usize, "blocked prefix must not be revisited per batch");
        assert_eq!(eligible, delivered.len()*2, "one eligibility check and one returned wire per eligible head");
        assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_base",[],|r|r.get(0))?,101);
    }
    eprintln!("SQLite VM instructions for conflict-blocked outgoing prefixes 500/5000: {counts:?}");
    assert!(counts[1] < counts[0]*2,"10x blocked history must not cause repeated prefix scans");
    Ok(())
}

#[test]
fn purge_versions_follow_their_parent_clock() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = open(&dir.path().join("clock.db"))?;
    for id in ["cli", "http", "auto", "content", "clean"] {
        let explicit = matches!(id, "cli" | "http");
        let initial = if explicit { "2099-01-01T00:00:00Z" } else { STAMP };
        store.put_entry(&entry(id, "body")?, "owner", initial, !explicit, None)?;
        match id {
            "cli" => assert!(store.purge_entry(id)?),
            "http" => assert!(store.purge_memory_exact(id)?),
            "content" => store.purge_content(id)?,
            "auto" => assert_eq!(store.auto_purge_old(0)?, 1),
            _ => {
                store.connection.execute("UPDATE memories SET dirty=0 WHERE id=?1", [id])?;
                assert_eq!(store.auto_purge_old(0)?, 1);
                assert_eq!(store.updated_at_of(id)?.as_deref(), Some(initial));
            }
        }
        let stamps = store.connection.prepare("SELECT updated_at FROM sync_outbox WHERE id=?1 ORDER BY seq")?
            .query_map([id], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(stamps.len(), match id { "cli" => 3, "clean" => 1, _ => 2 });
        for pair in stamps.windows(2) {
            assert!(crate::transport::compare_timestamps(&pair[1], &pair[0])?.is_gt());
        }
    }
    Ok(())
}
