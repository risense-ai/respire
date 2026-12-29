    use super::*;
    use anyhow::Context;
    use crate::memory::search::HashingEmbedder;
    use crate::{Kind, MemoryQuery, MemoryEngine, SessionKeys, StoredMemory};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct CountingEmbedder(AtomicUsize);

    impl Embedder for CountingEmbedder {
        fn dims(&self) -> usize {
            HashingEmbedder::default().dims()
        }

        fn model_name(&self) -> &str { "test-hash:256" }
        fn prepare(&self, entry: &MemoryEntry) -> Result<respire_core_sdk::Prepared> {
            self.0.fetch_add(1, Ordering::Relaxed);
            HashingEmbedder::default().prepare(entry)
        }
    }

    fn entry(id: &str, parent: &str) -> MemoryEntry {
        MemoryEntry {
            metadata: Default::default(),
            unknown_fields: Default::default(),
            supersedes: String::new(),
            superseded_by: String::new(),
            see_also: Vec::new(),
            id: id.into(),
            kind: Kind::Context,
            tags: vec![],
            title: id.into(),
            content: format!("memory {id}"),
            user: "test".into(),
            computer: "test".into(),
            project: "merge".into(),
            created_at: "2026-01-01T00:00:00.000Z".into(),
            updated_at: "2026-01-01T00:00:00.000Z".into(),
            emotion: -1.0,
            parent_id: parent.into(),
            importance: "important".into(),
            device: "test".into(),
            modified_by: "test".into(),
        }
    }

    fn seed(store: &LocalStore, rows: &[(&str, &str)]) -> Result<()> {
        for (id, parent) in rows {
            let row = entry(id, parent);
            let prepared = HashingEmbedder::default().prepare(&row)?;
            store.put_entry(&row, &row.user, &row.updated_at, false, None, &prepared.artifact)?;
        }
        Ok(())
    }

    fn assert_tree(store: &LocalStore) -> Result<()> {
        let all = store.entry_records(false)?;
        let by_id: HashMap<&str, &LocalRecord> = all.iter().map(|r| (r.entry.id.as_str(), r)).collect();
        let mut checked = HashSet::new();
        for row in &all {
            assert_eq!(
                row.entry.parent_id,
                row.memory.local_parent_id
            );
            validate_chain(
                &row.entry.id,
                &by_id,
                &HashSet::new(),
                &HashMap::new(),
                &mut checked,
            )?;
        }
        Ok(())
    }

    #[test]
    fn merge_parent_child_orders_roots_and_deep_chains() -> Result<()> {
        for root in [true, false] {
            for order in [
                vec!["a", "b", "c"],
                vec!["c", "b", "a"],
                vec!["b", "a", "c"],
            ] {
                let dir = tempfile::tempdir()?;
                let store = LocalStore::open_plaintext(&dir.path().join("merge.db"))?;
                        let parent = if root { "" } else { "p" };
                seed(
                    &store,
                    &[
                        ("p", ""),
                        ("a", parent),
                        ("b", "a"),
                        ("c", "b"),
                        ("leaf", "c"),
                        ("other", "p"),
                    ],
                )?;
                let captured_leaf = store.entry_record("leaf")?.context("leaf missing")?;
                let mut linked_leaf = captured_leaf.entry.clone();
                linked_leaf.see_also = vec!["a".into()];
                let leaf_version = store.put_entry(&linked_leaf, "test", &linked_leaf.updated_at,
                    false, Some(captured_leaf.version), &captured_leaf.memory.local_artifact)?;
                let before = store.all(false)?;
                let old_leaf = before
                    .iter()
                    .find(|r| r.id == "leaf")
                    .ok_or_else(|| anyhow!("no leaf"))?;
                let embedder = CountingEmbedder::default();
                let mut merged = entry("merged", "");
                let ids: Vec<String> = order.iter().map(|s| (*s).to_owned()).collect();
                assert_eq!(
                    merge_entries(&store, &embedder, &mut merged, &ids, "", true)?.len(),
                    3
                );
                assert_eq!(merged.parent_id, parent);
                assert_eq!(
                    embedder.0.load(Ordering::Relaxed),
                    1,
                    "only the combined content is embedded"
                );
                let after = store.all(false)?;
                let leaf = after
                    .iter()
                    .find(|r| r.id == "leaf")
                    .ok_or_else(|| anyhow!("lost leaf"))?;
                assert_eq!(leaf.local_parent_id, parent);
                assert_eq!(leaf.local_artifact, old_leaf.local_artifact);
                let combined = store.entry_record("leaf")?.context("leaf missing")?;
                assert_eq!(combined.version, leaf_version + 1, "parent and relation changes share one CAS");
                assert_eq!(combined.entry.see_also, ["merged"]);
                assert_eq!(combined.entry.content, "memory leaf");
                let old_other = before
                    .iter()
                    .find(|r| r.id == "other")
                    .ok_or_else(|| anyhow!("no other"))?;
                let other = after
                    .iter()
                    .find(|r| r.id == "other")
                    .ok_or_else(|| anyhow!("lost other"))?;
                assert_eq!(other.ciphertext, old_other.ciphertext);
                assert_eq!(other.updated_at, old_other.updated_at);
                assert_tree(&store)?;
            }
        }
        Ok(())
    }

    #[test]
    fn merge_siblings_aliases_duplicates_and_explicit_parent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalStore::open_plaintext(&dir.path().join("merge.db"))?;
        let a = "aaaaaaaa-0000-4000-8000-000000000001";
        let b = "bbbbbbbb-0000-4000-8000-000000000002";
        seed(
            &store,
            &[("p", ""), ("q", ""), (a, "p"), (b, "p"), ("leaf", a)],
        )?;
        let captured = store.entry_record(b)?.context("no b")?;
        let mut renamed = captured.entry.clone();
        renamed.title = "unique title".into();
        renamed.updated_at = store.edit_stamp(b)?;
        let prepared = HashingEmbedder::default().prepare(&renamed)?;
        store.put_entry(&renamed, "test", &renamed.updated_at, false, Some(captured.version), &prepared.artifact)?;
        let ids = vec!["aaaaaaaa".into(), "unique title".into(), a.into()];
        let mut merged = entry("merged", "");
        merged.importance = "trivial".into();
        let resolved = merge_entries(
            &store,
            &HashingEmbedder::default(),
            &mut merged,
            &ids,
            "q",
            false,
        )?;
        assert_eq!(resolved, vec![a.to_owned(), b.to_owned()]);
        assert_eq!(merged.parent_id, "q");
        assert_eq!(
            merged.importance, "trivial",
            "App keeps explicit importance"
        );
        assert_tree(&store)?;
        Ok(())
    }

    #[test]
    fn merge_rejects_invalid_targets_parents_and_cycles_without_changes() -> Result<()> {
        for (rows, ids, parent) in [
            (vec![("a", ""), ("b", "a")], vec!["a", "b"], "a"),
            (vec![("a", ""), ("b", "a")], vec!["a", "b"], "missing"),
            (vec![("a", ""), ("b", "a")], vec!["a", "missing"], ""),
            (vec![("a", ""), ("b", "a")], vec![], ""),
            (vec![("a", "b"), ("b", "a")], vec!["a", "b"], ""),
            (vec![("a", "missing"), ("b", "a")], vec!["a", "b"], ""),
            (vec![("a", "b"), ("b", "a")], vec!["a"], ""),
        ] {
            let dir = tempfile::tempdir()?;
            let store = LocalStore::open_plaintext(&dir.path().join("merge.db"))?;
                seed(&store, &rows)?;
            let before = serde_json::to_value(store.all(true)?)?;
            let ids: Vec<String> = ids.iter().map(|s| (*s).into()).collect();
            let embedder = CountingEmbedder::default();
            assert!(merge_entries(
                &store,
                &embedder,
                &mut entry("merged", ""),
                &ids,
                parent,
                true
            )
            .is_err());
            assert_eq!(embedder.0.load(Ordering::Relaxed), 0);
            assert_eq!(serde_json::to_value(store.all(true)?)?, before);
        }
        Ok(())
    }

    #[test]
    fn merge_rolls_back_replacement_reparents_and_tombstones_on_write_failure() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("merge.db");
        let store = LocalStore::open_plaintext(&path)?;
        seed(
            &store,
            &[("p", ""), ("a", "p"), ("b", "a"), ("leaf", "b")],
        )?;
        let connection = rusqlite::Connection::open(&path)?;
        connection.execute_batch("CREATE TRIGGER fail_merge BEFORE UPDATE OF deleted ON memories WHEN NEW.id = 'b' AND NEW.deleted = 1 BEGIN SELECT RAISE(ABORT, 'injected merge failure'); END;")?;
        let before = serde_json::to_value(store.all(true)?)?;
        let ids = vec!["a".into(), "b".into()];
        let error = merge_entries(
            &store,
            &HashingEmbedder::default(),
            &mut entry("merged", ""),
            &ids,
            "",
            true,
        )
        .err()
        .ok_or_else(|| anyhow!("expected injected failure"))?;
        assert!(error.to_string().contains("injected merge failure"));
        assert_eq!(serde_json::to_value(store.all(true)?)?, before);
        assert_tree(&store)?;
        Ok(())
    }

    #[test]
    fn merge_restores_context_and_matches_correct_tree_ranking() -> Result<()> {
        let _guard = crate::test_lock::guard();
        let dir = tempfile::tempdir()?;
        let store = LocalStore::open_plaintext(&dir.path().join("merge.db"))?;
        seed(
            &store,
            &[("p", ""), ("a", "p"), ("b", "a"), ("other", "p")],
        )?;
        let embedder = HashingEmbedder::default();
        let mut merged = entry("merged", "");
        merge_entries(
            &store,
            &embedder,
            &mut merged,
            &["b".into(), "a".into()],
            "",
            true,
        )?;
        let actual: Vec<_> = store.entry_records(false)?.into_iter()
            .map(|record| crate::core_sdk::Snapshot::new(&record.memory, Some(record.entry))).collect();
        // Independently build the expected healthy tree, with the same text,
        // timestamps and vectors, to compare the unchanged ranking algorithm.
        let keys = SessionKeys::from_urk([7; 32])?;
        let expected: Vec<StoredMemory> =
            [entry("p", ""), entry("other", "p"), entry("merged", "p")]
                .iter()
                .map(|e| MemoryEngine::seal(&keys, &embedder, e, &e.user))
                .collect::<Result<_>>()?;
        let query = MemoryQuery::new("memory merged").limit(3);
        let expected_snapshots = crate::memory::engine::snapshots(&keys, &expected)?;
        let score = |rows: &[crate::core_sdk::Snapshot]| -> Result<Vec<(String, f32)>> {
            let ranked: Vec<(f32,MemoryEntry)> = crate::core_sdk::query(&embedder, rows, &query, "scored")?;
            Ok(ranked.into_iter().map(|(score, entry)| (entry.id, score)).collect())
        };
        assert_eq!(score(&actual)?, score(&expected_snapshots)?);
        let contexts: Vec<crate::memory::engine::RecalledWithContext> = crate::core_sdk::query(&embedder, &actual, &query, "contextual")?;
        let hit = contexts
            .iter()
            .find(|hit| hit.entry.id == "merged")
            .ok_or_else(|| anyhow!("merged hit missing"))?;
        assert_eq!(
            hit.ancestors
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            vec!["p"]
        );
        Ok(())
    }

    #[test]
    fn app_create_uses_atomic_merge_and_keeps_requested_importance() -> Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let app = super::super::App {
            keys: SessionKeys::from_urk([7; 32])?,
            store: LocalStore::open_plaintext(&isolate.path().join("merge.db"))?,
            embedder: Box::new(HashingEmbedder::default()),
        };
        seed(
            &app.store,
            &[("a", ""), ("b", "a"), ("leaf", "b")],
        )?;
        let captured = app.store.entry_record("a")?.context("source missing")?;
        let mut source = captured.entry.clone();
        source.see_also = vec!["missing-inherited-target".into()];
        app.store.put_entry(&source, "test", &source.updated_at, false, Some(captured.version),
            &captured.memory.local_artifact)?;
        let merged = app.create(&super::super::CreateReq {
            title: "merged".into(),
            content: "combined memory".into(),
            importance: Some("important".into()),
            merge_ids: Some(vec!["a".into(), "b".into()]),
            ..Default::default()
        })?;
        assert!(merged.parent_id.is_empty());
        assert_eq!(merged.importance, "important");
        assert_eq!(merged.see_also, ["missing-inherited-target"]);
        assert_eq!(app.store.all(false)?.len(), 2);
        assert_tree(&app.store)?;
        let prefix = "\u{7532}\u{4e59}\u{4e19}\u{4e01}\u{620a}\u{5df1}\u{5e9a}\u{8f9b}";
        let exact = format!("{prefix}-a");
        seed(&app.store, &[(exact.as_str(), ""), (&format!("{prefix}-b"), "")])?;
        let error = app.update(prefix, Some("ambiguous".into()), None, None, None)
            .err().context("ambiguous prefix was accepted")?;
        assert!(error.to_string().contains("prefix is not unique (2 hits)"));
        let renamed = app.update(&format!("#{exact}"), Some("unique outline title".into()), None, None, None)?;
        assert_eq!(renamed.id, exact);
        assert_eq!(app.update("unique outline title", None, Some("resolved by title".into()), None, None)?.id,
            renamed.id);
        let _defer = crate::core_sdk::defer_indexing();
        let deferred = app.create(&super::super::CreateReq {
            title: "deferred".into(), content: "saved before indexing".into(),
            ..Default::default()
        })?;
        app.update(&deferred.id, None, Some("updated before indexing".into()), None, None)?;
        assert!(app.delete(&deferred.id)?);
        assert_eq!(app.restore(&deferred.id)?.content, "updated before indexing");
        assert!(app.store.entry_record(&deferred.id)?.context("deferred entry")?
            .memory.local_artifact.is_empty());
        Ok(())
    }
