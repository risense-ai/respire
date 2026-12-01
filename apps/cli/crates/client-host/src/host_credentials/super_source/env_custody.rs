//! Receipt-owned transaction factors, never an ordinary session unlock source.
//! The original operation owner serializes access to each slot, including recovery.
use anyhow::{ensure, Context, Result};
#[cfg(target_os = "linux")]
use std::{fs::{self, File, OpenOptions}, io::{Read, Write}, path::{Path, PathBuf},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt}, time::{Duration, SystemTime}};
#[cfg(target_os = "linux")]
use sha2::{Digest, Sha256};

#[cfg(target_os = "linux")]
const MAX_SLOT_BYTES: u64 = 65536;
#[cfg(target_os = "linux")]
const SLOT_TTL: std::time::Duration = std::time::Duration::from_secs(15 * 60);
#[cfg(target_os = "linux")]
const TEMP_TTL: std::time::Duration = std::time::Duration::from_secs(60);

pub(crate) fn validate_key(key: &str) -> Result<()> {
    let (prefix, account) = key.split_once(':').context("invalid env custody slot key")?;
    ensure!(matches!(prefix, "super" | "pass" | "login-control" | "key-control" | "legacy-secret")
        && account.starts_with("login-") && account.len() <= 128
        && account.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "invalid env custody slot key");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn ephemeral_read(_key: &str) -> Result<Option<String>> {
    Err(anyhow::anyhow!("headless env custody is supported only on Linux; use native OS credentials"))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn ephemeral_write(_key: &str, _value: &str) -> Result<()> {
    Err(anyhow::anyhow!("headless env custody is supported only on Linux; use native OS credentials"))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn ephemeral_remove(_key: &str) -> Result<()> {
    Err(anyhow::anyhow!("headless env custody is supported only on Linux; use native OS credentials"))
}

#[cfg(not(target_os = "linux"))]
pub fn sweep_expired_env_custody() -> Result<usize> { Ok(0) }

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

// Stable UUID names let the receipt owner retire a temp left by an interrupted rename.
#[cfg(target_os = "linux")]
fn temporary_path(path: &Path, key: &str) -> PathBuf {
    let digest = Sha256::digest(key.as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    path.with_file_name(format!(".tmp-{}", uuid::Uuid::from_bytes(bytes)))
}

#[cfg(target_os = "linux")]
fn retired_path(path: &Path) -> PathBuf { path.with_extension("retiring") }

#[cfg(target_os = "linux")]
fn erase_slot(path: &Path) -> Result<()> {
    let Some(mut file) = open_slot(path, true)? else { return Ok(()); };
    let length = file.metadata()?.len();
    ensure!(length <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    // Best-effort local cleanup only: no erasure guarantee for CoW filesystems,
    // SSD wear-leveling, or host snapshots/backups.
    file.write_all(&vec![0; length as usize])?;
    file.sync_all()?;
    drop(file);
    fs::remove_file(path).context("cannot remove env custody slot")
}

#[cfg(target_os = "linux")]
fn is_expired(meta: &fs::Metadata, now: SystemTime, ttl: Duration) -> Result<bool> {
    Ok(now.duration_since(meta.modified()?).ok().is_some_and(|age| age >= ttl))
}

#[cfg(target_os = "linux")]
fn sweep_expired_in(directory: &Path, now: SystemTime) -> Result<usize> {
    let Some(_directory) = open_directory(directory)? else { return Ok(0); };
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
            let ttl = if name.starts_with(".tmp-") { TEMP_TTL } else { SLOT_TTL };
            let expired = is_expired(&file.metadata()?, now, ttl)?;
            drop(file);
            if expired {
                if name.ends_with(".slot") {
                    let retired = retired_path(&path);
                    fs::rename(&path, &retired).context("cannot retire expired env custody slot")?;
                    erase_slot(&retired)?;
                } else {
                    erase_slot(&path)?;
                }
                removed += 1;
            }
        }
    }
    Ok(removed)
}

#[cfg(target_os = "linux")]
pub fn sweep_expired_env_custody() -> Result<usize> {
    let directory = crate::config::control_roots()?.0.join("runtime/autostart/.env-custody");
    crate::config::normalize_control_path(&directory)?;
    sweep_expired_in(&directory, SystemTime::now())
}

#[cfg(target_os = "linux")]
pub(crate) fn ephemeral_read(key: &str) -> Result<Option<String>> {
    let path = slot_path(key, false)?;
    let now = SystemTime::now();
    sweep_expired_in(path.parent().context("env custody directory missing")?, now)?;
    erase_slot(&temporary_path(&path, key))?;
    erase_slot(&retired_path(&path))?;
    let Some(file) = open_slot(&path, false)? else { return Ok(None); };
    if is_expired(&file.metadata()?, now, SLOT_TTL)? {
        drop(file);
        let retired = retired_path(&path);
        fs::rename(&path, &retired).context("cannot retire expired env custody slot")?;
        erase_slot(&retired)?;
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(MAX_SLOT_BYTES + 1).read_to_end(&mut bytes).context("cannot read env custody slot")?;
    ensure!(bytes.len() as u64 <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    Ok(Some(String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("env custody slot is not valid UTF-8"))?))
}

#[cfg(target_os = "linux")]
pub(crate) fn ephemeral_write(key: &str, value: &str) -> Result<()> {
    ensure!(value.len() as u64 <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    let path = slot_path(key, true)?;
    sweep_expired_in(path.parent().context("env custody directory missing")?, SystemTime::now())?;
    erase_slot(&retired_path(&path))?;
    // Inspect an existing destination before replacement, including its privacy and type.
    drop(open_slot(&path, false)?);
    let temporary = temporary_path(&path, key);
    erase_slot(&temporary)?;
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
        drop(open_slot(&path, false)?);
        fs::rename(&temporary, &path).context("cannot publish env custody slot")?;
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
    sweep_expired_in(path.parent().context("env custody directory missing")?, SystemTime::now())?;
    erase_slot(&temporary_path(&path, key))?;
    let retired = retired_path(&path);
    erase_slot(&retired)?;
    if open_slot(&path, false)?.is_some() {
        // Publish deletion before overwriting, so a crash cannot expose a zeroed factor.
        fs::rename(&path, &retired).context("cannot retire env custody slot")?;
        erase_slot(&retired)?;
    }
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
        let root = tempfile::tempdir()?;
        let root = root.path().canonicalize()?;
        let _root = EnvRestore::set("RSRS_DATA_DIR", Some(root.to_str().context("UTF-8 path")?));
        let key = "super:login-interrupted";
        ephemeral_write(key, "original-secret")?;
        let slot = slot_path(key, false)?;
        let temporary = temporary_path(&slot, key);
        let mut file = OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&temporary)?;
        file.write_all(b"interrupted-secret")?;
        file.sync_all()?;
        assert_eq!(ephemeral_read(key)?.as_deref(), Some("original-secret"));
        assert!(!temporary.try_exists()?);
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        assert_eq!(bytes, vec![0; b"interrupted-secret".len()]);
        drop(file);
        let retired = retired_path(&slot);
        fs::rename(&slot, &retired)?;
        let mut interrupted = OpenOptions::new().write(true).open(&retired)?;
        interrupted.write_all(&vec![0; interrupted.metadata()?.len() as usize])?;
        interrupted.sync_all()?;
        drop(interrupted);
        assert!(ephemeral_read(key)?.is_none());
        assert!(!retired.try_exists()?);
        ephemeral_write(key, "original-secret")?;
        ephemeral_remove(key)?;
        assert!(!slot.try_exists()?);
        let uid = current_uid()?;
        assert!(check_owner_and_mode(uid.wrapping_add(1), uid, 0o600).is_err());
        fs::write(&temporary, b"not-private")?;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o644))?;
        assert!(ephemeral_read(key).is_err());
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
        let root = tempfile::tempdir()?;
        let root = root.path().canonicalize()?;
        let _root = EnvRestore::set("RSRS_DATA_DIR", Some(root.to_str().context("UTF-8 path")?));
        let abandoned = "super:login-abandoned";
        ephemeral_write(abandoned, "abandoned-secret")?;
        let slot = slot_path(abandoned, false)?;
        let temporary = temporary_path(&slot, abandoned);
        let retired = retired_path(&slot);
        let active = "super:login-active";
        ephemeral_write(active, "active-secret")?;
        for path in [&temporary, &retired] {
            let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
            file.write_all(b"interrupted-secret")?;
        }
        let old = SystemTime::now() - SLOT_TTL - Duration::from_secs(1);
        for (path, ttl) in [(&slot, SLOT_TTL), (&temporary, TEMP_TTL)] {
            File::options().write(true).open(path)?.set_times(fs::FileTimes::new()
                .set_modified(SystemTime::now() - ttl - Duration::from_secs(1)))?;
        }
        assert_eq!(sweep_expired_env_custody()?, 3);
        assert!(!slot.try_exists()? && !temporary.try_exists()? && !retired.try_exists()?);
        assert_eq!(ephemeral_read(active)?.as_deref(), Some("active-secret"));
        let active_slot = slot_path(active, false)?;
        File::options().write(true).open(&active_slot)?
            .set_times(fs::FileTimes::new().set_modified(old))?;
        assert!(ephemeral_read(active)?.is_none());
        assert!(!active_slot.try_exists()?);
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
        assert_eq!(sweep_expired_env_custody()?, 0);
        Ok(())
    }
}
