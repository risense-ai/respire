    #[test]
    fn required_source_walk_reads_only_reachable_rows() -> anyhow::Result<()> {
        let root = "00000000-0000-4000-8000-000000000001";
        let first = "00000000-0000-4000-8000-000000000002";
        let second = "00000000-0000-4000-8000-000000000003";
        let poison = "00000000-0000-4000-8000-000000000004";
        let reference = |id: &str, required| serde_json::json!({"id":id,"revision":format!("sha256:{}", "0".repeat(64)),"required":required});
        for count in [500, 5000] {
            let directory = tempfile::tempdir()?;
            let path = directory.path().join("sources.db");
            let store = LocalStore::open_plaintext(&path)?;
            store.meta_set("memory_metadata_v1_enabled", "1")?;
            let db = rusqlite::Connection::open(&path)?;
            crate::transport::local::register_witness_functions(&db)?;
            let plan: String = db.query_row("EXPLAIN QUERY PLAN SELECT source_refs FROM memories WHERE id=?1 AND deleted=0", [first], |row| row.get(3))?;
            assert!(plan.contains("USING INDEX sqlite_autoindex_memories_1"));
            eprintln!("source lookup plan: {plan}");
            db.execute("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<?1)
                INSERT INTO memories(id,source_refs,content,tags,dirty)
                SELECT printf('unrelated-%06d',x),'invalid unrelated JSON','','[]',0 FROM n", [count])?;
            for (id, refs) in [(first, serde_json::to_string(&vec![reference(second, true)])?),
                (second, "[]".to_owned()), (poison, "invalid optional JSON".to_owned())] {
                db.execute("INSERT INTO memories(id,source_refs,content,tags,dirty) VALUES(?1,?2,'','[]',0)",
                    rusqlite::params![id, refs])?;
            }
            let entry: MemoryEntry = serde_json::from_value(serde_json::json!({
                "id":root,"kind":"Context","tags":[],"title":"Graph fixture","content":"Candidate",
                "user":"owner","computer":"","project":"","parent_id":"","emotion":-1,
                "created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z",
                "memory_contract":1,"summary":"Graph fixture",
                "source_refs":[reference(first,true),reference(second,true),reference(poison,false)]
            }))?;
            eprintln!("graph fixture unrelated={count}: acyclic");
            crate::metadata_gate::ensure_sources(&store, &entry)?;
            db.execute("UPDATE memories SET source_refs=?1 WHERE id=?2",
                rusqlite::params![serde_json::to_string(&vec![reference(root, true)])?, second])?;
            eprintln!("graph fixture unrelated={count}: cycle");
            assert!(crate::metadata_gate::ensure_sources(&store, &entry).unwrap_err().to_string().contains("required source cycle"));
            db.execute("UPDATE memories SET source_refs='invalid required JSON' WHERE id=?1", [second])?;
            eprintln!("graph fixture unrelated={count}: malformed required source");
            assert!(crate::metadata_gate::ensure_sources(&store, &entry).is_err());
        }
        Ok(())
    }

    fn test_app(dir: &std::path::Path) -> anyhow::Result<App> {
        let keys = crate::memory::SessionKeys::from_urk([7u8; 32])?;
        let store = LocalStore::open_plaintext(&dir.join("t.db"))?;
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

    fn receive_unindexed(app: &App, entry: &MemoryEntry) -> Result<()> {
        let wire = MemoryEngine::seal_for_indexing(&app.keys, entry, "fixture")?;
        app.store.apply_legacy(&app.keys, vec![wire], 42)?;
        Ok(())
    }

    #[test]
    fn app_search_keeps_equal_score_top_k_order_after_metadata_only_change() -> anyhow::Result<()> {
        let _guard = crate::test_lock::guard();
        let mut comparisons = Vec::new();
        for limit in [10, 1] {
            crate::resident::clear()?;
            let directory = tempfile::tempdir()?;
            let app = test_app(directory.path())?;
            for _ in 0..2 { app.create(&important("Identical", "rust memory identical content"))?; }
            for row in app.store.entry_records(false)? {
                let mut entry = row.entry;
                entry.created_at = "2030-01-01T00:00:00Z".into();
                entry.updated_at = entry.created_at.clone();
                app.store.put_entry(&entry, &row.memory.user, &entry.updated_at,
                    false, Some(row.version), &row.memory.local_artifact)?;
            }
            let baseline = app.search("rust memory", 10, None)?;
            assert_eq!(baseline.len(), 2);
            assert_eq!(baseline[0].score, baseline[1].score, "fixture must produce an actual tie");
            let first = &baseline[0].entry.id;
            let row = app.store.active_indexed_memory_exact(first, &app.store.active_generation_key()?)?
                .context("tied indexed source missing")?;
            assert!(!row.memory.local_artifact.is_empty());
            let heat = |app: &App| -> anyhow::Result<HashMap<String, i64>> {
                Ok(app.store.all(false)?.into_iter().map(|row| (row.id, row.local_recall_count)).collect())
            };
            let before = heat(&app)?;
            let mut entry = row.entry;
            entry.unknown_fields.insert("ordering_fixture".into(), serde_json::json!(true));
            app.store.put_entry(&entry, &row.memory.user, &entry.updated_at,
                false, Some(row.version), &row.memory.local_artifact)?;
            assert_eq!(heat(&app)?, before, "metadata edit changed heat");
            let expected: Vec<_> = baseline.into_iter().take(limit).map(|hit| hit.entry.id).collect();
            let actual: Vec<_> = app.search("rust memory", limit, None)?.into_iter().map(|hit| hit.entry.id).collect();
            eprintln!("App metadata-only tied top-k={limit}: actual={actual:?}, expected={expected:?}");
            comparisons.push((limit, actual, expected));
            crate::resident::clear()?;
        }
        for (limit, actual, expected) in comparisons {
            assert_eq!(actual, expected, "metadata-only update changed tied App top-k={limit}");
        }
        Ok(())
    }

    #[test]
    fn recall_keeps_indexed_memories_available_during_sync() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let app = test_app(dir.path())?;
        let (empty, _, pending) = recall_candidates(&app.store)?;
        assert!(empty.is_empty());
        assert_eq!(pending, 0);
        let indexed = app.create(&important("indexed", "rust memory"))?;
        let mut incoming = app.create(&important("incoming", "rust memory"))?;
        incoming.updated_at = "2099-01-01T00:00:00Z".into();
        incoming.content = "synchronized rust memory".into();
        receive_unindexed(&app, &incoming)?;
        let (ready, _, pending) = recall_candidates(&app.store)?;
        assert_eq!(pending, 1);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].id, indexed.id);
        let hits = app.search("rust memory", 10, None)?;
        assert!(hits.iter().any(|hit| hit.entry.id == indexed.id));
        assert!(hits.iter().all(|hit| hit.entry.id != incoming.id));
        assert_eq!(app.store.rebuild_index_with_progress(
            &crate::memory::search::HashingEmbedder::default(), "m3", |_, _| Ok(())
        )?, 1);
        let (ready, _, pending) = recall_candidates(&app.store)?;
        assert_eq!(ready.len(), 2);
        assert_eq!(pending, 0);
        let (_, _, retained) = crate::resident::recall_catalog(&app.store, app.embedder.model_name())?;
        assert!(crate::resident::recall_catalog(&app.store, "test-hash:8").is_err(),
            "a model change reused the old same-revision lease");
        let previous = app.store.entry_record(&incoming.id)?.context("indexed incoming row")?;
        incoming.content = "new source awaiting indexing".into();
        incoming.updated_at = app.store.edit_stamp(&incoming.id)?;
        app.store.put_entry(&incoming, &previous.memory.user, &incoming.updated_at,
            false, Some(previous.version), &[])?;
        assert!(app.search("rust memory", 10, None)?.iter().all(|hit| hit.entry.id != incoming.id),
            "ready-to-pending kept the old body in the incremental view");
        assert!(app.list(10).is_err(), "full list silently accepted a pending index");
        let _retained = retained.enter();
        let old_entries: Vec<MemoryEntry> = crate::core_sdk::query(&app.embedder, &[],
            &MemoryQuery::default().limit(10), "plain")?;
        assert_eq!(old_entries.iter().find(|entry| entry.id == incoming.id)
            .context("retained source missing")?.content, "synchronized rust memory");
        Ok(())
    }

    #[test]
    fn recall_preserves_all_pending_and_corrupt_index_errors() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let app = test_app(dir.path())?;
        let mut memory = app.create(&important("source", "rust memory"))?;
        memory.updated_at = "2099-01-01T00:00:00Z".into();
        receive_unindexed(&app, &memory)?;
        let error = recall_candidates(&app.store).err()
            .ok_or_else(|| anyhow!("all-pending recall succeeded"))?;
        assert!(error.downcast_ref::<IndexPending>().is_some());
        let version = app.store.entry_record(&memory.id)?.context("pending source")?.version;
        app.store.put_entry(&memory, "fixture", &memory.updated_at, false, Some(version), b"invalid artifact")?;
        assert!(recall_candidates(&app.store).is_err());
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
        let generation = app.store.active_generation_key()?;
        let artifact = app.store.active_indexed_memory_exact(&child.id, &generation)?.context("indexed child")?.memory.local_artifact;
        assert!(!artifact.is_empty());
        let stale = app.store.entry_record(&child.id)?.context("child version")?;
        let (cid, pid) = app.attach(&child.id, &parent.id)?;
        assert_eq!(cid, child.id);
        assert_eq!(pid, parent.id);
        assert_eq!(app.store.active_indexed_memory_exact(&child.id, &generation)?.context("attached child")?.memory.local_artifact, artifact);
        let version = app.store.entry_record(&child.id)?.context("attached version")?.version;
        assert!(reparent_exact(&app.store, &stale, "").err().is_some_and(|error| error.downcast_ref::<crate::transport::local::MemorySourceChanged>().is_some()));
        assert_eq!(app.store.entry_record(&child.id)?.context("stale caller changed child")?.version, version);
        let (promoted, gp) = app.promote(&child.id)?;
        assert_eq!(promoted, child.id);
        assert!(gp.is_empty());
        assert_eq!(app.store.active_indexed_memory_exact(&child.id, &generation)?.context("promoted child")?.memory.local_artifact, artifact);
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
    fn restore_preserves_a_legally_emptied_entry() -> anyhow::Result<()> {
        let _guard = crate::test_lock::guard();
        let dir = tempfile::tempdir()?;
        let app = test_app(dir.path())?;
        let original = app.create(&important("empty later", "body before update"))?;
        let _defer = crate::core_sdk::defer_indexing();
        let empty = app.update(&original.id, Some(String::new()), Some(String::new()), None, None)?;
        assert!(empty.title.is_empty() && empty.content.is_empty());
        assert!(app.delete(&original.id)?);
        let restored = app.restore(&original.id)?;
        assert_eq!(restored.id, original.id);
        assert!(restored.title.is_empty() && restored.content.is_empty());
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
        // Local reads do not depend on the cloud key, including a live restore no-op.
        let wrong = App { keys: crate::memory::SessionKeys::from_urk([9; 32])?, store: app.store, embedder: app.embedder };
        let previous = wrong.store.entry_record(&child.id)?.context("local child")?;
        assert_eq!(serde_json::to_value(wrong.restore(&child.id)?)?, serde_json::to_value(&child)?);
        assert_eq!(wrong.store.entry_record(&child.id)?.context("local child")?.version, previous.version);
        // Authentic old ciphertext and sync still reject the wrong cloud key.
        let wire = MemoryEngine::seal_for_indexing(&app.keys, &child, &previous.memory.user)?;
        let legacy = LocalStore::open(&dir.path().join("legacy-wire.db"))?;
        legacy.put(&wire)?;
        let original = legacy.all(false)?.remove(0);
        assert_eq!((&original.ciphertext, &original.nonce), (&wire.ciphertext, &wire.nonce));
        let error = MemoryEngine::open(&wrong.keys, &original).err().context("wrong legacy key was accepted")?;
        assert!(error.downcast_ref::<crate::input_error::InputError>().is_none());
        let revision = wrong.store.memory_revision()?;
        assert!(wrong.store.apply_legacy(&wrong.keys, vec![wire], 42).is_err());
        assert_eq!(wrong.store.memory_revision()?, revision);
        assert_eq!(wrong.store.entry_record(&child.id)?.context("local child")?.version, previous.version);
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
            let entries: Vec<_> = open_store()?.entry_records(false)?.into_iter().map(|row| row.entry).collect();
            let parent = entries.iter().find(|entry| entry.content == "unique parent").ok_or_else(|| anyhow!("parent missing"))?;
            let child = entries.iter().find(|entry| entry.content == "third body").ok_or_else(|| anyhow!("child missing"))?;
            assert_eq!(child.parent_id, parent.id);
            assert_eq!(child.see_also, vec![parent.id.clone()]);
            assert!(import_json_text(r#"[{"id":"a","content":"a","parent_id":"b"},{"id":"b","content":"b","parent_id":"a"}]"#).is_err());
            assert_eq!(open_store()?.all(false)?.len(), 3);
            let snapshot = local_snapshot(Some(&code))?;
            let snapshot_entries: Vec<MemoryEntry> = serde_json::from_str(&snapshot)?;
            assert_eq!(snapshot_entries.len(), 3);
            assert!(snapshot_entries.windows(2).all(|pair| pair[0].id < pair[1].id));
            assert_eq!(local_snapshot(Some(&code))?, snapshot);
            let extra = r#"[{"id":"existing","content":"unique parent"},{"id":"new","content":"fourth body","supersedes":"existing","see_also":["existing"]}]"#;
            assert_eq!((import_json_text(extra)?.imported, import_json_text(extra)?.duplicates), (1, 2));
            let store = open_store()?;
            let entries: Vec<_> = store.entry_records(false)?.into_iter().map(|row| row.entry).collect();
            let parent = entries.iter().find(|entry| entry.content == "unique parent").ok_or_else(|| anyhow!("parent missing"))?;
            let replacement = entries.iter().find(|entry| entry.content == "fourth body").ok_or_else(|| anyhow!("replacement missing"))?;
            assert_eq!(parent.superseded_by, replacement.id);
            assert!(parent.see_also.contains(&replacement.id));
            Ok(())
        })();
        match saved_super {
            Some(value) => std::env::set_var("RSRS_SUPER", value),
            None => std::env::remove_var("RSRS_SUPER"),
        }
        result
    }
