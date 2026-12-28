use super::RuntimeLibrary;
use crate::{service, transport::local::LocalStore};
use respire_protocol::LocalRecord;
use anyhow::{ensure, Context, Result};

pub struct PlannedOutline {
    pub root: String,
    pub id: String,
    pub title: String,
    pub members: Vec<String>,
}

impl RuntimeLibrary<'_> {
    /// Apply the exact preview as one local edit, preserving scoped delivery and revision checks.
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
                    .filter(|row| row.user == owner && row.local_importance != "trivial")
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
                crate::metadata_gate::ensure_write(store, &node)?;
                store.put_record(&LocalRecord::from_entry(&node, owner))?;
                for id in &group.members {
                    service::local_memory::update(store, id, |entry| {
                        ensure!(
                            entry.user == owner && entry.parent_id == root.id
                                && entry.importance != "trivial" && entry.id != root.id,
                            "planned member is no longer in scope"
                        );
                        entry.parent_id.clone_from(&group.id);
                        Ok(())
                    })?.context("planned member is no longer active")?;
                }
            }
            authorize_commit()
        })
    }
}
