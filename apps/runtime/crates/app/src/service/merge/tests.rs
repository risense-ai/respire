#![cfg(test)]

use super::*;
use crate::memory::search::HashingEmbedder;
use crate::{Kind, MemoryQuery};
use crate::{MemoryEngine, MemoryTransport, SessionKeys, StoredMemory};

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
    for &(id, parent) in rows {
        store.put_record(&LocalRecord::from_entry(&entry(id, parent), "test"))?;
    }
    Ok(())
}

fn assert_tree(store: &LocalStore) -> Result<()> {
    let mut checked = HashSet::new();
    for row in store.all(false)? {
        let opened = local_memory::read(store, &row.id)?.unwrap();
        assert_eq!(opened.parent_id, row.local_parent_id);
        validate_chain(
            store,
            &row.id,
            &HashSet::new(),
            &Default::default(),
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
            let store = crate::test_store::create(&dir.path().join("merge.db"), "test")?;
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
            let before = store.all(false)?;
            let old_leaf = before
                .iter()
                .find(|r| r.id == "leaf")
                .ok_or_else(|| anyhow!("no leaf"))?;
            let mut merged = entry("merged", "");
            let ids: Vec<String> = order.iter().map(|s| (*s).to_owned()).collect();
            assert_eq!(
                merge_entries(&store, &mut merged, &ids, "", true, None)?
                    .0
                    .len(),
                3
            );
            assert_eq!(merged.parent_id, parent);
            assert!(store.outgoing()?.is_empty());
            let after = store.all(false)?;
            let leaf = after
                .iter()
                .find(|r| r.id == "leaf")
                .ok_or_else(|| anyhow!("lost leaf"))?;
            assert_eq!(leaf.local_parent_id, parent);
            assert_eq!(leaf.local_artifact, old_leaf.local_artifact);
            assert_eq!(
                local_memory::read(&store, &leaf.id)?.unwrap().content,
                "memory leaf"
            );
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
    let store = crate::test_store::create(&dir.path().join("merge.db"), "test")?;
    let a = "aaaaaaaa-0000-4000-8000-000000000001";
    let b = "bbbbbbbb-0000-4000-8000-000000000002";
    seed(
        &store,
        &[("p", ""), ("q", ""), (a, "p"), (b, "p"), ("leaf", a)],
    )?;
    local_memory::update(&store, b, |row| {
        row.title = "unique title".into();
        Ok(())
    })?;
    let ids = vec!["aaaaaaaa".into(), "unique title".into(), a.into()];
    let mut merged = entry("merged", "");
    merged.importance = "trivial".into();
    let resolved = merge_entries(&store, &mut merged, &ids, "q", false, None)?;
    assert_eq!(resolved.0, vec![a.to_owned(), b.to_owned()]);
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
        let store = crate::test_store::create(&dir.path().join("merge.db"), "test")?;
        seed(&store, &rows)?;
        let before = serde_json::to_value(store.all(true)?)?;
        let ids: Vec<String> = ids.iter().map(|s| (*s).into()).collect();
        assert!(
            merge_entries(&store, &mut entry("merged", ""), &ids, parent, true, None,).is_err()
        );
        assert_eq!(serde_json::to_value(store.all(true)?)?, before);
    }
    Ok(())
}

#[test]
fn merge_rolls_back_replacement_reparents_and_tombstones_on_write_failure() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("merge.db");
    let store = crate::test_store::create(&path, "test")?;
    seed(&store, &[("p", ""), ("a", "p"), ("b", "a"), ("leaf", "b")])?;
    let connection = rusqlite::Connection::open(&path)?;
    connection.execute_batch("CREATE TRIGGER fail_merge BEFORE UPDATE OF deleted ON memories WHEN NEW.id = 'b' AND NEW.deleted = 1 BEGIN SELECT RAISE(ABORT, 'injected merge failure'); END;")?;
    let before = serde_json::to_value(store.all(true)?)?;
    let ids = vec!["a".into(), "b".into()];
    let error = merge_entries(&store, &mut entry("merged", ""), &ids, "", true, None)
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
    let store = crate::test_store::create(&dir.path().join("merge.db"), "test")?;
    seed(&store, &[("p", ""), ("a", "p"), ("b", "a"), ("other", "p")])?;
    let embedder = HashingEmbedder::default();
    let mut merged = entry("merged", "");
    merge_entries(
        &store,
        &mut merged,
        &["b".into(), "a".into()],
        "",
        true,
        None,
    )?;
    // Exercise the frozen ranking API on the exact structured heads read after merge.
    let keys = SessionKeys::from_urk([7; 32])?;
    let actual = store
        .all(false)?
        .into_iter()
        .map(|row| {
            let current = local_memory::read(&store, &row.id)?.unwrap();
            MemoryEngine::seal(&keys, &embedder, &current, &current.user)
        })
        .collect::<Result<Vec<_>>>()?;
    // Independently build the expected healthy tree, with the same text,
    // timestamps and vectors, to compare the unchanged ranking algorithm.
    let expected: Vec<StoredMemory> = [entry("p", ""), entry("other", "p"), entry("merged", "p")]
        .iter()
        .map(|e| MemoryEngine::seal(&keys, &embedder, e, &e.user))
        .collect::<Result<_>>()?;
    let query = MemoryQuery::new("memory merged").limit(3);
    let score = |rows: &[StoredMemory]| -> Result<Vec<(String, f32)>> {
        Ok(
            MemoryEngine::recall_local_scored(&keys, &embedder, rows, &query)?
                .into_iter()
                .map(|(score, e)| (e.id, score))
                .collect(),
        )
    };
    assert_eq!(score(&actual)?, score(&expected)?);
    let contexts = MemoryEngine::recall_local_contextual(&keys, &embedder, &actual, &query)?;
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
        store: crate::test_store::create(&isolate.path().join("merge.db"), "test")?,
        embedder: Box::new(HashingEmbedder::default()),
    };
    seed(&app.store, &[("a", ""), ("b", "a"), ("leaf", "b")])?;
    let merged = app.create(&super::super::CreateReq {
        title: "merged".into(),
        content: "combined memory".into(),
        importance: Some("important".into()),
        merge_ids: Some(vec!["a".into(), "b".into()]),
        ..Default::default()
    })?;
    assert!(merged.parent_id.is_empty());
    assert_eq!(merged.importance, "important");
    assert_eq!(app.store.all(false)?.len(), 2);
    assert_tree(&app.store)?;
    Ok(())
}

#[test]
fn merge_redirects_asymmetric_legacy_links() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = crate::test_store::create(&dir.path().join("merge.db"), "test")?;
    seed(
        &store,
        &[("source", ""), ("incoming", ""), ("successor", "")],
    )?;
    local_memory::update(&store, "incoming", |row| {
        row.see_also = vec!["x".into(), "source".into(), "y".into()];
        Ok(())
    })?;
    local_memory::update(&store, "successor", |row| {
        row.supersedes = "source".into();
        Ok(())
    })?;
    let mut merged = entry("new", "");
    merge_entries(&store, &mut merged, &["source".into()], "", false, None)?;
    assert_eq!(
        local_memory::read(&store, "incoming")?.unwrap().see_also,
        ["x", "new", "y"]
    );
    assert_eq!(
        local_memory::read(&store, "successor")?.unwrap().supersedes,
        "new"
    );
    assert_eq!(merged.superseded_by, "successor");
    Ok(())
}
