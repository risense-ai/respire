#![cfg(test)]
use super::super::lan_auth::*;
use super::lan_auth_support::{isolated, ENV_TOKEN, TOKEN_ENV, WRONG};
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::{fs, sync::Barrier, thread};

#[test]
fn ipv4_bind_policy() -> Result<()> {
    for (host, addr) in [
        ("127.0.0.1", "127.0.0.1:32100"),
        ("localhost", "127.0.0.1:32100"),
        ("127.0.0.2", "127.0.0.2:32100"),
    ] {
        assert_eq!(validate_host_policy(host, false)?, BindPolicy::Loopback(host.into()));
        assert_eq!(resolve_bind_addr(host, false, 32100)?, addr.parse()?);
    }
    assert_eq!(validate_host_policy("127.0.0.1", true)?, BindPolicy::AllowLan);
    assert_eq!(resolve_bind_addr("127.0.0.1", true, 32100)?, "0.0.0.0:32100".parse()?);
    for (host, allow_lan) in ["0.0.0.0", "::", "::1", "[::1]", "192.168.1.10"]
        .map(|host| (host, false))
        .into_iter()
        .chain(["localhost", "127.0.0.2", "0.0.0.0", "192.168.1.10"].map(|host| (host, true)))
    {
        assert!(validate_host_policy(host, allow_lan).is_err(), "{host} {allow_lan}");
        assert!(resolve_bind_addr(host, allow_lan, 32100).is_err(), "{host} {allow_lan}");
    }
    Ok(())
}

#[test]
fn hash_round_trip_rotation_and_revoke() -> Result<()> {
    isolated(module_path!(), "hash_round_trip_rotation_and_revoke", || {
        let path = lan_token_hash_path();
        let mut last_salt = String::new();
        let mut previous: Option<(String, [u8; 32])> = None;
        for _ in 0..2 {
            let token = reset_lan_token().expect("reset LAN token");
            let record = fs::read_to_string(&path)?;
            let (salt, digest) = record
                .strip_prefix("v1:sha256:")
                .and_then(|record| record.split_once(':'))
                .context("salted record")?;
            assert_eq!(salt.len(), 32);
            assert_ne!(salt, last_salt);
            assert!(!record.contains(&token));
            let mut expected = Sha256::new();
            expected.update(hex::decode(salt)?);
            expected.update(token.as_bytes());
            assert_eq!(hex::encode(expected.finalize()), digest);
            assert_eq!(lan_token_source()?, LanTokenSource::Hash);
            let fingerprint = verify_lan_token(&token).context("reset token should verify")?;
            assert!(lan_record_is_current(&fingerprint));
            assert!(verify_lan_token(WRONG).is_none());
            if let Some((old, fingerprint)) = previous.take() {
                assert!(verify_lan_token(&old).is_none());
                assert!(!lan_record_is_current(&fingerprint));
            }
            last_salt = salt.to_owned();
            previous = Some((token, fingerprint));
        }
        let (token, fingerprint) = previous.context("rotated token")?;
        revoke_lan_token().expect("revoke LAN token");
        assert!(!path.try_exists()?);
        assert_eq!(lan_token_source()?, LanTokenSource::None);
        assert!(verify_lan_token(&token).is_none());
        assert!(!lan_record_is_current(&fingerprint));
        Ok(())
    })
}

