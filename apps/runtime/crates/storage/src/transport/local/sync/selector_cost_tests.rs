#![cfg(test)]
//! Aggregate SQLite work for the actual selector, not a whole-queue performance claim.
use super::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

#[derive(Default, Clone)]
struct Observed {
    probes: usize,
    bodies: usize,
    headers: usize,
    race: Option<PathBuf>,
    race_error: Option<String>,
    steps: u64,
}
thread_local! { static TRACE: RefCell<Observed> = RefCell::new(Observed::default()); }

fn observe(sql: &str) {
    let race = TRACE.with(|state| {
        let mut state=state.borrow_mut();
        if sql.starts_with("SELECT seq,id FROM sync_outbox") { state.headers+=1; }
        if sql.starts_with("SELECT 1 FROM sync_outbox WHERE id=") { state.probes+=1; }
        if sql.starts_with("SELECT op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,embedding_enc,updated_at,deleted") {
            state.bodies+=1; state.race.take()
        } else { None }
    });
    if let Some(path)=race {
        let result=(|| -> Result<()> {
            let mut writer=rusqlite::Connection::open(path)?;
            let tx=writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute("UPDATE sync_outbox SET ciphertext='concurrent' WHERE seq=1",[])?;
            tx.execute("UPDATE sync_outbox SET nonce='' WHERE seq=2",[])?;
            tx.commit()?;
            Ok(())
        })();
        TRACE.with(|state|state.borrow_mut().race_error=result.err().map(|error|error.to_string()));
    }
}
struct Hooks<'a>(&'a mut LocalStore);
impl Drop for Hooks<'_> {
    fn drop(&mut self) {
        self.0.connection.trace(None);
        self.0.connection.progress_handler(0,None::<fn()->bool>);
        TRACE.with(|state|*state.borrow_mut()=Observed::default());
    }
}
fn measure(store: &mut LocalStore, race: Option<PathBuf>) -> (Result<Vec<Operation>>,Observed) {
    TRACE.with(|state|*state.borrow_mut()=Observed { race,..Observed::default() });
    let steps=Arc::new(AtomicU64::new(0)); let count=steps.clone();
    store.connection.progress_handler(1,Some(move || {count.fetch_add(1,Ordering::Relaxed);false}));
    store.connection.trace(Some(observe));
    let hooks=Hooks(store);
    let result=hooks.0.outgoing_through(i64::MAX);
    let mut seen=TRACE.with(|state|state.borrow().clone());
    seen.steps=steps.load(Ordering::Relaxed);
    drop(hooks);
    (result,seen)
}
fn fixture(rows: i64, chain: bool, bad: i64) -> Result<(tempfile::TempDir,LocalStore)> {
    let dir=tempfile::tempdir()?;
    let store=LocalStore::open(&dir.path().join("queue.db"))?;
    store.connection.execute("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<?1)
        INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted)
        SELECT 'op-'||i,CASE WHEN ?2 THEN 'chain' ELSE 'id-'||i END,'u',
            CASE WHEN ?3=2 OR (?3=1 AND i=?1) THEN '' ELSE 'cipher' END,'nonce','2026-09-19T00:00:00Z',0 FROM n",
        params![rows,chain,bad])?;
    Ok((dir,store))
}

#[test]
fn blocked_lineage_is_probed_once_and_aggregate_work_scales_linearly_per_call() -> Result<()> {
    let mut observed=Vec::new();
    for rows in [300,600] {
        let (_dir,mut store)=fixture(rows,true,1)?;
        let (result,seen)=measure(&mut store,None);
        assert!(result.unwrap_err().to_string().contains("unresolved"));
        observed.push(seen);
    }
    eprintln!("blocked steps={} / {}, probes={} / {}, bodies={} / {}",observed[0].steps,observed[1].steps,
        observed[0].probes,observed[1].probes,observed[0].bodies,observed[1].bodies);
    assert_eq!(observed[0].probes,1); assert_eq!(observed[1].probes,1);
    assert_eq!(observed[0].bodies+observed[1].bodies,0);
    assert!(observed[1].steps<observed[0].steps*3);
    Ok(())
}

