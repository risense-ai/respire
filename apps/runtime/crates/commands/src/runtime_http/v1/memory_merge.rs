use crate::runtime_http::v1::writes::new_entry;
use anyhow::{bail, Result};
use respire_app::{
    service::{local_memory, merge_exact as commit, update_relations},
    transport::local::{LocalStore, MemorySourceChanged},
    MemoryEntry,
};
use respire_protocol::LocalRecord;

fn entry(id: &str) -> MemoryEntry {
    let mut row = new_entry("author".into(), id.into(), "界".repeat(501) + "tail");
    row.id = id.into();
    row
}

#[test]
fn keyless_merge_preserves_evidence_and_rolls_back_receipt_failure() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.db");
    let store = LocalStore::open(&path)?;
    store.install_structured_source()?;
    let mut a = entry("a");
    a.see_also = vec!["peer".into()];
    let mut b = entry("b");
    b.parent_id = a.id.clone();
    b.see_also = a.see_also.clone();
    let mut peer = entry("peer");
    peer.parent_id = b.id.clone();
    peer.see_also = vec!["z".into(), "b".into(), "x".into(), "a".into(), "z".into()];
    for old in [&a, &b, &peer] {
        let mut raw = LocalRecord::from_entry(old, "route");
        raw.payload.tags = "red, blue,,red ".into();
        raw.payload.kind = " Context ".into();
        store.put_record(&raw)?;
    }
    let mut unrelated = LocalRecord::from_entry(&entry("unrelated"), "route");
    unrelated.payload.kind = "unknown-future-kind".into();
    store.put_record(&unrelated)?;
    let ids = [b.id.clone(), a.id.clone()];
    let revision = store.memory_revision()?;
    let rejected = commit(
        &store,
        &mut entry("merged"),
        &ids,
        "stale",
        "",
        false,
        None,
        |_, _| -> Result<()> { unreachable!() },
    );
    assert!(rejected.unwrap_err().is::<MemorySourceChanged>());
    let failed = commit(
        &store,
        &mut entry("merged"),
        &ids,
        &revision,
        "",
        false,
        None,
        |_, _| -> Result<()> { bail!("receipt denied") },
    );
    assert_eq!(failed.unwrap_err().to_string(), "receipt denied");
    assert!(store.read_record("merged")?.is_none());
    assert_eq!(store.read_record("peer")?.unwrap().payload.parent_id, "b");
    assert!(!store.read_record("a")?.unwrap().deleted);
    commit(
        &store,
        &mut entry("merged"),
        &ids,
        &revision,
        "",
        false,
        None,
        |_, revision| {
            assert!(revision.is_some());
            Ok(serde_json::Value::Null)
        },
    )?;
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    let saved = store.read_record("peer")?.unwrap();
    assert_eq!(saved.user, "route");
    assert_eq!(saved.payload.user, "author");
    assert_eq!(saved.payload.kind, " Context ");
    assert_eq!(saved.payload.tags, "red, blue,,red ");
    assert_eq!(saved.payload.content, peer.content);
    assert_eq!(saved.payload.parent_id, "");
    assert_eq!(saved.payload.see_also, ["z", "merged", "x", "z"]);
    for source in [&a, &b] {
        let old = store.read_record(&source.id)?.unwrap();
        assert!(old.deleted);
        assert_eq!(old.payload.updated_at, source.updated_at);
        assert_eq!(old.payload.see_also, ["peer"]);
    }
    Ok(())
}

#[test]
fn keyless_relations_reject_competition_and_remove_reverse_edges() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("test.db"))?;
    store.install_structured_source()?;
    let mut first = entry("first");
    first.supersedes = "base".into();
    first.see_also.push("base".into());
    store.put_record(&LocalRecord::from_entry(&entry("base"), "route"))?;
    store.write_transaction(|| {
        update_relations(&store, &first, None)?;
        store.put_record(&LocalRecord::from_entry(&first, "route"))
    })?;
    let mut second = entry("second");
    second.supersedes = "base".into();
    let conflict = store.write_transaction(|| update_relations(&store, &second, None));
    assert!(conflict
        .unwrap_err()
        .to_string()
        .contains("active replacement"));
    store.write_transaction(|| update_relations(&store, &entry("first"), Some(&first)))?;
    let base = store.read_record("base")?.unwrap();
    assert!(base.payload.see_also.is_empty());
    assert!(base.payload.superseded_by.is_empty());
    Ok(())
}
