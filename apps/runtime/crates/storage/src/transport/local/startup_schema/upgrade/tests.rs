#![cfg(test)]

use super::*;
use crate::transport::local::WitnessReport;
use serde_json::json;
use std::fs;

fn publish_bound(store: &LocalStore, path: &std::path::Path) -> Result<()> {
    let root = path.parent().unwrap().canonicalize()?;
    let scope = crate::transport::local::StoreScope {
        installation: root.clone(), profile: root, database: path.canonicalize()?,
        generation: uuid::Uuid::new_v4().to_string(), space: "parent".into(), owner: "route".into(),
    };
    store.install_store_scope(&scope, Some("synthetic"))
}

fn fixture(version: i64) -> Result<(tempfile::TempDir, PathBuf, SessionKeys, Connection)> {
    let dir = tempfile::tempdir()?;
    #[cfg(windows)]
    let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
        dir.path(),
    )?;
    #[cfg(not(windows))]
    let root = dir.path().canonicalize()?;
    let path = root.join("legacy.db");
    let keys = SessionKeys::from_urk([42; 32])?;
    if version == 0 {
        fs::write(
            &path,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../../test-cases/fixtures/db/respire-1x-synthetic.db"
            )),
        )?;
    } else {
        drop(LocalStore::open(&path)?);
    }
    let db = Connection::open(&path)?;
    witness::register_witness_functions(&db)?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA wal_checkpoint(TRUNCATE);",
    )?;
    for suffix in ["old", "new"] {
        let raw = json!({"title":"title","kind":"context","tags":"","content":"X".repeat(501)+suffix,
        "user":"inner","computer":"","project":"","created_at":"created","updated_at":"clock",
        "see_also":["other","other"],"future":{"nullable":null}});
        let (nonce, cipher) = keys.encrypt_content(&raw.to_string())?;
        db.execute("INSERT INTO memories(id,user,updated_at,ciphertext,nonce,dirty,title,kind,created_at,importance)
          VALUES('one','route','outer',?1,?2,1,'title','context','created','normal')
          ON CONFLICT(id) DO UPDATE SET ciphertext=excluded.ciphertext,nonce=excluded.nonce", [&cipher,&nonce])?;
    }
    db.execute_batch("INSERT INTO memories(id,deleted,dirty) VALUES('empty',1,0)")?;
    Ok((dir, path, keys, db))
}

fn plan(keys: &SessionKeys) -> PreviewUpgrade<'_> {
    PreviewUpgrade {
        keys,
        backup_budget: u64::MAX,
        binding: Binding::Bound { epoch: None },
        uncaptured: &[],
    }
}

fn reopen_twice(path: &Path) -> Result<()> {
    let snapshot = || {
        migration_manifest::read(&Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?)
    };
    let committed = snapshot()?;
    for _ in 0..2 {
        let store = LocalStore::open_existing(path)?;
        assert!(store.has_structured_records()?);
        drop(store);
        assert!(LocalStore::upgrade_preview(
            path,
            |_| panic!("repeated unlock"),
            |_, _| panic!("repeated conversion")
        )?
        .is_none());
        assert!(snapshot()? == committed);
    }
    let prefix = format!(
        "{}.bak-pre-v2-",
        path.file_name().unwrap().to_string_lossy()
    );
    let count = fs::read_dir(path.parent().unwrap())?
        .collect::<std::io::Result<Vec<_>>>()?
        .iter()
        .filter(|f| f.file_name().to_string_lossy().starts_with(&prefix))
        .count();
    assert_eq!(count, 1);
    Ok(())
}

