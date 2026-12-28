    struct TestIndex;
    impl crate::memory::search::Embedder for TestIndex {
        fn model_name(&self) -> &str { "m3" }
        fn dims(&self) -> usize { 256 }
        fn prepare(&self, entry: &MemoryEntry) -> Result<crate::core_sdk::Prepared> {
            crate::memory::search::HashingEmbedder::default().prepare(entry)
        }
    }

    fn test_app(dir: &std::path::Path) -> anyhow::Result<App> {
        let store = crate::test_store::create(&dir.join("t.db"), "test")?;
        Ok(App {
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
        let (empty, pending) = CandidateSource::recall(&app.store)?;
        assert!(empty.eligible.is_empty());
        assert_eq!(pending, 0);
        let indexed = app.create(&important("indexed", "rust memory"))?;
        let mut incoming = app.create(&important("incoming", "rust memory"))?;
        incoming.updated_at = "2099-01-01T00:00:00Z".into();
        incoming.content = "synchronized rust memory".into();
        app.store.index_record(&indexed.id, &TestIndex)?;
        app.store.put_record(&crate::memory::model::LocalRecord::from_entry(&incoming, "fixture"))?;
        let (ready, pending) = CandidateSource::recall(&app.store)?;
        assert_eq!(pending, 1);
        assert_eq!(ready.eligible.len(), 1);
        assert_eq!(ready.eligible[0].id, indexed.id);
        let hits = app.search("rust memory", 10, None)?;
        assert!(hits.iter().any(|hit| hit.entry.id == indexed.id));
        assert!(hits.iter().all(|hit| hit.entry.id != incoming.id));
        app.store.index_record(&incoming.id, &TestIndex)?;
        let (ready, pending) = CandidateSource::recall(&app.store)?;
        assert_eq!(ready.eligible.len(), 2);
        assert_eq!(pending, 0);
        Ok(())
    }

    #[test]
    fn recall_preserves_all_pending_and_corrupt_index_errors() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let app = test_app(dir.path())?;
        let mut memory = app.create(&important("source", "rust memory"))?;
        memory.updated_at = "2099-01-01T00:00:00Z".into();
        app.store.put_record(&crate::memory::model::LocalRecord::from_entry(&memory, "fixture"))?;
        let error = CandidateSource::recall(&app.store).err()
            .ok_or_else(|| anyhow!("all-pending recall succeeded"))?;
        assert!(error.downcast_ref::<IndexPending>().is_some());
        app.store.index_record(&memory.id, &TestIndex)?;
        let db = rusqlite::Connection::open(app.store.library_identity()?)?;
        assert_eq!(db.execute("UPDATE core_artifacts SET artifact=x'01'", [])?, 1);
        assert!(CandidateSource::recall(&app.store).is_err());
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
        app.store.index_record(&parent.id, &TestIndex)?;
        app.store.index_record(&child.id, &TestIndex)?;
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
        app.store.index_record(&child.id, &TestIndex)?;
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
        // Storage failures are runtime errors even when input is valid.
        let db = rusqlite::Connection::open(app.store.library_identity()?)?;
        db.execute_batch("DROP TABLE memories")?;
        let error = app.show(&child.id).err().context("malformed source was accepted")?;
        assert!(error.downcast_ref::<crate::input_error::InputError>().is_none());
        Ok(())
    }

    #[test]
    fn status_light_and_titles() -> anyhow::Result<()> {
        let _isolate = crate::test_lock::Isolate::new()?;
        crate::test_store::create(&database_path(&data_dir())?, "local")?.refresh_status_snapshot()?;
        let info = status_light()?;
        assert_eq!(info.local_total, 0);
        assert_eq!(derive_title("\u{3010}\u{7ecf}\u{9a8c}\u{3011}first line\nsecond"), "first line");
        assert_eq!(derive_title(""), "(untitled)");
        assert!(diary_mode() == "concise" || diary_mode() == "verbose");
        let _deferred = respire_core_sdk::defer_indexing();
        let snapshot = r#"[{"id":"parent","content":"unique parent","title":"parent"},{"id":"child","content":"unique child","parent_id":"parent"},{"id":"parent-copy","content":"unique parent"},{"id":"new-child","content":"third body","parent_id":"parent-copy","see_also":["parent","parent-copy"]},{"id":"parent","content":"unique parent"}]"#;
        let first = import_json_text(snapshot)?;
        assert_eq!((first.imported, first.duplicates), (3, 2));
        let again = import_json_text(snapshot)?;
        assert_eq!((again.imported, again.duplicates), (0, 5));
        let entries = export_json_from_store(&open_store()?)?;
        let parent = entries.iter().find(|entry| entry.content == "unique parent").ok_or_else(|| anyhow!("parent missing"))?;
        let child = entries.iter().find(|entry| entry.content == "third body").ok_or_else(|| anyhow!("child missing"))?;
        assert_eq!(child.parent_id, parent.id);
        assert_eq!(child.see_also, vec![parent.id.clone()]);
        assert!(import_json_text(r#"[{"id":"a","content":"a","parent_id":"b"},{"id":"b","content":"b","parent_id":"a"}]"#).is_err());
        assert_eq!(open_store()?.all(false)?.len(), 3);
        let path = data_dir().join("export.json");
        assert_eq!(export_json(&path)?, 3);
        let snapshot = std::fs::read_to_string(path)?;
        assert_eq!(serde_json::from_str::<Vec<MemoryEntry>>(&snapshot)?.len(), 3);
        assert_eq!(import_json_text(&snapshot)?.duplicates, 3);
        let extra = r#"[{"id":"existing","content":"unique parent"},{"id":"new","content":"fourth body","supersedes":"existing","see_also":["existing"]}]"#;
        assert_eq!((import_json_text(extra)?.imported, import_json_text(extra)?.duplicates), (1, 2));
        let store = open_store()?;
        let entries = export_json_from_store(&store)?;
        let parent = entries.iter().find(|entry| entry.content == "unique parent").ok_or_else(|| anyhow!("parent missing"))?;
        let replacement = entries.iter().find(|entry| entry.content == "fourth body").ok_or_else(|| anyhow!("replacement missing"))?;
        assert_eq!(parent.superseded_by, replacement.id);
        assert!(parent.see_also.contains(&replacement.id));
        Ok(())
    }

    #[test]
    fn import_preserves_ordered_links_and_rejects_conflicting_replacements() -> anyhow::Result<()> {
        let _isolate = crate::test_lock::Isolate::new()?;
        let store = crate::test_store::create(&database_path(&data_dir())?, "local")?;
        let _deferred = respire_core_sdk::defer_indexing();
        let invalid = r#"[{"id":"a","content":"one","superseded_by":"b"},{"id":"b","content":"two"}]"#;
        assert!(import_json_text(invalid).is_err());
        assert!(store.all(true)?.is_empty());
        let snapshot = r#"[{"id":"a","content":"one","see_also":["c","b","c"]},{"id":"b","content":"two"},{"id":"c","content":"three"}]"#;
        assert_eq!(import_json_text(snapshot)?.imported, 3);
        let rows = export_json_from_store(&store)?;
        let find = |body| rows.iter().find(|row| row.content == body).context("missing imported row");
        let b = find("two")?.id.clone();
        let c = find("three")?.id.clone();
        assert_eq!(find("one")?.see_also, [c.clone(), b, c]);
        Ok(())
    }
