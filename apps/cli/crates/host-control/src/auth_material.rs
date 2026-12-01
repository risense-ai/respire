//! Host-owned v4 generation and credential custody for keygen and registration.
use anyhow::{ensure, Context, Result};
use respire_client_host::host_credentials::{read_auth_super, write_auth_super, write_auth_password, remove_auth_material};
use respire_crypto::crypto;
use respire_protocol::HostAuthKeygenMaterial;
use serde_json::Value;

/// Normalize only a new auth source, before freezing any operation identity.
/// Interrupted operations retain their original session and journal for explicit recovery.
pub fn prepare_source(takeover: &respire_client_host::lock::LibraryLock) -> Result<bool> {
    use respire_client_host::lock::LibraryLock;
    use std::time::Duration;
    let (root, profile) = respire_client_host::config::control_roots()?;
    ensure!(takeover.protects(&root.join("runtime/takeover"))?,
        "host_preparation_required: auth source requires installation takeover ownership");
    let path = profile.join("session.json");
    let Some(original) = crate::maintenance::private_io::bounded_bytes(&path, 65536)? else { return Ok(false); };
    let session: Value = serde_json::from_slice(&original).context("invalid auth source session")?;
    let factor_free = |value: &Value| ["pass", "super", "secret", "secret_key"]
        .iter().all(|field| value.get(*field).is_none());
    if factor_free(&session) { return Ok(false); }
    let journal = respire_client_host::paths::client_config_path().with_file_name(".login-recovery.json");
    ensure!(!journal.try_exists()?,
        "host_recovery_required: source factors and an existing login journal require explicit recovery; originals retained");
    ensure!(respire_client_host::host_credentials::legacy_session_needs_migration(&session),
        "host_preparation_required: this inline source format has no host canonicalization path; original session retained");
    ensure!(crate::lifecycle_io::probe_runtime()?.is_none() && !crate::lifecycle_io::endpoint_path().try_exists()?,
        "host_preparation_required: release the source Runtime owner before canonicalizing inline factors");
    let root = root.canonicalize()?;
    let profile = profile.canonicalize()?;
    let _root_lock = LibraryLock::acquire(&root, Duration::from_secs(1))?;
    let _profile_lock = if root == profile { None } else {
        Some(LibraryLock::acquire(&profile, Duration::from_secs(1))?)
    };
    ensure!(crate::maintenance::private_io::bounded_bytes(&path, 65536)?.as_deref() == Some(original.as_slice()),
        "host_preparation_required: auth source changed before exclusive preparation");
    let migrated = crate::lifecycle_io::migrate_legacy_session_under_takeover(takeover)?;
    let bytes = crate::maintenance::private_io::bounded_bytes(&path, 65536)?
        .context("host_preparation_required: canonical auth source is missing")?;
    let canonical: Value = serde_json::from_slice(&bytes)?;
    ensure!(migrated && factor_free(&canonical)
        && ["vault_version", "kdf_salt", "wrapped_urk", "urk_nonce"].iter()
            .all(|field| canonical[*field] == session[*field]),
        "host_preparation_required: source canonicalization did not preserve the original vault");
    Ok(true)
}

/// Generate only for a newly admitted operation, never when reconnecting to an existing one.
pub fn generate() -> Result<HostAuthKeygenMaterial> {
    generate_with_options(false)
}

/// Generate a new v4 vault, optionally forcing headless `"env"` backend when `no_keyring` is true.
pub fn generate_with_options(no_keyring: bool) -> Result<HostAuthKeygenMaterial> {
    let super_password = crypto::generate_secret_key();
    let urk = crypto::generate_key();
    let kdf_salt = crypto::random_hex(16);
    let kek = crypto::derive_rsrs_kek(&super_password, &kdf_salt)?;
    let (urk_nonce, wrapped) = crypto::wrap_key(&urk, &kek)?;
    let backend = respire_client_host::host_credentials::select_auth_backend(no_keyring)?;
    Ok(HostAuthKeygenMaterial { kdf_salt, wrapped_urk: format!("{}{wrapped}", crypto::RSRS_PREFIX),
        urk_nonce, super_password, keyring_account: format!("login-{}", uuid::Uuid::new_v4().simple()),
        keyring_backend: backend.to_owned() })
}

