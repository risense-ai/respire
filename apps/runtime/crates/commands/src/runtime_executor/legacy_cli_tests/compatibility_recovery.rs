#![cfg(test)]

use super::{capture_run, with_isolated_profile, with_isolated_session};
use anyhow::{Context, Result};
use serde_json::{json, Value};

#[test]
fn compatibility_commands_export_201_complete_records_and_settle_without_cloud() -> Result<()> {
    with_isolated_session(|root| {
        let store = respire_app::transport::local::LocalStore::open(&root.join("rsrs.db"))?;
        let keys = crate::engine::build_session()?;
        let db = rusqlite::Connection::open(store.database_path().context("fixture path")?)?;
        let source = r#" {
          "kind":"knowledge","memory_contract":1,"artifact":{"future":{"nested":[null,42,"tail"]}},
          "future":{"null":null,"n":1.2300e+04},"see_also":[],"supersedes":"","summary":null,
          "emotion":0.123456789,"tags":" a, b ,,a ","title":"original","content":"unicode-λ\nTAIL",
          "user":"inner","computer":"fixture","project":"p","created_at":"created","updated_at":"inner-clock"
        }
"#;
        let expected = json!({"id":"entry","user":"routing","updated_at":"2026-10-01T00:00:00Z",
            "deleted":true,"payload_json":source});
        let mut blob = respire_app::StoredMemory::new_pending("entry".into(), "routing".into());
        blob.updated_at = "2026-10-01T00:00:00Z".into();
        blob.deleted = true;
        (blob.nonce, blob.ciphertext) = keys.encrypt_content(source)?;
        for n in 0..201 {
            let epoch = format!("local:compatibility:{n:04}");
            db.execute("INSERT INTO sync_inbox(epoch,rev,id,status,wire) VALUES(?1,1,'entry','conflict_saved',?2)",
                rusqlite::params![epoch,serde_json::to_string(&blob)?])?;
            db.execute("INSERT INTO sync_conflict_analysis VALUES(?1,1,'needs_review',0,'incoming_compatibility_field_loss')",[epoch])?;
        }
        let run = |args: Vec<String>| -> Result<crate::output::ResultEnvelope> {
            let captured = capture_run(args);
            anyhow::ensure!(captured.exit == 0, "{:?}", captured.envelope);
            Ok(captured.envelope)
        };
        let first = run(vec![
            "--json".into(),
            "sync-history".into(),
            "--local-conflicts".into(),
            "--id".into(),
            "entry".into(),
        ])?;
        assert_eq!(first.details.as_array().unwrap().len(), 200);
        assert_eq!(first.summary["complete_export"], true);
        assert_eq!(first.details[0]["record"], expected);
        assert_eq!(first.details[0]["entry_unavailable"], true);
        let after = first.summary["next_after"]
            .as_str()
            .context("continuation")?;
        let second = run(vec![
            "--json".into(),
            "sync-history".into(),
            "--local-conflicts".into(),
            "--after".into(),
            after.into(),
            "--id".into(),
            "entry".into(),
        ])?;
        assert_eq!(second.details.as_array().unwrap().len(), 1);
        assert_eq!(second.summary["complete_export"], true);
        assert!(second.summary["next_after"].is_null());
        assert_eq!(second.details[0]["record"], expected);
        let export = root.join("complete-originals.json");
        std::fs::write(&export, serde_json::to_vec(&second)?)?;
        let recovered: Value = serde_json::from_slice(&std::fs::read(export)?)?;
        assert_eq!(recovered["details"][0]["record"], expected);
        assert_eq!(
            recovered["details"][0]["record"]["payload_json"]
                .as_str()
                .unwrap()
                .as_bytes(),
            source.as_bytes()
        );
        assert_eq!(store.sync_counts()?.1, 201); // Export is never an implicit decision.
        assert!(store
            .processed_conflict_action("local:compatibility:0000", 1)?
            .is_none());
        let epoch = second.details[0]["epoch"].as_str().unwrap();
        let resolution = run(vec![
            "--json".into(),
            "sync-resolve".into(),
            "--epoch".into(),
            epoch.into(),
            "--rev".into(),
            "1".into(),
            "--head-rev".into(),
            "0".into(),
            "--action".into(),
            "keep-current".into(),
        ])?;
        assert_eq!(resolution.summary["local"], true);
        assert_eq!(resolution.summary["pending_conflicts"], 200);
        assert!(store.outgoing_resolutions()?.is_empty());
        assert!(store.outgoing()?.is_empty());
        store.maintain_sync_storage()?;
        assert_eq!(
            store
                .local_compatibility_history(Some("entry"), None)?
                .0
                .len(),
            200
        );
        Ok(())
    })
}

