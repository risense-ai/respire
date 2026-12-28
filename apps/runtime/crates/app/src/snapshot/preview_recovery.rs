//! Offline Preview recovery. A detached image never selects a library or starts sync.
use super::*;
use crate::transport::local::LocalStore;
use anyhow::ensure;
use std::path::PathBuf;

/// Recover a native Preview snapshot without opening or replacing the live store.
/// The original selection supplies the expected identity even when it is offline.
pub fn restore_native_detached(
    root: &Path,
    id: &str,
    owner: &str,
    original_canonical_database: &Path,
    destination: &Path,
) -> Result<PathBuf> {
    let manifest = read_manifest_file(root, id)?;
    let original = original_canonical_database
        .to_str()
        .context("invalid original path")?;
    ensure!(
        original_canonical_database.is_absolute()
            && manifest.source_library == format!("{:x}", Sha256::digest(original.as_bytes()))
            && manifest.account_fingerprint == format!("{:x}", Sha256::digest(owner.as_bytes())),
        "different recovery scope"
    );
    let source = root.join("snapshots").join(format!("{id}.db"));
    check_snapshot_file(&source)?;
    let path = crate::service::restore_portable_offline(&source, destination)?;
    // Check the bytes actually recovered, even if the source changed during copying.
    if let Err(error) = verify_manifest_database(&path, &manifest) {
        fs::remove_file(&path).context("failed to remove invalid detached image")?;
        fs::remove_dir(destination).context("failed to remove invalid recovery directory")?;
        return Err(error);
    }
    Ok(path)
}

/// Restore into a new directory beneath a caller-owned private recovery root.
/// The source identity comes from the original scope, even when the original
/// database is offline. Return the path only after all validation succeeds.
pub fn restore_detached(
    archive: impl Read,
    keys: &crate::SessionKeys,
    account: &str,
    original_canonical_database: &Path,
    destination: &Path,
) -> Result<PathBuf> {
    let original = original_canonical_database
        .to_str()
        .context("invalid original path")?;
    ensure!(
        original_canonical_database.is_absolute(),
        "missing original identity"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(destination)?;
    }
    #[cfg(windows)]
    fs::create_dir(destination)?;
    let path = destination.join("detached.db");
    let mut output = private_new(&path)?;
    let result = (|| -> Result<()> {
        let manifest =
            backup_archive::open_to_stage(keys, account, archive, &mut output, || Ok(()))?;
        output.sync_all()?;
        drop(output);
        ensure!(
            manifest.source_library == format!("{:x}", Sha256::digest(original.as_bytes())),
            "different recovery scope"
        );
        LocalStore::validate_preview_archive(&path)?;
        ensure!(
            schema_digest(&path)? == manifest.database_schema_sha256,
            "detached schema mismatch"
        );
        ensure!(
            inventory(&path)? == (manifest.entries, manifest.sqlite_user_version),
            "detached inventory mismatch"
        );
        verify_key(&path, &manifest, keys)?;
        verify_witness(&path, &manifest)?;
        ensure!(
            digest_file(&path)? == manifest.database_sha256,
            "detached content changed"
        );
        Ok(())
    })();
    if let Err(error) = result {
        fs::remove_file(&path).context("failed to remove invalid detached image")?;
        fs::remove_dir(destination).context("failed to remove invalid recovery directory")?;
        return Err(error);
    }
    Ok(path)
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod rehearsal;
