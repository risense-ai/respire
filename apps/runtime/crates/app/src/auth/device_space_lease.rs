//! Share process ownership while each verified native directory stays open.
use crate::lock::LibraryLock;
use anyhow::{ensure, Result};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};

type Lease = Arc<Mutex<LibraryLock>>;
struct Entry {
    lease: Weak<Mutex<LibraryLock>>,
    exclusive: bool,
}
static LEASES: LazyLock<Mutex<BTreeMap<PathBuf, Entry>>> = LazyLock::new(Mutex::default);

pub(super) fn acquire(path: &Path, exclusive: bool) -> Result<Lease> {
    let mut leases = LEASES
        .lock()
        .map_err(|_| anyhow::anyhow!("device space leases poisoned"))?;
    leases.retain(|_, entry| entry.lease.strong_count() != 0);
    let lease = match leases
        .get(path)
        .and_then(|entry| entry.lease.upgrade().map(|lease| (lease, entry.exclusive)))
    {
        Some((_, active_exclusive)) if exclusive || active_exclusive => {
            anyhow::bail!("device local library is busy")
        }
        Some((lease, _)) => lease,
        None => {
            let lease = Arc::new(Mutex::new(LibraryLock::try_acquire_device_space(path)?));
            leases.insert(
                path.to_owned(),
                Entry {
                    lease: Arc::downgrade(&lease),
                    exclusive,
                },
            );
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
        let first = acquire(root.path(), false)?;
        let second = acquire(root.path(), false)?;
        assert!(Arc::ptr_eq(&first, &second));
        assert!(acquire(root.path(), true).is_err());
        assert!(LibraryLock::try_acquire_device_space(root.path()).is_err());
        drop(first);
        assert!(acquire(root.path(), true).is_err());
        assert!(LibraryLock::try_acquire_device_space(root.path()).is_err());
        drop(second);

        let exclusive = acquire(root.path(), true)?;
        assert!(acquire(root.path(), false).is_err());
        assert!(acquire(root.path(), true).is_err());
        assert!(LibraryLock::try_acquire_device_space(root.path()).is_err());
        drop(exclusive);
        drop(LibraryLock::try_acquire_device_space(root.path())?);
        Ok(())
    }
}