/// The caller holds operation ownership and durably records public material before the write.
/// Never serialize the entire material into that record: it contains the plaintext Super Key.
pub fn persist(material: &HostAuthKeygenMaterial, before_write: impl FnOnce() -> Result<()>) -> Result<()> {
    validate(material)?;
    before_write()?;
    write_auth_super(&material.keyring_account, &material.keyring_backend, &material.super_password)
}

/// Registration has already recorded its password-slot intent under the same operation owner.
pub fn persist_password(material: &HostAuthKeygenMaterial, password: &str) -> Result<()> {
    validate(material)?;
    ensure!(read_auth_super(&material.keyring_account, &material.keyring_backend)?.as_deref()
        == Some(material.super_password.as_str()), "host registration Super Key persist is missing");
    write_auth_password(&material.keyring_account, &material.keyring_backend, password)
}

/// Retire only newly generated, receipt-owned slots, never a reused source vault.
/// Supply the expected registration password to preserve any conflicting password slot.
pub fn remove(material: &HostAuthKeygenMaterial, password: Option<&str>) -> Result<()> {
    validate(material)?;
    remove_auth_material(&material.keyring_account, &material.keyring_backend,
        &material.super_password, password)
}

/// Reconnect using the exact public candidate and credential slot; never generate a replacement.
pub fn load(candidate: &Value) -> Result<HostAuthKeygenMaterial> {
    load_with(candidate, read_auth_super)
}

/// Reuse an existing session before publishing transaction custody.
pub fn load_reused_session(session: &Value) -> Result<HostAuthKeygenMaterial> {
    load_with(session, |account, backend| {
        if backend == "env" { respire_client_host::host_credentials::resolve_env_super() }
        else { read_auth_super(account, backend) }
    })
}

fn load_with(candidate: &Value,
    read_super: impl FnOnce(&str, &str) -> Result<Option<String>>) -> Result<HostAuthKeygenMaterial> {
    let field = |name: &str| -> Result<String> {
        Ok(candidate[name].as_str().filter(|value| !value.is_empty())
            .with_context(|| format!("host auth candidate is missing {name}"))?.to_owned())
    };
    let keyring_account = field("keyring_account")?;
    let keyring_backend = field("keyring_backend")?;
    let super_password = read_super(&keyring_account, &keyring_backend)?
        .context("host auth candidate credential is missing; retain the original operation")?;
    let material = HostAuthKeygenMaterial { kdf_salt: field("kdf_salt")?, wrapped_urk: field("wrapped_urk")?,
        urk_nonce: field("urk_nonce")?, super_password, keyring_account, keyring_backend };
    validate(&material)?;
    Ok(material)
}

