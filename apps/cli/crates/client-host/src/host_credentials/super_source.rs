//! Headless backend selection, Linux secret files, and private transaction custody.
#[cfg(target_os = "linux")]
use std::{io::Read, path::Path, sync::{OnceLock, atomic::{AtomicBool, Ordering}}};

use anyhow::{Context, Result};
use respire_protocol::credentials::ProviderUnavailableCode;

mod env_custody;
#[cfg(feature = "locks")]
pub use env_custody::sweep_expired_env_custody;
pub(crate) use env_custody::{ephemeral_read, ephemeral_write, ephemeral_remove};
pub(super) use env_custody::validate_key;

#[cfg(target_os = "linux")]
const MAX_SUPER_FILE_BYTES: u64 = 4096;
const BACKEND_PROBE_ACCOUNT: &str = "probe:respire-backend-check";

/// Whether `backend` is supported for host auth/session custody on this platform.
pub fn is_supported_auth_backend(backend: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        matches!(backend, "secret_service" | "kernel" | "env")
    }
    #[cfg(not(target_os = "linux"))]
    {
        backend == "native"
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
        return cfg!(target_os = "linux");
    }
    let Ok(entry) = super::entry("rsrs", BACKEND_PROBE_ACCOUNT, backend) else {
        return false;
    };
    matches!(entry.get_password(), Ok(_) | Err(keyring::Error::NoEntry))
}

/// Select the best available auth credential backend on this host.
pub fn select_auth_backend(no_keyring: bool) -> Result<&'static str> {
    #[cfg(not(target_os = "linux"))]
    {
        anyhow::ensure!(!no_keyring && !no_keyring_env_enabled(),
            "headless env mode (--no-keyring / RSRS_NO_KEYRING) is supported only on Linux; use native OS credentials");
        Ok("native")
    }
    #[cfg(target_os = "linux")]
    {
        if no_keyring || no_keyring_env_enabled() { return Ok("env"); }
        static BACKEND: OnceLock<&'static str> = OnceLock::new();
        static WARNED: AtomicBool = AtomicBool::new(false);
        let backend = *BACKEND.get_or_init(|| {
            if probe_backend_available("secret_service") { "secret_service" }
            else if probe_backend_available("kernel") { "kernel" }
            else { "env" }
        });
        if backend != "secret_service" && !WARNED.swap(true, Ordering::Relaxed) {
            if backend == "kernel" {
                eprintln!("warning: Linux Secret Service is unavailable; using volatile kernel keyring (keyutils) -- keys do not persist across reboot; set RSRS_SUPER or RSRS_SUPER_FILE for unattended restart");
            } else {
                eprintln!("warning: no Linux keyring backend is available; using headless env mode -- save your recovery code and set RSRS_SUPER or RSRS_SUPER_FILE");
            }
        }
        Ok(backend)
    }
}

