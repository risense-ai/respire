use super::RuntimeLibrary;
use crate::{service, transport::local::LocalStore};
use anyhow::{ensure, Context, Result};

pub struct PlannedOutline {
    pub root: String,
    pub id: String,
    pub title: String,
    pub members: Vec<String>,
}

impl RuntimeLibrary<'_> {
    /// Apply the exact preview as one local edit, preserving legacy ciphertext and sync writes.
    pub fn apply_deepen(
        &self,
        store: &LocalStore,
        owner: &str,
        revision: &str,
        generation: &str,
        groups: &[PlannedOutline],
        authorize_commit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        store.write_transaction(|| {
            ensure!(
                store.memory_revision()? == revision
                    && store.active_generation_key()? == generation,
                "outline or index changed after planning"
            );
            let stamp = service::now_stamp();
            for group in groups {
                let root = store
                    .active_memory_exact(&group.root)?
                    .filter(|row| row.memory.user == owner && row.entry.importance != "trivial")
                    .context("outline is no longer in scope")?;
                ensure!(
                    store.updated_at_of(&group.id)?.is_none(),
                    "planned outline ID already exists"
                );
                let node = service::deepen_node(
                    &root,
                    group.id.clone(),
                    &group.title,
                    group.members.len(),
                    &stamp,
                );
                self.commit_memory_if(store, &node, owner, None, &[], || true)?;
                for id in &group.members {
                    let child = store
                        .active_indexed_memory_exact(id, generation)?
                        .filter(|row| {
                            row.memory.user == owner
                                && row.entry.parent_id == root.entry.id
                                && row.entry.importance != "trivial"
                                && row.entry.id != root.entry.id
                        })
                        .context("planned member is no longer in scope")?;
                    let mut entry = child.entry;
                    entry.parent_id = group.id.clone();
                    entry.updated_at = store.edit_stamp(id)?;
                    self.commit_memory_if(store, &entry, owner, Some(child.version), &child.memory.local_artifact, || true)?;
                }
            }
            authorize_commit()
        })
    }
}