#[test]
fn compatibility_raw_export_handles_typed_failure_and_keeps_failed_export_unresolved() -> Result<()>
{
    with_isolated_session(|root| {
        let path = root.join("rsrs.db");
        let store = respire_app::transport::local::LocalStore::open(&path)?;
        let keys = crate::engine::build_session()?;
        let db = rusqlite::Connection::open(&path)?;
        let epoch = "local:compatibility:raw";
        for (source, complete) in [
            (" {\"kind\":42,\"emotion\":\"future\",\"n\":1e400} \n", true),
            ("{\"broken\":", false),
        ] {
            let mut blob = respire_app::StoredMemory::new_pending("entry".into(), "routing".into());
            (blob.nonce, blob.ciphertext) = keys.encrypt_content(source)?;
            let wire = serde_json::to_string(&blob)?;
            db.execute("INSERT OR REPLACE INTO sync_inbox(epoch,rev,id,status,wire) VALUES(?1,1,'entry','conflict_saved',?2)",rusqlite::params![epoch,wire])?;
            db.execute("INSERT OR REPLACE INTO sync_conflict_analysis VALUES(?1,1,'needs_review',0,'incoming_compatibility_field_loss')",[epoch])?;
            let result = capture_run(vec![
                "--json".into(),
                "sync-history".into(),
                "--local-conflicts".into(),
            ]);
            assert_eq!(result.exit, if complete { 0 } else { 2 });
            assert_eq!(result.envelope.summary["complete_export"], complete);
            if complete {
                assert_eq!(
                    result.envelope.details[0]["record"]["payload_json"]
                        .as_str()
                        .unwrap()
                        .as_bytes(),
                    source.as_bytes()
                );
                assert_eq!(result.envelope.details[0]["entry_unavailable"], true);
            } else {
                assert!(result.envelope.details[0].get("record").is_none());
                assert!(result.envelope.details[0].get("decode_error").is_some());
            }
            assert_eq!(store.sync_counts()?.1, 1);
            assert!(store.processed_conflict_action(epoch, 1)?.is_none());
            store.maintain_sync_storage()?;
            let reopened = respire_app::transport::local::LocalStore::open(&path)?;
            let retained: String = db.query_row(
                "SELECT wire FROM sync_inbox WHERE epoch=?1",
                [epoch],
                |row| row.get(0),
            )?;
            assert_eq!(retained, wire);
            assert_eq!(reopened.local_compatibility_history(None, None)?.0.len(), 1);
        }
        Ok(())
    })
}

#[test]
fn compatibility_locked_export_reports_incomplete_without_discarding_original() -> Result<()> {
    with_isolated_profile(false, |root| {
        let store = respire_app::transport::local::LocalStore::open(&root.join("rsrs.db"))?;
        let db = rusqlite::Connection::open(store.database_path().context("fixture path")?)?;
        let blob = respire_app::StoredMemory::new_pending("entry".into(), "routing".into());
        db.execute("INSERT INTO sync_inbox VALUES('local:compatibility:locked',1,'entry','conflict_saved',NULL,?1,'')",[serde_json::to_string(&blob)?])?;
        db.execute("INSERT INTO sync_conflict_analysis VALUES('local:compatibility:locked',1,'needs_review',0,'incoming_compatibility_field_loss')",[])?;
        let result = capture_run(vec![
            "--json".into(),
            "sync-history".into(),
            "--local-conflicts".into(),
        ]);
        assert_eq!(result.exit, 2, "{:?}", result.envelope);
        assert!(matches!(
            result.envelope.status,
            crate::output::Status::Warn
        ));
        assert_eq!(result.envelope.summary["complete_export"], false);
        assert_eq!(result.envelope.details[0]["locked"], true);
        assert_eq!(store.sync_counts()?.1, 1);
        store.maintain_sync_storage()?;
        assert_eq!(store.local_compatibility_history(None, None)?.0.len(), 1);
        Ok(())
    })
}

#[test]
fn compatibility_supported_restore_uses_the_existing_queue_without_cloud_binding() -> Result<()> {
    with_isolated_session(|root| {
        let store = respire_app::transport::local::LocalStore::open(&root.join("rsrs.db"))?;
        let keys = crate::engine::build_session()?;
        let db = rusqlite::Connection::open(store.database_path().context("fixture path")?)?;
        let mut blob = respire_app::StoredMemory::new_pending("entry".into(), "test".into());
        blob.updated_at = "2026-10-01T00:00:00Z".into();
        let payload = json!({"kind":"context","tags":" a, b ","title":"supported original",
            "content":"full original body","user":"test","computer":"fixture","project":"p",
            "created_at":"2026-10-01T00:00:00Z","updated_at":"2026-10-01T00:00:00Z"});
        (blob.nonce, blob.ciphertext) = keys.encrypt_content(&payload.to_string())?;
        db.execute("INSERT INTO sync_inbox VALUES('local:compatibility:restore',1,'entry','conflict_saved',NULL,?1,'')",[serde_json::to_string(&blob)?])?;
        db.execute("INSERT INTO sync_conflict_analysis VALUES('local:compatibility:restore',1,'needs_review',0,'incoming_compatibility_field_loss')",[])?;
        let result = capture_run(vec![
            "--json".into(),
            "sync-restore".into(),
            "--epoch".into(),
            "local:compatibility:restore".into(),
            "--rev".into(),
            "1".into(),
        ]);
        assert_eq!(result.exit, 2, "{:?}", result.envelope);
        assert!(matches!(
            result.envelope.status,
            crate::output::Status::Pending
        ));
        assert_eq!(result.envelope.summary["local"], true);
        assert_eq!(result.envelope.summary["pending_sync"], true);
        let outgoing = store.outgoing()?;
        assert_eq!(outgoing.len(), 1);
        assert!(store.outgoing_resolutions()?.is_empty());
        assert_eq!(
            store.processed_conflict_action("local:compatibility:restore", 1)?,
            None
        );
        store.acknowledge_legacy(&outgoing, &[true])?;
        assert_eq!(
            store
                .processed_conflict_action("local:compatibility:restore", 1)?
                .as_deref(),
            Some("restore")
        );
        store.maintain_sync_storage()?;
        assert!(store.local_compatibility_history(None, None)?.0.is_empty());
        Ok(())
    })
}
