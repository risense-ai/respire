//! Receipt-owned transaction factors, never an ordinary session unlock source.
//! The original operation owner serializes access to each slot, including recovery.
use std::{fs::{self, File, OpenOptions}, io::{Read, Write}, path::{Path, PathBuf}};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};

const MAX_SLOT_BYTES: u64 = 65536;

#[cfg(windows)]
mod windows_acl;

pub(crate) fn validate_key(key: &str) -> Result<()> {
    let (prefix, account) = key.split_once(':').context("invalid env custody slot key")?;
    ensure!(matches!(prefix, "super" | "pass" | "login-control" | "key-control" | "legacy-secret")
        && account.starts_with("login-") && account.len() <= 128
        && account.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "invalid env custody slot key");
    Ok(())
}

fn no_redirect(meta: &fs::Metadata) -> Result<()> {
    ensure!(!meta.file_type().is_symlink(), "env custody must not be a symlink");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(meta.file_attributes() & 0x400 == 0, "env custody must not be a reparse point");
    }
    Ok(())
}

fn private_metadata(meta: &fs::Metadata, path: &Path) -> Result<()> {
    #[cfg(windows)]
    windows_acl::check(path, false)?;
    #[cfg(not(windows))]
    let _ = path;
    no_redirect(meta)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(meta.mode() & 0o077 == 0, "env custody permissions must be owner-only");
        #[cfg(target_os = "linux")]
        ensure!(meta.uid() == fs::metadata("/proc/self")?.uid(), "env custody must belong to the current user");
    }
    Ok(())
}

fn slot_path(key: &str, create: bool) -> Result<PathBuf> {
    validate_key(key)?;
    let directory = crate::config::control_roots()?.0.join("runtime/autostart/.env-custody");
    crate::config::normalize_control_path(&directory)?;
    if create {
        fs::create_dir_all(directory.parent().context("env custody parent missing")?)?;
        #[allow(unused_mut)]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&directory) {
            Ok(()) => {
                #[cfg(windows)]
                windows_acl::check(&directory, true)?;
            },
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
            Err(error) => return Err(error).context("cannot create env custody directory"),
        }
    }
    match fs::symlink_metadata(&directory) {
        Ok(meta) => {
            private_metadata(&meta, &directory)?;
            ensure!(meta.is_dir(), "env custody must be a directory");
        },
        Err(error) if !create && error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => return Err(error).context("cannot inspect env custody directory"),
    }
    Ok(directory.join(format!("{:x}.slot", Sha256::digest(key.as_bytes()))))
}

fn open_slot(path: &Path, write: bool) -> Result<Option<File>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => no_redirect(&meta)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("cannot inspect env custody slot"),
    }
    let mut options = OpenOptions::new();
    options.read(true).write(write);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(super::nofollow_nonblock());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // Open the reparse point itself for validation.
    }
    let file = options.open(path).context("cannot open env custody slot")?;
    let meta = file.metadata().context("cannot inspect opened env custody slot")?;
    private_metadata(&meta, path)?;
    ensure!(meta.is_file(), "env custody slot must be a regular file");
    ensure!(meta.len() <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    Ok(Some(file))
}

// Stable UUID names let the receipt owner retire a temp left by an interrupted rename.
fn temporary_path(path: &Path, key: &str) -> PathBuf {
    let digest = Sha256::digest(key.as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    path.with_file_name(format!(".tmp-{}", uuid::Uuid::from_bytes(bytes)))
}

fn retired_path(path: &Path) -> PathBuf {
    path.with_extension("retiring")
}

fn erase_slot(path: &Path) -> Result<()> {
    let Some(mut file) = open_slot(path, true)? else { return Ok(()); };
    let length = file.metadata()?.len();
    ensure!(length <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    file.write_all(&vec![0; length as usize])?;
    file.sync_all()?;
    drop(file);
    fs::remove_file(path).context("cannot remove env custody slot")
}

pub(crate) fn ephemeral_read(key: &str) -> Result<Option<String>> {
    let path = slot_path(key, false)?;
    erase_slot(&temporary_path(&path, key))?;
    erase_slot(&retired_path(&path))?;
    let Some(file) = open_slot(&path, false)? else { return Ok(None); };
    let mut bytes = Vec::new();
    file.take(MAX_SLOT_BYTES + 1).read_to_end(&mut bytes).context("cannot read env custody slot")?;
    ensure!(bytes.len() as u64 <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    Ok(Some(String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("env custody slot is not valid UTF-8"))?))
}

pub(crate) fn ephemeral_write(key: &str, value: &str) -> Result<()> {
    ensure!(value.len() as u64 <= MAX_SLOT_BYTES, "env custody slot exceeds maximum size");
    let path = slot_path(key, true)?;
    erase_slot(&retired_path(&path))?;
    // Inspect an existing destination before replacement, including its privacy and type.
    drop(open_slot(&path, false)?);
    let temporary = temporary_path(&path, key);
    erase_slot(&temporary)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary).context("cannot create env custody temporary slot")?;
    let result = (|| -> Result<()> {
        private_metadata(&file.metadata()?, &temporary)?;
        file.write_all(value.as_bytes())?;
        file.sync_all()?;
        drop(file);
        // A changed destination is rejected rather than followed.
        drop(open_slot(&path, false)?);
        fs::rename(&temporary, &path).context("cannot publish env custody slot")?;
        Ok(())
    })();
    if result.is_err() {
        erase_slot(&temporary).context("cannot clean failed env custody temporary slot")?;
    }
    result
}

pub(crate) fn ephemeral_remove(key: &str) -> Result<()> {
    let path = slot_path(key, false)?;
    erase_slot(&temporary_path(&path, key))?;
    let retired = retired_path(&path);
    erase_slot(&retired)?;
    if open_slot(&path, false)?.is_some() {
        // Publish the deletion phase before overwriting, so a crash cannot expose a zeroed factor.
        fs::rename(&path, &retired).context("cannot retire env custody slot")?;
        erase_slot(&retired)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::test_support::{EnvRestore, ENV_LOCK};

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
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::{symlink, PermissionsExt};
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
            fs::remove_dir(directory)?;
            symlink(&root, directory)?;
            assert!(ephemeral_read(key).is_err());
        }
        Ok(())
    }
}