fn validate(material: &HostAuthKeygenMaterial) -> Result<()> {
    ensure!(material.keyring_account.starts_with("login-") && material.keyring_account.len() <= 128
        && material.keyring_account.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "invalid host auth credential account");
    ensure!(respire_client_host::host_credentials::is_supported_auth_backend(&material.keyring_backend),
        "host auth requires supported credentials");
    ensure!(!material.super_password.is_empty(), "host auth material is missing its Super Key");
    let wrapped = material.wrapped_urk.strip_prefix(crypto::RSRS_PREFIX)
        .context("new host auth material requires the current crypto namespace")?;
    let kek = crypto::derive_rsrs_kek(&material.super_password, &material.kdf_salt)?;
    crypto::unwrap_key(wrapped, &material.urk_nonce, &kek)
        .context("host auth credential does not unlock its candidate")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use sha2::{Digest, Sha256};

    #[test]
    fn custody_sweep_rejects_an_unrelated_lock() -> Result<()> {
        const CHILD: &str = "RSRS_TEST_SWEEP_LOCK_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let root = tempfile::tempdir()?;
            let module = module_path!().split_once("::").context("missing test module")?.1;
            let name = format!("{module}::custody_sweep_rejects_an_unrelated_lock");
            let output = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", &name, "--test-threads=1"]).env(CHILD, "1")
                .env("RSRS_DATA_DIR", root.path().canonicalize()?).output()?;
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return Ok(());
        }
        let root = respire_client_host::config::control_roots()?.0;
        let takeover = respire_client_host::lock::LibraryLock::acquire(
            &root.join("runtime/takeover"), std::time::Duration::from_secs(5))?;
        let unrelated = respire_client_host::lock::LibraryLock::acquire(
            &root.join("other"), std::time::Duration::from_secs(5))?;
        assert!(respire_client_host::host_credentials::sweep_expired_env_custody(&unrelated).is_err());
        let report = respire_client_host::host_credentials::sweep_expired_env_custody(&takeover)?;
        assert_eq!(report.removed, 0);
        assert_eq!(report.skipped_entries, 0);
        assert!(report.skipped_reason.is_none());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn takeover_serializes_sweep_with_journal_and_slot_publication() -> Result<()> {
        use std::{io::{BufRead, BufReader, Read}, process::{Command, Stdio}, time::{Duration, SystemTime}};
        const CHILD: &str = "RSRS_TEST_SERIALIZED_SWEEP_CHILD";
        let module = module_path!().split_once("::").context("missing test module")?.1;
        let name = format!("{module}::takeover_serializes_sweep_with_journal_and_slot_publication");
        let stage = std::env::var(CHILD).ok();
        if stage.is_none() {
            let root = tempfile::tempdir()?;
            let mut child = Command::new(std::env::current_exe()?);
            child.args(["--exact", &name, "--test-threads=1"]).env(CHILD, "publish")
                .env("RSRS_DATA_DIR", root.path().canonicalize()?);
            for name in ["RSRS_SUPER", "RSRS_SUPER_FILE", "RSRS_NO_KEYRING",
                "ONEMEMORY_SUPER", "ONEMEMORY_SUPER_FILE", "ONEMEMORY_NO_KEYRING",
                "RESPIRE_SUPER", "RESPIRE_SUPER_FILE", "RESPIRE_NO_KEYRING"] {
                child.env_remove(name);
            }
            let output = child.output()?;
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return Ok(());
        }
        let root = respire_client_host::config::control_roots()?.0;
        let takeover = crate::maintenance::takeover_lock()?;
        if stage.as_deref() == Some("sweep") {
            let report = respire_client_host::host_credentials::sweep_expired_env_custody(&takeover)?;
            assert_eq!(report.removed, 0);
            assert_eq!(report.skipped_entries, 0);
            assert!(report.skipped_reason.is_none());
            return Ok(());
        }
        let mut child = Command::new(std::env::current_exe()?);
        child.args(["--exact", &name, "--test-threads=1", "--nocapture"]).env(CHILD, "sweep")
            .stdout(Stdio::piped()).stderr(Stdio::piped());
        for name in ["RSRS_SUPER", "RSRS_SUPER_FILE", "RSRS_NO_KEYRING",
            "ONEMEMORY_SUPER", "ONEMEMORY_SUPER_FILE", "ONEMEMORY_NO_KEYRING",
            "RESPIRE_SUPER", "RESPIRE_SUPER_FILE", "RESPIRE_NO_KEYRING"] {
            child.env_remove(name);
        }
        let mut child = child.spawn()?;
        let mut stderr = BufReader::new(child.stderr.take().context("child stderr")?);
        let mut line = String::new();
        stderr.read_line(&mut line)?;
        assert!(line.contains("memory library is locked"), "{line}");
        assert!(child.try_wait()?.is_none());
        let material = generate_with_options(true)?;
        let record = root.join("runtime/autostart/offline-keygen.json");
        std::fs::create_dir_all(record.parent().context("journal parent")?)?;
        persist(&material, || {
            std::fs::write(&record, serde_json::to_vec(&serde_json::json!({
                "schema":1,"operation_id":uuid::Uuid::new_v4(),"stage":"sent",
                "material":{"keyring_account":material.keyring_account}}))?)?;
            Ok(())
        })?;
        let slot = root.join("runtime/autostart/.env-custody").join(format!("{:x}.slot",
            Sha256::digest(format!("super:{}", material.keyring_account).as_bytes())));
        std::fs::File::options().write(true).open(&slot)?.set_times(std::fs::FileTimes::new()
            .set_modified(SystemTime::now() - Duration::from_secs(61)))?;
        drop(takeover);
        stderr.read_to_string(&mut line)?;
        let output = child.wait_with_output()?;
        assert!(output.status.success(), "{line}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        assert!(slot.try_exists()?);
        assert_eq!(read_auth_super(&material.keyring_account, "env")?.as_deref(), Some(material.super_password.as_str()));
        remove(&material, None)?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn isolated_env_test(name: &str) -> Result<bool> {
        const CHILD: &str = "RSRS_TEST_ISOLATED_AUTH";
        if std::env::var(CHILD).ok().as_deref() == Some(name) { return Ok(false); }
        let root = tempfile::tempdir()?;
        let root = root.path().canonicalize()?;
        let module = module_path!().split_once("::").context("missing test module")?.1;
        let mut child = std::process::Command::new(std::env::current_exe()?);
        child.args(["--exact", &format!("{module}::{name}"), "--test-threads=1"])
            .env(CHILD, name).env("RSRS_DATA_DIR", root);
        for name in ["RSRS_SUPER", "RSRS_SUPER_FILE", "RSRS_NO_KEYRING",
            "ONEMEMORY_SUPER", "ONEMEMORY_SUPER_FILE", "ONEMEMORY_NO_KEYRING",
            "RESPIRE_SUPER", "RESPIRE_SUPER_FILE", "RESPIRE_NO_KEYRING"] {
            child.env_remove(name);
        }
        let output = child.output()?;
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        Ok(true)
    }

    #[cfg(target_os = "linux")]
    fn public_candidate(material: &HostAuthKeygenMaterial) -> Value {
        serde_json::json!({"vault_version":4,"kdf_salt":material.kdf_salt,
            "wrapped_urk":material.wrapped_urk,"urk_nonce":material.urk_nonce,
            "keyring_account":material.keyring_account,"keyring_backend":material.keyring_backend})
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn persist_password_rejects_missing_slot_even_when_env_super_matches() -> Result<()> {
        if isolated_env_test("persist_password_rejects_missing_slot_even_when_env_super_matches")? { return Ok(()); }
        let material = generate_with_options(true)?;
        let candidate = public_candidate(&material);
        std::env::set_var("RSRS_SUPER", &material.super_password);
        assert!(read_auth_super(&material.keyring_account, "env")?.is_none());
        assert!(persist_password(&material, "registration-password").is_err());
        assert!(respire_client_host::host_credentials::read_auth_password(&material.keyring_account, "env")?.is_none());
        assert!(load(&candidate).is_err());
        let reused = load_reused_session(&candidate)?;
        assert_eq!(reused.super_password, material.super_password);
        assert_eq!(public_candidate(&reused), candidate);
        persist(&material, || Ok(()))?;
        std::env::remove_var("RSRS_SUPER");
        assert!(load_reused_session(&candidate).is_err());
        std::env::set_var("RSRS_SUPER", crypto::generate_secret_key());
        assert!(load_reused_session(&candidate).is_err());
        assert_eq!(load(&candidate)?.super_password, material.super_password);
        remove(&material, None)?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn interrupted_registration_record_survives_explicit_custody_sweep() -> Result<()> {
        use respire_client_host::host_credentials::{read_auth_password, sweep_expired_env_custody};
        use std::{fs, time::{Duration, SystemTime}};
        if isolated_env_test("interrupted_registration_record_survives_explicit_custody_sweep")? { return Ok(()); }
        let root = respire_client_host::config::control_roots()?.0;
        let takeover = crate::maintenance::takeover_lock()?;
        let material = generate_with_options(true)?;
        let candidate = public_candidate(&material);
        let operation_id = uuid::Uuid::new_v4();
        let results = root.join("runtime/autostart/account-results");
        fs::create_dir_all(&results)?;
        persist(&material, || {
            fs::write(results.join(format!("{operation_id}.registration.json")),
                serde_json::to_vec(&serde_json::json!({"operation_id":operation_id,"candidate":candidate}))?)?;
            Ok(())
        })?;
        let password = "registration-password";
        persist_password(&material, password)?;
        let orphan = generate_with_options(true)?;
        persist(&orphan, || Ok(()))?;
        let directory = root.join("runtime/autostart/.env-custody");
        for entry in fs::read_dir(&directory)? {
            fs::File::options().write(true).open(entry?.path())?.set_times(fs::FileTimes::new()
                .set_modified(SystemTime::now() - Duration::from_secs(25 * 60 * 60)))?;
        }
        assert_eq!(fs::read_dir(&directory)?.count(), 3);
        let report = sweep_expired_env_custody(&takeover)?;
        assert_eq!(report.removed, 1);
        assert_eq!(report.skipped_entries, 0);
        assert!(report.skipped_reason.is_none());
        assert_eq!(fs::read_dir(&directory)?.count(), 2);
        assert!(read_auth_super(&orphan.keyring_account, "env")?.is_none());
        assert_eq!(read_auth_super(&material.keyring_account, "env")?.as_deref(), Some(material.super_password.as_str()));
        assert_eq!(read_auth_password(&material.keyring_account, "env")?.as_deref(), Some(password));
        let recovered = load(&candidate)?;
        assert_eq!(recovered.super_password, material.super_password);
        assert_eq!(public_candidate(&recovered), candidate);
        remove(&material, Some(password))?;
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn headless_generation_is_rejected_off_linux() {
        assert!(generate_with_options(true).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn abandoned_env_auth_slot_is_swept_in_unrelated_process() -> Result<()> {
        const CHILD: &str = "RSRS_TEST_ABANDONED_AUTH_CHILD";
        let Some(stage) = std::env::var_os(CHILD) else {
            let root = tempfile::tempdir()?;
            let root = root.path().canonicalize()?;
            let module = module_path!().split_once("::").context("missing test module")?.1;
            let name = format!("{module}::abandoned_env_auth_slot_is_swept_in_unrelated_process");
            let directory = root.join("runtime/autostart/.env-custody");
            for stage in ["persist-orphan", "sweep-orphan", "persist-owned", "recover-owned"] {
                if matches!(stage, "sweep-orphan" | "recover-owned") {
                    let seconds = if stage == "recover-owned" { 25 * 60 * 60 } else { 61 };
                    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
                    for entry in std::fs::read_dir(&directory)? {
                        std::fs::File::options().write(true).open(entry?.path())?
                            .set_times(std::fs::FileTimes::new().set_modified(old))?;
                    }
                }
                let mut child = std::process::Command::new(std::env::current_exe()?);
                child.args(["--exact", &name, "--test-threads=1", "--nocapture"])
                    .env(CHILD, stage).env("RSRS_DATA_DIR", &root);
                for name in ["RSRS_SUPER", "RSRS_SUPER_FILE", "RSRS_NO_KEYRING",
                    "ONEMEMORY_SUPER", "ONEMEMORY_SUPER_FILE", "ONEMEMORY_NO_KEYRING",
                    "RESPIRE_SUPER", "RESPIRE_SUPER_FILE", "RESPIRE_NO_KEYRING"] {
                    child.env_remove(name);
                }
                let output = child.output()?;
                assert!(output.status.success(), "child {stage} failed: {}",
                    String::from_utf8_lossy(&output.stderr));
                assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                    "child {stage} did not execute the selected test");
                if stage == "sweep-orphan" { assert_eq!(std::fs::read_dir(&directory)?.count(), 0); }
            }
            assert_eq!(std::fs::read_dir(directory)?.count(), 0);
            return Ok(());
        };
        let root = respire_client_host::config::control_roots()?.0;
        let takeover = respire_client_host::lock::LibraryLock::acquire(
            &root.join("runtime/takeover"), std::time::Duration::from_secs(5))?;
        let record = root.join("runtime/autostart/offline-keygen.json");
        if stage == "persist-orphan" || stage == "persist-owned" {
            let material = generate_with_options(true)?;
            assert_eq!(material.keyring_backend, "env");
            let candidate = serde_json::json!({"schema":1,"operation_id":uuid::Uuid::new_v4(),"stage":"sent", "material":{
                "vault_version":4, "kdf_salt":material.kdf_salt, "wrapped_urk":material.wrapped_urk,
                "urk_nonce":material.urk_nonce, "keyring_account":material.keyring_account,
                "keyring_backend":material.keyring_backend},
                "super_sha256":format!("{:x}", Sha256::digest(material.super_password.as_bytes()))});
            persist(&material, || {
                if stage == "persist-owned" { std::fs::write(&record, serde_json::to_vec(&candidate)?)?; }
                Ok(())
            })?;
            assert_eq!(record.try_exists()?, stage == "persist-owned");
        } else if stage == "sweep-orphan" {
            assert!(!record.try_exists()?);
            let report = respire_client_host::host_credentials::sweep_expired_env_custody(&takeover)?;
            assert_eq!(report.removed, 1);
            assert_eq!(report.skipped_entries, 0);
            assert!(report.skipped_reason.is_none());
        } else {
            assert_eq!(stage, "recover-owned");
            let report = respire_client_host::host_credentials::sweep_expired_env_custody(&takeover)?;
            assert_eq!(report.removed, 0);
            assert_eq!(report.skipped_entries, 0);
            assert!(report.skipped_reason.is_none());
            let candidate: Value = serde_json::from_slice(&std::fs::read(&record)?)?;
            assert_eq!(candidate["stage"], "sent");
            let material = load(&candidate["material"])?;
            assert_eq!(format!("{:x}", Sha256::digest(material.super_password.as_bytes())), candidate["super_sha256"]);
            remove(&material, None)?;
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn env_auth_recovers_sent_material_in_a_second_process() -> Result<()> {
        const CHILD: &str = "RSRS_TEST_AUTH_MATERIAL_CHILD";
        let Some(stage) = std::env::var_os(CHILD) else {
            let root = tempfile::tempdir()?;
            let root = root.path().canonicalize()?;
            let module = module_path!().split_once("::").context("missing test module")?.1;
            let name = format!("{module}::env_auth_recovers_sent_material_in_a_second_process");
            for stage in ["persist", "recover"] {
                let mut child = std::process::Command::new(std::env::current_exe()?);
                child.args(["--exact", &name, "--test-threads=1", "--nocapture"])
                    .env(CHILD, stage).env("RSRS_DATA_DIR", &root);
                for name in ["RSRS_SUPER", "RSRS_SUPER_FILE", "RSRS_NO_KEYRING",
                    "ONEMEMORY_SUPER", "ONEMEMORY_SUPER_FILE", "ONEMEMORY_NO_KEYRING",
                    "RESPIRE_SUPER", "RESPIRE_SUPER_FILE", "RESPIRE_NO_KEYRING"] {
                    child.env_remove(name);
                }
                let output = child.output()?;
                assert!(output.status.success(), "child {stage} failed: {}",
                    String::from_utf8_lossy(&output.stderr));
                assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                    "child {stage} did not execute the selected test: {}", String::from_utf8_lossy(&output.stdout));
            }
            assert_eq!(std::fs::read_dir(root.join("runtime/autostart/.env-custody"))?.count(), 0);
            return Ok(());
        };
        let root = respire_client_host::config::control_roots()?.0;
        let record = root.join("sent-candidate.json");
        if stage == "persist" {
            let material = generate_with_options(true)?;
            assert_eq!(material.keyring_backend, "env");
            let candidate = serde_json::json!({"schema":1,"operation_id":uuid::Uuid::new_v4(),"stage":"sent", "material":{
                "vault_version":4, "kdf_salt":material.kdf_salt, "wrapped_urk":material.wrapped_urk,
                "urk_nonce":material.urk_nonce, "keyring_account":material.keyring_account,
                "keyring_backend":material.keyring_backend},
                "super_sha256":format!("{:x}", Sha256::digest(material.super_password.as_bytes()))});
            persist(&material, || {
                std::fs::write(&record, serde_json::to_vec(&candidate)?)?;
                Ok(())
            })?;
        } else {
            assert_eq!(stage, "recover");
            let candidate: Value = serde_json::from_slice(&std::fs::read(&record)?)?;
            assert_eq!(candidate["stage"], "sent");
            let material = load(&candidate["material"])?;
            assert_eq!(format!("{:x}", Sha256::digest(material.super_password.as_bytes())), candidate["super_sha256"]);
            let slot = root.join("runtime/autostart/.env-custody").join(format!("{:x}.slot",
                Sha256::digest(format!("super:{}", material.keyring_account).as_bytes())));
            assert!(slot.is_file());
            remove(&material, None)?;
            assert!(!slot.try_exists()?);
            assert!(read_auth_super(&material.keyring_account, "env")?.is_none());
        }
        Ok(())
    }
}
