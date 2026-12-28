#![cfg(test)]

use super::*;

#[test]
fn parent_only_dispatch_resumes_before_conversion_proof() -> Result<()> {
    use respire_protocol::credentials::{RuntimeUnlock, CREDENTIAL_SCHEMA_V};
    const CHILD: &str = "RESPIRE_TEST_PENDING_SQLITE_CHILD";
    if let Some(profile) = std::env::var_os(CHILD) {
        let db = Connection::open(PathBuf::from(profile).join("rsrs.db"))?;
        crate::transport::local::register_witness_functions(&db)?;
        db.execute_batch(
            "PRAGMA journal_mode=DELETE; BEGIN IMMEDIATE;
            UPDATE memories SET title='uncommitted' WHERE id='parent'",
        )?;
        db.cache_flush()?;
        // Model process loss with SQLite's flushed, uncommitted pages and its
        // genuine hot journal intact. No Rust destructor may roll it back.
        std::process::exit(0);
    }
    let isolate = crate::test_lock::Isolate::new()?;
    let root = isolate.path().canonicalize()?;
    #[cfg(windows)]
    let root = LocalSpaceNamespace::make_fixture_installation(&root)?;
    std::env::set_var("RSRS_DATA_DIR", &root);
    let (factor, urk, salt, wrapped, nonce) = auth::new_vault_v4()?;
    let bytes = serde_json::to_vec(&json!({"user":"alice","vault_version":4,
        "kdf_salt":salt,"wrapped_urk":wrapped,"urk_nonce":nonce}))?;
    fs::write(root.join("session.json"), &bytes)?;
    let session_sha256 = digest(&bytes);
    let identity = HostAuthIdentity::Bound {
        account_id: digest("alice"),
        session_sha256: session_sha256.clone(),
    };
    let material = HostAuthSessionMaterial {
        session_sha256: session_sha256.clone(),
        factors: HostAuthVaultFactors::V4 {
            super_password: factor.clone(),
        },
    };
    seed(
        &root.join("rsrs.db"),
        &SessionKeys::from_urk(urk)?,
        "parent",
    )?;
    Connection::open(root.join("rsrs.db"))?.execute_batch("PRAGMA journal_mode=DELETE")?;
    let lock = LibraryLock::try_acquire(&root)?;
    let aliases = BTreeMap::new();
    let uncaptured = BTreeMap::new();
    let request = PreviewMigration {
        installation: &root,
        profile: &root,
        identity: &identity,
        aliases: &aliases,
        selected: None,
        destination: None,
        epoch: None,
        uncaptured: &uncaptured,
        backup_budget: u64::MAX,
    };
    let journal_bytes = std::cell::RefCell::new(None);
    let error = lock
        .run_preview(&request, Some(&material), &|| {
            if fs::read_dir(&root)?.any(|item| {
                item.is_ok_and(|item| {
                    item.file_name()
                        .to_string_lossy()
                        .starts_with("rsrs.db.bak-pre-v2-")
                })
            }) {
                *journal_bytes.borrow_mut() = Some(fs::read(root.join("rsrs.db-journal"))?);
                anyhow::bail!("before conversion proof");
            }
            Ok(())
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "before conversion proof");
    assert!(lock.preview_migration_pending()?);
    assert_eq!(version(&root.join("rsrs.db"))?, 1);
    // Replay the actual SQLite sidecar captured at the interrupted writer,
    // rather than inventing a recovery journal or a metadata receipt.
    fs::write(
        root.join("rsrs.db-journal"),
        journal_bytes
            .into_inner()
            .context("missing rollback journal")?,
    )?;
    assert!(LocalStore::preview_ready(&root.join("rsrs.db")).is_err());
    auth::supply_runtime_session(RuntimeUnlock {
        schema_version: CREDENTIAL_SCHEMA_V,
        profile: root.clone(),
        session_sha256,
        instance_id: Uuid::new_v4().to_string(),
        generation: 1,
        super_password: Some(factor),
        login_password: None,
        legacy_secret: None,
        provider_credentials: Vec::new(),
    })?;
    let database = root.join("rsrs.db");
    let sidecar = root.join("rsrs.db-journal");
    let original = fs::read(&database)?;
    let rollback = fs::read(&sidecar)?;
    {
        let db = Connection::open(&database)?;
        crate::transport::local::register_witness_functions(&db)?;
        db.execute("UPDATE memories SET title='tampered' WHERE id='parent'", [])?;
    }
    fs::write(&sidecar, &rollback)?;
    let changed = fs::read(&database)?;
    assert_ne!(changed, original);
    assert!(lock.migrate_selected_preview(|| false).is_err());
    assert_eq!(fs::read(&database)?, changed);
    assert_eq!(fs::read(&sidecar)?, rollback);
    assert!(RuntimeLibrary::local_profile_owner(&root).is_err());
    fs::write(&database, &original)?;
    let area = LocalSpaceNamespace::open(&root)?;
    Journal::read(&area)?
        .context("missing migration journal")?
        .recover_legacy_journals(&lock, &area, &Location::current(&lock)?)?;
    assert_eq!(fs::read(&database)?, original);
    assert!(!sidecar.try_exists()?);
    let child = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", "migration::preview::tests::identity_tests::parent_only_dispatch_resumes_before_conversion_proof", "--nocapture"])
        .env(CHILD, &root).output()?;
    ensure!(child.status.success(), "SQLite interruption child failed");
    assert!(sidecar.try_exists()?);
    assert_ne!(fs::read(&database)?, original);
    Journal::read(&area)?
        .context("missing migration journal")?
        .recover_legacy_journals(&lock, &area, &Location::current(&lock)?)?;
    assert_eq!(fs::read(&database)?, original);
    assert!(!sidecar.try_exists()?);
    // Replaying the same native sidecar also exercises the public dispatcher.
    fs::write(&sidecar, rollback)?;
    let result = lock.migrate_selected_preview(|| false);
    auth::clear_runtime_session()?;
    result?;
    Ok(())
}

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
