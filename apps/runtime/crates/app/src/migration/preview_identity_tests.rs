#![cfg(test)]

use super::*;

fn discover_locked(fx: &Fixture, lock: &LibraryLock) -> Result<()> {
    assert!(lock.preview_migration_pending()?);
    assert_eq!(auth::profile_identity(&fx.root)?, digest("alice"));
    assert!(RuntimeLibrary::local_profile_owner(&fx.root).is_err());
    assert!(auth::with_runtime_library(&fx.root, |_, _, _| ()).is_err());
    assert!(matches!(
        auth::open_runtime_library(lock)?,
        auth::RuntimeStartup::LockedLegacy
    ));
    Ok(())
}

#[test]
fn pending_identity_survives_commits_without_admitting_business() -> Result<()> {
    for count in 1..=3 {
        let fx = Fixture::new()?;
        let lock = LibraryLock::try_acquire(&fx.root)?;
        fx.interrupt(&lock, count)?;
        discover_locked(&fx, &lock)?;
        if count == 3 {
            // A pending journal for one profile cannot excuse missing authority
            // on an unrelated structured profile in the same installation.
            let foreign = fx.root.join("foreign");
            fs::create_dir(&foreign)?;
            drop(LocalStore::create_preview(&service::database_path(
                &foreign,
            )?)?);
            assert!(auth::profile_identity(&foreign).is_err());
        }
    }
    Ok(())
}

#[test]
fn pending_publication_identity_rejects_damaged_receipts_and_journal() -> Result<()> {
    for boundary in 0..=4 {
        let fx = Fixture::new()?;
        let lock = LibraryLock::try_acquire(&fx.root)?;
        let area = LocalSpaceNamespace::open(&fx.root)?;
        let index = std::cell::Cell::new(0);
        let error = lock
            .run_preview(&fx.request(), Some(&fx.material), &|| {
                if Journal::read(&area)?.is_some_and(|j| j.phase == Phase::Publishing) {
                    if index.get() == boundary {
                        anyhow::bail!("identity publication interrupted");
                    }
                    index.set(index.get() + 1);
                }
                Ok(())
            })
            .unwrap_err();
        assert_eq!(error.to_string(), "identity publication interrupted");
        discover_locked(&fx, &lock)?;
        if boundary == 4 {
            let db = Connection::open(fx.root.join("rsrs.db"))?;
            crate::transport::local::register_witness_functions(&db)?;
            let raw: String = db.query_row(
                "SELECT value FROM meta WHERE key='preview.store.scope.v1'",
                [],
                |r| r.get(0),
            )?;
            let mut receipt: Value = serde_json::from_str(&raw)?;
            receipt["scope"]["owner"] = json!("foreign-owner");
            db.execute(
                "UPDATE meta SET value=?1 WHERE key='preview.store.scope.v1'",
                [receipt.to_string()],
            )?;
            assert!(auth::profile_identity(&fx.root).is_err());
        } else if boundary == 0 {
            let journal = Journal::read(&area)?.context("missing pending journal")?;
            // Corrupt the digest of an actual migration journal, not its authority.
            area.replace_state_record(
                "9ba80490daab4cddaa7c6201b548abe5",
                &serde_json::to_vec(&("invalid-digest", journal))?,
                || Ok(()),
            )?;
            assert!(auth::profile_identity(&fx.root).is_err());
        }
    }
    Ok(())
}
