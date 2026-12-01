//! Headless credential backend selection, `RSRS_SUPER_FILE`, and in-process `"env"` custody.
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result};

const MAX_SUPER_FILE_BYTES: u64 = 4096;
const BACKEND_PROBE_ACCOUNT: &str = "probe:respire-backend-check";

static EPHEMERAL_SLOTS: OnceLock<Mutex<BTreeMap<String, String>>> = OnceLock::new();

fn ephemeral_map() -> &'static Mutex<BTreeMap<String, String>> {
    EPHEMERAL_SLOTS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

pub(crate) fn ephemeral_read(key: &str) -> Result<Option<String>> {
    let guard = ephemeral_map()
        .lock()
        .map_err(|_| anyhow::anyhow!("ephemeral credential store lock poisoned"))?;
    Ok(guard.get(key).cloned())
}

pub(crate) fn ephemeral_write(key: &str, value: &str) -> Result<()> {
    let mut guard = ephemeral_map()
        .lock()
        .map_err(|_| anyhow::anyhow!("ephemeral credential store lock poisoned"))?;
    guard.insert(key.to_owned(), value.to_owned());
    Ok(())
}

pub(crate) fn ephemeral_remove(key: &str) -> Result<()> {
    let mut guard = ephemeral_map()
        .lock()
        .map_err(|_| anyhow::anyhow!("ephemeral credential store lock poisoned"))?;
    guard.remove(key);
    Ok(())
}

/// Whether `backend` is supported for host auth/session custody on this platform.
pub fn is_supported_auth_backend(backend: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        matches!(backend, "secret_service" | "kernel" | "env")
    }
    #[cfg(not(target_os = "linux"))]
    {
        matches!(backend, "native" | "env")
    }
}

/// Whether `RSRS_NO_KEYRING` (or compatibility alias) requests keyring-free `"env"` mode.
pub fn no_keyring_env_enabled() -> bool {
    crate::env::var("RSRS_NO_KEYRING")
        .ok()
        .is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Non-destructively probe whether a credential backend is reachable on this host.
pub fn probe_backend_available(backend: &str) -> bool {
    if backend == "env" {
        return true;
    }
    let Ok(entry) = super::entry("rsrs", BACKEND_PROBE_ACCOUNT, backend) else {
        return false;
    };
    matches!(entry.get_password(), Ok(_) | Err(keyring::Error::NoEntry))
}

/// Select the best available auth credential backend on this host.
pub fn select_auth_backend(no_keyring: bool) -> &'static str {
    if no_keyring || no_keyring_env_enabled() {
        return "env";
    }
    #[cfg(not(target_os = "linux"))]
    {
        "native"
    }
    #[cfg(target_os = "linux")]
    {
        if probe_backend_available("secret_service") {
            return "secret_service";
        }
        if probe_backend_available("kernel") {
            eprintln!(
                "warning: Linux Secret Service is unavailable; using volatile kernel keyring (keyutils) -- \
                 keys do not persist across reboot; set RSRS_SUPER or RSRS_SUPER_FILE for unattended restart"
            );
            return "kernel";
        }
        eprintln!(
            "warning: no Linux keyring backend is available; using headless env mode -- \
             save your recovery code and set RSRS_SUPER or RSRS_SUPER_FILE"
        );
        "env"
    }
}

/// Resolve super password from environment: `RSRS_SUPER` > `RSRS_SUPER_FILE` > `None`.
pub fn resolve_env_super() -> Result<Option<String>> {
    match crate::env::var("RSRS_SUPER") {
        Ok(value) if !value.is_empty() => return Ok(Some(value)),
        Ok(_) | Err(std::env::VarError::NotPresent) => {}
        Err(std::env::VarError::NotUnicode(_)) => {
            anyhow::bail!("RSRS_SUPER is not valid Unicode");
        }
    }
    match crate::env::var_os("RSRS_SUPER_FILE") {
        Some(raw) if !raw.is_empty() => read_super_file(Path::new(&raw)).map(Some),
        Some(_) | None => Ok(None),
    }
}

