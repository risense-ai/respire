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
    let source = if let Some(owner) = super::RuntimeLibrary::local_profile_owner(&profile)? {
        owner
    } else {
        let database = crate::service::database_path(&profile)?;
        anyhow::ensure!(
            !database.try_exists()? || !LocalStore::preview_ready(&database)?,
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