#[test]
fn wal_upgrade_and_two_cold_opens() -> Result<()> {
    for version in [0, 1] {
        let (_dir, path, keys, db) = fixture(version)?;
        let before = migration_manifest::read(&db)?;
        let prefix = WitnessReport::verify(&db)?;
        let backup = LocalStore::upgrade_preview(
            &path,
            |_| Ok(plan(&keys)),
            |tx, _| {
                assert!(!tx.is_autocommit());
                assert_eq!(
                    super::super::schema_version::require_supported(tx)?,
                    version
                );
                tx.prepare(
                    "SELECT content,local_payload FROM memories JOIN sync_outbox USING(id)",
                )?;
                Ok(())
            },
        )?
        .unwrap();
        assert!(migration_manifest::read(&Connection::open(backup)?)? == before);
        assert_eq!(WitnessReport::verify(&db)?.count, prefix.count);
        assert!(db
            .prepare("SELECT 1 FROM memory_entries WHERE id='one' AND substr(content,502)='new'")?
            .exists([])?);
        assert!(db
            .prepare("SELECT 1 FROM memory_link_index WHERE source='one' AND target='other'")?
            .exists([])?);
        assert!(db.prepare("SELECT 1 FROM sync_outbox p JOIN sync_outbox c ON p.op_id=c.parent_op_id WHERE p.seq=1 AND c.seq=2")?.exists([])?);
        for name in [
            "memory_receipt_by_id",
            "retrieval_changes_by_revision",
            "incoming_link",
        ] {
            assert!(db
                .prepare("SELECT 1 FROM sqlite_schema WHERE type='index' AND name=?1")?
                .exists([name])?);
        }
        drop(db);
        reopen_twice(&path)?;
        let store = LocalStore::open_existing(&path)?;
        let mut record = store.read_record("one")?.unwrap();
        assert_eq!(record.payload.content, "X".repeat(501) + "new");
        assert!(record.payload.unknown_fields.contains_key("future"));
        // The new local record is independent of the opaque migrated extension.
        record.payload.unknown_fields.clear();
        record.id = "local".into();
        record.payload.content = "written after conversion".into();
        assert!(store.put_record(&record).is_err());
        publish_bound(&store, &path)?;
        store.put_record(&record)?;
        assert!(store.prepare_outbox_seal(&keys, store.outgoing_boundary()?)?.is_some());
        drop(store);
        let restarted = LocalStore::open_existing(&path)?;
        assert_eq!(
            restarted.read_record("local")?.unwrap().payload.content,
            record.payload.content
        );
        assert_eq!(restarted.outgoing()?.len(), 2);
    }
    Ok(())
}

#[test]
fn valid_pages_with_semantic_damage_roll_back_all_stages() -> Result<()> {
    let cases = [
        (
            "UPDATE memories SET content=substr(content,1,501)||'bad' WHERE id='one'",
            "logical head",
        ),
        (
            "UPDATE sync_outbox SET parent_op_id=NULL WHERE seq=2",
            "pending evidence",
        ),
        (
            "DELETE FROM witness_log WHERE seq=(SELECT max(seq) FROM witness_log)",
            "retained authority",
        ),
        (
            "DROP TRIGGER sync_capture_insert;
          CREATE TRIGGER sync_capture_insert AFTER INSERT ON memories BEGIN SELECT 1; END;",
            "schema or triggers",
        ),
        (
            "PRAGMA defer_foreign_keys=ON;
          INSERT INTO query_feedback VALUES(999,'one',1,'human',0,1)",
            "foreign key",
        ),
        (
            "UPDATE memories SET recall_count=123 WHERE id='one'",
            "legacy memory",
        ),
        (
            "UPDATE memories SET content_head='changed' WHERE id='one'",
            "content prefix",
        ),
        (
            "INSERT INTO meta(key,value) VALUES('unexpected','preserve')",
            "metadata mismatch",
        ),
        (
            "UPDATE sync_outbox SET user='other' WHERE seq=2",
            "pending evidence",
        ),
    ];
    for (sql, reason) in cases {
        let (_dir, path, keys, db) = fixture(1)?;
        let before = migration_manifest::read(&db)?;
        let failure = LocalStore::upgrade_preview(
            &path,
            |_| Ok(plan(&keys)),
            |tx, _| {
                tx.execute_batch(sql)?;
                assert_eq!(
                    tx.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))?,
                    "ok"
                );
                Ok(())
            },
        )
        .unwrap_err();
        assert!(failure.to_string().contains(reason), "{sql}: {failure:#}");
        assert!(before == migration_manifest::read(&db)?);
    }
    Ok(())
}

#[test]
#[ignore = "requires frozen #364 replay.generate in the isolated target"]
fn frozen_upgrade() -> Result<()> {
    let root = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("oracle");
    let (_dir, path, keys, db) = fixture(1)?;
    drop(db);
    fs::copy(root.join("source.db"), &path)?;
    LocalStore::upgrade_preview(&path, |_| Ok(plan(&keys)), |_, _| Ok(()))?.unwrap();
    reopen_twice(&path)?;
    Connection::open(path)?.backup(rusqlite::DatabaseName::Main, root.join("verified.db"), None)?;
    Ok(())
}

