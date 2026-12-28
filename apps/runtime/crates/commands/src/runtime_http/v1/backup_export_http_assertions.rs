#![cfg(test)]

use anyhow::{ensure, Result};
use respire_app::service;
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) fn confirmation_failure(error: ureq::Error) -> anyhow::Error {
    match error {
        ureq::Error::Status(status, response) => anyhow::anyhow!(
            "synthetic backup confirmation returned {status}: {}",
            response
                .into_string()
                .unwrap_or_else(|_| "unreadable problem response".into())
        ),
        other => other.into(),
    }
}

pub(super) fn recovery_evidence(root: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut evidence = Vec::new();
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains(".bak-pre-v2-")
        {
            evidence.push((path.clone(), Sha256::digest(fs::read(path)?).to_vec()));
        }
    }
    ensure!(
        !evidence.is_empty(),
        "missing original migration recovery evidence"
    );
    Ok(evidence)
}

pub(super) fn seed_grant(root: &Path, id: &str) -> Result<()> {
    Connection::open(service::database_path(root)?)?.execute(
        "INSERT INTO access_grants VALUES('http-grant','private',?1,'synthetic-http-grant','today',0)", [id],
    )?;
    Ok(())
}

pub(super) fn seed_legacy_tombstone(root: &Path, urk: [u8; 32]) -> Result<()> {
    let store = respire_app::transport::local::LocalStore::open(&root.join("onememory.db"))?;
    let keys = respire_app::SessionKeys::from_urk(urk)?;
    let stamp = chrono::Utc::now().to_rfc3339();
    let record = respire_protocol::LocalRecord {
        id: "legacy-evidence".into(),
        user: "backup-fixture".into(),
        updated_at: stamp.clone(),
        deleted: true,
        payload: serde_json::from_value(serde_json::json!({
            "title":"original", "kind":"context", "tags":"", "content":"original encrypted recovery body",
            "user":"backup-fixture", "updated_at":stamp,
            "created_at":stamp, "computer":"", "project":""
        }))?,
    };
    ensure!(
        store.put_inner(
            &respire_app::MemoryEngine::seal_record(&keys, record)?,
            false
        )?,
        "legacy fixture was not inserted"
    );
    Ok(())
}

pub(super) fn portable(db: &Connection) -> Result<()> {
    ensure!(
        !db.prepare("SELECT 1 FROM access_grants")?.exists([])?,
        "portable grants leaked"
    );
    Ok(())
}

pub(super) fn restored(root: &Path, space: &str, originals: &[(PathBuf, Vec<u8>)]) -> Result<()> {
    for (original, digest) in originals {
        ensure!(
            Sha256::digest(fs::read(original)?).as_slice() == digest,
            "original recovery evidence changed"
        );
        let tuple = |path: &Path| -> Result<(String, String)> {
            Ok(
                Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?.query_row(
                    "SELECT ciphertext,nonce FROM memories WHERE id='legacy-evidence'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?,
            )
        };
        ensure!(
            tuple(original)? == tuple(&service::database_path(root)?)?,
            "legacy recovery tuple changed"
        );
    }
    for directory in [
        root.to_path_buf(),
        root.join(".respire-local-spaces-v1").join(space),
    ] {
        let db = Connection::open_with_flags(
            service::database_path(&directory)?,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        portable(&db)?;
        ensure!(
            db.prepare("SELECT 1 FROM meta WHERE key='snapshot_sync_quarantine_v1'")?
                .exists([])?,
            "restored work can upload"
        );
        ensure!(
            !db.prepare("SELECT 1 FROM sqlite_schema WHERE name='snapshot_key_check'")?
                .exists([])?,
            "archive challenge installed live"
        );
        let entries = fs::read_dir(&directory)?.collect::<std::io::Result<Vec<_>>>()?;
        let recovery = entries
            .into_iter()
            .map(|entry| entry.path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .contains(".bak-pre-v2-http-restore-")
            })
            .ok_or_else(|| anyhow::anyhow!("pre-restore evidence missing"))?;
        let private = Connection::open_with_flags(recovery, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if directory == root {
            ensure!(
                private
                    .prepare("SELECT 1 FROM access_grants WHERE token_hash='synthetic-http-grant'")?
                    .exists([])?,
                "private grant evidence lost"
            );
            ensure!(private.prepare("SELECT 1 FROM memory_entries WHERE content='post-export parent memory to discard'")?.exists([])?, "newer work lost");
        }
    }
    Ok(())
}
