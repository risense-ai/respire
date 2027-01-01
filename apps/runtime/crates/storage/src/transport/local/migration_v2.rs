use super::{schema_version, witness, Connection, LocalStore, OpenFlags, Result};
use anyhow::{ensure, Context};
use respire_protocol::{Kind, PayloadV2};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use std::path::Path;

#[cfg(test)]
#[path = "migration_v2_tests.rs"]
mod tests;

const SCRUB: &str = "(source_token <> '' OR purged <> 0) AND
    (ciphertext <> '' OR nonce <> '' OR embedding_enc <> '' OR embedding IS NOT NULL
     OR length(source_token) > 67 OR (source_token <> '' AND substr(source_token, 1, 3) <> 'v2:'))";
const PRUNE: &str = "(a.model <> ?1 AND a.model <> ?2) OR m.id IS NULL
    OR m.deleted <> 0 OR m.purged <> 0
    OR (a.model = ?1 AND COALESCE(NULLIF(m.source_token, ''), m.ciphertext) <> a.source)";
const UPDATE_TRIGGERS: &[&str] = &["memory_revision_update", "witness_source_update_v1",
    "sync_capture_update", "retrieval_memory_update", "retrieval_artifact_update"];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CompactionStats {
    pub scrubbed_memories: usize,
    pub pruned_artifacts: usize,
    pub vacuumed: bool,
}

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

impl LocalStore {
    /// Scrub redundant local bytes and retired derived artifacts without editing sync history.
    pub fn compact_plaintext_storage(&self) -> Result<CompactionStats> {
        let active_gen = self.active_generation_key()?;
        let keep_second = self.pending_selection()?.map(|s| s.generation)
            .unwrap_or_else(|| active_gen.clone());
        let needs_scrub: bool = self.connection.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM memories WHERE {SCRUB})"), [], |r| r.get(0))?;
        let needs_prune: bool = self.connection.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM core_artifacts a LEFT JOIN memories m
                ON m.id=a.memory_id WHERE {PRUNE})"),
            params![active_gen, keep_second], |r| r.get(0))?;
        let vacuum_pending = self.meta_get("plaintext_compaction_vacuum_pending")?.as_deref() == Some("1");
        let mut stats = CompactionStats::default();
        if !needs_scrub && !needs_prune && !vacuum_pending { return Ok(stats); }
        if needs_scrub || needs_prune {
            if let Some(path) = self.database_path() {
                if path.try_exists()? { backup_if_missing(&path)?; }
            }
            let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
            let mut triggers = suspend_triggers(&tx, UPDATE_TRIGGERS)?;
            triggers.extend(suspend_triggers(&tx, &["retrieval_artifact_delete"])?);
            let has_outbox = has_sync_outbox(&tx)?;
            let sources = tx.prepare(&format!("SELECT id,source_token,ciphertext,nonce FROM memories WHERE {SCRUB}"))?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (id, old, ciphertext, nonce) in sources {
                let token = crate::compact_source_token(&old);
                stats.scrubbed_memories += tx.execute(
                    "UPDATE memories SET ciphertext='',nonce='',embedding_enc='',embedding=NULL,
                        source_token=?1 WHERE id=?2", params![token, id])?;
                let nonce = (!nonce.is_empty()).then_some(nonce.as_str());
                if token != old || old == ciphertext {
                    remap_source(&tx, &id, &old, nonce, &token, has_outbox)?;
                }
                if !ciphertext.is_empty() && ciphertext != old {
                    remap_source(&tx, &id, &ciphertext, nonce, &token, has_outbox)?;
                }
            }
            stats.pruned_artifacts = tx.execute(&format!(
                "DELETE FROM core_artifacts WHERE rowid IN (SELECT a.rowid FROM core_artifacts a
                 LEFT JOIN memories m ON m.id=a.memory_id WHERE {PRUNE})"),
                params![active_gen, keep_second])?;
            for sql in triggers { tx.execute_batch(&sql)?; }
            if stats.scrubbed_memories > 0 || stats.pruned_artifacts > 0 {
                self.meta_set("plaintext_compaction_vacuum_pending", "1")?;
            }
            quick_check(&tx)?;
            tx.commit()?;
        }
        if self.connection.is_autocommit()
            && self.meta_get("plaintext_compaction_vacuum_pending")?.as_deref() == Some("1") {
            self.connection.busy_timeout(std::time::Duration::from_millis(250))?;
            let mut vacuumed = false;
            let compact = (|| -> rusqlite::Result<bool> {
                let busy: i64 = self.connection.query_row(
                    "PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
                if busy != 0 { return Ok(false); }
                let free: i64 = self.connection.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
                let page_size: i64 = self.connection.query_row("PRAGMA page_size", [], |r| r.get(0))?;
                if free * page_size >= 256 * 1024 {
                    self.connection.execute_batch("VACUUM")?;
                    vacuumed = true;
                }
                let busy: i64 = self.connection.query_row(
                    "PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
                Ok(busy == 0)
            })();
            self.connection.busy_timeout(std::time::Duration::from_secs(30))?;
            stats.vacuumed = vacuumed;
            match compact {
                Ok(true) => self.meta_set("plaintext_compaction_vacuum_pending", "0")?,
                Ok(false) => {},
                Err(rusqlite::Error::SqliteFailure(error, _)) if matches!(error.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                    | rusqlite::ErrorCode::DiskFull | rusqlite::ErrorCode::SystemIoFailure) => {},
                Err(error) => return Err(error.into()),
            }
        }
        Ok(stats)
    }
}

fn suspend_triggers(tx: &Transaction<'_>, names: &[&str]) -> Result<Vec<String>> {
    let mut suspended = Vec::new();
    for name in names {
        let sql: Option<String> = tx.query_row(
            "SELECT sql FROM sqlite_schema WHERE type='trigger' AND name=?1", [name], |r| r.get(0))
            .optional()?;
        if let Some(sql) = sql {
            tx.execute_batch(&format!("DROP TRIGGER {name}"))?;
            suspended.push(sql);
        }
    }
    Ok(suspended)
}

fn has_sync_outbox(db: &Connection) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
        AND name='sync_outbox')", [], |r| r.get(0))?)
}

