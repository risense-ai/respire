use super::{schema_version, witness, Connection, LocalStore, OpenFlags, Result};
use anyhow::{ensure, Context};
use respire_protocol::{Kind, PayloadV2};
use rusqlite::{params, Transaction, TransactionBehavior};
use std::path::Path;

#[cfg(test)]
#[path = "migration_v2_tests.rs"]
mod tests;

const PENDING: &str = "ciphertext <> '' AND source_token = '' AND purged = 0";

impl LocalStore {
    pub fn has_unmigrated_ciphertext(&self) -> Result<bool> {
        Ok(self.connection.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM memories WHERE {PENDING})"),
            [],
            |row| row.get(0),
        )?)
    }

    pub fn migrate_legacy_ciphertext(&self, keys: &crate::SessionKeys) -> Result<usize> {
        if !self.has_unmigrated_ciphertext()? {
            return Ok(0);
        }
        require_vault(keys)?;
        let file: String = self.connection.query_row(
            "SELECT file FROM pragma_database_list WHERE name='main'",
            [],
            |row| row.get(0),
        )?;
        if !file.is_empty() && Path::new(&file).try_exists()? {
            backup_if_missing(Path::new(&file))?;
        }
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        let count = backfill(&tx, keys)?;
        quick_check(&tx)?;
        tx.commit()?;
        Ok(count)
    }
}

fn require_vault(keys: &crate::SessionKeys) -> Result<()> {
    ensure!(
        keys.has_vault(),
        "legacy encrypted library requires credentials to unlock and upgrade"
    );
    Ok(())
}

fn backup_if_missing(path: &Path) -> Result<()> {
    let parent = path.parent().context("missing database parent")?;
    let leaf = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("expected portable database filename")?;
    let prefix = format!("{leaf}.bak-pre-v2-");
    for entry in std::fs::read_dir(parent)? {
        if entry?.file_name().to_string_lossy().starts_with(&prefix) {
            return Ok(());
        }
    }
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        let suffix = format!(
            "{}-{}",
            chrono::Utc::now().format("%Y%m%dT%H%M%S"),
            uuid::Uuid::new_v4().simple()
        );
        super::migration_backup::publish_before_ddl(path, schema_version::CURRENT, &suffix)?;
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    anyhow::bail!("no private backup support on this platform")
}

fn quick_check(db: &Connection) -> Result<()> {
    let checks = db
        .prepare("PRAGMA quick_check")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(checks == ["ok"], "upgraded local memory database failed SQLite quick_check");
    Ok(())
}

// The caller owns the immediate transaction. Decode every row before any write.
fn backfill(tx: &Transaction<'_>, keys: &crate::SessionKeys) -> Result<usize> {
    let encrypted = tx
        .prepare(&format!("SELECT id,ciphertext,nonce FROM memories WHERE {PENDING} ORDER BY id"))?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if encrypted.is_empty() {
        return Ok(0);
    }
    require_vault(keys)?;
    let mut decoded = Vec::with_capacity(encrypted.len());
    for (id, ciphertext, nonce) in encrypted {
        let payload: PayloadV2 = serde_json::from_str(&keys.decrypt_content(&ciphertext, &nonce)?)
            .context("legacy payload parse failed")?;
        payload.metadata.validate()?;
        let normalized = payload.kind.trim().to_lowercase();
        let wire = if payload.metadata.memory_contract == 0 { &normalized } else { &payload.kind };
        ensure!(Kind::try_from_str(wire).is_some(), "unsupported_metadata: unknown memory kind");
        decoded.push((id, payload));
    }
    // These two triggers treat hydration as an edit. Preserve their exact DDL;
    // transactional suspension keeps artifacts and the attested history intact.
    let mut triggers = Vec::new();
    for name in ["memory_revision_update", "witness_source_update_v1"] {
        let sql: String = tx.query_row(
            "SELECT sql FROM sqlite_schema WHERE type='trigger' AND name=?1",
            [name],
            |row| row.get(0),
        )?;
        triggers.push(sql);
        tx.execute_batch(&format!("DROP TRIGGER {name}"))?;
    }
    if decoded.iter().any(|(_, payload)| payload.metadata.memory_contract != 0) {
        tx.execute(
            "INSERT INTO meta(key,value) VALUES('memory_metadata_v1_enabled','1')
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [],
        )?;
    }
    for (id, p) in &decoded {
        let m = &p.metadata;
        tx.execute(
            "UPDATE memories SET content=?2,content_head=?3,kind=?4,tags=?5,title=?6,
             project=?7,computer=?8,parent_id=?9,created_at=?10,importance=?11,
             device=?12,modified_by=?13,emotion=?14,supersedes=?15,superseded_by=?16,
             see_also=?17,extra_fields=?18,author=?19,memory_contract=?20,summary=?21,
             source_refs=?22,valid_until=?23,review_at=?24,artifact=?25,verification=?26,
             source_token=ciphertext WHERE id=?1",
            params![
                id,
                p.content,
                p.content.chars().take(500).collect::<String>(),
                p.kind,
                p.tags,
                p.title,
                p.project,
                p.computer,
                p.parent_id,
                p.created_at,
                p.importance,
                p.device,
                p.modified_by,
                p.emotion,
                p.supersedes,
                p.superseded_by,
                serde_json::to_string(&p.see_also)?,
                serde_json::to_string(&p.unknown_fields)?,
                p.user,
                m.memory_contract,
                m.summary,
                serde_json::to_string(&m.source_refs)?,
                m.valid_until,
                m.review_at,
                m.artifact.as_ref().map(serde_json::to_string).transpose()?,
                m.verification.as_ref().map(serde_json::to_string).transpose()?
            ],
        )?;
    }
    for sql in triggers {
        tx.execute_batch(&sql)?;
    }
    Ok(decoded.len())
}

/// Upgrade an authenticated, schema-normalized detached copy without backup sidecars.
pub fn upgrade_verified_restore_stage(path: &Path, keys: &crate::SessionKeys) -> Result<()> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    schema_version::require_supported(&db)?;
    witness::register_witness_functions(&db)?;
    quick_check(&db)?;
    // SQLite cannot switch a WAL database to DELETE inside a transaction.
    let mode: String = db.query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))?;
    ensure!(mode.eq_ignore_ascii_case("delete"), "restore stage is not standalone");
    let tx = Transaction::new_unchecked(&db, TransactionBehavior::Immediate)?;
    backfill(&tx, keys)?;
    tx.pragma_update(None, "user_version", schema_version::CURRENT)?;
    quick_check(&tx)?;
    tx.commit()?;
    Ok(())
}
