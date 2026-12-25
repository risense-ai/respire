//! Share process ownership while each verified native directory stays open.
use crate::lock::LibraryLock;
use anyhow::{ensure, Result};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};

type Lease = Arc<Mutex<LibraryLock>>;
static LEASES: LazyLock<Mutex<BTreeMap<PathBuf, Weak<Mutex<LibraryLock>>>>> =
    LazyLock::new(Mutex::default);

pub(super) fn acquire(path: &Path) -> Result<Lease> {
    let mut leases = LEASES
        .lock()
        .map_err(|_| anyhow::anyhow!("device space leases poisoned"))?;
    leases.retain(|_, lease| lease.strong_count() != 0);
    let lease = match leases.get(path).and_then(Weak::upgrade) {
        Some(lease) => lease,
        None => {
            let lease = Arc::new(Mutex::new(LibraryLock::try_acquire_device_space(path)?));
            leases.insert(path.to_owned(), Arc::downgrade(&lease));
            lease
        }
    };
    drop(leases);
    ensure!(
        lease
            .lock()
            .map_err(|_| anyhow::anyhow!("device space ownership poisoned"))?
            .protects(path)?,
        "device local library ownership changed"
    );
    Ok(lease)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_leases_share_ownership_and_release_it() -> Result<()> {
        let root = tempfile::tempdir()?;
        drop(LibraryLock::try_acquire(root.path())?);
        let first = acquire(root.path())?;
        let second = acquire(root.path())?;
        assert!(Arc::ptr_eq(&first, &second));
        assert!(LibraryLock::try_acquire_device_space(root.path()).is_err());
        drop(first);
        assert!(LibraryLock::try_acquire_device_space(root.path()).is_err());
        drop(second);
        drop(LibraryLock::try_acquire_device_space(root.path())?);
        Ok(())
    }
}
