use super::*;

#[test]
fn failed_off_mode_resume_retries_until_library_open_succeeds() -> Result<()> {
    let _serial = crate::TEST_ENV_LOCK.lock()
        .map_err(|_| anyhow::anyhow!("test environment lock poisoned"))?;
    struct Restore(Option<std::ffi::OsString>);
    impl Drop for Restore {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => std::env::set_var("RSRS_DATA_DIR", value),
                None => std::env::remove_var("RSRS_DATA_DIR"),
            }
        }
    }
    let _restore = Restore(std::env::var_os("RSRS_DATA_DIR"));
    let root = tempfile::tempdir()?;
    let profile = root.path().canonicalize()?;
    std::env::set_var("RSRS_DATA_DIR", &profile);
    let ownership = respire_app::lock::LibraryLock::acquire(&profile, Duration::from_secs(1))?;
    let database = profile.join("rsrs.db");
    let original = b"synthetic malformed database";
    std::fs::write(&database, original)?;
    let mut was_off = true;
    assert!(resume_runtime_library(&mut was_off, true, &ownership)?.is_none());
    for _ in 0..2 {
        assert!(resume_runtime_library(&mut was_off, false, &ownership).is_err());
        assert!(was_off, "failed resume must remain eligible for retry");
        assert_eq!(std::fs::read(&database)?, original);
    }
    std::fs::remove_file(&database)?;
    assert!(matches!(resume_runtime_library(&mut was_off, false, &ownership)?,
        Some(respire_app::auth::RuntimeStartup::Uninitialized)));
    assert!(!was_off);
    // A successful uninitialized result must not be reopened on every idle tick.
    std::fs::write(&database, original)?;
    assert!(resume_runtime_library(&mut was_off, false, &ownership)?.is_none());
    assert!(resume_runtime_library(&mut was_off, true, &ownership)?.is_none());
    assert!(was_off);
    assert!(resume_runtime_library(&mut was_off, false, &ownership).is_err());
    assert_eq!(std::fs::read(&database)?, original);
    Ok(())
}