/// Resolve only the direct environment factor, without consulting a file.
pub fn resolve_direct_env_super() -> Result<Option<String>> {
    match crate::env::var("RSRS_SUPER") {
        Ok(value) => Ok((!value.is_empty()).then_some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => anyhow::bail!("RSRS_SUPER is not valid Unicode"),
    }
}

/// Direct environment factors win; secret files are supported only on Linux.
pub fn resolve_env_super() -> Result<Option<String>> {
    if let Some(value) = resolve_direct_env_super()? { return Ok(Some(value)); }
    match crate::env::var_os("RSRS_SUPER_FILE") {
        Some(raw) if !raw.is_empty() => {
            #[cfg(target_os = "linux")]
            { read_super_file(Path::new(&raw)).map(Some) }
            #[cfg(not(target_os = "linux"))]
            { anyhow::bail!("RSRS_SUPER_FILE is supported only on Linux; use RSRS_SUPER or native OS credentials"); }
        }
        Some(_) | None => Ok(None),
    }
}

pub(super) fn configured_super(backend: &str,
    read: impl FnOnce() -> Result<Option<String>, ProviderUnavailableCode>,
) -> Result<Option<String>> {
    let value = resolve_configured_super(backend, || match read() {
        Ok(value) => Ok(value),
        Err(ProviderUnavailableCode::BackendUnavailable | ProviderUnavailableCode::AccessDenied
            | ProviderUnavailableCode::PlatformFailure) => Ok(None),
        Err(code) => anyhow::bail!("host session credential read failed ({code:?})"),
    }, |_| false, |error| error)?;
    if backend == "env" {
        return Ok(Some(value.context("env session requires RSRS_SUPER or RSRS_SUPER_FILE")?));
    }
    Ok(value)
}

// Only absent or unavailable OS custody permits a file; structural failures remain fatal.
pub(super) fn resolve_configured_super<E>(
    backend: &str,
    read_os: impl FnOnce() -> std::result::Result<Option<String>, E>,
    is_fallback_error: impl Fn(&E) -> bool,
    map_err: impl Fn(anyhow::Error) -> E,
) -> std::result::Result<Option<String>, E> {
    if backend == "env" && !cfg!(target_os = "linux") {
        return Err(map_err(anyhow::anyhow!(
            "headless env mode is supported only on Linux; use native OS credentials")));
    }
    if let Some(value) = resolve_direct_env_super().map_err(&map_err)? { return Ok(Some(value)); }
    if backend == "env" { return resolve_env_super().map_err(map_err); }
    match read_os() {
        Ok(Some(value)) => Ok(Some(value)),
        Ok(None) => resolve_env_super().map_err(map_err),
        Err(error) if is_fallback_error(&error) => match resolve_env_super().map_err(map_err)? {
            Some(value) => Ok(Some(value)),
            None => Err(error),
        },
        Err(error) => Err(error),
    }
}

// NONBLOCK prevents a substituted FIFO from hanging.
#[cfg(target_os = "linux")]
pub(super) fn nofollow_nonblock() -> i32 {
    libc::O_NOFOLLOW | libc::O_NONBLOCK
}

#[cfg(target_os = "linux")]
fn read_super_file(path: &Path) -> Result<String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = std::fs::OpenOptions::new().read(true)
        .custom_flags(nofollow_nonblock()).open(path).map_err(|error| {
            if error.raw_os_error() == Some(libc::ELOOP) {
                anyhow::anyhow!("RSRS_SUPER_FILE must not be a symlink")
            } else { anyhow::anyhow!("cannot open RSRS_SUPER_FILE (io kind: {:?})", error.kind()) }
        })?;
    let meta = file.metadata().context("cannot inspect opened RSRS_SUPER_FILE")?;
    anyhow::ensure!(meta.is_file(), "RSRS_SUPER_FILE must be a regular file");
    anyhow::ensure!(meta.uid() == std::fs::metadata("/proc/self")?.uid(),
        "RSRS_SUPER_FILE must be owned by the current user");
    anyhow::ensure!(meta.mode() & 0o077 == 0,
        "RSRS_SUPER_FILE permissions are too open; restrict to owner-only (chmod 600)");
    anyhow::ensure!(meta.len() <= MAX_SUPER_FILE_BYTES, "RSRS_SUPER_FILE exceeds maximum size");
    let mut bytes = Vec::new();
    file.take(MAX_SUPER_FILE_BYTES + 1).read_to_end(&mut bytes)
        .context("cannot read RSRS_SUPER_FILE")?;
    anyhow::ensure!(bytes.len() as u64 <= MAX_SUPER_FILE_BYTES, "RSRS_SUPER_FILE exceeds maximum size");
    let text = String::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!("RSRS_SUPER_FILE is not valid UTF-8"))?;
    anyhow::ensure!(!text.trim().is_empty(), "RSRS_SUPER_FILE is empty");
    Ok(text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::test_support::{EnvRestore, ENV_LOCK};
    use crate::host_credentials::{self as host, read_session_credentials};

    #[cfg(target_os = "linux")]
    #[test]
    fn super_file_reads_trimmed_and_rejects_unsafe_sources() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("super.secret");
        let _direct = EnvRestore::set("RSRS_SUPER", Some(""));
        let _source = EnvRestore::set("RSRS_SUPER_FILE", Some(file.to_str().context("UTF-8 path")?));
        assert!(resolve_env_super().is_err());
        std::fs::write(&file, b"  A3-never-leak-me\n")?;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))?;
        let error = resolve_env_super().unwrap_err().to_string();
        assert!(error.contains("permissions are too open"));
        assert!(!error.contains("A3-never-leak-me"));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
        assert_eq!(resolve_env_super()?.as_deref(), Some("A3-never-leak-me"));
        let link = dir.path().join("link.secret");
        std::os::unix::fs::symlink(&file, &link)?;
        let _link = EnvRestore::set("RSRS_SUPER_FILE", Some(link.to_str().context("UTF-8 path")?));
        let error = resolve_env_super().unwrap_err().to_string();
        assert_eq!(error, "RSRS_SUPER_FILE must not be a symlink");
        assert!(!error.contains("A3-never-leak-me"));
        let _file = EnvRestore::set("RSRS_SUPER_FILE", Some(file.to_str().context("UTF-8 path")?));
        for bytes in [vec![b'A'; 4097], b" \n\t".to_vec(), vec![0xff]] {
            std::fs::write(&file, bytes)?;
            assert!(resolve_env_super().is_err());
        }
        let _directory = EnvRestore::set("RSRS_SUPER_FILE", Some(dir.path().to_str().context("UTF-8 path")?));
        assert!(resolve_env_super().unwrap_err().to_string().contains("regular file"));
        let _wins = EnvRestore::set("RSRS_SUPER", Some("A3-direct"));
        assert_eq!(resolve_env_super()?.as_deref(), Some("A3-direct"));
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn super_file_is_rejected_off_linux() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let _direct = EnvRestore::set("RSRS_SUPER", Some(""));
        let _file = EnvRestore::set("RSRS_SUPER_FILE", Some("missing.secret"));
        assert_eq!(resolve_env_super().unwrap_err().to_string(),
            "RSRS_SUPER_FILE is supported only on Linux; use RSRS_SUPER or native OS credentials");
        let _wins = EnvRestore::set("RSRS_SUPER", Some("A3-direct"));
        assert_eq!(resolve_env_super()?.as_deref(), Some("A3-direct"));
        Ok(())
    }

    #[test]
    fn healthy_keyring_precedes_invalid_super_file_for_session_and_configured_read() -> Result<()> {
        use respire_protocol::credentials::{CredentialRequest, CredentialOperation, CREDENTIAL_SCHEMA_V};
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("super.secret");
        std::fs::write(&file, b"stale-file-secret")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))?;
        }
        let _direct = EnvRestore::set("RSRS_SUPER", Some(""));
        let _source = EnvRestore::set("RSRS_SUPER_FILE", Some(file.to_str().ok_or_else(|| anyhow::anyhow!("UTF-8 path"))?));
        let backend = if cfg!(target_os = "linux") { "secret_service" } else { "native" };
        let session = serde_json::json!({"vault_version":4, "keyring_account":"login-fixture", "keyring_backend":backend});
        let request = CredentialRequest { credential_request: CREDENTIAL_SCHEMA_V,
            id: uuid::Uuid::new_v4().to_string(), service:"rsrs".into(), account:"super:login-fixture".into(),
            backend:backend.into(), operation:CredentialOperation::ReadConfigured };
        for path in [file, dir.path().join("missing.secret")] {
            let _source = EnvRestore::set("RSRS_SUPER_FILE", Some(path.to_str().ok_or_else(|| anyhow::anyhow!("UTF-8 path"))?));
            host::tests::prime("super:login-fixture", Ok("healthy-keyring"))?;
            assert_eq!(read_session_credentials(&session)?.0.as_deref(), Some("healthy-keyring"));
            host::tests::prime("super:login-fixture", Ok("healthy-keyring"))?;
            assert_eq!(host::execute(&request)?.as_deref(), Some("healthy-keyring"));
        }
        let _direct = EnvRestore::set("RSRS_SUPER", Some("direct-factor"));
        assert_eq!(read_session_credentials(&session)?.0.as_deref(), Some("direct-factor"));
        assert_eq!(host::execute(&request)?.as_deref(), Some("direct-factor"));
        Ok(())
    }

    #[test]
    fn configured_super_read_preserves_absent_and_ambiguous_errors() -> Result<()> {
        use respire_protocol::credentials::{CredentialRequest, CredentialOperation, CredentialError, CREDENTIAL_SCHEMA_V};
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let _direct = EnvRestore::set("RSRS_SUPER", None);
        let _source = EnvRestore::set("RSRS_SUPER_FILE", None);
        let mut request = CredentialRequest { credential_request: CREDENTIAL_SCHEMA_V,
            id: uuid::Uuid::new_v4().to_string(), service: "rsrs".into(), account: "super:login-fixture".into(),
            backend: "env".into(), operation: CredentialOperation::ReadConfigured };
        #[cfg(target_os = "linux")]
        assert!(matches!(host::execute(&request), Err(CredentialError::NoEntry)));
        #[cfg(not(target_os = "linux"))]
        assert!(matches!(host::execute(&request), Err(CredentialError::Invalid)));
        let _source = EnvRestore::set("RSRS_SUPER_FILE", Some("missing.secret"));
        request.backend = if cfg!(target_os = "linux") { "secret_service" } else { "native" }.into();
        host::tests::prime(&request.account, Err(keyring::Error::Ambiguous(Vec::new())))?;
        assert!(matches!(host::execute(&request), Err(CredentialError::Ambiguous)));
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn headless_env_mode_is_rejected_off_linux() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let _unset = EnvRestore::set("RSRS_NO_KEYRING", None);
        assert!(select_auth_backend(true).is_err());
        {
            let _enabled = EnvRestore::set("RSRS_NO_KEYRING", Some("1"));
            assert!(select_auth_backend(false).is_err());
        }
        assert_eq!(select_auth_backend(false)?, "native");
        assert!(!is_supported_auth_backend("env") && !is_supported_auth_backend("kernel"));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_keyring_flag_and_env_select_env_backend() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        assert_eq!(select_auth_backend(true)?, "env");
        let _r = EnvRestore::set("RSRS_NO_KEYRING", Some("1"));
        assert!(no_keyring_env_enabled());
        assert_eq!(select_auth_backend(false)?, "env");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn env_custody_is_private_validated_and_never_unlocks_a_session() -> Result<()> {
        use host::{key_control, login, read_auth_super, remove_auth_material, write_auth_super};
        use respire_protocol::credentials::{CredentialRequest, CredentialOperation, CredentialError, CREDENTIAL_SCHEMA_V};
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let _root = EnvRestore::set("RSRS_DATA_DIR", Some(root.to_str().ok_or_else(|| anyhow::anyhow!("UTF-8 path"))?));
        let _direct = EnvRestore::set("RSRS_SUPER", Some(""));
        let _file = EnvRestore::set("RSRS_SUPER_FILE", Some(""));
        let account = format!("login-{}", uuid::Uuid::new_v4().simple());
        write_auth_super(&account, "env", "A3-transaction")?;
        assert_eq!(read_auth_super(&account, "env")?.as_deref(), Some("A3-transaction"));
        login::write(&account, "env", "login-control", None, "continuation")?;
        assert_eq!(login::read(&account, "env", "login-control")?.as_deref(), Some("continuation"));
        login::remove(&account, "env", "login-control", "continuation")?;
        key_control::persist(&account, "env", "key-control", "k1")?;
        key_control::replace(&account, "env", "k1", "k2")?;
        assert_eq!(key_control::read(&account, "env", "key-control")?.as_deref(), Some("k2"));
        key_control::remove(&account, "env", "key-control", "k2")?;
        let session = serde_json::json!({"vault_version":4, "keyring_account":account, "keyring_backend":"env"});
        assert!(read_session_credentials(&session).is_err());
        let mut request = CredentialRequest { credential_request:CREDENTIAL_SCHEMA_V,
            id:uuid::Uuid::new_v4().to_string(), service:"other".into(), account:format!("super:{account}"),
            backend:"env".into(), operation:CredentialOperation::Read };
        for operation in [CredentialOperation::Read, CredentialOperation::ReadConfigured,
            CredentialOperation::Write("x".into()), CredentialOperation::Delete] {
            request.operation = operation;
            assert!(matches!(host::execute(&request), Err(CredentialError::Invalid)));
        }
        for key in ["super:legacy-fixture", "invalid:login-fixture", "super:login-../escape",
            "super:login-fixture:other", &format!("super:login-{}", "a".repeat(128))] {
            assert!(ephemeral_read(key).is_err());
            assert!(ephemeral_write(key, "x").is_err());
            assert!(ephemeral_remove(key).is_err());
        }
        let _external = EnvRestore::set("RSRS_SUPER", Some("A3-external"));
        assert_eq!(read_session_credentials(&session)?.0.as_deref(), Some("A3-external"));
        remove_auth_material(&account, "env", "A3-transaction", None)?;
        assert_eq!(std::fs::read_dir(root.join("runtime/autostart/.env-custody"))?.count(), 0);
        let v1 = serde_json::json!({"vault_version":1, "pass":"v1-password"});
        assert_eq!(read_session_credentials(&v1)?.1.as_deref(), Some("v1-password"));
        Ok(())
    }
}