#[test]
fn env_token_precedence_validation_and_management() -> Result<()> {
    isolated(module_path!(), "env_token_precedence_validation_and_management", || {
        let hash_token = reset_lan_token().expect("reset before environment override");
        let original = fs::read(lan_token_hash_path())?;
        for invalid in ["short", &format!("{ENV_TOKEN} "), &format!("{ENV_TOKEN}\t"), &format!("{ENV_TOKEN}\x7f")] {
            std::env::set_var(TOKEN_ENV, invalid);
            let error = require_lan_token_configured().expect_err("invalid environment token");
            assert!(error.to_string().contains(TOKEN_ENV));
            assert!(verify_lan_token(&hash_token).is_none());
        }
        std::env::set_var(TOKEN_ENV, ENV_TOKEN);
        assert_eq!(lan_token_source()?, LanTokenSource::Env);
        assert!(verify_lan_token(ENV_TOKEN).is_some());
        assert!(verify_lan_token(&hash_token).is_none());
        assert!(matches!(reset_lan_token(), Err(TokenManageError::ManagedByEnv)));
        assert!(matches!(revoke_lan_token(), Err(TokenManageError::ManagedByEnv)));
        assert_eq!(fs::read(lan_token_hash_path())?, original);
        Ok(())
    })
}

#[test]
fn corrupt_oversized_and_linked_records_fail_closed() -> Result<()> {
    isolated(module_path!(), "corrupt_oversized_and_linked_records_fail_closed", || {
        let token = reset_lan_token().expect("reset before corrupting record");
        let path = lan_token_hash_path();
        let valid = fs::read(&path)?;
        let mut oversized = valid.clone();
        oversized.resize(513, b'x');
        for (record, message) in [
            (b"malformed".as_slice(), "invalid LAN token record"),
            (&oversized, "LAN token record is too large"),
        ] {
            fs::write(&path, record)?;
            assert_eq!(require_lan_token_configured().expect_err(message).to_string(), message);
            assert!(verify_lan_token(&token).is_none());
        }
        #[cfg(unix)]
        {
            let target = path.with_file_name("real-token.hash");
            fs::write(&target, &valid)?;
            fs::remove_file(&path)?;
            std::os::unix::fs::symlink(&target, &path)?;
            assert!(matches!(reset_lan_token(), Err(TokenManageError::Internal(_))));
            assert!(matches!(revoke_lan_token(), Err(TokenManageError::Internal(_))));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            let runtime = path.parent().context("fixture runtime directory")?;
            let profile = runtime.parent().context("fixture profile")?;
            let target = profile.join("real-runtime");
            fs::write(&path, &valid)?;
            fs::rename(runtime, &target)?;
            let output = std::process::Command::new("cmd.exe")
                .current_dir(profile)
                .args(["/d", "/c", "mklink", "/j", "runtime", "real-runtime"])
                .output()?;
            anyhow::ensure!(output.status.success(), "could not create fixture junction: {output:?}");
            assert_ne!(fs::symlink_metadata(runtime)?.file_attributes() & 0x400, 0);
            assert!(matches!(reset_lan_token(), Err(TokenManageError::Internal(_))));
            assert!(matches!(revoke_lan_token(), Err(TokenManageError::Internal(_))));
            assert_eq!(fs::read(target.join("lan_token.hash"))?, valid);
        }
        let error = require_lan_token_configured().expect_err("linked record");
        assert!(error.to_string().contains("symlink") || error.to_string().contains("reparse point"));
        assert!(verify_lan_token(&token).is_none());
        #[cfg(windows)]
        fs::remove_dir(path.parent().context("fixture junction")?)?;
        Ok(())
    })
}

#[test]
fn concurrent_resets_publish_one_current_token() -> Result<()> {
    isolated(module_path!(), "concurrent_resets_publish_one_current_token", || {
        let path = lan_token_hash_path();
        let barrier = Barrier::new(8);
        let tokens = thread::scope(|scope| {
            let jobs: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        reset_lan_token().expect("concurrent reset")
                    })
                })
                .collect();
            jobs.into_iter().map(|job| job.join().expect("reset worker")).collect::<Vec<_>>()
        });
        assert_eq!(tokens.iter().collect::<std::collections::BTreeSet<_>>().len(), tokens.len());
        assert_eq!(tokens.iter().filter(|token| verify_lan_token(token).is_some()).count(), 1);
        assert_eq!(fs::read_dir(path.parent().context("runtime directory")?)?.count(), 1);
        Ok(())
    })
}