#[test]
fn unique_valid_page_does_not_scan_the_unvisited_queue() -> Result<()> {
    let mut observed=Vec::new();
    for rows in [1_000,100_000] {
        let (_dir,mut store)=fixture(rows,false,0)?;
        let (result,seen)=measure(&mut store,None);
        assert_eq!(result?.len(),PUSH_ITEMS);
        assert_eq!(seen.probes,PUSH_ITEMS); assert_eq!(seen.bodies,PUSH_ITEMS); assert_eq!(seen.headers,1);
        observed.push(seen);
    }
    eprintln!("unique 1k/100k steps={} / {}",observed[0].steps,observed[1].steps);
    assert!(observed[1].steps<observed[0].steps*2+1000);
    Ok(())
}

#[test]
fn many_blocked_objects_reach_the_later_valid_body_without_fetching_blocked_bodies() -> Result<()> {
    let mut observed=Vec::new();
    for rows in [300,600] {
        let (_dir,mut store)=fixture(rows,false,2)?;
        store.connection.execute("INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted)
            VALUES('valid','independent','u','cipher','nonce','2026-09-19T00:00:00Z',0)",[])?;
        let (result,seen)=measure(&mut store,None);
        let items=result?; assert_eq!(items.len(),1); assert_eq!(items[0].op_id,"valid");
        assert_eq!(seen.probes,rows as usize+1); assert_eq!(seen.bodies,1);
        observed.push(seen);
    }
    eprintln!("blocked unique steps={} / {}",observed[0].steps,observed[1].steps);
    assert!(observed[1].steps<observed[0].steps*3);
    Ok(())
}

#[test]
fn active_header_cursor_pins_probe_and_body_reads_against_a_real_wal_writer() -> Result<()> {
    let (dir,mut store)=fixture(2,true,0)?;
    let (result,seen)=measure(&mut store,Some(dir.path().join("queue.db")));
    assert!(seen.race.is_none()); assert!(seen.race_error.is_none(),"{:?}",seen.race_error);
    let items=result?; assert_eq!(items.len(),2);
    assert!(items.iter().all(|op|op.blob.ciphertext=="cipher" && op.blob.nonce=="nonce"));
    assert_eq!(seen.probes,1); assert_eq!(seen.bodies,2);
    assert_eq!(store.connection.query_row("SELECT ciphertext FROM sync_outbox WHERE seq=1",[],|r|r.get::<_,String>(0))?,"concurrent");
    // A new call must discard eligibility bookkeeping and observe the new invalid version.
    assert!(store.outgoing().unwrap_err().to_string().contains("unresolved"));
    Ok(())
}

#[test]
fn byte_caps_fetch_only_the_one_overflow_candidate_and_oversize_work_is_retained() -> Result<()> {
    let (_dir,mut store)=fixture(2,false,0)?;
    store.connection.execute("UPDATE sync_outbox SET ciphertext=?1",["x".repeat(BATCH_BYTES/2)])?;
    let before=store.connection.query_row("SELECT group_concat(op_id) FROM sync_outbox",[],|r|r.get::<_,String>(0))?;
    let (result,seen)=measure(&mut store,None);
    assert_eq!(result?.len(),1); assert_eq!(seen.probes,2); assert_eq!(seen.bodies,2);
    assert_eq!(store.connection.query_row("SELECT group_concat(op_id) FROM sync_outbox",[],|r|r.get::<_,String>(0))?,before);
    store.connection.execute("UPDATE sync_outbox SET ciphertext=?1 WHERE seq=1",["x".repeat(BATCH_BYTES)])?;
    let (result,seen)=measure(&mut store,None);
    assert!(result.unwrap_err().to_string().contains("single sync item exceeds"));
    assert_eq!(seen.bodies,1);
    assert_eq!(store.connection.query_row("SELECT count(*) FROM sync_outbox WHERE state='pending'",[],|r|r.get::<_,i64>(0))?,2);
    Ok(())
}

#[test]
fn acknowledged_pages_visit_the_retained_blocked_prefix_once_per_sync() -> Result<()> {
    for blocked_rows in [300,600] {
        let dir = tempfile::tempdir()?;
        let mut store = LocalStore::open(&dir.path().join("queue.db"))?;
        for index in 0..blocked_rows+PUSH_ITEMS*2+1 {
            let mut row = StoredMemory::new_pending(format!("id-{index}"),"u".into());
            row.updated_at = "2026-09-19T00:00:00Z".into();
            if index >= blocked_rows { row.ciphertext="cipher".into(); row.nonce="nonce".into(); }
            store.put_inner_policy(&row,true,true)?;
        }
        let raw = |store:&LocalStore| -> Result<Vec<String>> {
            Ok(store.connection.prepare("SELECT json_array(seq,op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,embedding_enc,updated_at,deleted,state)
                FROM sync_outbox WHERE state='pending' ORDER BY seq")?
                .query_map([],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?)
        };
        let retained = raw(&store)?[..blocked_rows].to_vec();
        let boundary = store.outgoing_boundary()?;
        TRACE.with(|state|*state.borrow_mut()=Observed::default());
        let steps=Arc::new(AtomicU64::new(0)); let count=steps.clone();
        store.connection.progress_handler(1,Some(move || {count.fetch_add(1,Ordering::Relaxed);false}));
        store.connection.trace(Some(observe));
        let hooks=Hooks(&mut store);
        let (mut after_seq,mut unresolved,mut delivered,mut pages)=(0,false,0,0);
        loop {
            let page=hooks.0.outgoing_after(after_seq,boundary)?;
            after_seq=page.after_seq; unresolved|=page.unresolved;
            if page.items.is_empty() { break; }
            pages+=1;
            let receipts:Vec<_>=page.items.iter().map(|op| Receipt {
                op_id:op.op_id.clone(),status:"applied".into(),stored_rev:1,head_rev:1,
            }).collect();
            delivered+=hooks.0.acknowledge(&page.items,&receipts,false)?;
        }
        let seen=TRACE.with(|state|state.borrow().clone());
        let total_steps=steps.load(Ordering::Relaxed);
        drop(hooks);
        assert!(unresolved);
        assert_eq!(pages,3); assert_eq!(delivered,PUSH_ITEMS*2+1);
        assert_eq!(seen.probes,blocked_rows+delivered,"retained prefix was reread across pages");
        assert_eq!(seen.bodies,delivered); assert_eq!(seen.headers,4);
        assert_eq!(raw(&store)?,retained);
        eprintln!("drain blocked={blocked_rows} delivered={delivered} pages={pages} probes={} bodies={} steps={total_steps}",seen.probes,seen.bodies);
    }
    Ok(())
}

#[test]
fn byte_overflow_candidate_stays_ahead_of_the_page_cursor() -> Result<()> {
    let (_dir,mut store)=fixture(2,false,0)?;
    store.connection.execute("UPDATE sync_outbox SET ciphertext=?1",["x".repeat(BATCH_BYTES/2)])?;
    let first=store.outgoing_after(0,2)?;
    assert_eq!(first.items.len(),1); assert_eq!(first.after_seq,1);
    let second=store.outgoing_after(first.after_seq,2)?;
    assert_eq!(second.items.len(),1); assert_eq!(second.after_seq,2);
    assert_eq!(second.items[0].op_id,"op-2");
    assert!(store.outgoing_after(second.after_seq,2)?.items.is_empty());
    Ok(())
}

#[test]
fn later_page_probes_blocked_ancestry_behind_its_cursor() -> Result<()> {
    let (_dir,store)=fixture(2,true,0)?;
    store.connection.execute("UPDATE sync_outbox SET nonce='' WHERE seq=1",[])?;
    let page=store.outgoing_after(1,2)?;
    assert!(page.unresolved); assert!(page.items.is_empty()); assert_eq!(page.after_seq,2);
    assert_eq!(store.sync_counts()?.0,2);
    Ok(())
}
