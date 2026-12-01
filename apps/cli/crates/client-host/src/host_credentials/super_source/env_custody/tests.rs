#[cfg(target_os = "linux")]
mod linux {
    use super::super::*;
    use crate::env::test_support::{EnvRestore, ENV_LOCK};
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn deferred_report() -> SweepReport {
        SweepReport {
            skipped_reason: Some("unverifiable recovery journal; slots preserved"),
            ..SweepReport::default()
        }
    }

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
        assert_eq!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?, SweepReport { removed: 1, ..SweepReport::default() });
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
        let report = sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?;
        assert_eq!(report, SweepReport { skipped_entries: 1, ..SweepReport::default() });
        assert_eq!(fs::read(&temporary)?, b"not-private");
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
        let assert_invalid_directory = || {
            assert!(sweep_expired_in(directory, SystemTime::now()).is_err());
            assert!(ephemeral_read(key).is_err());
            assert!(ephemeral_write(key, "replacement").is_err());
            assert!(ephemeral_remove(key).is_err());
        };
        fs::set_permissions(directory, fs::Permissions::from_mode(0o755))?;
        assert_invalid_directory();
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
        fs::remove_dir(directory)?;
        symlink(&root, directory)?;
        assert_invalid_directory();
        Ok(())
    }
    #[test]
    fn valid_abandoned_custody_is_swept_while_invalid_siblings_are_preserved() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let root = tempfile::tempdir()?; let root = root.path().canonicalize()?;
        let _root = EnvRestore::set("RSRS_DATA_DIR", Some(root.to_str().context("UTF-8 path")?));
        let abandoned = "super:login-abandoned";
        ephemeral_write(abandoned, "abandoned-secret")?;
        let slot = slot_path(abandoned, false)?;
        let temporary = slot.with_file_name(format!(".tmp-{}", uuid::Uuid::new_v4()));
        let retired = slot.with_file_name("interrupted.retiring");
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
        let directory = slot.parent().context("slot directory")?;
        let public = directory.join("public.slot");
        fs::write(&public, b"public")?;
        fs::set_permissions(&public, fs::Permissions::from_mode(0o644))?;
        let link = directory.join("link.slot");
        symlink(&public, &link)?;
        let subdir = retired_path(&slot);
        fs::create_dir(&subdir)?;
        let oversized = directory.join(".tmp-oversized");
        OpenOptions::new().write(true).create_new(true).mode(0o600).open(&oversized)?
            .set_len(MAX_SLOT_BYTES + 1)?;

        let report = sweep_expired_in(directory, SystemTime::now())?;
        assert_eq!(report, SweepReport { removed: 3, skipped_entries: 4, skipped_reason: None });
        assert_eq!(fs::read(&public)?, b"public");
        assert_eq!(fs::metadata(&public)?.mode() & 0o777, 0o644);
        assert_eq!(fs::read_link(&link)?, public);
        assert!(subdir.is_dir());
        assert_eq!(fs::metadata(&oversized)?.len(), MAX_SLOT_BYTES + 1);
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
            assert_eq!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?, deferred_report());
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
                assert_eq!(sweep_expired_in(directory, SystemTime::now())?, deferred_report(), "{name}: {value}");
                assert!(slot.try_exists()?);
            }
            fs::remove_file(journal)?;
        }
        for (name, value) in [&cases[0], &cases[1], &cases[4]] {
            let journal = root.join("runtime/autostart").join(name);
            fs::write(&journal, serde_json::to_vec(value)?)?;
            assert_eq!(sweep_expired_in(directory, SystemTime::now())?, SweepReport { removed: 1, ..SweepReport::default() });
            ephemeral_write(key, "pending-secret")?;
            File::options().write(true).open(&slot)?.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - ORPHAN_TTL - Duration::from_secs(1)))?;
            fs::remove_file(journal)?;
        }
        symlink(&slot, &record)?;
        assert_eq!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?, deferred_report());
        assert!(slot.try_exists()?);
        fs::remove_file(&record)?;
        fs::create_dir(&record)?;
        assert_eq!(sweep_expired_in(slot.parent().context("slot directory")?, SystemTime::now())?, deferred_report());
        assert_eq!(ephemeral_read(key)?.as_deref(), Some("pending-secret"));
        fs::remove_dir(&record)?;
        let results = record.with_file_name("account-results");
        fs::remove_dir(&results)?;
        symlink(&root, &results)?;
        assert_eq!(sweep_expired_in(directory, SystemTime::now())?, deferred_report());
        assert!(slot.try_exists()?);
        fs::remove_file(&results)?;
        fs::write(&results, b"not a directory")?;
        assert_eq!(sweep_expired_in(directory, SystemTime::now())?, deferred_report());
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
        let owned = serde_json::json!({"schema_version":1, "operation_id":uuid::Uuid::new_v4(),
            "sent":true, "candidate":{"keyring_account":"login-race"}});
        for (value, expected) in [
            (serde_json::json!({}), RetireOutcome::UnverifiableJournals),
            (owned, RetireOutcome::Preserved),
        ] {
            fs::write(&journal, serde_json::to_vec(&value)?)?;
            assert_eq!(retire_if_unowned_expired(root.path(), &path, &name, meta.dev(), meta.ino(),
                SystemTime::now())?, expected);
        }
        fs::remove_file(journal)?;
        fs::remove_file(&path)?;
        let fresh = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        assert_ne!(fresh.metadata()?.ino(), meta.ino());
        fresh.set_times(fs::FileTimes::new().set_modified(SystemTime::now() - ORPHAN_TTL))?;
        assert_eq!(retire_if_unowned_expired(root.path(), &path, &name, meta.dev(), meta.ino(), SystemTime::now())?, RetireOutcome::Preserved);
        fresh.set_times(fs::FileTimes::new().set_modified(SystemTime::now()))?; let current = fresh.metadata()?;
        assert_eq!(retire_if_unowned_expired(root.path(), &path, &name, current.dev(), current.ino(), SystemTime::now())?, RetireOutcome::Preserved);
        assert!(path.try_exists()?);
        Ok(())
    }
    #[test]
    fn env_totp_round_trips_through_key_control_and_host_requests() -> Result<()> {
        use crate::host_credentials::{self as host, key_control};
        use respire_protocol::credentials::{CredentialError, CredentialOperation, CredentialRequest, CREDENTIAL_SCHEMA_V};
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow::anyhow!("env lock poisoned"))?;
        let root = tempfile::tempdir()?;
        let root_path = root.path().canonicalize()?;
        let _root = EnvRestore::set("RSRS_DATA_DIR", Some(root_path.to_str().context("UTF-8 path")?));
        let account = "login-totp-fixture";
        let value = "totp-fixture";
        key_control::persist(account, "env", "totp", value)?;
        assert_eq!(key_control::read(account, "env", "totp")?.as_deref(), Some(value));
        key_control::remove(account, "env", "totp", value)?;
        assert_eq!(key_control::read(account, "env", "totp")?, None);

        let mut request = CredentialRequest {
            credential_request: CREDENTIAL_SCHEMA_V,
            id: uuid::Uuid::new_v4().to_string(),
            service: "rsrs".into(),
            account: format!("totp:{account}"),
            backend: "env".into(),
            operation: CredentialOperation::Write(value.into()),
        };
        assert_eq!(host::execute(&request)?, None);
        request.operation = CredentialOperation::Read;
        assert_eq!(host::execute(&request)?.as_deref(), Some(value));

        let slot = slot_path(&request.account, false)?;
        let directory = slot.parent().context("slot directory")?;
        let owner = directory.with_file_name("key-control.json");
        fs::write(&owner, serde_json::to_vec(&serde_json::json!({
            "schema_version":1, "operation_id":uuid::Uuid::new_v4(),
            "sent":true, "candidate":{"keyring_account":account}
        }))?)?;
        File::options().write(true).open(&slot)?.set_times(
            fs::FileTimes::new().set_modified(SystemTime::now() - ORPHAN_TTL))?;
        assert_eq!(sweep_expired_in(directory, SystemTime::now())?, SweepReport::default());
        assert_eq!(host::execute(&request)?.as_deref(), Some(value));

        request.operation = CredentialOperation::Delete;
        assert_eq!(host::execute(&request)?, None);
        request.operation = CredentialOperation::Read;
        assert!(matches!(host::execute(&request), Err(CredentialError::NoEntry)));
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
        assert_eq!(CUSTODY_SLOTS, &["super", "pass", "login-control", "key-control", "legacy-secret", "totp"]);
        assert_eq!(owned.len(), cases.len() * CUSTODY_SLOTS.len());
        for (_, _, account) in &cases {
            for prefix in CUSTODY_SLOTS {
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

#[cfg(not(target_os = "linux"))]
mod non_linux {
    use super::super::*;
    #[test]
    fn env_custody_is_rejected_off_linux() -> Result<()> {
        assert!(ephemeral_read("super:login-fixture").unwrap_err().to_string().contains("supported only on Linux"));
        assert!(ephemeral_write("super:login-fixture", "secret").unwrap_err().to_string().contains("supported only on Linux"));
        assert!(ephemeral_remove("super:login-fixture").unwrap_err().to_string().contains("supported only on Linux"));
        Ok(())
    }
}
