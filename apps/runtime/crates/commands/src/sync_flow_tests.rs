#![cfg(test)]

use super::*;
use respire_app::sync::SyncControl;
use std::cell::Cell;

#[test]
fn runtime_generation_fence_blocks_plaintext_sealing_send_and_late_ack() -> Result<()> {
    let _serial=crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    struct Restore(Option<std::ffi::OsString>,bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(root)=&self.0 {std::env::set_var("RSRS_DATA_DIR",root);}
            else {std::env::remove_var("RSRS_DATA_DIR");}
            crate::rpc_worker::set_worker_active(self.1);
        }
    }
    let _restore=Restore(std::env::var_os("RSRS_DATA_DIR"),rpc::worker_active());
    let root=tempfile::tempdir()?;
    std::env::set_var("RSRS_DATA_DIR",root.path());
    let store=LocalStore::open_plaintext(&root.path().join("local.db"))?;
    let keys=SessionKeys::from_urk([34;32])?;
    let source:respire_app::MemoryEntry=serde_json::from_value(serde_json::json!({
        "id":"entry","kind":"Context","tags":[],"title":"title","content":"isolated body",
        "user":"author","computer":"host","project":"project","created_at":"2026-01-01T00:00:00Z",
        "updated_at":"2026-01-01T00:00:00Z","emotion":-1.0,"parent_id":""
    }))?;
    store.put_entry(&source,"owner",&source.updated_at,false,None, &[])?;
    rpc::mark_worker();
    let before=RuntimeSyncControl {generation:rpc::global_generation()};
    before.remote(||crate::rpc_serve::advance_generation(before.generation))?;
    let seals=Cell::new(0);
    assert!(before.local(||{seals.set(seals.get()+1);store.outgoing_through(i64::MAX,Some(&keys))}).is_err());
    let sends=Cell::new(0);
    assert!(before.remote(||{sends.set(sends.get()+1);Ok(())}).is_err());
    assert_eq!((seals.get(),sends.get()),(0,0));
    let current=RuntimeSyncControl {generation:rpc::global_generation()};
    let sent=current.local(||store.outgoing_through(i64::MAX,Some(&keys)))?;
    current.remote(||crate::rpc_serve::advance_generation(current.generation))?;
    let acknowledgements=Cell::new(0);
    assert!(current.local(||{
        acknowledgements.set(acknowledgements.get()+1);
        store.acknowledge(&sent,&[respire_app::transport::protocol::Receipt {
            op_id:sent[0].op_id.clone(),status:"applied".into(),stored_rev:1,head_rev:1
        }],false)
    }).is_err());
    assert_eq!(acknowledgements.get(),0);
    assert_eq!(store.sync_counts()?.0,1);
    Ok(())
}
