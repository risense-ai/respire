#![cfg(test)]
//! Synthetic failures and owned-child process termination at actual restore boundaries.
use super::*;
use std::{
    cell::RefCell,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
thread_local! { static COLLISION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
thread_local! { static FAILURE: RefCell<Option<&'static str>> = const { RefCell::new(None) }; }
const PHASES: [&str; 5] = [
    "before-publication",
    "after-publication",
    "page-copy",
    "after-commit",
    "after-reopen",
];

pub(crate) fn boundary(phase: &str) -> Result<()> {
    if FAILURE.with(|slot| *slot.borrow() == Some(phase)) {
        anyhow::bail!("synthetic restore failure at {phase}");
    }
    if std::env::var("RSRS_RESTORE_TEST_PHASE").ok().as_deref() == Some(phase) {
        let marker =
            PathBuf::from(std::env::var_os("RSRS_RESTORE_TEST_MARKER").context("missing marker")?);
        std::fs::write(marker, phase)?;
        // Parent owns this test process and kills it; no destructors can clean stages.
        loop {
            std::thread::park_timeout(Duration::from_secs(1));
        }
    }
    Ok(())
}

pub(crate) fn before_publish(path: &Path) -> Result<()> {
    if COLLISION.with(|slot| slot.get()) {
        std::fs::write(path, b"synthetic-existing-recovery-evidence")?;
    }
    Ok(())
}

fn pending_manifest(db: &Connection) -> Result<Vec<(String, Vec<u8>)>> {
    Ok(db
        .prepare("SELECT op_id,local_payload FROM sync_outbox ORDER BY seq")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

fn prepare(root: &Path, child: bool) -> Result<(LocalStore, StoreScope, PathBuf, Vec<u8>)> {
    let directory = if child {
        let p = root.join("selected-child");
        std::fs::create_dir(&p)?;
        p
    } else {
        root.to_owned()
    };
    let (store, scope) = fixture_at(root, &directory)?;
    // Ensure installation returns More after actual pages have been copied.
    store.connection.execute(
        "INSERT INTO meta(key,value) VALUES('synthetic_large_restore',hex(zeroblob(1500000)))",
        [],
    )?;
    let archive_path = root.join("portable.db");
    archive(&store, &archive_path)?;
    put(&store, "newer", "displaced pending work")?;
    std::fs::write(
        root.join("before-pending.json"),
        serde_json::to_vec(&pending_manifest(&store.connection)?)?,
    )?;
    let bytes = std::fs::read(&archive_path)?;
    Ok((store, scope, archive_path, bytes))
}

fn recovery_paths(root: &Path) -> Result<Vec<PathBuf>> {
    Ok(std::fs::read_dir(root)?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().contains(".bak-pre-v2-http-restore-"))
        })
        .collect())
}

fn verify(root: &Path, scope: &StoreScope, staged: &Path, bytes: &[u8], phase: &str) -> Result<()> {
    crate::transport::local::sweep_backup_pending(root);
    assert!(!std::fs::read_dir(root)?
        .any(|e| e.is_ok_and(|v| v.file_name().to_string_lossy().ends_with(".pending"))));
    let store = LocalStore::open_preview(&scope.database)?;
    let committed = matches!(phase, "after-commit" | "after-reopen");
    assert_eq!(
        ids(&store.connection)?,
        if committed {
            vec!["original"]
        } else {
            vec!["newer", "original"]
        }
    );
    assert_eq!(
        store.snapshot_quarantine_id()?.as_deref(),
        committed.then_some("synthetic-interruption")
    );
    assert_eq!(
        store
            .connection
            .prepare("SELECT 1 FROM access_grants")?
            .exists([])?,
        !committed
    );
    assert!(store.bound_to(scope, &scope.owner, "synthetic-offline-destination")?);
    assert!(store.witness_verify()?.intact);
    if !committed {
        let expected: Vec<(String, Vec<u8>)> =
            serde_json::from_slice(&std::fs::read(root.join("before-pending.json"))?)?;
        assert_eq!(pending_manifest(&store.connection)?, expected);
    }
    if committed {
        assert!(store.ensure_snapshot_sync_allowed().is_err());
    }
    let recovery = recovery_paths(root)?;
    assert_eq!(recovery.len(), usize::from(phase != "before-publication"));
    for path in recovery {
        // Native owner-only verification also validates that the recovery was not swept.
        let leaf = path
            .file_name()
            .context("missing recovery leaf")?
            .to_str()
            .context("non UTF8 recovery")?;
        let pin = respire_spawn::owner_credential::MigrationCopy::create(
            root,
            ".backup-export-verification.pending",
        )?;
        pin.source_identity(leaf)?;
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        assert_eq!(ids(&db)?, ["newer", "original"]);
        assert_eq!(
            db.query_row("SELECT token_hash FROM access_grants", [], |r| r
                .get::<_, String>(0))?,
            "synthetic-secret"
        );
        let expected: Vec<(String, Vec<u8>)> =
            serde_json::from_slice(&std::fs::read(root.join("before-pending.json"))?)?;
        assert_eq!(pending_manifest(&db)?, expected);
        assert!(!db
            .prepare("SELECT 1 FROM meta WHERE key='snapshot_sync_quarantine_v1'")?
            .exists([])?);
    }
    assert_eq!(std::fs::read(staged)?, bytes);
    Ok(())
}

#[test]
fn injected_failures_preserve_atomic_restore_and_recovery() -> Result<()> {
    for phase in PHASES {
        let dir = tempfile::tempdir()?;
        let root = root(&dir)?;
        let (store, scope, staged, bytes) = prepare(&root, true)?;
        FAILURE.with(|slot| *slot.borrow_mut() = Some(phase));
        let result = store.restore_preview_from_verified_stage(
            &staged,
            &root,
            &scope.owner,
            "synthetic-interruption",
        );
        FAILURE.with(|slot| *slot.borrow_mut() = None);
        if matches!(phase, "after-commit" | "after-reopen") {
            assert!(result?.post_commit_warning.is_some(), "{phase}");
        } else {
            assert!(result.is_err(), "{phase}");
        }
        drop(store);
        verify(&root, &scope, &staged, &bytes, phase)?;
    }
    Ok(())
}

#[test]
fn abrupt_child() -> Result<()> {
    let Some(root) = std::env::var_os("RSRS_RESTORE_TEST_ROOT") else {
        return Ok(());
    };
    let root = PathBuf::from(root);
    let db = root.join("selected-child/live.db");
    let store = LocalStore::open_preview(&db)?;
    store.restore_preview_from_verified_stage(
        &root.join("portable.db"),
        &root,
        "synthetic-owner",
        "synthetic-interruption",
    )?;
    anyhow::bail!("interruption boundary was not reached")
}

#[test]
fn abrupt_interruption_reopens_atomic_state_and_sweeps_shared_custody() -> Result<()> {
    for phase in PHASES {
        let dir = tempfile::tempdir()?;
        let root = root(&dir)?;
        let (store, scope, staged, bytes) = prepare(&root, true)?;
        drop(store);
        let marker = root.join("boundary.marker");
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--exact", "transport::local::migration_backup::preview_restore::tests::interruptions::abrupt_child", "--nocapture"])
            .env("RSRS_RESTORE_TEST_ROOT", &root).env("RSRS_RESTORE_TEST_PHASE", phase)
            .env("RSRS_RESTORE_TEST_MARKER", &marker)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while !marker.exists() && Instant::now() < deadline {
            if let Some(status) = child.try_wait()? {
                anyhow::bail!("child exited before {phase}: {status}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let reached = marker.exists();
        child.kill()?;
        child.wait()?;
        assert!(reached, "boundary timed out: {phase}");
        let pending: Vec<_> = std::fs::read_dir(&root)?
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".pending"))
            .collect();
        assert!(
            !pending.is_empty(),
            "crash must leave actual scratch evidence: {phase}"
        );
        assert!(pending.iter().all(|e| e
            .file_name()
            .to_string_lossy()
            .starts_with(".backup-export-")));
        verify(&root, &scope, &staged, &bytes, phase)?;
    }
    Ok(())
}

#[test]
fn native_publish_collision_retains_existing_evidence_and_live_state() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = root(&dir)?;
    let (store, scope, staged, bytes) = prepare(&root, true)?;
    COLLISION.with(|slot| slot.set(true));
    let result = store.restore_preview_from_verified_stage(
        &staged,
        &root,
        &scope.owner,
        "synthetic-interruption",
    );
    COLLISION.with(|slot| slot.set(false));
    assert!(result.is_err());
    assert_eq!(ids(&store.connection)?, ["newer", "original"]);
    assert!(store.snapshot_quarantine_id()?.is_none());
    assert_eq!(std::fs::read(&staged)?, bytes);
    let recovery = recovery_paths(&root)?;
    assert_eq!(recovery.len(), 1);
    assert_eq!(
        std::fs::read(&recovery[0])?,
        b"synthetic-existing-recovery-evidence"
    );
    crate::transport::local::sweep_backup_pending(&root);
    assert_eq!(
        std::fs::read(&recovery[0])?,
        b"synthetic-existing-recovery-evidence"
    );
    assert!(!std::fs::read_dir(&root)?
        .any(|e| e.is_ok_and(|v| v.file_name().to_string_lossy().ends_with(".pending"))));
    Ok(())
}