fn read_super_file(path: &Path) -> Result<String> {
    let path_meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("cannot inspect RSRS_SUPER_FILE {}", path.display()))?;
    anyhow::ensure!(
        !path_meta.file_type().is_symlink(),
        "RSRS_SUPER_FILE must not be a symlink"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        anyhow::ensure!(
            path_meta.file_attributes() & 0x400 == 0,
            "RSRS_SUPER_FILE must not be a reparse point"
        );
    }
    anyhow::ensure!(path_meta.is_file(), "RSRS_SUPER_FILE must be a regular file");
    let file = std::fs::File::open(path)
        .with_context(|| format!("cannot open RSRS_SUPER_FILE {}", path.display()))?;
    let meta = file
        .metadata()
        .with_context(|| format!("cannot inspect opened RSRS_SUPER_FILE {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        anyhow::ensure!(
            meta.dev() == path_meta.dev() && meta.ino() == path_meta.ino(),
            "RSRS_SUPER_FILE changed while opening"
        );
        anyhow::ensure!(
            meta.permissions().mode() & 0o077 == 0,
            "RSRS_SUPER_FILE permissions are too open; restrict to owner-only (chmod 600)"
        );
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        anyhow::ensure!(
            meta.file_attributes() & 0x400 == 0,
            "RSRS_SUPER_FILE must not be a reparse point"
        );
    }
    anyhow::ensure!(meta.is_file(), "RSRS_SUPER_FILE must be a regular file");
    anyhow::ensure!(
        meta.len() <= MAX_SUPER_FILE_BYTES,
        "RSRS_SUPER_FILE exceeds maximum size"
    );
    let mut bytes = Vec::new();
    file.take(MAX_SUPER_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("cannot read RSRS_SUPER_FILE {}", path.display()))?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_SUPER_FILE_BYTES,
        "RSRS_SUPER_FILE exceeds maximum size"
    );
    let text = String::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!("RSRS_SUPER_FILE is not valid UTF-8"))?;
    let trimmed = text.trim();
    anyhow::ensure!(!trimmed.is_empty(), "RSRS_SUPER_FILE is empty");
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvRestore {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }

    impl EnvRestore {
        fn set(key: &'static str, value: Option<&str>) -> Self {
            let prev = std::env::var_os(key);
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
            Self { key, prev }
        }
    }

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[test]
    fn super_file_reads_trimmed_and_respects_rsrs_super_precedence() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("super.secret");
        {
            let mut f = std::fs::File::create(&file)?;
            writeln!(f, "  A3-synthetic-secret-value  ")?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
        }
        let _r1 = EnvRestore::set("RSRS_SUPER", None);
        let _r2 = EnvRestore::set("RSRS_SUPER_FILE", Some(&file.to_string_lossy()));
        assert_eq!(
            resolve_env_super()?.as_deref(),
            Some("A3-synthetic-secret-value")
        );

        let _r3 = EnvRestore::set("RSRS_SUPER", Some("A3-explicit-env-wins"));
        assert_eq!(resolve_env_super()?.as_deref(), Some("A3-explicit-env-wins"));
        Ok(())
    }

    #[test]
    fn super_file_rejects_missing_empty_oversized_directory_and_symlink() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let dir = tempfile::tempdir()?;
        let _r1 = EnvRestore::set("RSRS_SUPER", None);

        // Missing file
        let missing = dir.path().join("missing.secret");
        let _rm = EnvRestore::set("RSRS_SUPER_FILE", Some(&missing.to_string_lossy()));
        assert!(resolve_env_super().is_err());

        // Empty / whitespace file
        let empty = dir.path().join("empty.secret");
        std::fs::write(&empty, b"   \n\t ")?;
        let _re = EnvRestore::set("RSRS_SUPER_FILE", Some(&empty.to_string_lossy()));
        assert!(resolve_env_super().is_err());

        // Oversized file
        let big = dir.path().join("big.secret");
        std::fs::write(&big, vec![b'A'; 4097])?;
        let _rb = EnvRestore::set("RSRS_SUPER_FILE", Some(&big.to_string_lossy()));
        assert!(resolve_env_super().is_err());

        // Directory
        let _rd = EnvRestore::set("RSRS_SUPER_FILE", Some(&dir.path().to_string_lossy()));
        assert!(resolve_env_super().is_err());

        // Symlink (where supported)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let target = dir.path().join("real.secret");
            std::fs::write(&target, b"A3-never-leak-me\n")?;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644))?;
            let _rp = EnvRestore::set("RSRS_SUPER_FILE", Some(&target.to_string_lossy()));
            let err = resolve_env_super().unwrap_err();
            assert!(!err.to_string().contains("A3-never-leak-me"));

            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))?;
            let link = dir.path().join("link.secret");
            std::os::unix::fs::symlink(&target, &link)?;
            let _rl = EnvRestore::set("RSRS_SUPER_FILE", Some(&link.to_string_lossy()));
            let err = resolve_env_super().unwrap_err();
            assert!(!err.to_string().contains("A3-never-leak-me"));
        }
        Ok(())
    }

    #[test]
    fn no_keyring_flag_and_env_select_env_backend() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        assert_eq!(select_auth_backend(true), "env");
        let _r = EnvRestore::set("RSRS_NO_KEYRING", Some("1"));
        assert!(no_keyring_env_enabled());
        assert_eq!(select_auth_backend(false), "env");
        Ok(())
    }

    #[test]
    fn env_backend_ephemeral_custody_and_super_file_unlock_roundtrip() -> Result<()> {
        use crate::host_credentials::{
            key_control, login, read_auth_super, read_session_credentials, remove_auth_material,
            write_auth_super,
        };
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let account = format!("login-{}", uuid::Uuid::new_v4().simple());
        write_auth_super(&account, "env", "A3-ephemeral-super")?;
        assert_eq!(
            read_auth_super(&account, "env")?.as_deref(),
            Some("A3-ephemeral-super")
        );
        login::write(&account, "env", "login-control", None, "{\"step\":1}")?;
        assert_eq!(
            login::read(&account, "env", "login-control")?.as_deref(),
            Some("{\"step\":1}")
        );
        login::remove(&account, "env", "login-control", "{\"step\":1}")?;
        assert!(login::read(&account, "env", "login-control")?.is_none());

        key_control::persist(&account, "env", "key-control", "k1")?;
        key_control::replace(&account, "env", "k1", "k2")?;
        assert_eq!(
            key_control::read(&account, "env", "key-control")?.as_deref(),
            Some("k2")
        );
        key_control::remove(&account, "env", "key-control", "k2")?;
        assert!(key_control::read(&account, "env", "key-control")?.is_none());

        remove_auth_material(&account, "env", "A3-ephemeral-super", None)?;

        let dir = tempfile::tempdir()?;
        let file = dir.path().join("super.secret");
        std::fs::write(&file, b"A3-from-super-file\n")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
        }
        let _r1 = EnvRestore::set("RSRS_SUPER", None);
        let _r2 = EnvRestore::set("RSRS_SUPER_FILE", Some(&file.to_string_lossy()));
        let session = serde_json::json!({
            "vault_version": 4,
            "keyring_account": account,
            "keyring_backend": "env",
        });
        let (super_pw, login_pw) = read_session_credentials(&session)?;
        assert_eq!(super_pw.as_deref(), Some("A3-from-super-file"));
        assert!(login_pw.is_none());

        // Finding #12: v1 unlock must not fail due to an invalid RSRS_SUPER_FILE.
        let _r_bad_file = EnvRestore::set(
            "RSRS_SUPER_FILE",
            Some(&dir.path().join("does-not-exist.secret").to_string_lossy()),
        );
        let v1_session = serde_json::json!({
            "vault_version": 1,
            "pass": "v1-login-pass",
        });
        let (v1_super, v1_pass) = read_session_credentials(&v1_session)?;
        assert!(v1_super.is_none());
        assert_eq!(v1_pass.as_deref(), Some("v1-login-pass"));

        // Finding #2: remove_auth_material for env backend must not conflict with unrelated RSRS_SUPER.
        let _r_other_super = EnvRestore::set("RSRS_SUPER", Some("A3-unrelated-shell-super"));
        let rollback_account = format!("login-{}", uuid::Uuid::new_v4().simple());
        write_auth_super(&rollback_account, "env", "A3-tx-super")?;
        remove_auth_material(&rollback_account, "env", "A3-tx-super", None)?;
        Ok(())
    }
}
