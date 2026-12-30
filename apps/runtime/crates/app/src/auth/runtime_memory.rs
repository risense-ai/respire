//! Typed local memory operations under the existing Runtime authorization.
use super::RuntimeLibrary;
use anyhow::Result;

pub struct RuntimeMemoryPage {
    pub entries: Vec<crate::MemoryEntry>,
    pub next: Option<(String, i64)>,
}

impl RuntimeLibrary<'_> {
    /// Keep importer ownership bound to the existing runtime or private session.
    pub(crate) fn with_import_owner<T>(
        run: impl FnOnce(&str, &std::path::Path, &dyn Fn() -> Result<bool>) -> Result<T>,
    ) -> Result<T> {
        let profile = crate::service::data_dir().canonicalize()?;
        let snapshot = if crate::credential_io::is_private_control() || cfg!(any(test, feature = "test-support")) {
            Some(super::read_session_json()?)
        } else { None };
        let (owner, epoch) = if let Some(snapshot) = &snapshot {
            let (_, owner) = super::load_local_session_with_owner()?;
            let owner = owner.ok_or_else(|| anyhow::anyhow!("session import requires a library owner"))?;
            anyhow::ensure!(crate::service::data_dir().canonicalize()? == profile
                && snapshot["user"].as_str() == Some(owner.as_str())
                && super::read_session_json()? == *snapshot, "session import identity changed");
            (owner, None)
        } else {
            super::with_runtime_session_owner(&profile, |owner, epoch| (owner.to_owned(), Some(epoch)))?
                .ok_or_else(|| anyhow::anyhow!("session import requires a verified library owner"))?
        };
        let current = || match &snapshot {
            Some(snapshot) => Ok(crate::service::data_dir().canonicalize()? == profile
                && super::read_session_json()? == *snapshot),
            None => Ok(super::with_runtime_session_owner(&profile, |live, token|
                live == owner && Some(token) == epoch)? == Some(true)),
        };
        run(&owner, &profile, &current)
    }

    pub fn sync_access<'a>(&'a self, store: &'a crate::transport::local::LocalStore)
        -> crate::sync::SyncLocal<'a>
    {
        crate::sync::SyncLocal::new(store, self.0)
    }

    pub fn memory_exact(&self, store: &crate::transport::local::LocalStore, id: &str)
        -> Result<Option<crate::MemoryEntry>>
    {
        Ok(store.active_memory_exact(id)?.map(|record| record.entry))
    }

    pub fn create_memory(&self, store: &crate::transport::local::LocalStore, entry: &crate::MemoryEntry)
        -> Result<()>
    {
        self.create_memory_with_admission(store, entry, None, || true)
    }

    pub fn update_memory_exact(
        &self,
        store: &crate::transport::local::LocalStore,
        id: &str,
        edit: impl FnOnce(&mut crate::MemoryEntry),
    ) -> Result<Option<crate::MemoryEntry>> {
        self.update_memory_with_admission(store, id, edit, || true)
    }

    pub fn update_memory_with_admission(
        &self, store: &crate::transport::local::LocalStore, id: &str,
        edit: impl FnOnce(&mut crate::MemoryEntry), admit: impl FnOnce() -> bool,
    ) -> Result<Option<crate::MemoryEntry>> {
        let Some(current) = store.active_memory_exact(id)? else { return Ok(None); };
        let mut entry = current.entry;
        edit(&mut entry);
        entry.updated_at = store.edit_stamp(id)?;
        self.commit_memory_if(store, &entry, &current.memory.user, Some(current.version), &[], admit)?;
        Ok(Some(entry))
    }

    pub fn create_memory_with_admission(
        &self, store: &crate::transport::local::LocalStore, entry: &crate::MemoryEntry,
        tombstone: Option<&crate::transport::local::LocalRecord>,
        admit: impl FnOnce() -> bool,
    ) -> Result<()> {
        anyhow::ensure!(tombstone.is_none_or(|row| row.memory.deleted && row.entry.id == entry.id),
            crate::transport::local::MemorySourceChanged);
        self.commit_memory_if(store, entry, &entry.user, tombstone.map(|row| row.version), &[], admit)
    }

    pub(super) fn commit_memory_if(&self, store: &crate::transport::local::LocalStore,
        entry: &crate::MemoryEntry, storage_user: &str, previous: Option<i64>,
        artifact: &[u8], admit: impl FnOnce() -> bool,
    ) -> Result<()> {
        crate::metadata_gate::ensure_write(store, entry)?;
        store.write_transaction(|| {
        crate::metadata_gate::ensure_sources(store, entry)?;
        anyhow::ensure!(admit(), "memory commit was not admitted");
        store.put_entry(entry, storage_user, &entry.updated_at, false, previous, artifact)?;
        Ok(())
        })
    }

    pub fn memory_page(&self, store: &crate::transport::local::LocalStore,
        limit: usize, after: Option<(&str, i64)>) -> Result<RuntimeMemoryPage>
    {
        anyhow::ensure!((1..=200).contains(&limit), "invalid memory page size");
        let rows = store.active_memory_page(limit + 1, after)?;
        let next = (rows.len() > limit)
            .then(|| (rows[limit - 1].1.memory.updated_at.clone(), rows[limit - 1].0));
        let entries = rows.into_iter().take(limit)
            .map(|(_, row)| row.entry).collect();
        Ok(RuntimeMemoryPage { entries, next })
    }

    pub fn diary_entries(&self, store: &crate::transport::local::LocalStore,
        date: Option<&str>, day_of: impl Fn(&str) -> String + Send + 'static) -> Result<Vec<crate::MemoryEntry>>
    {
        Ok(store.active_diary_entries(date, day_of)?.into_iter().map(|record| record.entry).collect())
    }

    pub fn append_diary_with_admission(&self, store: &crate::transport::local::LocalStore,
        entry: &crate::MemoryEntry, previous: &crate::transport::local::LocalRecord,
        duplicates: &[&crate::transport::local::LocalRecord], admit: impl FnOnce() -> bool) -> Result<()>
    {
        crate::metadata_gate::ensure_write(store, entry)?;
        store.write_transaction(|| {
        crate::metadata_gate::ensure_sources(store, entry)?;
        anyhow::ensure!(admit(), "diary commit was not admitted");
        store.put_diary_entry(entry, previous, duplicates, &[])?;
        Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{auth, memory::crypto, transport::local::LocalStore, MemoryEntry};
    use serde_json::json;

    #[test]
    fn import_owner_fence_keeps_committed_chunks_and_reader_errors() -> Result<()> {
        for remove_source in [false, true] {
            let isolated = crate::test_lock::Isolate::new()?;
            let salt = crypto::random_hex(16);
            let kek = crypto::derive_super_kek("synthetic-super", &salt)?;
            let (nonce, wrapped) = crypto::wrap_key(&[11; 32], &kek)?;
            let mut snapshot = json!({
                "user":"snapshot-owner", "pass":"unused", "super":"synthetic-super",
                "vault_version":2, "kdf_salt":salt, "wrapped_urk":wrapped, "urk_nonce":nonce
            });
            let session = auth::write_session_json(&snapshot)?;
            let store = LocalStore::open_plaintext(&isolated.path().join("import.db"))?;
            let mut entries: Vec<MemoryEntry> = (0..30).map(|index| serde_json::from_value(json!({
                "id":format!("private-import-{index}"), "kind":"Context", "title":"Imported source",
                "content":"Private import identity regression", "tags":[], "user":"payload-author",
                "computer":"", "project":"", "parent_id":"", "emotion":-1, "importance":"important",
                "created_at":"2026-12-01T00:00:00Z", "updated_at":"2026-12-01T00:00:00Z"
            }))).collect::<std::result::Result<_, _>>()?;
            let mut callbacks = 0;
            let mut notified = false;
            let result = RuntimeLibrary::with_import_owner(|owner, _, current| {
                crate::session_import::import_entries_into_store(
                    &store, owner, None::<&crate::memory::search::HashingEmbedder>,
                    &mut entries, "", |_, _| {},
                    |start, completed| {
                        assert_eq!(start, 0);
                        assert_eq!(completed.len(), 25);
                        assert!(completed.iter().all(|done| *done));
                        callbacks += 1;
                        if remove_source { std::fs::remove_file(&session)?; }
                        else {
                            snapshot["user"] = json!("replacement-owner");
                            auth::write_session_json(&snapshot)?;
                        }
                        Ok(())
                    }, current, || notified = true,
                )
            });
            let error = result.err().ok_or_else(|| anyhow::anyhow!("changed import source was accepted"))?;
            let expected = if remove_source { "no local session" } else { "request cancelled" };
            assert!(error.to_string().contains(expected), "{error:#}");
            let rows = store.entry_records(false)?;
            assert_eq!(rows.len(), 25);
            assert!(rows.iter().all(|row| row.memory.user == "snapshot-owner" && row.entry.user == "payload-author"));
            assert_eq!(callbacks, 1);
            assert!(notified);
        }
        Ok(())
    }
}
