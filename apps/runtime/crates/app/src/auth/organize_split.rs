use super::RuntimeLibrary;
use crate::{
    service::{self, SplitSpec},
    transport::local::{LocalRecord, LocalStore, MemorySourceChanged},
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
            let row = store
                .active_memory_exact(&source.entry.id)?
                .filter(|row| {
                    row.memory.user == owner
                        && row.entry.importance != "trivial"
                        && row.version == source.version
                })
                .ok_or(MemorySourceChanged)?;
            let entry = row.entry;
            ensure!(
                entry.user == owner && entry.importance != "trivial",
                MemorySourceChanged
            );
            service::split_exec_with(store, &entry, spec, |entry, owner| {
                let version = (entry.id == source.entry.id).then_some(source.version);
                self.commit_memory_if(store, entry, owner, version, &[], || true)
            })?;
            authorize_commit()
        })
    }
}