#[test]
fn incomplete_receipt_projection_rolls_back() -> Result<()> {
    let (_dir, path, keys, db) = fixture(1)?;
    db.execute_batch("INSERT INTO meta SELECT 'v1_memory_receipt_example',json_object('memory_id',id,'snapshot',
        json_object('id',id,'user',user,'updated_at',updated_at,'deleted',json('false'),
        'ciphertext',ciphertext,'nonce',nonce,'embedding_enc',embedding_enc)) FROM sync_outbox WHERE seq=1")?;
    let before = migration_manifest::read(&db)?;
    let item = |tx: &Transaction<'_>, _: &SessionKeys| -> Result<()> {
        tx.execute("UPDATE meta SET value=json_set(value,'$.item',json_object('content','old')) WHERE key='v1_memory_receipt_example'",[])?;
        Ok(())
    };
    for failure in ["callback interrupted", "metadata mismatch"] {
        let error = LocalStore::upgrade_preview(
            &path,
            |_| Ok(plan(&keys)),
            |tx, k| {
                item(tx, k)?;
                if failure == "callback interrupted" {
                    anyhow::bail!(failure);
                }
                tx.execute(
                    "UPDATE meta SET value=json_set(value,'$.memory_id','changed')
                     WHERE key='v1_memory_receipt_example'",
                    [],
                )?;
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), failure);
        assert!(before == migration_manifest::read(&db)?);
    }
    let error = LocalStore::upgrade_preview(&path, |_| Ok(plan(&keys)), item).unwrap_err();
    assert_eq!(error.to_string(), "metadata mismatch");
    assert!(before == migration_manifest::read(&db)?);
    Ok(())
}

#[test]
fn device_backfill_is_verified_once_and_never_sendable() -> Result<()> {
    let (_dir, path, keys, db) = fixture(0)?;
    db.execute_batch("DELETE FROM sync_outbox WHERE seq=2")?;
    LocalStore::upgrade_preview(
        &path,
        |_| {
            Ok(PreviewUpgrade {
                binding: Binding::Device,
                uncaptured: &["one"],
                ..plan(&keys)
            })
        },
        |_, _| Ok(()),
    )?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sync_outbox WHERE state='device_pending'",
            [],
            |r| r.get::<_, usize>(0)
        )?,
        2
    );
    assert!(!db
        .prepare("SELECT 1 FROM sync_outbox WHERE state='pending'")?
        .exists([])?);
    drop(db);
    reopen_twice(&path)
}

#[test]
fn preparation_race_stops_before_publication() -> Result<()> {
    let (_dir, path, keys, db) = fixture(1)?;
    let error = LocalStore::upgrade_preview(
        &path,
        |_| {
            db.execute("UPDATE memories SET recall_count=19 WHERE id='one'", [])?;
            Ok(plan(&keys))
        },
        |_, _| panic!("changed generation"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("generation changed"));
    assert_eq!(super::super::schema_version::require_supported(&db)?, 1);
    for entry in fs::read_dir(path.parent().unwrap())? {
        assert!(!entry?.file_name().to_string_lossy().contains("bak-pre-"));
    }
    Ok(())
}

#[test]
fn current_requires_exact_indexes_and_triggers() -> Result<()> {
    for name in [
        "INDEX memory_receipt_by_id",
        "INDEX retrieval_changes_by_revision",
        "TRIGGER link_insert",
        "TRIGGER witness_source_update_v1",
    ] {
        let (_dir, path, keys, db) = fixture(1)?;
        LocalStore::upgrade_preview(&path, |_| Ok(plan(&keys)), |_, _| Ok(()))?;
        db.execute_batch(&format!("DROP {name}"))?;
        assert!(LocalStore::open_existing(&path).is_err());
        assert!(LocalStore::open_read_only(&path).is_err());
        assert!(LocalStore::open(&path).is_err());
        assert!(LocalStore::upgrade_preview(
            &path,
            |_| panic!("unexpected unlock"),
            |_, _| panic!("unexpected repair")
        )
        .is_err());
    }
    Ok(())
}

#[test]
fn bound_v2_keeps_epoch_and_continues_original_witness() -> Result<()> {
    let (_dir, path, keys, db) = fixture(1)?;
    db.execute("INSERT INTO meta VALUES('sync_v2_epoch','epoch')", [])?;
    let prefix = WitnessReport::verify(&db)?;
    LocalStore::upgrade_preview(
        &path,
        |_| {
            Ok(PreviewUpgrade {
                binding: Binding::Bound {
                    epoch: Some("epoch"),
                },
                ..plan(&keys)
            })
        },
        |_, _| Ok(()),
    )?;
    assert_eq!(WitnessReport::verify(&db)?.head, prefix.head);
    db.execute("UPDATE memories SET content='later' WHERE id='one'", [])?;
    let continued = WitnessReport::verify(&db)?;
    assert!(continued.intact);
    assert_eq!(continued.count, prefix.count + 1);
    assert!(db
        .prepare("SELECT 1 FROM witness_log WHERE prev=?1 AND after_digest LIKE 'v2:%'")?
        .exists([prefix.head])?);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sync_outbox WHERE state='pending'",
            [],
            |r| r.get::<_, usize>(0)
        )?,
        2
    );
    Ok(())
}

