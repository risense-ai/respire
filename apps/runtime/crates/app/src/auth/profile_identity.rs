//! Serving identity belongs to the library. Cloud auth identity is separate.
use crate::transport::local::LocalStore;
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::path::Path;

pub fn profile_identity(profile: &Path) -> Result<String> {
    let profile = respire_protocol::metadata_control::metadata_status_path(profile)?;
    if !profile.try_exists()? {
        return Ok(hex::encode(Sha256::digest(
            profile.display().to_string().as_bytes(),
        )));
    }
    let root = crate::service::main_data_dir().canonicalize()?;
    let pending = crate::migration::preview::pending_at(&root)?;
    // Discovery verifies persisted identity without admitting a business library.
    let source = if let Some(parent) = super::LocalParent::verified(&profile)? {
        parent.scope.owner
    } else {
        let database = crate::service::database_path(&profile)?;
        // A committed DB can precede publication of its parent receipt. Only
        // that journal's exact scope may retain the locked legacy identity.
        let staged = pending.as_ref().is_some_and(|scope| {
            scope.installation == root && scope.profile == profile && scope.database == database
        });
        anyhow::ensure!(
            staged || !database.try_exists()? || !LocalStore::preview_ready(&database)?,
            "structured library authority missing"
        );
        respire_protocol::metadata_control::offline_read_user(&profile)?
            .unwrap_or_else(|| profile.display().to_string())
    };
    Ok(hex::encode(Sha256::digest(source.as_bytes())))
}

#[cfg(test)]
#[path = "profile_identity_tests.rs"]
mod tests;
