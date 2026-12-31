    fn test_app(dir: &std::path::Path) -> anyhow::Result<App> {
        let keys = crate::memory::SessionKeys::from_urk([7u8; 32])?;
        let store = LocalStore::open(&dir.join("t.db"))?;
        Ok(App {
            keys,
            store,
            embedder: Box::new(crate::memory::search::HashingEmbedder::default()),
        })
    }

    fn important(title: &str, content: &str) -> CreateReq {
        CreateReq {
            title: title.to_owned(),
            content: content.to_owned(),
            importance: Some("important".to_owned()),
            kind: "context".to_owned(),
            ..CreateReq::default()
        }
    }

    #[test]
    fn recall_keeps_indexed_memories_available_during_sync() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let app = test_app(dir.path())?;
        let (empty, pending) = recall_candidates(&app.store)?;
        assert!(empty.is_empty());
        assert_eq!(pending, 0);
        let indexed = app.create(&important("indexed", "rust memory"))?;
        let mut incoming = app.create(&important("incoming", "rust memory"))?;
        incoming.updated_at = "2099-01-01T00:00:00Z".into();
        incoming.content = "synchronized rust memory".into();
        let mut source = MemoryEngine::seal(&app.keys,
            &crate::memory::search::HashingEmbedder::default(), &incoming, "fixture")?;
        source.local_artifact.clear();
        app.store.put_synced(&source)?;
        let (ready, pending) = recall_candidates(&app.store)?;
        assert_eq!(pending, 1);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].id, indexed.id);
        let hits = app.search("rust memory", 10, None)?;
        assert!(hits.iter().any(|hit| hit.entry.id == indexed.id));
        assert!(hits.iter().all(|hit| hit.entry.id != incoming.id));
        assert_eq!(app.store.rebuild_index_with_progress(
            &app.keys, &crate::memory::search::HashingEmbedder::default(), "m3", |_, _| Ok(())
        )?, 1);
        let (ready, pending) = recall_candidates(&app.store)?;
        assert_eq!(ready.len(), 2);
        assert_eq!(pending, 0);
        Ok(())
    }

    #[test]
    fn recall_preserves_all_pending_and_corrupt_index_errors() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let app = test_app(dir.path())?;
        let mut memory = app.create(&important("source", "rust memory"))?;
        memory.updated_at = "2099-01-01T00:00:00Z".into();
        let mut source = MemoryEngine::seal(&app.keys,
            &crate::memory::search::HashingEmbedder::default(), &memory, "fixture")?;
        source.local_artifact.clear();
        app.store.put_synced(&source)?;
        let error = recall_candidates(&app.store).err()
            .ok_or_else(|| anyhow!("all-pending recall succeeded"))?;
        assert!(error.downcast_ref::<IndexPending>().is_some());
        source.local_artifact = b"invalid artifact".to_vec();
        app.store.put_inner(&source, false)?;
        assert!(recall_candidates(&app.store).is_err());
        Ok(())
    }

    #[test]
    fn plaintext_crud_preserves_owner_author_and_one_capture_per_edit() -> anyhow::Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let path = isolate.path().join("working.db");
        let app = App {
            keys: crate::memory::SessionKeys::from_urk([7; 32])?,
            store: LocalStore::open_plaintext(&path)?,
            embedder: Box::new(crate::memory::search::HashingEmbedder::default()),
        };
        let body = "\u{8bb0}\u{5fc6}\n".repeat(200);
        let mut entry = app.create(&important("original", &body))?;
        assert_eq!(app.show(&entry.id)?.entry.content, body);
        entry.user = "payload-author".into();
        let legacy = test_app(isolate.path())?;
        legacy.store.put(&MemoryEngine::seal(&legacy.keys, &legacy.embedder, &entry, "storage-owner")?)?;
        let check_owner = || -> anyhow::Result<()> {
            let row = legacy.store.read_entry(&legacy.keys, &entry.id)?.context("missing encrypted row")?;
            assert_eq!(row.owner, "storage-owner");
            assert_eq!(row.entry.user, entry.user);
            assert!(!row.deleted);
            Ok(())
        };
        legacy.update(&entry.id, None, Some("encrypted edit".into()), None, None)?;
        check_owner()?;
        assert!(legacy.delete(&entry.id)?);
        assert_eq!(legacy.restore(&entry.id)?.content, "encrypted edit");
        check_owner()?;
        let queued = legacy.store.outgoing()?;
        assert_eq!(queued.len(), 4);
        assert!(queued.iter().all(|op| op.blob.user == "storage-owner"));
        entry.unknown_fields.insert("future".into(), serde_json::json!({"nested":[1,null]}));
        assert!(crate::metadata_gate::ensure_write(&app.store, &entry).is_err());
        app.store.put_entry(&entry, "storage-owner", &entry.updated_at, false, Some(1))?;
        let revised = format!("{body}new tail");
        app.update(&entry.id[..8], None, Some(revised.clone()), None, None)?;
        assert!(app.delete(&entry.id)?);
        assert!(app.show(&entry.id).is_err());
        let restored = app.restore(&entry.id)?;
        assert_eq!(restored.content, revised);
        assert_eq!(restored.user, entry.user);
        assert_eq!(restored.unknown_fields, entry.unknown_fields);
        let db = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let captures = db.query_row(
            "SELECT count(*),count(DISTINCT local_version),sum(deleted),sum(user='storage-owner')
             FROM sync_outbox WHERE id=?1", [&entry.id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?, row.get::<_, i64>(3)?)))?;
        assert_eq!(captures, (5, 5, 1, 4));
        let parent = app.create(&important("parent", "parent body"))?;
        let rejected = app.attach(&entry.id, &parent.id).expect_err("cross-owner attachment");
        assert!(rejected.is::<crate::input_error::InputError>());
        app.store.put_entry(&parent, "storage-owner", &parent.updated_at, false, Some(1))?;
        app.attach(&entry.id, &parent.id)?;
        let attached = app.show(&entry.id)?.entry;
        assert_eq!(attached.parent_id, parent.id);
        assert!(attached.updated_at > restored.updated_at);
        app.store.write_transaction(|| reparent(&app.keys, &app.store, &entry.id, &parent.id))?;
        app.promote(&entry.id)?;
        let promoted = app.show(&entry.id)?.entry;
        assert!(promoted.parent_id.is_empty());
        assert_eq!(promoted.unknown_fields, entry.unknown_fields);
        assert_eq!(app.store.entry(&entry.id)?.context("missing child")?.1, 8);
        assert!(app.store.purge_memory_exact(&entry.id)?);
        assert!(app.restore(&entry.id).is_err());
        Ok(())
    }

    #[test]
    fn opposite_attachments_commit_only_one_edge() -> anyhow::Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let path = isolate.path().join("tree.db");
        let store = LocalStore::open_plaintext(&path)?;
        let app = App {
            keys: SessionKeys::from_urk([7; 32])?, store,
            embedder: Box::new(crate::memory::search::HashingEmbedder::default()),
        };
        let a = app.create(&important("a", "first"))?.id;
        let b = app.create(&important("b", "second"))?.id;
        let other = LocalStore::open_plaintext(&path)?;
        let first = other.active_memory_exact(&a)?.context("missing first row")?;
        let second = app.store.active_memory_exact(&b)?.context("missing second row")?;
        let start = std::sync::Barrier::new(2);
        let (left, right) = std::thread::scope(|scope| {
            let left = scope.spawn(|| {
                let store = other;
                start.wait();
                reparent_exact(&app.keys, &store, &first, &b)
            });
            start.wait();
            let right = reparent_exact(&app.keys, &app.store, &second, &a);
            (left.join(), right)
        });
        let left = left.map_err(|_| anyhow!("attachment worker panicked"))?;
        let ((child, parent), error) = match (left, right) {
            (Ok(edge), Err(error)) | (Err(error), Ok(edge)) => (edge, error),
            results => anyhow::bail!("expected exactly one successful attachment: {results:?}"),
        };
        assert!(error.is::<crate::input_error::InputError>());
        assert_eq!(app.store.ancestor_chain(&child)?, [parent.clone()]);
        assert!(app.store.ancestor_chain(&parent)?.is_empty());
        Ok(())
    }

    #[test]
    fn plaintext_selection_keeps_order_versions_and_full_bodies() -> anyhow::Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let path = isolate.path().join("selected.db");
        let app = App {
            keys: SessionKeys::from_urk([7; 32])?,
            store: LocalStore::open_plaintext(&path)?,
            embedder: Box::new(crate::memory::search::HashingEmbedder::default()),
        };
        let first = app.create(&important("first", &format!("{}tail", "x".repeat(501))))?;
        let second = app.create(&important("second", "second body"))?;
        let legacy = test_app(isolate.path())?;
        for entry in [&first, &second] {
            legacy.store.save_entry(&legacy.keys, &legacy.embedder, entry, &entry.user, None)?;
        }
        let expected = export_json_from_store(&legacy.store, &legacy.keys)?;
        assert_eq!(export_json_from_store(&app.store, &app.keys)?, expected);
        for limit in [1, 10] {
            assert_eq!(serde_json::to_value(app.list(limit)?)?, serde_json::to_value(legacy.list(limit)?)?);
        }
        let hits = app.search("second body", 10, None)?;
        assert!(hits.iter().any(|hit| hit.entry.id == second.id));
        let mut edited = first.clone();
        edited.user = "author".into();
        edited.unknown_fields.insert("future".into(), serde_json::json!([null, {"n":1}]));
        app.store.put_entry(&edited, "owner", &edited.updated_at, false, Some(1))?;
        let (_, selected) = app.store.selected_entries(|store| Ok(vec![
            store.active_memory_exact(&second.id)?.context("second")?,
            store.active_memory_exact(&first.id)?.context("first")?,
        ]))?;
        assert_eq!(selected[0].entry.id, second.id);
        assert_eq!((&selected[1].owner[..], selected[1].version), ("owner", Some(2)));
        let exported = app.store.write_transaction(|| export_json_from_store(&app.store, &app.keys))?;
        let expected = expected.into_iter().map(|item| {
            if item["id"] == first.id { serde_json::to_value(&edited) } else { Ok(item) }
        }).collect::<serde_json::Result<Vec<_>>>()?;
        assert_eq!(exported, expected);
        let db = rusqlite::Connection::open(&path)?;
        crate::transport::local::register_witness_functions(&db)?;
        let mut child = second.clone();
        child.id = uuid::Uuid::new_v4().to_string();
        child.parent_id = first.id.clone();
        app.store.put_entry(&child, "owner", &child.updated_at, false, None)?;
        let mut foreign = child.clone();
        foreign.id = uuid::Uuid::new_v4().to_string();
        foreign.user = "owner".into();
        app.store.put_entry(&foreign, "other", &child.updated_at, false, None)?;
        assert!(export_subtree_payload_from_store(&app.store, &app.keys, "owner", &foreign.id).is_err());
        let (payload, _) = export_subtree_payload_from_store(&app.store, &app.keys, "owner", &first.id)?;
        assert_eq!(payload.items.iter().map(|item| &item.id).collect::<Vec<_>>(), [&first.id, &child.id]);
        assert_eq!(payload.items[1].parent_id, first.id);
        assert_eq!(payload.items[0].content, edited.content);
        app.store.put_entry(&foreign, "other", &child.updated_at, true, Some(1))?;
        app.store.put_entry(&child, "owner", &child.updated_at, true, Some(1))?;
        let source = crate::review::ReviewService::new(&app.keys, &app.store, "owner")?.recall_source()?;
        assert!(source.snapshots().iter().any(|row| row.id == child.id && row.deleted && row.entry.is_none()));
        assert!(source.entries().all(|entry| entry.id != child.id));
        assert!(db.execute("UPDATE core_artifacts SET artifact=123", [])? > 0);
        assert_eq!(export_json_from_store(&app.store, &app.keys)?, expected);
        app.store.meta_set("memory_metadata_v1_enabled", "1")?;
        edited.metadata.memory_contract = 1;
        edited.metadata.review_at = Some("2020-01-01T00:00:00.000Z".into());
        app.store.put_entry(&edited, "owner", &edited.updated_at, false, Some(2))?;
        let prior = app.store.put_entry(&second, "other", &second.updated_at, false, Some(1))?;
        let review = crate::review::ReviewService::new(&app.keys, &app.store, "owner")?;
        let other_review = crate::review::ReviewService::new(&app.keys, &app.store, "other")?;
        assert!(review.recall_source()?.has_metadata());
        assert!(!other_review.recall_source()?.has_metadata());
        let now = "2026-01-01T00:00:00.000Z";
        let revision = app.store.memory_revision()?;
        let denied = other_review.change(&first.id, &revision, Some(None), None, now);
        assert!(denied.err().context("accepted foreign target")?.to_string().contains("no authorized"));
        let rejected = review.change(&first.id, &revision, Some(None), None, now);
        assert!(rejected.err().context("accepted unknown metadata")?.to_string().contains("unsupported_metadata"));
        assert_eq!(app.store.memory_revision()?, revision);
        let preserved = app.store.read_entry(&app.keys, &first.id)?.context("missing opaque entry")?;
        assert_eq!(preserved.entry.unknown_fields, edited.unknown_fields);
        db.execute("UPDATE memories SET extras='bad' WHERE id=?1", [&first.id])?;
        assert!(review.recall_source().is_err());
        let other_source = other_review.recall_source()?;
        assert_eq!(other_source.entries().map(|entry| &entry.id).collect::<Vec<_>>(), [&second.id]);
        assert!(export_subtree_payload_from_store(&app.store, &app.keys, "owner", &first.id).is_err());
        let (other, _) = export_subtree_payload_from_store(&app.store, &app.keys, "other", &second.id)?;
        assert_eq!(other.items[0].id, second.id);
        let (_, entries) = app.store.selected_entries(|store| Ok(vec![
            store.active_memory_exact(&second.id)?.context("second")?,
        ]))?;
        assert_eq!(entries.len(), 1);
        assert!(export_json_from_store(&app.store, &app.keys).is_err());

        db.execute("UPDATE memories SET source_refs='{}' WHERE id=?1", [&first.id])?;
        assert!(review.recall_source().is_err());
        let mut target = second;
        target.metadata = edited.metadata;
        let id = &target.id;
        let version = app.store.put_entry(&target, "other", &target.updated_at, false, Some(prior))?;
        let before = app.store.memory_revision()?;
        let change = || other_review.change(id, &before, Some(None), None, now);
        db.execute_batch("CREATE TRIGGER fail_review_history BEFORE INSERT ON review_history
            BEGIN SELECT RAISE(ABORT,'simulated history failure'); END;")?;
        let error = change().err().context("history failure must abort the review")?;
        assert!(format!("{error:#}").contains("simulated history failure"), "{error:#}");
        assert_eq!(app.store.memory_revision()?, before);
        let read = || app.store.read_entry(&app.keys, id)?.context("missing review target");
        let old = read()?;
        assert_eq!(old.version, Some(version));
        assert_eq!(serde_json::to_value(old.entry)?, serde_json::to_value(&target)?);
        assert!(app.store.review_history(id, 1)?.is_empty());
        db.execute_batch("DROP TRIGGER fail_review_history")?;
        change()?;
        assert!(change().err().context("stale review accepted")?.to_string().contains("review_conflict"));
        let saved = read()?;
        assert_eq!(saved.version, Some(version + 1));
        assert_eq!(saved.owner, "other");
        assert_eq!(saved.entry.user, target.user);
        assert_eq!(saved.entry.metadata.review_at, None);
        let history = app.store.review_history(id, 2)?;
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].previous_review_at, target.metadata.review_at);
        assert_eq!(history[0].next_review_at, None);
        Ok(())
    }

    #[test]
    fn app_crud_tree_attach_promote() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let app = test_app(dir.path())?;
        let parent = app.create(&important("parent-node", "parent body about rust memory"))?;
        let child = app.create(&CreateReq {
            parent: Some(parent.id.clone()),
            ..important("child-node", "child body about rust ownership")
        })?;
        let status = app.status()?;
        assert_eq!(status.local_alive, 2);
        let listed = app.list(10)?;
        assert!(!listed.is_empty());
        let found = app.search("rust memory", 5, None)?;
        assert!(!found.is_empty());
        let detail = app.show(&parent.id[..8])?;
        assert_eq!(detail.entry.id, parent.id);
        assert!(detail.children.iter().any(|c| c.id == child.id));
        let forest = app.tree("", 3)?;
        assert!(forest.iter().any(|n| n.id == parent.id));
        let updated = app.update(
            &child.id[..8],
            Some("child-renamed".to_owned()),
            Some("updated child body rust".to_owned()),
            Some("rust,mem".to_owned()),
            Some("decision".to_owned()),
        )?;
        assert_eq!(updated.title, "child-renamed");
        let (cid, pid) = app.attach(&child.id, &parent.id)?;
        assert_eq!(cid, child.id);
        assert_eq!(pid, parent.id);
        let (promoted, gp) = app.promote(&child.id)?;
        assert_eq!(promoted, child.id);
        assert!(gp.is_empty());
        assert!(app.delete(&child.id)?);
        let restored = app.restore(&child.id)?;
        assert_eq!(restored.id, child.id);
        let _ = app.candidates("rust memory ownership")?;
        let members = subtree_members(&app.store.all(true)?, &parent.id);
        assert!(members.contains(&parent.id));
        let _ = app.tree_cure(3)?;
        let _ = app.tree_float(false, 1)?;
        let _ = app.portrait_material(5)?;
        Ok(())
    }

    #[test]
    fn rejected_associations_restore_and_attach_are_input_errors_without_writes() -> anyhow::Result<()> {
        let _guard = crate::test_lock::guard();
        let dir = tempfile::tempdir()?;
        let app = test_app(dir.path())?;
        let diary = app.create(&CreateReq { title: "diary".into(), content: "diary body".into(), ..CreateReq::default() })?;
        let parent = app.create(&important("parent", "parent body"))?;
        let child = app.create(&CreateReq { parent: Some(parent.id.clone()), ..important("child", "child body") })?;
        let before = serde_json::to_value(app.store.all(true)?)?;
        let supersede = app.create(&CreateReq { supersedes: Some(diary.id.clone()), ..important("replacement", "replacement body") });
        let link = app.create(&CreateReq { see_also: vec![diary.id.clone()], ..important("linked", "linked body") });
        for error in [supersede.err(), link.err(), app.restore("deadbeef").err(), app.attach(&child.id, &child.id).err(), app.attach(&parent.id, &child.id).err()] {
            let error = error.ok_or_else(|| anyhow!("invalid input was accepted"))?;
            assert!(error.downcast_ref::<crate::input_error::InputError>().is_some(), "{error:#}");
        }
        assert_eq!(serde_json::to_value(app.store.all(true)?)?, before);
        // A cryptographic failure is still a runtime error, not malformed command input.
        let wrong = App { keys: crate::memory::SessionKeys::from_urk([9; 32])?, store: app.store, embedder: app.embedder };
        let error = wrong.restore(&child.id).err().ok_or_else(|| anyhow!("wrong key was accepted"))?;
        assert!(error.downcast_ref::<crate::input_error::InputError>().is_none());
        Ok(())
    }

    #[test]
    fn status_light_and_titles() -> anyhow::Result<()> {
        let _isolate = crate::test_lock::Isolate::new()?;
        open_store()?.refresh_status_snapshot()?;
        let info = status_light()?;
        assert_eq!(info.local_total, 0);
        assert_eq!(derive_title("\u{3010}\u{7ecf}\u{9a8c}\u{3011}first line\nsecond"), "first line");
        assert_eq!(derive_title(""), "(untitled)");
        assert!(diary_mode() == "concise" || diary_mode() == "verbose");
        let saved_super = std::env::var_os("RSRS_SUPER");
        let code = crate::memory::crypto::generate_secret_key();
        std::env::set_var("RSRS_SUPER", &code);
        let result = (|| -> Result<()> {
            let (salt, wrapped, nonce) = crate::auth::wrap_with_rsrs(&code, &[7; 32])?;
            crate::auth::write_session_json(&serde_json::json!({
                "user":"fixture","vault_version":4,"kdf_salt":salt,"wrapped_urk":wrapped,"urk_nonce":nonce
            }))?;
            let _deferred = respire_core_sdk::defer_indexing();
            let snapshot = r#"[{"id":"parent","content":"unique parent","title":"parent"},{"id":"child","content":"unique child","parent_id":"parent"},{"id":"parent-copy","content":"unique parent"},{"id":"new-child","content":"third body","parent_id":"parent-copy","see_also":["parent","parent-copy"]},{"id":"parent","content":"unique parent"}]"#;
            let first = import_json_text(snapshot)?;
            assert_eq!((first.imported, first.duplicates), (3, 2));
            let again = import_json_text(snapshot)?;
            assert_eq!((again.imported, again.duplicates), (0, 5));
            let keys = auth::load_local_session()?;
            let entries: Vec<_> = open_store()?.all(false)?.iter()
                .map(|stored| MemoryEngine::open(&keys, stored)).collect::<Result<_>>()?;
            let parent = entries.iter().find(|entry| entry.content == "unique parent").ok_or_else(|| anyhow!("parent missing"))?;
            let child = entries.iter().find(|entry| entry.content == "third body").ok_or_else(|| anyhow!("child missing"))?;
            assert_eq!(child.parent_id, parent.id);
            assert_eq!(child.see_also, vec![parent.id.clone()]);
            assert!(import_json_text(r#"[{"id":"a","content":"a","parent_id":"b"},{"id":"b","content":"b","parent_id":"a"}]"#).is_err());
            assert_eq!(open_store()?.all(false)?.len(), 3);
            let snapshot = local_snapshot(Some(&code))?;
            assert_eq!(serde_json::from_str::<Vec<MemoryEntry>>(&snapshot)?.len(), 3);
            let extra = r#"[{"id":"existing","content":"unique parent"},{"id":"new","content":"fourth body","supersedes":"existing","see_also":["existing"]}]"#;
            assert_eq!((import_json_text(extra)?.imported, import_json_text(extra)?.duplicates), (1, 2));
            let store = open_store()?;
            let all = store.all(false)?;
            let entries = all.iter().map(|stored| MemoryEngine::open(&keys, stored)).collect::<Result<Vec<_>>>()?;
            let parent = entries.iter().find(|entry| entry.content == "unique parent").ok_or_else(|| anyhow!("parent missing"))?;
            let replacement = entries.iter().find(|entry| entry.content == "fourth body").ok_or_else(|| anyhow!("replacement missing"))?;
            assert_eq!(parent.superseded_by, replacement.id);
            assert!(parent.see_also.contains(&replacement.id));
            let mut foreign = parent.clone();
            foreign.id = uuid::Uuid::new_v4().to_string();
            foreign.content = "foreign copy".into();
            let other_keys = crate::memory::SessionKeys::from_urk([9; 32])?;
            store.put(&MemoryEngine::seal(&other_keys, &crate::memory::search::HashingEmbedder::default(), &foreign, "other")?)?;
            let imported = r#"[{"content":"foreign copy","user":"author"}]"#;
            assert_eq!(import_json_text(imported)?.imported, 1);
            assert_eq!(import_json_text(imported)?.duplicates, 1);
            let rows = store.catalog_rows(false)?;
            let owned = rows.iter().filter(|row| row.user == "fixture")
                .map(|row| MemoryEngine::open(&keys, row)).collect::<Result<Vec<_>>>()?;
            assert_eq!(owned.len(), 5);
            assert!(owned.iter().any(|entry| entry.content == "foreign copy" && entry.user == "author"));
            Ok(())
        })();
        match saved_super {
            Some(value) => std::env::set_var("RSRS_SUPER", value),
            None => std::env::remove_var("RSRS_SUPER"),
        }
        result
    }
