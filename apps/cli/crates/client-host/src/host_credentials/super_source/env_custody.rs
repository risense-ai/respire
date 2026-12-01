//! Receipt-owned transaction factors, never an ordinary session unlock source.
//! Unique per-write temp files publish by atomic rename; retirement and sweeping tolerate NotFound.
use anyhow::{ensure, Context, Result};
#[cfg(target_os = "linux")]
use std::{collections::HashSet, fs::{self, File, OpenOptions}, io::{Read, Write}, path::{Path, PathBuf},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt}, time::{Duration, SystemTime}};
#[cfg(target_os = "linux")]
use sha2::{Digest, Sha256};

#[cfg(target_os = "linux")]
const MAX_SLOT_BYTES: u64 = 65536;
#[cfg(target_os = "linux")]
const ORPHAN_TTL: Duration = Duration::from_secs(60);

pub(crate) fn validate_key(key: &str) -> Result<()> {
    let (prefix, account) = key.split_once(':').context("invalid env custody slot key")?;
    ensure!(matches!(prefix, "super" | "pass" | "login-control" | "key-control" | "legacy-secret")
        && account.starts_with("login-") && account.len() <= 128
        && account.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "invalid env custody slot key");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn ephemeral_read(_key: &str) -> Result<Option<String>> { Err(anyhow::anyhow!("headless env custody is supported only on Linux; use native OS credentials")) }

#[cfg(not(target_os = "linux"))]
pub(crate) fn ephemeral_write(_key: &str, _value: &str) -> Result<()> { Err(anyhow::anyhow!("headless env custody is supported only on Linux; use native OS credentials")) }

#[cfg(not(target_os = "linux"))]
pub(crate) fn ephemeral_remove(_key: &str) -> Result<()> { Err(anyhow::anyhow!("headless env custody is supported only on Linux; use native OS credentials")) }

/// Intentional no-op for doctor --fix and runtime start/stop: non-Linux hosts never create .env-custody.
#[cfg(all(feature = "locks", not(target_os = "linux")))]
pub fn sweep_expired_env_custody(takeover: &crate::lock::LibraryLock) -> Result<usize> {
    let root = crate::config::control_roots()?.0;
    ensure!(takeover.protects(&root.join("runtime/takeover"))?, "env custody sweep requires the takeover lock");
    Ok(0)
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
fn erase_slot(path: &Path) -> Result<()> {
    let Some(mut file) = open_slot(path, true)? else { return Ok(()); };
    let length = file.metadata()?.len();
    match fs::remove_file(path) {
        Ok(()) => {},
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => return Err(error).context("cannot remove env custody slot"),
    }
    // Best-effort local cleanup only: no erasure guarantee for CoW filesystems,
    // SSD wear-leveling, or host snapshots/backups.
    file.write_all(&vec![0; length as usize])?;
    file.sync_all()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn is_expired(meta: &fs::Metadata, now: SystemTime, ttl: Duration) -> Result<bool> {
    Ok(now.duration_since(meta.modified()?).ok().is_some_and(|age| age >= ttl))
}

#[cfg(target_os = "linux")]
fn retire_slot(path: &Path) -> Result<()> {
    let retired = retired_path(path);
    match fs::rename(path, &retired) {
        Ok(()) => {},
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context("cannot retire env custody slot"),
    }
    erase_slot(&retired)
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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
            for prefix in ["super", "pass", "login-control", "key-control", "legacy-secret"] {
                owned.insert(format!("{:x}.slot", Sha256::digest(format!("{prefix}:{account}").as_bytes())));
            }
        }
    }
    Ok(Some(owned))
}

#[cfg(target_os = "linux")]
fn retire_if_unowned_expired(autostart_dir: &Path, path: &Path, name: &str,
    expected_dev: u64, expected_ino: u64, now: SystemTime) -> Result<bool> {
    let Some(owned) = active_owned_slots(autostart_dir)? else { return Ok(false); };
    if owned.contains(name) { return Ok(false); }
    let Some(file) = open_slot(path, false)? else { return Ok(false); };
    let meta = file.metadata()?;
    if (meta.dev(), meta.ino()) != (expected_dev, expected_ino) || !is_expired(&meta, now, ORPHAN_TTL)? {
        return Ok(false);
    }
    drop(file);
    retire_slot(path)?;
    Ok(true)
}

#[cfg(target_os = "linux")]
fn sweep_expired_in(directory: &Path, now: SystemTime) -> Result<usize> {
    let Some(_directory) = open_directory(directory)? else { return Ok(0); };
    let autostart_dir = directory.parent().context("env custody parent missing")?;
    let mut removed = 0;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".retiring") {
            erase_slot(&path)?;
            removed += 1;
        } else if name.starts_with(".tmp-") || name.ends_with(".slot") {
            let Some(file) = open_slot(&path, false)? else { continue; };
            let meta = file.metadata()?;
            let expired = is_expired(&meta, now, ORPHAN_TTL)?;
            drop(file);
            if expired {
                if name.starts_with(".tmp-") {
                    erase_slot(&path)?;
                    removed += 1;
                } else if retire_if_unowned_expired(autostart_dir, &path, &name, meta.dev(), meta.ino(), now)? {
                    removed += 1;
                }
            }
        }
    }
    Ok(removed)
}

