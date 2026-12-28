//! Resolve local identity through the same Runtime selected for the operation.
use anyhow::{Context, Result};
use respire_host_control::VerifiedRuntime;
use std::path::Path;

pub(super) fn selected_runtime() -> Result<VerifiedRuntime> {
    if let Some(selected) = crate::embedding::selection() {
        return selected.verify();
    }
    let port = crate::net_rpc::rpc_port();
    if respire_client_host::env::var_os("RSRS_RUNTIME_BIN").is_some() {
        let binary = crate::rpc::resolve_runtime_executable()?.canonicalize()?;
        return VerifiedRuntime::verify_selected(&binary, "explicit", port);
    }
    if let Some(binary) = crate::runtime_fetch::managed_runtime_path()? {
        let manifest =
            crate::runtime_fetch::read_manifest()?.context("Runtime manifest is missing")?;
        return VerifiedRuntime::verify_installed(
            &binary.canonicalize()?,
            &manifest.sha256,
            &manifest.version,
            port,
        );
    }
    let owner = crate::rpc::probe_runtime()?.context("no selected or verified serving Runtime")?;
    respire_host_control::lifecycle_io::verified_runtime_owner(&owner)
}

pub(super) fn runtime_for(binary: &Path, port: u16) -> Result<VerifiedRuntime> {
    let runtime = selected_runtime()?;
    anyhow::ensure!(
        runtime.path() == binary.canonicalize()? && runtime.port() == port,
        "serving identity Runtime differs from the selected launch image or port"
    );
    Ok(runtime)
}

pub(crate) fn serving_account(profile: &Path) -> Result<String> {
    let runtime = selected_runtime()?;
    let (root, _) = respire_client_host::config::control_roots()?;
    runtime.serving_account(&root, profile)
}

/// Local controls bind plaintext ownership. Legacy controls retain their cloud fence.
pub(crate) fn local_control_account(profile: &Path) -> Result<Option<String>> {
    let runtime = selected_runtime()?;
    let (root, _) = respire_client_host::config::control_roots()?;
    let identity = runtime.serving_identity(
        &root,
        profile,
        std::time::Instant::now() + std::time::Duration::from_secs(10),
    )?;
    if identity.local_store_ready {
        return Ok(Some(identity.account_id));
    }
    Ok(
        respire_client_host::identity::host_session_user_of_dir(profile, super::hash)?
            .map(|user| super::hash(user.as_bytes())),
    )
}

pub(crate) fn migrate_runtime_legacy_session(
    takeover: Option<&respire_client_host::lock::LibraryLock>,
) -> Result<bool> {
    if respire_client_host::settings::off_mode()? {
        return Ok(false);
    }
    let (_, profile) = respire_client_host::config::control_roots()?;
    if !profile.join("rsrs.db").try_exists()? && !profile.join("onememory.db").try_exists()? {
        return Ok(false);
    }
    let runtime = selected_runtime()?;
    respire_host_control::lifecycle_io::migrate_runtime_legacy_session(&runtime, takeover)
}

/// Plaintext metadata binds verified local ownership without opening cloud state.
pub(crate) fn metadata_identity(
    profile: &Path,
) -> Result<respire_protocol::metadata_control::HostMetadataIdentity> {
    if !profile.join("rsrs.db").try_exists()? && !profile.join("onememory.db").try_exists()? {
        return Ok(respire_protocol::metadata_control::metadata_identity(
            profile,
            super::hash,
        )?);
    }
    let runtime = selected_runtime()?;
    let (root, _) = respire_client_host::config::control_roots()?;
    let identity = runtime.serving_identity(
        &root,
        profile,
        std::time::Instant::now() + std::time::Duration::from_secs(10),
    )?;
    if identity.local_store_ready {
        return Ok(respire_protocol::metadata_control::HostMetadataIdentity {
            account_id: Some(identity.account_id),
            session_sha256: None,
        });
    }
    Ok(respire_protocol::metadata_control::metadata_identity(
        profile,
        super::hash,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_library_skips_historical_custody_before_runtime_selection() -> Result<()> {
        let _lock = crate::TEST_ENV_LOCK
            .lock()
            .map_err(|_| anyhow::anyhow!("test environment lock poisoned"))?;
        struct Restore(Vec<(&'static str, Option<std::ffi::OsString>)>);
        impl Drop for Restore {
            fn drop(&mut self) {
                for (key, value) in &self.0 {
                    match value {
                        Some(value) => std::env::set_var(key, value),
                        None => std::env::remove_var(key),
                    }
                }
            }
        }
        let _restore = Restore(
            ["RSRS_DATA_DIR", "RSRS_RUNTIME_BIN"]
                .into_iter()
                .map(|key| (key, std::env::var_os(key)))
                .collect(),
        );
        let root = tempfile::tempdir()?;
        std::env::set_var("RSRS_DATA_DIR", root.path());
        std::env::set_var("RSRS_RUNTIME_BIN", root.path().join("unavailable-runtime"));
        assert!(!migrate_runtime_legacy_session(None)?);
        assert!(!root.path().join("session.json").exists());
        assert!(!root.path().join("rsrs.db").exists());
        std::fs::write(
            root.path().join("onememory.db"),
            b"synthetic legacy presence",
        )?;
        assert!(migrate_runtime_legacy_session(None).is_err());
        Ok(())
    }
}
