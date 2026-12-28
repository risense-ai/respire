use anyhow::{Context, Result};
use respire_host_control::VerifiedRuntime;
use sha2::Digest;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires RESPIRE_IDENTITY_OLD and RESPIRE_IDENTITY_CURRENT frozen native images"]
fn native_identity_admission_preserves_profile() -> Result<()> {
    let old = std::env::var_os("RESPIRE_IDENTITY_OLD").context("set the frozen old image")?;
    let current =
        std::env::var_os("RESPIRE_IDENTITY_CURRENT").context("set both native identity images")?;
    let root = tempfile::tempdir()?;
    let profile = root.path().canonicalize()?;
    let previous = std::env::var_os("RSRS_DATA_DIR");
    // This opt-in native test runs alone with test-threads=1 in its own process.
    std::env::set_var("RSRS_DATA_DIR", &profile);
    struct Restore(Option<std::ffi::OsString>);
    impl Drop for Restore {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => std::env::set_var("RSRS_DATA_DIR", value),
                None => std::env::remove_var("RSRS_DATA_DIR"),
            }
        }
    }
    let _restore = Restore(previous);
    let marker = profile.join("retained-original");
    std::fs::write(&marker, b"synthetic original bytes")?;
    let old =
        VerifiedRuntime::verify_selected(&PathBuf::from(old).canonicalize()?, "native-old", 15169)?;
    let failure = old
        .serving_identity(&profile, &profile, Instant::now() + Duration::from_secs(10))
        .expect_err("old private identity must refuse");
    assert!(
        failure
            .to_string()
            .starts_with("profile_identity_unsupported:"),
        "{failure}"
    );
    assert_eq!(std::fs::read(&marker)?, b"synthetic original bytes");
    assert_eq!(
        std::fs::read_dir(&profile)?.count(),
        1,
        "old refusal must precede maintenance"
    );
    let current = VerifiedRuntime::verify_selected(
        &PathBuf::from(current).canonicalize()?,
        "native-current",
        15169,
    )?;
    let identity =
        current.serving_identity(&profile, &profile, Instant::now() + Duration::from_secs(10))?;
    assert_eq!(
        identity.account_id,
        hex::encode(sha2::Sha256::digest(
            profile.display().to_string().as_bytes()
        ))
    );
    println!(
        "old_sha256={} current_sha256={} old_error={failure}",
        old.sha256(),
        current.sha256()
    );
    assert!(!identity.local_store_ready);
    assert_eq!(std::fs::read(&marker)?, b"synthetic original bytes");
    assert_eq!(
        std::fs::read_dir(&profile)?.count(),
        1,
        "identity admission must not create maintenance or profile state"
    );
    Ok(())
}