fn remap_source(db: &Connection, id: &str, old: &str, nonce: Option<&str>, token: &str, has_outbox: bool) -> Result<()> {
    db.execute("UPDATE core_artifacts SET source=?1 WHERE memory_id=?2 AND source=?3",
        params![token, id, old])?;
    if has_outbox {
        db.execute("UPDATE sync_outbox SET source_token=?1 WHERE id=?2 AND (source_token=?3
                OR (source_token='' AND ciphertext=?3 AND (?4 IS NULL OR nonce=?4)))",
            params![token, id, old, nonce])?;
    }
    Ok(())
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
        decoded.push((id, ciphertext, nonce, payload));
    }
    // Preserve the exact DDL; rollback also restores triggers on any failure.
    let triggers = suspend_triggers(tx, UPDATE_TRIGGERS)?;
    let has_outbox = has_sync_outbox(tx)?;
    if decoded.iter().any(|(_, _, _, payload)| payload.metadata.memory_contract != 0) {
        tx.execute(
            "INSERT INTO meta(key,value) VALUES('memory_metadata_v1_enabled','1')
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [],
        )?;
    }
    for (id, old_ciphertext, nonce, p) in &decoded {
        let token = crate::compact_source_token(old_ciphertext);
        let m = &p.metadata;
        tx.execute(
            "UPDATE memories SET content=?2,content_head=?3,kind=?4,tags=?5,title=?6,
             project=?7,computer=?8,parent_id=?9,created_at=?10,importance=?11,
             device=?12,modified_by=?13,emotion=?14,supersedes=?15,superseded_by=?16,
             see_also=?17,extra_fields=?18,author=?19,memory_contract=?20,summary=?21,
             source_refs=?22,valid_until=?23,review_at=?24,artifact=?25,verification=?26,
             source_token=?27,ciphertext='',nonce='',embedding_enc='',embedding=NULL WHERE id=?1",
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
                m.verification.as_ref().map(serde_json::to_string).transpose()?,
                token
            ],
        )?;
        remap_source(tx, id, old_ciphertext, Some(nonce), &token, has_outbox)?;
    }
    for sql in triggers {
        tx.execute_batch(&sql)?;
    }
    tx.execute("INSERT INTO meta(key,value) VALUES('plaintext_compaction_vacuum_pending','1')
        ON CONFLICT(key) DO UPDATE SET value=excluded.value", [])?;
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
