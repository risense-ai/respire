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
        )?
        .account_id,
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

#[test]
fn unsupported_identity_requires_exact_rejection_exit_and_empty_stdout() {
    let diagnostic = concat!(
        "unsupported Runtime argument: --profile-identity-internal; use the CLI or Client2 for host operations\n",
        "Usage: rsrs-runtime serve [--allow-lan] [--host 127.0.0.1] [--port 15169] [--data-dir DIR] [--supervised] [--foreground]\n",
        "       rsrs-runtime --version\n\n",
    ).as_bytes();
    assert!(unsupported_identity(Some(2), true, diagnostic));
    for exit in [None, Some(0), Some(1), Some(137)] {
        assert!(!unsupported_identity(exit, true, diagnostic));
    }
    assert!(!unsupported_identity(Some(2), false, diagnostic));
    for other in [
        b"".as_slice(),
        b"private fixture secret",
        &diagnostic[..diagnostic.len() - 1],
    ] {
        assert!(!unsupported_identity(Some(2), true, other));
    }
    let error = read_identity(&mut Cursor::new([])).expect_err("empty response must fail");
    assert!(empty_identity_response(&error));
    for partial in [&[0][..], &[0, 0, 0, 1, b'{'][..]] {
        assert!(!empty_identity_response(
            &read_identity(&mut Cursor::new(partial)).expect_err("partial response must fail")
        ));
    }
}

#[test]
fn identity_diagnostic_bounds_retention_and_drains_the_complete_pipe() -> Result<()> {
    let mut stderr = Cursor::new(vec![b'x'; 65536]);
    let prefix = identity_diagnostic(&mut stderr)?;
    assert_eq!(prefix.len(), 1025);
    assert_eq!(stderr.position(), 65536);
    assert!(!unsupported_identity(Some(2), true, &prefix));
    Ok(())
}
