//! Receipt-owned transaction factors, never an ordinary session unlock source.
//! Unique per-write temp files publish by atomic rename; retirement and sweeping tolerate NotFound.
use anyhow::{Context, Result};
#[cfg(any(feature = "locks", target_os = "linux"))]
use anyhow::ensure;
use crate::host_credentials::{validate_custody_slot, CUSTODY_SLOTS};
#[cfg(target_os = "linux")]
use std::{fs::{self, File, OpenOptions}, io::{Read, Write}, path::{Path, PathBuf},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt}};
#[cfg(all(target_os = "linux", any(feature = "locks", test)))]
use std::{collections::HashSet, time::{Duration, SystemTime}};
#[cfg(target_os = "linux")]
use sha2::{Digest, Sha256};

#[cfg(target_os = "linux")]
const MAX_SLOT_BYTES: u64 = 65536;
#[cfg(all(target_os = "linux", any(feature = "locks", test)))]
const ORPHAN_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SweepReport {
    pub removed: usize,
    pub skipped_entries: usize,
    pub skipped_reason: Option<&'static str>,
}

pub(crate) fn validate_key(key: &str) -> Result<()> {
    let (prefix, account) = key.split_once(':').context("invalid env custody slot key")?;
    validate_custody_slot(account, prefix, CUSTODY_SLOTS, "env custody slot key")
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn ephemeral_read(_key: &str) -> Result<Option<String>> { Err(anyhow::anyhow!("headless env custody is supported only on Linux; use native OS credentials")) }

#[cfg(not(target_os = "linux"))]
pub(crate) fn ephemeral_write(_key: &str, _value: &str) -> Result<()> { Err(anyhow::anyhow!("headless env custody is supported only on Linux; use native OS credentials")) }

#[cfg(not(target_os = "linux"))]
pub(crate) fn ephemeral_remove(_key: &str) -> Result<()> { Err(anyhow::anyhow!("headless env custody is supported only on Linux; use native OS credentials")) }

/// Intentional no-op for doctor --fix and runtime start/stop: non-Linux hosts never create .env-custody.
#[cfg(all(feature = "locks", not(target_os = "linux")))]
pub fn sweep_expired_env_custody(takeover: &crate::lock::LibraryLock) -> Result<SweepReport> {
    let root = crate::config::control_roots()?.0;
    ensure!(takeover.protects(&root.join("runtime/takeover"))?, "env custody sweep requires the takeover lock");
    Ok(SweepReport::default())
}

#[cfg(target_os = "linux")]
fn current_uid() -> Result<u32> { Ok(fs::metadata("/proc/self")?.uid()) }

#[cfg(target_os = "linux")]
fn check_owner_and_mode(uid: u32, expected_uid: u32, mode: u32) -> Result<()> {
    ensure!(mode & 0o077 == 0, "env custody permissions must be owner-only");
    ensure!(uid == expected_uid, "env custody must belong to the current user");
    Ok(())
}

#[cfg(target_os = "linux")]
fn open_directory(directory: &Path) -> Result<Option<File>> {
    let file = match OpenOptions::new().read(true)
        .custom_flags(super::nofollow_nonblock()).open(directory) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("cannot open env custody directory"),
    };
    let meta = file.metadata()?;
    ensure!(meta.is_dir(), "env custody must be a directory");
    check_owner_and_mode(meta.uid(), current_uid()?, meta.mode())?;
    Ok(Some(file))
}

#[cfg(target_os = "linux")]
fn slot_path(key: &str, create: bool) -> Result<PathBuf> {
    validate_key(key)?;
    let directory = crate::config::control_roots()?.0.join("runtime/autostart/.env-custody");
    crate::config::normalize_control_path(&directory)?;
    if create {
        fs::create_dir_all(directory.parent().context("env custody parent missing")?)?;
        match fs::DirBuilder::new().mode(0o700).create(&directory) {
            Ok(()) => {},
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
            Err(error) => return Err(error).context("cannot create env custody directory"),
        }
    }
    drop(open_directory(&directory)?);
    Ok(directory.join(format!("{:x}.slot", Sha256::digest(key.as_bytes()))))
}

