#![cfg(test)]
use super::{capture_run, with_isolated_session};
use anyhow::Result;
use respire_app::transport::local::{LocalStore, StoreScope};
use respire_protocol::LocalRecord;
use serde_json::json;

#[test]
fn sync_reset_entrypoint_seals_offline_edits_and_preserves_binding() -> Result<()> {
    with_isolated_session(|root| {
        let path = root.join("rsrs.db");
        let store = LocalStore::create_preview(&path)?;
        let root = root.canonicalize()?;
        let scope = StoreScope {
            installation: root.clone(),
            profile: root,
            database: path.canonicalize()?,
            generation: uuid::Uuid::new_v4().to_string(),
            space: "parent".into(),
            owner: "test".into(),
        };
        store.install_store_scope(&scope, None)?;
        store.bind_after_pull(&scope, "test", "http://127.0.0.1:1", &Default::default())?;
        let mut record = LocalRecord {
            id: "entry".into(),
            user: "test".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            deleted: false,
            payload: serde_json::from_value(
                json!({"kind":"context","tags":"","title":"offline", "content":"A",
                "user":"test","updated_at":"inner","created_at":"created","computer":"fixture","project":"p"}),
            )?,
        };
        store.put_record(&record)?;
        let boundary = store.outgoing_boundary()?;
        record.payload.content = "B".into();
        store.put_record(&record)?;
        store.begin_sync_epoch("old")?;
        let before = store.local_history(None)?;
        let captured = capture_run(vec!["--json".into(), "sync-reset".into()]);
        assert_eq!(captured.exit, 0, "{:?}", captured.envelope);
        assert_eq!(captured.envelope.command, "sync-reset");
        assert_eq!(store.meta_get("sync_v2_epoch")?, None);
        assert!(store.bound_to(&scope, "test", "http://127.0.0.1:1")?);
        assert!(store.outgoing_through(boundary)?.is_empty());
        let queue = store.outgoing()?;
        assert_eq!(queue.len(), 2);
        let keys = crate::engine::build_session()?;
        for (index, op) in queue.iter().enumerate() {
            assert!(before.iter().all(|old| old["op_id"] != op.op_id));
            assert_eq!(op.base_rev, None);
            assert_eq!(
                respire_app::MemoryEngine::open(&keys, &op.blob)?.content,
                ["A", "B"][index]
            );
        }
        assert_eq!(queue[0].parent_op_id, None);
        assert_eq!(
            queue[1].parent_op_id.as_deref(),
            Some(queue[0].op_id.as_str())
        );
        assert_eq!(store.read_record("entry")?.unwrap().payload.content, "B");
        drop(store);
        let reopened = LocalStore::open_existing(&path)?;
        assert_eq!(
            serde_json::to_value(reopened.outgoing()?)?,
            serde_json::to_value(queue)?
        );
        assert!(reopened.bound_to(&scope, "test", "http://127.0.0.1:1")?);
        Ok(())
    })
}
