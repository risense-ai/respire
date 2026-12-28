use super::*;
use std::io::Cursor;

fn response() -> ProfileIdentity {
    ProfileIdentity {
        schema_version: 1,
        installation_root: "/synthetic/root".into(),
        profile: "/synthetic/profile".into(),
        account_id: "a".repeat(64),
        local_store_ready: true,
        helper_pid: 4242,
        helper_birth: "19".into(),
    }
}

#[test]
fn verified_local_owner_is_independent_of_cloud_or_profile_hash() -> Result<()> {
    let value = response();
    assert_eq!(
        validate(
            value,
            Path::new("/synthetic/root"),
            Path::new("/synthetic/profile"),
            4242,
            "19"
        )?.account_id,
        "a".repeat(64)
    );
    Ok(())
}

#[test]
fn rejects_scope_helper_schema_and_account_substitution() {
    for mutation in 0..8 {
        let mut value = response();
        match mutation {
            0 => value.schema_version = 2,
            1 => value.installation_root = "/foreign/root".into(),
            2 => value.profile = "/foreign/profile".into(),
            3 => value.helper_pid += 1,
            4 => value.helper_birth = "20".into(),
            5 => value.account_id.clear(),
            6 => value.account_id = "A".repeat(64),
            _ => value.account_id = "x".repeat(64),
        }
        assert!(validate(
            value,
            Path::new("/synthetic/root"),
            Path::new("/synthetic/profile"),
            4242,
            "19"
        )
        .is_err());
    }
}

#[test]
fn fixed_read_rejects_malformed_truncated_and_oversized_frames() -> Result<()> {
    let bytes = serde_json::to_vec(&serde_json::json!({
        "schema_version": 1, "installation_root": "/synthetic/root", "profile": "/synthetic/profile",
        "account_id": "a".repeat(64), "local_store_ready": true, "helper_pid": 4242, "helper_birth": "19",
    }))?;
    let mut frame = Vec::new();
    crate::exchange::append_request_frame(&mut frame, &bytes)?;
    assert_eq!(
        read_identity(&mut Cursor::new(&frame))?.account_id,
        "a".repeat(64)
    );
    for length in [0, 3, frame.len() - 1] {
        assert!(read_identity(&mut Cursor::new(&frame[..length])).is_err());
    }
    for length in [0u32, MAX_FRAME as u32 + 1] {
        assert!(read_identity(&mut Cursor::new(length.to_be_bytes())).is_err());
    }
    let mut invalid = Vec::new();
    crate::exchange::append_request_frame(&mut invalid, b"private-invalid-json")?;
    assert_eq!(
        read_identity(&mut Cursor::new(invalid))
            .err()
            .context("expected refusal")?
            .to_string(),
        "invalid profile identity response"
    );
    Ok(())
}