#[cfg(target_os = "linux")]
fn open_slot(path: &Path, write: bool) -> Result<Option<File>> {
    let file = match OpenOptions::new().read(true).write(write)
        .custom_flags(super::nofollow_nonblock()).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("cannot open env custody slot"),
    };
    let meta = file.metadata().context("cannot inspect opened env custody slot")?;
    ensure!(meta.is_file(), "env custody slot must be a regular file");
    ensure!(meta.len() <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    check_owner_and_mode(meta.uid(), current_uid()?, meta.mode())?;
    Ok(Some(file))
}

#[cfg(target_os = "linux")]
fn retired_path(path: &Path) -> PathBuf { path.with_extension("retiring") }

#[cfg(target_os = "linux")]
fn erase_slot(path: &Path) -> Result<bool> {
    let Some(mut file) = open_slot(path, true)? else { return Ok(false); };
    let length = file.metadata()?.len();
    let removed = match fs::remove_file(path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).context("cannot remove env custody slot"),
    };
    // Best-effort local cleanup only: no erasure guarantee for CoW filesystems,
    // SSD wear-leveling, or host snapshots/backups.
    file.write_all(&vec![0; length as usize])?;
    file.sync_all()?;
    Ok(removed)
}

#[cfg(all(target_os = "linux", any(feature = "locks", test)))]
fn is_expired(meta: &fs::Metadata, now: SystemTime, ttl: Duration) -> Result<bool> {
    Ok(now.duration_since(meta.modified()?).ok().is_some_and(|age| age >= ttl))
}

#[cfg(target_os = "linux")]
fn retire_slot(path: &Path, retired: &Path) -> Result<bool> {
    match fs::rename(path, retired) {
        Ok(()) => {},
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context("cannot retire env custody slot"),
    }
    erase_slot(retired)
}

#[cfg(all(target_os = "linux", any(feature = "locks", test)))]
fn read_recovery_record(path: &Path) -> Result<Option<serde_json::Value>> {
    let file = match OpenOptions::new().read(true)
        .custom_flags(super::nofollow_nonblock()).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("cannot open env custody recovery record"),
    };
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.len() <= MAX_SLOT_BYTES, "invalid env custody recovery record");
    let mut bytes = Vec::new();
    file.take(MAX_SLOT_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_SLOT_BYTES, "env custody recovery record exceeds maximum size");
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    ensure!(value.is_object(), "env custody recovery record must be an object");
    Ok(Some(value))
}

#[cfg(all(target_os = "linux", any(feature = "locks", test)))]
fn record_owner(name: &str, value: &serde_json::Value) -> Option<Option<String>> {
    let raw_id = value.get("operation_id")?.as_str()?;
    let id = uuid::Uuid::parse_str(raw_id).ok()?;
    if id.get_version_num() != 4 || id.to_string() != raw_id { return None; }
    let account = |value: &serde_json::Value| -> Option<String> {
        let account = value.as_str()?;
        validate_key(&format!("super:{account}")).ok()?;
        Some(account.to_owned())
    };
    match name {
        "offline-keygen.json" => {
            if value.get("schema")?.as_u64()? != 1 { return None; }
            let stage = value.get("stage")?.as_str()?;
            if !matches!(stage, "prepared" | "sent" | "committed" | "starting" | "verified"
                | "finished" | "handed_off" | "rolled_back" | "rollback_starting"
                | "rollback_finished" | "rollback_handed_off") { return None; }
            match value.get("material") {
                None | Some(serde_json::Value::Null) if stage == "prepared" => Some(None),
                Some(material) if material.is_object() => Some(Some(account(material.get("keyring_account")?)?)),
                _ => None,
            }
        }
        "key-control.json" => {
            if value.get("schema_version")?.as_u64()? != 1 { return None; }
            value.get("sent")?.as_bool()?;
            if let Some(rolled_back) = value.get("rolled_back") { rolled_back.as_bool()?; }
            match value.get("candidate") {
                None | Some(serde_json::Value::Null) => Some(None),
                Some(candidate) if candidate.is_object() => Some(Some(account(candidate.get("keyring_account")?)?)),
                _ => None,
            }
        }
        "space-write.json" => {
            if value.get("schema_version")?.as_u64()? != 1 { return None; }
            match value.get("credential_backend") {
                None | Some(serde_json::Value::Null) => {},
                Some(backend) if super::is_supported_auth_backend(backend.as_str()?) => {},
                _ => return None,
            }
            Some(Some(format!("login-{}", id.simple())))
        }
        _ if name.ends_with(".registration.json") => {
            if name != format!("{raw_id}.registration.json") { return None; }
            Some(Some(account(value.get("candidate")?.as_object()?.get("keyring_account")?)?))
        }
        _ if name.starts_with("account-login-") && name.ends_with(".json") => {
            let owner = account(value.get("account")?)?;
            let retired = value.get("retired")?.as_bool()?;
            let slots_removed = value.get("slots_removed")?.as_bool()?;
            if !retired { Some(Some(owner)) } else if slots_removed { Some(None) } else { None }
        }
        _ => None,
    }
}