#[cfg(all(feature = "locks", target_os = "linux"))]
pub fn sweep_expired_env_custody(takeover: &crate::lock::LibraryLock) -> Result<usize> {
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
    if open_slot(&path, false)?.is_some() { retire_slot(&path)?; }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::env::test_support::{EnvRestore, ENV_LOCK};
    use std::os::unix::fs::{symlink, PermissionsExt};
    #[test]
    fn interrupted_temporary_slot_is_erased_and_redirects_are_rejected() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let root = tempfile::tempdir()?; let root = root.path().canonicalize()?;
        let _root = EnvRestore::set("RSRS_DATA_DIR", Some(root.to_str().context("UTF-8 path")?));
        let key = "super:login-interrupted";
        ephemeral_write(key, "original-secret")?;
        let slot = slot_path(key, false)?;
        let temporary = slot.with_file_name(format!(".tmp-{}", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&temporary)?;
        file.write_all(b"interrupted-secret")?; file.sync_all()?;
        assert_eq!(ephemeral_read(key)?.as_deref(), Some("original-secret"));
        assert!(temporary.try_exists()?);
        file.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - ORPHAN_TTL - Duration::from_secs(1)))?;
        assert_eq!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?, 1);
        assert!(!temporary.try_exists()?);
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        assert_eq!(bytes, vec![0; b"interrupted-secret".len()]);
        drop(file); let retired = retired_path(&slot);
        fs::rename(&slot, &retired)?;
        let mut interrupted = OpenOptions::new().write(true).open(&retired)?;
        interrupted.write_all(&vec![0; interrupted.metadata()?.len() as usize])?;
        interrupted.sync_all()?; drop(interrupted);
        assert!(ephemeral_read(key)?.is_none());
        assert!(!retired.try_exists()?);
        assert!(ephemeral_write(key, "invalid\0secret").is_err());
        ephemeral_write(key, "original-secret")?;
        fs::write(&slot, b"invalid\0secret")?;
        assert!(ephemeral_read(key).unwrap_err().to_string().contains("NUL byte"));
        ephemeral_remove(key)?;
        assert!(!slot.try_exists()?);
        let uid = current_uid()?;
        assert!(check_owner_and_mode(uid.wrapping_add(1), uid, 0o600).is_err());
        fs::write(&temporary, b"not-private")?;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o644))?;
        assert!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now()).is_err());
        assert!(ephemeral_read(key)?.is_none());
        fs::remove_file(&temporary)?;
        let target = root.join("target");
        fs::write(&target, b"untouched-secret")?;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600))?;
        symlink(&target, &slot)?;
        assert!(ephemeral_read(key).is_err());
        assert!(ephemeral_write(key, "replacement").is_err());
        assert!(ephemeral_remove(key).is_err());
        assert_eq!(fs::read(&target)?, b"untouched-secret");
        fs::remove_file(&slot)?;
        let directory = slot.parent().context("slot directory")?;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o755))?;
        assert!(ephemeral_read(key).is_err());
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
        fs::remove_dir(directory)?;
        symlink(&root, directory)?;
        assert!(ephemeral_read(key).is_err());
        Ok(())
    }
    #[test]
    fn abandoned_interrupted_custody_is_swept_without_resuming() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let root = tempfile::tempdir()?; let root = root.path().canonicalize()?;
        let _root = EnvRestore::set("RSRS_DATA_DIR", Some(root.to_str().context("UTF-8 path")?));
        let abandoned = "super:login-abandoned";
        ephemeral_write(abandoned, "abandoned-secret")?;
        let slot = slot_path(abandoned, false)?;
        let temporary = slot.with_file_name(format!(".tmp-{}", uuid::Uuid::new_v4()));
        let retired = retired_path(&slot);
        let active = "super:login-active";
        ephemeral_write(active, "active-secret")?;
        let active_slot = slot_path(active, false)?;
        let record = root.join("runtime/autostart/offline-keygen.json");
        fs::write(&record, serde_json::to_vec(&serde_json::json!({
            "schema":1, "operation_id":uuid::Uuid::new_v4(),
            "stage":"sent", "material":{"keyring_account":"login-active"}}))?)?;
        for path in [&temporary, &retired] {
            let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
            file.write_all(b"interrupted-secret")?;
        }
        for path in [&slot, &temporary] {
            File::options().write(true).open(path)?.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - ORPHAN_TTL - Duration::from_secs(1)))?;
        }
        File::options().write(true).open(&active_slot)?.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(25 * 60 * 60)))?;
        assert_eq!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?, 3);
        assert!(!slot.try_exists()? && !temporary.try_exists()? && !retired.try_exists()?);
        assert!(active_slot.try_exists()?);
        assert_eq!(ephemeral_read(active)?.as_deref(), Some("active-secret"));
        Ok(())
    }
    #[test]
    fn unverifiable_recovery_records_preserve_slots() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let root = tempfile::tempdir()?; let root = root.path().canonicalize()?;
        let _root = EnvRestore::set("RSRS_DATA_DIR", Some(root.to_str().context("UTF-8 path")?));
        let key = "super:login-unknown-owner";
        ephemeral_write(key, "pending-secret")?;
        let slot = slot_path(key, false)?;
        File::options().write(true).open(&slot)?.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(25 * 60 * 60)))?;
        let record = root.join("runtime/autostart/offline-keygen.json");
        for bytes in [b"{broken".to_vec(), b"[]".to_vec(), vec![b' '; MAX_SLOT_BYTES as usize + 1]] {
            fs::write(&record, bytes)?;
            assert_eq!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?, 0);
            assert_eq!(ephemeral_read(key)?.as_deref(), Some("pending-secret"));
        }
        fs::remove_file(&record)?;
        let id = uuid::Uuid::new_v4();
        let registration = format!("account-results/{id}.registration.json");
        let cases = [
            ("offline-keygen.json", serde_json::json!({"schema":1,"operation_id":id,"stage":"prepared"})),
            ("key-control.json", serde_json::json!({"schema_version":1,"operation_id":id,"sent":false,"candidate":null})),
            ("space-write.json", serde_json::json!({"schema_version":1,"operation_id":id})),
            (registration.as_str(), serde_json::json!({"operation_id":id,"candidate":{"keyring_account":"login-other"}})),
            ("account-login-active.json", serde_json::json!({"operation_id":id,"account":"login-other","retired":true,"slots_removed":true})),
        ];
        let directory = slot.parent().context("slot directory")?;
        fs::create_dir(root.join("runtime/autostart/account-results"))?;
        for (name, valid) in &cases {
            let journal = root.join("runtime/autostart").join(name);
            let mut invalid_id = valid.clone(); invalid_id["operation_id"] = serde_json::json!(id.simple().to_string());
            let mut invalid_field = valid.clone();
            let field = match *name {
                "offline-keygen.json" => "stage", "key-control.json" => "sent",
                "space-write.json" => "credential_backend",
                _ if name.ends_with(".registration.json") => "candidate", _ => "slots_removed",
            };
            invalid_field[field] = serde_json::json!("unknown");
            for value in [serde_json::json!({}), invalid_id, invalid_field] {
                fs::write(&journal, serde_json::to_vec(&value)?)?;
                assert_eq!(sweep_expired_in(directory, SystemTime::now())?, 0, "{name}: {value}");
                assert!(slot.try_exists()?);
            }
            fs::remove_file(journal)?;
        }
        for (name, value) in [&cases[0], &cases[1], &cases[4]] {
            let journal = root.join("runtime/autostart").join(name);
            fs::write(&journal, serde_json::to_vec(value)?)?;
            assert_eq!(sweep_expired_in(directory, SystemTime::now())?, 1);
            ephemeral_write(key, "pending-secret")?;
            File::options().write(true).open(&slot)?.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - ORPHAN_TTL - Duration::from_secs(1)))?;
            fs::remove_file(journal)?;
        }
        symlink(&slot, &record)?;
        assert_eq!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?, 0);
        assert!(slot.try_exists()?);
        fs::remove_file(&record)?;
        fs::create_dir(&record)?;
        assert_eq!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?, 0);
        assert_eq!(ephemeral_read(key)?.as_deref(), Some("pending-secret"));
        fs::remove_dir(&record)?;
        let results = record.with_file_name("account-results");
        fs::remove_dir(&results)?;
        symlink(&root, &results)?;
        assert_eq!(sweep_expired_in(directory, SystemTime::now())?, 0);
        assert!(slot.try_exists()?);
        fs::remove_file(&results)?;
        fs::write(&results, b"not a directory")?;
        assert_eq!(sweep_expired_in(directory, SystemTime::now())?, 0);
        assert_eq!(ephemeral_read(key)?.as_deref(), Some("pending-secret"));
        Ok(())
    }
    #[test]
    fn retirement_rechecks_journals_and_slot_identity() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = root.path().join(".env-custody");
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let name = format!("{:x}.slot", Sha256::digest(b"super:login-race"));
        let path = directory.join(&name);
        let mut old = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        old.write_all(b"old")?; old.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - ORPHAN_TTL))?;
        let meta = old.metadata()?;
        let journal = root.path().join("key-control.json");
        for value in [serde_json::json!({}), serde_json::json!({"schema_version":1,
            "operation_id":uuid::Uuid::new_v4(),"sent":true,"candidate":{"keyring_account":"login-race"}})] {
            fs::write(&journal, serde_json::to_vec(&value)?)?;
            assert!(!retire_if_unowned_expired(root.path(), &path, &name, meta.dev(), meta.ino(), SystemTime::now())?);
        }
        fs::remove_file(journal)?;
        fs::remove_file(&path)?;
        let fresh = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        assert_ne!(fresh.metadata()?.ino(), meta.ino());
        fresh.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - ORPHAN_TTL))?;
        assert!(!retire_if_unowned_expired(root.path(), &path, &name, meta.dev(), meta.ino(), SystemTime::now())?);
        fresh.set_times(fs::FileTimes::new().set_modified(SystemTime::now()))?; let current = fresh.metadata()?;
        assert!(!retire_if_unowned_expired(root.path(), &path, &name, current.dev(), current.ino(), SystemTime::now())?);
        assert!(path.try_exists()?);
        Ok(())
    }
    #[test]
    fn all_durable_record_owners_protect_every_factor_prefix() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = root.path();
        let id = uuid::Uuid::new_v4();
        let registration = format!("account-results/{id}.registration.json");
        let cases = [
            ("offline-keygen.json", serde_json::json!({"schema":1,"operation_id":id,"stage":"sent","material":{"keyring_account":"login-offline"}}), "login-offline".to_owned()),
            ("key-control.json", serde_json::json!({"schema_version":1,"operation_id":id,"sent":true,"candidate":{"keyring_account":"login-key"}}), "login-key".to_owned()),
            ("space-write.json", serde_json::json!({"schema_version":1,"operation_id":id.to_string()}), format!("login-{}", id.simple())),
            (registration.as_str(), serde_json::json!({"operation_id":id,"candidate":{"keyring_account":"login-registration"}}), "login-registration".to_owned()),
            ("account-login-active.json", serde_json::json!({"operation_id":id,"account":"login-account","retired":false,"slots_removed":false}), "login-account".to_owned()),
        ];
        fs::create_dir(directory.join("account-results"))?;
        for (name, value, _) in &cases { fs::write(directory.join(name), serde_json::to_vec(value)?)?; }
        fs::write(directory.join("account-login-retired.json"), serde_json::to_vec(&serde_json::json!({
            "operation_id":id,"account":"login-retired","retired":true,"slots_removed":true}))?)?;
        let owned = active_owned_slots(directory)?.context("verified owners")?;
        assert_eq!(owned.len(), cases.len() * 5);
        for (_, _, account) in &cases {
            for prefix in ["super", "pass", "login-control", "key-control", "legacy-secret"] {
                assert!(owned.contains(&format!("{:x}.slot", Sha256::digest(format!("{prefix}:{account}").as_bytes()))));
            }
        }
        for value in [serde_json::json!({"operation_id":uuid::Uuid::new_v4(),"candidate":{"keyring_account":"login-registration"}}),
            serde_json::json!({"operation_id":id,"candidate":{}}),
            serde_json::json!({"operation_id":id,"candidate":{"keyring_account":"invalid"}})] {
            fs::write(directory.join(&registration), serde_json::to_vec(&value)?)?;
            assert!(active_owned_slots(directory)?.is_none());
        }
        fs::write(directory.join(&registration), serde_json::to_vec(&cases[3].1)?)?;
        assert!(active_owned_slots(directory)?.is_some());
        fs::write(directory.join("space-write.json"), br#"{"operation_id":"invalid"}"#)?;
        assert!(active_owned_slots(directory)?.is_none());
        Ok(())
    }
}

#[cfg(all(test, not(target_os = "linux")))]
mod tests {
    use super::*;
    #[test]
    fn env_custody_is_rejected_off_linux() -> Result<()> {
        assert!(ephemeral_read("super:login-fixture").unwrap_err().to_string().contains("supported only on Linux"));
        assert!(ephemeral_write("super:login-fixture", "secret").unwrap_err().to_string().contains("supported only on Linux"));
        assert!(ephemeral_remove("super:login-fixture").unwrap_err().to_string().contains("supported only on Linux"));
        Ok(())
    }
}
