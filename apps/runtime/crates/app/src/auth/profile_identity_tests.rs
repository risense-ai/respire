#![cfg(test)]

use super::*;

#[test]
fn verified_local_owner_survives_cloud_hints_but_rejects_store_owner_tampering() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let profile = isolate.path().canonicalize()?;
    let lock = crate::lock::LibraryLock::try_acquire(&profile)?;
    let store = crate::service::create_local_library(&lock)?;
    let expected = hex::encode(Sha256::digest(b"local"));
    assert_eq!(profile_identity(&profile)?, expected);
    for bytes in [
        br#"{"user":"alice"}"#.as_slice(),
        br#"{"user":"mallory"}"#,
        b"{corrupt",
    ] {
        std::fs::write(profile.join("session.json"), bytes)?;
        assert_eq!(profile_identity(&profile)?, expected);
    }
    std::fs::remove_file(profile.join("session.json"))?;
    assert_eq!(profile_identity(&profile)?, expected);
    drop(store);
    let connection = rusqlite::Connection::open(profile.join("rsrs.db"))?;
    let raw: String = connection.query_row(
        "SELECT value FROM meta WHERE key='preview.store.scope.v1'",
        [],
        |r| r.get(0),
    )?;
    let mut receipt: serde_json::Value = serde_json::from_str(&raw)?;
    receipt["scope"]["owner"] = serde_json::json!("mallory");
    connection.execute(
        "UPDATE meta SET value=? WHERE key='preview.store.scope.v1'",
        [serde_json::to_string(&receipt)?],
    )?;
    drop(connection);
    assert!(
        profile_identity(&profile).is_err(),
        "damaged local authority must not become a profile or cloud identity"
    );
    Ok(())
}