#[cfg(all(target_os = "linux", any(feature = "locks", test)))]
fn active_owned_slots(autostart_dir: &Path) -> Result<Option<HashSet<String>>> {
    let mut records: Vec<_> = ["offline-keygen.json", "key-control.json", "space-write.json"]
        .into_iter().map(|name| autostart_dir.join(name)).collect();
    let entries = match fs::read_dir(autostart_dir) {
        Ok(entries) => entries, Err(_) => return Ok(None),
    };
    for entry in entries {
        let Ok(entry) = entry else { return Ok(None); };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("account-login-") && name.ends_with(".json") { records.push(entry.path()); }
    }
    let results = autostart_dir.join("account-results");
    match OpenOptions::new().read(true).custom_flags(super::nofollow_nonblock()).open(&results) {
        Ok(directory) => {
            if !directory.metadata().is_ok_and(|meta| meta.is_dir()) { return Ok(None); }
            let Ok(entries) = fs::read_dir(&results) else { return Ok(None); };
            for entry in entries {
                let Ok(entry) = entry else { return Ok(None); };
                if entry.file_name().to_string_lossy().ends_with(".registration.json") { records.push(entry.path()); }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(_) => return Ok(None),
    }
    let mut owned = HashSet::new();
    for path in records {
        let value = match read_recovery_record(&path) {
            Ok(Some(value)) => value, Ok(None) => continue, Err(_) => return Ok(None),
        };
        let Some(account) = path.file_name().and_then(|name| name.to_str())
            .and_then(|name| record_owner(name, &value)) else { return Ok(None); };
        if let Some(account) = account {
            for prefix in CUSTODY_SLOTS {
                owned.insert(format!("{:x}.slot", Sha256::digest(format!("{prefix}:{account}").as_bytes())));
            }
        }
    }
    Ok(Some(owned))
}

#[cfg(all(target_os = "linux", any(feature = "locks", test)))]
#[derive(Debug, PartialEq, Eq)]
enum RetireOutcome {
    Removed,
    Preserved,
    UnverifiableJournals,
}

#[cfg(all(target_os = "linux", any(feature = "locks", test)))]
fn retire_if_unowned_expired(autostart_dir: &Path, path: &Path, name: &str,
    expected_dev: u64, expected_ino: u64, now: SystemTime) -> Result<RetireOutcome> {
    let Some(owned) = active_owned_slots(autostart_dir)? else {
        return Ok(RetireOutcome::UnverifiableJournals);
    };
    if owned.contains(name) { return Ok(RetireOutcome::Preserved); }
    let Some(file) = open_slot(path, true)? else { return Ok(RetireOutcome::Preserved); };
    let meta = file.metadata()?;
    if (meta.dev(), meta.ino()) != (expected_dev, expected_ino) || !is_expired(&meta, now, ORPHAN_TTL)? {
        return Ok(RetireOutcome::Preserved);
    }
    drop(file);
    // Use a fresh retirement path so a malformed sibling cannot block or be replaced by this slot.
    let retired = path.with_file_name(format!("{}.retiring", uuid::Uuid::new_v4()));
    if retire_slot(path, &retired)? { Ok(RetireOutcome::Removed) } else { Ok(RetireOutcome::Preserved) }
}

#[cfg(all(target_os = "linux", any(feature = "locks", test)))]
fn sweep_expired_in(directory: &Path, now: SystemTime) -> Result<SweepReport> {
    let Some(_directory) = open_directory(directory)? else { return Ok(SweepReport::default()); };
    let autostart_dir = directory.parent().context("env custody parent missing")?;
    let mut report = SweepReport::default();
    for entry in fs::read_dir(directory)? {
        let Ok(entry) = entry else {
            report.skipped_entries += 1;
            continue;
        };
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let outcome = (|| -> Result<RetireOutcome> {
            let from_erased = |removed| {
                if removed { RetireOutcome::Removed } else { RetireOutcome::Preserved }
            };
            if name.ends_with(".retiring") {
                return erase_slot(&path).map(from_erased);
            }
            let temporary = name.starts_with(".tmp-");
            if !temporary && !name.ends_with(".slot") {
                return Ok(RetireOutcome::Preserved);
            }
            let Some(file) = open_slot(&path, false)? else { return Ok(RetireOutcome::Preserved); };
            let meta = file.metadata()?;
            drop(file);
            if !is_expired(&meta, now, ORPHAN_TTL)? {
                return Ok(RetireOutcome::Preserved);
            }
            if temporary {
                erase_slot(&path).map(from_erased)
            } else {
                retire_if_unowned_expired(autostart_dir, &path, &name, meta.dev(), meta.ino(), now)
            }
        })();
        match outcome {
            Ok(RetireOutcome::Removed) => report.removed += 1,
            Ok(RetireOutcome::Preserved) => {}
            Ok(RetireOutcome::UnverifiableJournals) => {
                report.skipped_reason = Some("unverifiable recovery journal; slots preserved");
            }
            Err(_) => report.skipped_entries += 1,
        }
    }
    Ok(report)
}

#[cfg(all(feature = "locks", target_os = "linux"))]
pub fn sweep_expired_env_custody(takeover: &crate::lock::LibraryLock) -> Result<SweepReport> {
    let root = crate::config::control_roots()?.0;
    ensure!(takeover.protects(&root.join("runtime/takeover"))?, "env custody sweep requires the takeover lock");
    let directory = root.join("runtime/autostart/.env-custody");
    crate::config::normalize_control_path(&directory)?;
    sweep_expired_in(&directory, SystemTime::now())
}

#[cfg(target_os = "linux")]
pub(crate) fn ephemeral_read(key: &str) -> Result<Option<String>> {
    let path = slot_path(key, false)?;
    erase_slot(&retired_path(&path))?;
    let Some(file) = open_slot(&path, false)? else { return Ok(None); };
    let mut bytes = Vec::new();
    file.take(MAX_SLOT_BYTES + 1).read_to_end(&mut bytes).context("cannot read env custody slot")?;
    ensure!(bytes.len() as u64 <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    ensure!(!bytes.contains(&0), "env custody slot contains NUL byte");
    Ok(Some(String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("env custody slot is not valid UTF-8"))?))
}

#[cfg(target_os = "linux")]
pub(crate) fn ephemeral_write(key: &str, value: &str) -> Result<()> {
    ensure!(value.len() as u64 <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    ensure!(!value.as_bytes().contains(&0), "env custody slot contains NUL byte");
    let path = slot_path(key, true)?;
    let parent = path.parent().context("env custody directory missing")?;
    erase_slot(&retired_path(&path))?;
    // Inspect an existing destination before replacement, including its privacy and type.
    drop(open_slot(&path, false)?);
    let temporary = path.with_file_name(format!(".tmp-{}", uuid::Uuid::new_v4()));
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600)
        .custom_flags(super::nofollow_nonblock()).open(&temporary)
        .context("cannot create env custody temporary slot")?;
    let result = (|| -> Result<()> {
        let meta = file.metadata()?;
        ensure!(meta.is_file() && meta.len() <= MAX_SLOT_BYTES, "invalid env custody temporary slot");
        check_owner_and_mode(meta.uid(), current_uid()?, meta.mode())?;
        file.write_all(value.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, &path).context("cannot publish env custody slot")?;
        if let Some(dir) = open_directory(parent)? { dir.sync_all()?; }
        Ok(())
    })();
    if result.is_err() {
        erase_slot(&temporary).context("cannot clean failed env custody temporary slot")?;
    }
    result
}

#[cfg(target_os = "linux")]
pub(crate) fn ephemeral_remove(key: &str) -> Result<()> {
    let path = slot_path(key, false)?;
    let retired = retired_path(&path);
    erase_slot(&retired)?;
    if open_slot(&path, false)?.is_some() { retire_slot(&path, &retired)?; }
    Ok(())
}

#[cfg(test)]
mod tests;
