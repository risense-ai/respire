//! Typed local memory operations under the existing Runtime authorization.
use super::RuntimeLibrary;
use anyhow::Result;

pub struct RuntimeMemoryPage {
    pub entries: Vec<crate::MemoryEntry>,
    pub next: Option<(String, i64)>,
}

impl RuntimeLibrary<'_> {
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
        self.create_memory_with_admission(store, entry, || true)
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
        admit: impl FnOnce() -> bool,
    ) -> Result<()> {
        self.commit_memory_if(store, entry, &entry.user, None, &[], admit)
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
