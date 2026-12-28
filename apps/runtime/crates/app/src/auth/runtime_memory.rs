//! Read structured records under the selected local library.
use super::RuntimeLibrary;
use anyhow::Result;

pub struct RuntimeMemoryPage {
    pub entries: Vec<crate::MemoryEntry>,
    pub next: Option<(String, i64)>,
}

impl RuntimeLibrary<'_> {
    pub fn memory_exact(&self, store: &crate::transport::local::LocalStore, id: &str)
        -> Result<Option<crate::MemoryEntry>>
    {
        crate::service::local_memory::read(store, id)
    }

    pub fn memory_page(&self, store: &crate::transport::local::LocalStore,
        limit: usize, after: Option<(&str, i64)>) -> Result<RuntimeMemoryPage>
    {
        anyhow::ensure!((1..=200).contains(&limit), "invalid memory page size");
        let rows = store.active_memory_page(limit + 1, after)?;
        let next = (rows.len() > limit)
            .then(|| (rows[limit - 1].1.updated_at.clone(), rows[limit - 1].0));
        let entries = rows.into_iter().take(limit)
            .map(|(_, row)| row.payload.into_entry(row.id).map_err(anyhow::Error::msg))
            .collect::<Result<Vec<_>>>()?;
        Ok(RuntimeMemoryPage { entries, next })
    }
}
