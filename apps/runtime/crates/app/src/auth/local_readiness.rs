use super::*;
use crate::auth::VAULT_LOADS;
use crate::lock::LibraryLock;
use crate::service::{self, local_memory};
use crate::transport::MemoryTransport;
use crate::{core_sdk, MemoryEntry};
use anyhow::Context;
use core_sdk::search::{Embedder, HashingEmbedder};
use keyring::credential::{Credential, CredentialBuilderApi};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct Probe {
    denied: bool,
    calls: Arc<AtomicUsize>,
}

impl CredentialBuilderApi for Probe {
    fn build(
        &self,
        target: Option<&str>,
        service: &str,
        user: &str,
    ) -> keyring::Result<Box<Credential>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.denied {
            return Err(keyring::Error::NoStorageAccess(Box::new(
                std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            )));
        }
        keyring::mock::default_credential_builder().build(target, service, user)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct RestoreMock;

impl Drop for RestoreMock {
    fn drop(&mut self) {
        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    }
}

fn start(lock: &LibraryLock) -> Result<LocalStore> {
    let RuntimeStartup::Ready { store, snapshot: None } = open_runtime_library(lock)? else {
        anyhow::bail!("synthetic structured library unavailable");
    };
    assert!(!runtime_vault_available()?);
    let verified = with_runtime_library(&service::data_dir().canonicalize()?, |owner, _, library| {
        library.local_scope().is_some_and(|scope| scope.owner == owner)
    })?;
    assert_eq!(verified, Some(true));
    Ok(store)
}

#[test]
fn offline_crud_and_core_recall_across_cold_open() -> Result<()> {
    for denied in [false, true] {
        let _isolate = crate::test_lock::Isolate::new()?;
        let root = service::data_dir();
        let calls = Arc::new(AtomicUsize::new(0));
        keyring::set_default_credential_builder(Box::new(Probe {
            denied,
            calls: calls.clone(),
        }));
        let _restore = RestoreMock;
        VAULT_LOADS.set(0);
        let path = service::database_path(&root)?;
        let lock = LibraryLock::try_acquire(&root)?;
        assert!(matches!(
            open_runtime_library(&lock)?,
            RuntimeStartup::Uninitialized
        ));
        assert!(!path.try_exists()?);
        drop(service::create_local_library(&lock)?);
        assert!(service::create_local_library(&lock).is_err());
        let store = start(&lock)?;
        let entry: MemoryEntry = serde_json::from_value(serde_json::json!({
            "id":"one", "kind":"Context", "tags":[], "title":"Offline", "content":"before",
            "user":"local", "computer":"fixture", "project":"", "parent_id":"", "emotion":0,
            "importance":"important", "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:00Z"
        }))?;
        local_memory::create(&store, &entry, || true)?;
        local_memory::update(&store, "one", |entry| {
            entry.content = "winter orchard".into();
            Ok(())
        })?
        .context("missing update")?;
        drop(store);
        drop(lock);
        let lock = LibraryLock::try_acquire(&root)?;
        let store = start(&lock)?;
        let current = local_memory::read(&store, "one")?.context("missing after restart")?;
        assert_eq!(current.content, "winter orchard");
        let provider = HashingEmbedder::new(256);
        let rows = store.all(false)?;
        assert_eq!(rows.len(), 1);
        let mut snapshot = core_sdk::Snapshot::new(&rows[0], Some(current.clone()));
        snapshot.features = Some(provider.prepare(&current)?);
        let hits: Vec<MemoryEntry> = core_sdk::query(
            &provider,
            &[snapshot],
            &respire_protocol::MemoryQuery::new("winter orchard"),
            "plain",
        )?;
        assert_eq!(hits.first().context("no recall hit")?.id, "one");
        assert!(store.forget_memory_exact("one")?);
        drop(store);
        drop(lock);
        let lock = LibraryLock::try_acquire(&root)?;
        let store = start(&lock)?;
        assert!(local_memory::read(&store, "one")?.is_none());
        assert!(store.read_record("one")?.context("lost tombstone")?.deleted);
        assert!(store.outgoing()?.is_empty());
        assert!(!root.join("session.json").try_exists()?);
        drop(store);
        std::fs::rename(&path, root.join("saved.db"))?;
        assert!(open_runtime_library(&lock).is_err());
        assert!(service::create_local_library(&lock).is_err());
        assert!(!path.try_exists()?);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(VAULT_LOADS.get(), 0);
    }
    Ok(())
}

#[test]
fn locked_legacy_is_preserved_and_invalid_stores_are_refused() -> Result<()> {
    let _isolate = crate::test_lock::Isolate::new()?;
    let root = service::data_dir();
    let path = root.join("onememory.db");
    let lock = LibraryLock::try_acquire(&root)?;
    LocalStore::open(&path)?.meta_set("legacy-fixture", "retain")?;
    VAULT_LOADS.set(0);
    let before = std::fs::read(&path)?;
    assert!(matches!(
        open_runtime_library(&lock)?,
        RuntimeStartup::LockedLegacy
    ));
    assert_eq!(std::fs::read(&path)?, before);
    assert!(!root.join("rsrs.db").try_exists()?);
    let other = tempfile::tempdir()?;
    assert!(open_runtime_library(&LibraryLock::try_acquire(other.path())?).is_err());
    std::fs::write(&path, b"damaged fixture")?;
    assert!(open_runtime_library(&lock).is_err());
    assert_eq!(std::fs::read(path)?, b"damaged fixture");
    assert_eq!(VAULT_LOADS.get(), 0);
    Ok(())
}

#[test]
fn missing_database_with_orphaned_evidence_is_never_fresh() -> Result<()> {
    let _isolate = crate::test_lock::Isolate::new()?;
    let root = service::data_dir();
    let lock = LibraryLock::try_acquire(&root)?;
    for file in ["rsrs.db-wal", "onememory.db.bak-pre-v1-1", "session.json.tmp"] {
        let marker = root.join(file);
        std::fs::write(&marker, b"evidence")?;
        assert!(open_runtime_library(&lock).is_err());
        assert!(service::create_local_library(&lock).is_err());
        assert!(!root.join("rsrs.db").try_exists()?);
        assert_eq!(std::fs::read(&marker)?, b"evidence");
        std::fs::remove_file(marker)?;
    }
    Ok(())
}