#[test]
fn failed_legacy_steps_leave_the_verified_original_selected() -> Result<()> {
    for stage in ["history", "projection", "queue"] {
        let (_dir, path, keys, db) = fixture(1)?;
        let sql = match stage {
            "history" => "UPDATE sync_outbox SET nonce='broken' WHERE seq=1",
            "projection" => "UPDATE memories SET title='different' WHERE id='one'",
            _ => "UPDATE sync_outbox SET parent_op_id='lost' WHERE seq=2",
        };
        db.execute_batch(sql)?;
        let before = migration_manifest::read(&db)?;
        let result = LocalStore::upgrade_preview(
            &path,
            |_| Ok(plan(&keys)),
            |_, _| panic!("unexpected callback"),
        );
        assert!(result.is_err(), "{stage}");
        assert!(before == migration_manifest::read(&db)?);
        assert_eq!(super::super::schema_version::require_supported(&db)?, 1);
    }
    Ok(())
}

#[test]
fn historical_catalog_keeps_evidence_and_accepts_new_writes() -> Result<()> {
    for version in [0, 1] {
        let (_dir, path, keys, db) = fixture(1)?;
        drop(db);
        fs::write(&path, super::super::startup_schema_tests::golden_db()?)?;
        let db = Connection::open(&path)?;
        witness::register_witness_functions(&db)?;
        db.execute_batch("DELETE FROM sync_outbox; DELETE FROM memories")?;
        let body = json!({"title":"old","kind":"context","tags":"","content":"historical",
            "user":"owner","computer":"","project":"","created_at":"created","updated_at":"clock"});
        let (nonce, cipher) = keys.encrypt_content(&body.to_string())?;
        db.execute("INSERT INTO memories(id,user,ciphertext,nonce,created_at,updated_at,title,embedding_enc)
            VALUES('one','owner',?1,?2,'created','clock','old','vector')", [&cipher,&nonce])?;
        // The golden remote head predates retained wire bytes. Its missing
        // evidence must block conversion even when the local body is valid.
        if version == 0 {
            let before = migration_manifest::read_historical(&db)?;
            let error = LocalStore::upgrade_preview(
                &path,
                |_| {
                    Ok(PreviewUpgrade {
                        uncaptured: &["one"],
                        ..plan(&keys)
                    })
                },
                |_, _| panic!("missing evidence"),
            )
            .unwrap_err();
            assert!(error.to_string().contains("missing remote head evidence"));
            assert!(before == migration_manifest::read_historical(&db)?);
        }
        db.execute_batch("DELETE FROM sync_remote_heads")?;
        if version == 1 {
            super::super::all_steps(&db)?;
            db.pragma_update(None, "user_version", 1)?;
        }
        drop(db);
        let destination = path.with_file_name("complete.db");
        fs::copy(&path, &destination)?;
        let path = destination;
        let backup = LocalStore::upgrade_preview(
            &path,
            |_| {
                Ok(PreviewUpgrade {
                    uncaptured: if version == 0 { &["one"] } else { &[] },
                    ..plan(&keys)
                })
            },
            |_, _| Ok(()),
        )?
        .unwrap();
        assert_eq!(
            super::super::schema_version::require_supported(&Connection::open(backup)?)?,
            version
        );
        reopen_twice(&path)?;
        let store = LocalStore::open_existing(&path)?;
        let mut record = store.read_record("one")?.unwrap();
        assert_eq!(record.payload.content, "historical");
        assert!(store.connection.prepare(
            "SELECT 1 FROM memories WHERE ciphertext=?1 AND nonce=?2 AND embedding_enc='vector'"
        )?.exists([cipher, nonce])?);
        record.id = "another".into();
        assert!(store.put_record(&record).is_err());
        publish_bound(&store, &path)?;
        store.put_record(&record)?;
        assert!(store.prepare_outbox_seal(&keys, store.outgoing_boundary()?)?.is_some());
        drop(store);
        let store = LocalStore::open_existing(&path)?;
        assert_eq!(
            store.read_record("another")?.unwrap().payload.content,
            "historical"
        );
        assert_eq!(store.outgoing()?.len(), 1);
    }
    Ok(())
}
