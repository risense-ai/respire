use super::*;

#[test]
fn launch_context_uses_verified_library_owner_independently_of_cloud_session() -> Result<()> {
    const CHILD: &str = "RESPIRE_TEST_NATIVE_LOCAL_OWNER";
    const TEST: &str = "startup_identity::local_owner_tests::launch_context_uses_verified_library_owner_independently_of_cloud_session";
    if std::env::var_os(CHILD).is_none() {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("native-owner-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root)?;
        let result = (|| -> Result<()> {
            let mut child = std::process::Command::new(std::env::current_exe()?);
            child.args(["--exact", TEST, "--nocapture"]).env_clear();
            for key in ["SystemRoot", "WINDIR", "PATH", "SystemDrive"] {
                if let Some(value) = std::env::var_os(key) {
                    child.env(key, value);
                }
            }
            child
                .env(CHILD, "1")
                .env("HOME", &root)
                .env("USERPROFILE", &root)
                .env("APPDATA", &root)
                .env("LOCALAPPDATA", &root)
                .env("TEMP", &root)
                .env("TMP", &root)
                .env("RSRS_DATA_DIR", &root)
                .env("RSRS_CORE_TEST_MODE", "1");
            anyhow::ensure!(
                child.status()?.success(),
                "native owner regression child failed"
            );
            Ok(())
        })();
        fs::remove_dir_all(root)?;
        return result;
    }
    let profile = respire_app::service::data_dir().canonicalize()?;
    let ownership = respire_app::lock::LibraryLock::try_acquire(&profile)?;
    let store = respire_app::service::create_local_library(&ownership)?;
    let account = respire_app::auth::profile_identity(&profile)?;
    assert_ne!(account, hash(profile.display().to_string().as_bytes()));
    assert_eq!(current_context(19873)?.account_id, account);
    for user in ["synthetic-cloud-a", "synthetic-cloud-b"] {
        fs::write(
            profile.join("session.json"),
            serde_json::to_vec(&json!({"user":user, "vault_version":4}))?,
        )?;
        assert_ne!(account, hash(user.as_bytes()));
        assert_eq!(current_context(19873)?.account_id, account);
    }
    fs::write(profile.join("session.json"), b"{malformed-cloud")?;
    assert_eq!(current_context(19873)?.account_id, account);
    let metadata = local_metadata_identity(&profile)?;
    assert_eq!(metadata.account_id.as_ref(), Some(&account));
    assert!(metadata.session_sha256.is_none());
    for kind in [respire_protocol::metadata_control::HostOfflineRead::MetadataStatus,
        respire_protocol::metadata_control::HostOfflineRead::AgentConfigRead] {
        assert_eq!(offline_read_context(19873, kind)?.account_id, account);
    }
    fs::remove_file(profile.join("session.json"))?;
    assert_eq!(current_context(19873)?.account_id, account);
    drop(store);
    drop(ownership);
    Ok(())
}
