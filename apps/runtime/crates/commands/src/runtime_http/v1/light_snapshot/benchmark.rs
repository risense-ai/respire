#![cfg(test)]

use super::*;
use anyhow::{Context, Result};
use axum::response::IntoResponse;
use respire_app::{auth, service};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    process::{Command, Stdio},
};

const OBSERVER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../test-cases/fixtures/db/perf/io.py"
));

fn measure(run: impl FnOnce() -> Result<()>) -> Result<[u64; 3]> {
    let mut child = Command::new("py")
        .args(["-3", "-I", "-c", OBSERVER, &std::process::id().to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let result = (|| -> Result<_> {
        let mut sample = || -> Result<[u64; 3]> {
            child
                .stdin
                .as_mut()
                .context("observer input")?
                .write_all(b"?")?;
            let mut bytes = [0; 24];
            child
                .stdout
                .as_mut()
                .context("observer output")?
                .read_exact(&mut bytes)?;
            Ok(std::array::from_fn(|i| {
                u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap())
            }))
        };
        let start = sample()?;
        let before = sample()?;
        run()?;
        let after = sample()?;
        // Subtract the measured empty handshake (one pipe read and write).
        Ok(std::array::from_fn(|i| {
            (after[i] - before[i]) - (before[i] - start[i])
        }))
    })();
    let exit = child.wait()?;
    anyhow::ensure!(exit.success(), "I/O observer failed");
    result
}

#[test]
#[ignore = "isolated Windows #365 status benchmark"]
fn perf365_status() -> Result<()> {
    const CHILD: &str = "RSRS_PERF365_CHILD";
    if let Some(base) = std::env::var_os(CHILD) {
        return check_status(std::path::Path::new(&base));
    }
    let directory = tempfile::tempdir()?;
    let base = directory.path().canonicalize()?;
    let root =
        respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(&base)?;
    respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_runtime_parent(&root)?;
    let path = root.to_str().context("fixture root")?;
    let output = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "runtime_http::v1::light_snapshot::tests::benchmark::perf365_status",
            "--ignored",
            "--nocapture",
        ])
        .env(CHILD, &base)
        .env("HOME", &base)
        .env("USERPROFILE", &base)
        .env("RSRS_DATA_DIR", path.strip_prefix(r"\\?\").unwrap_or(path))
        .env("RSRS_CORE_TEST_MODE", "1")
        .env_remove("RSRS_RPC_TOKEN")
        .env_remove("RSRS_DEFAULT_DATA_DIR")
        .env_remove("RSRS_ADDR")
        .env_remove("RSRS_TOKEN")
        .output()?;
    let stdout = String::from_utf8(output.stdout)?;
    anyhow::ensure!(
        output.status.success() && stdout.matches("PERF365 ").count() == 2,
        "status benchmark failed: {stdout} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    print!("{stdout}");
    Ok(())
}

fn check_status(base: &std::path::Path) -> Result<()> {
    let profile = service::data_dir().canonicalize()?;
    assert!(profile.starts_with(base));
    let token = crate::net_rpc::token_path();
    fs::create_dir_all(token.parent().context("token parent")?)?;
    fs::write(&token, "synthetic-status")?;
    let (secret, _, salt, wrapped, nonce) = auth::new_vault_v4()?;
    let session = auth::write_session_json(
        &json!({"user":"fixture","vault_version":4,"kdf_salt":salt,"urk_nonce":nonce,"wrapped_urk":wrapped}),
    )?;
    auth::supply_runtime_session(respire_protocol::credentials::RuntimeUnlock {
        schema_version: respire_protocol::credentials::CREDENTIAL_SCHEMA_V,
        profile: profile.clone(),
        session_sha256: hex::encode(Sha256::digest(fs::read(session)?)),
        instance_id: uuid::Uuid::new_v4().to_string(),
        generation: 1,
        super_password: Some(secret),
        login_password: None,
        legacy_secret: None,
        provider_credentials: vec![],
    })?;
    let lock = LibraryLock::acquire(&profile, Duration::from_secs(5))?;
    let store = LocalStore::open(&profile.join("onememory.db"))?;
    crate::rpc_serve::mark_http_fixture_ready();
    let addr = "127.0.0.1:12345".parse()?;
    let parts = axum::http::Request::get("/v1/status/light")
        .header("host", "127.0.0.1:12345")
        .header("authorization", "Bearer synthetic-status")
        .body(())?
        .into_parts()
        .0;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let scope = runtime.block_on(transport::authorize(&parts, addr, addr))?;
    let mut previous = 0;
    let mut hash = Sha256::new();
    for count in [1000, 100000] {
        store.write_transaction(|| {
            for i in previous..count {
                let mut row = respire_app::StoredMemory::new_pending(
                    format!("perf-{i:06}"),
                    "fixture".into(),
                );
                row.updated_at = "2025-01-01T00:00:00.000Z".into();
                hash.update(row.id.as_bytes());
                hash.update(row.updated_at.as_bytes());
                assert!(store.put_synced(&row)?);
            }
            Ok(())
        })?;
        previous = count;
        let publication = measure(|| {
            refresh(Some(&store), &lock);
            Ok(())
        })?;
        let read = || -> Result<()> {
            assert_eq!(read_now(&scope, None, false)?["memory_count"], count);
            Ok(())
        };
        read()?;
        let cached = measure(|| {
            for _ in 0..100 {
                refresh(Some(&store), &lock);
                let slot = SNAPSHOT.lock().unwrap();
                assert_eq!(slot.as_ref().unwrap().counts(None)?.1.local_alive, count);
            }
            Ok(())
        })?;
        assert_eq!(cached, [0; 3]);
        // #359 retains per-read authority checks even for a warm snapshot.
        let authority = measure(|| {
            for _ in 0..100 {
                transport::with_scope(&scope, || Ok(()))?;
            }
            Ok(())
        })?;
        let authenticated = measure(|| {
            for _ in 0..100 {
                read()?;
            }
            Ok(())
        })?;
        assert_eq!(authenticated, authority, "additional warm snapshot I/O");
        fs::write(&token, "rotated-status")?;
        let revoked = read_now(&scope, None, false).unwrap_err();
        assert_eq!(revoked.body()["status"], 401);
        fs::write(&token, "synthetic-status")?;
        let other = profile.join("accounts").join("other");
        fs::create_dir_all(&other)?;
        let config = service::client_config_path();
        serde_json::to_writer(fs::File::create_new(&config)?, &json!({"data_dir": other}))?;
        let switched = read_now(&scope, None, false).unwrap_err();
        assert_eq!(switched.body()["status"], 503);
        fs::remove_file(config)?;
        read()?;
        let mut rejected_scopes = serde_json::Map::new();
        for mismatch in ["generation", "instance", "account", "vault_epoch"] {
            let mut stale = scope.clone();
            match mismatch {
                "generation" => stale.generation += 1,
                "instance" => stale.instance = uuid::Uuid::new_v4(),
                "account" => stale.account.push_str("-other"),
                _ => stale.vault_epoch = uuid::Uuid::new_v4(),
            }
            let status = read_now(&stale, None, false).unwrap_err().body()["status"].clone();
            assert_eq!(status, 401);
            rejected_scopes.insert(mismatch.to_owned(), status);
        }
        local::invalidate_status_snapshot();
        let problem = read_now(&scope, None, false).unwrap_err();
        let phases = || crate::runtime_http::v1::problem::diagnostics()["problem_phases"].clone();
        let mut expected = phases();
        expected["store_not_ready"] = json!(expected["store_not_ready"].as_u64().unwrap() + 1);
        let response = problem.into_response();
        assert_eq!(phases(), expected);
        assert_eq!(response.status(), 503);
        let body: Value = serde_json::from_slice(
            &runtime.block_on(axum::body::to_bytes(response.into_body(), 4096))?,
        )?;
        assert_eq!(
            body,
            json!({"status":503,"type":"about:blank","title":"Runtime unavailable","detail":"Runtime unavailable","code":"runtime_unavailable","retryable":true,"phase":"store_not_ready"})
        );
        refresh(Some(&store), &lock);
        read()?;
        println!(
            "PERF365 {}",
            json!({
                "rows": count,
                "publication_io": publication,
                "cached_io": cached,
                "authority_io": authority,
                "authenticated_io": authenticated,
                "rejected_scopes": rejected_scopes,
                "revoked_token_status": revoked.body()["status"],
                "changed_profile_status": switched.body()["status"],
                "republished_memory_count": count,
                "problem": body,
                "phases": expected,
                "sha256": hex::encode(hash.clone().finalize())
            })
        );
    }
    clear();
    auth::clear_runtime_session()?;
    Ok(())
}
