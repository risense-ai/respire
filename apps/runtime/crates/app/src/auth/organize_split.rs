use super::RuntimeLibrary;
use crate::{
    service::{self, SplitSpec},
    transport::local::{LocalStore, MemorySourceChanged},
    memory::model::LocalRecord,
};
use anyhow::{ensure, Result};

impl RuntimeLibrary<'_> {
    /// Commit the outline and all children together against the planned source.
    pub fn apply_split(
        &self,
        store: &LocalStore,
        owner: &str,
        source: &LocalRecord,
        spec: &SplitSpec,
        authorize_commit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        ensure!(
            spec.summary.is_some()
                && spec.items.len() >= 2
                && spec.items.iter().all(|item| item.parent.is_empty()),
            "scoped split requires an outline and at least two direct children"
        );
        store.write_transaction(|| {
            let record = store.read_record(&source.id)?.filter(|record| {
                !record.deleted && record.user == owner && record.updated_at == source.updated_at
            }).ok_or(MemorySourceChanged)?;
            ensure!(
                serde_json::to_value(&record.payload)? == serde_json::to_value(&source.payload)?,
                MemorySourceChanged
            );
            let entry = record.payload.into_entry(record.id).map_err(anyhow::Error::msg)?;
            ensure!(entry.user == owner && entry.importance != "trivial", MemorySourceChanged);
            service::split_in_transaction(store, &entry, spec)?;
            authorize_commit()
        })
    }
}
