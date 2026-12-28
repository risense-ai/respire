//! Host admission against synthetic authenticated health, without a cloud session.
#[path = "../../test-support/loopback_http.rs"]
mod loopback_http;

use anyhow::{ensure, Context, Result};
use respire_host_control::lifecycle_io::AccountRuntimeExpectation;
use serde_json::json;
use std::time::Duration;

#[test]
fn keyless_host_startup() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let server = loopback_http::Server::bind()?;
    let address = server.addr();
    ensure!(address.ip().is_loopback() && address.port() != 15169);
    std::env::set_var("RSRS_DATA_DIR", dir.path());
    std::env::set_var("HOME", dir.path());
    std::env::set_var("USERPROFILE", dir.path());
    // Keep another listener alive so a default-port probe cannot accidentally pass.
    let configured_default = loopback_http::Server::bind()?;
    ensure!(configured_default.addr() != address);
    std::env::set_var("RSRS_RPC_PORT", configured_default.addr().port().to_string());
    std::env::set_var("RSRS_RPC_TOKEN", "synthetic-local-bearer");
    let owner = serde_json::from_value(json!({"server":"respire","bin":"fixture","pid":42,"v":1,
        "installation_root":dir.path(),"data_dir":dir.path(),"url":format!("http://{address}"),
        "account_id":"synthetic","instance_id":"offline","generation":7,
        "store_ready":true,"credential_state":"required"}))?;
    let ready = json!({"status":"ready","instance_id":"offline","account_id":"synthetic",
        "pid":42,"generation":7,"data_dir":dir.path(),"store_ready":true,
        "capabilities":["readiness.v1"],
        "readiness":{"local":"ready","migration":"none","sync":"unbound"}});
    let startup = AccountRuntimeExpectation::Startup;
    for (index, (field, value, allowed)) in [
        ("generation", json!(8), false),
        ("readiness", ready["readiness"].clone(), true),
        ("readiness", ready["readiness"].clone(), true),
        (
            "readiness",
            json!({"local":"ready","migration":"none","sync":"locked"}),
            true,
        ),
        (
            "readiness",
            json!({"local":"ready","migration":"required","sync":"unavailable"}),
            false,
        ),
        ("readiness", json!(null), false),
        (
            "readiness",
            json!({"local":"ready","migration":"unknown","sync":"unavailable"}),
            false,
        ),
        ("status", json!("starting"), false),
        ("store_ready", json!(false), false),
        ("generation", json!(8), false),
        ("account_id", json!("other"), false),
        ("instance_id", json!("replacement"), false),
        ("pid", json!(43), false),
        ("data_dir", json!(dir.path().join("other")), false),
        ("capabilities", json!([]), false),
    ].into_iter().enumerate() {
        let expectation = if index < 2 {
            AccountRuntimeExpectation::LockedAfterFullLogout
        } else { startup };
        let mut health = ready.clone();
        health[field] = value;
        std::thread::scope(|scope| -> Result<()> {
            let worker = scope.spawn(|| expectation.confirm_credentials(&owner));
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut requests = 0;
            while !worker.is_finished() {
                ensure!(std::time::Instant::now() < deadline, "discovery did not finish");
                if let Some(request) = server.recv_timeout(Duration::from_millis(10))? {
                    ensure!(request.url() == "/v1/health");
                    ensure!(request.header("Authorization") == Some("Bearer synthetic-local-bearer"));
                    request.reply(health.to_string())?;
                    requests += 1;
                }
            }
            ensure!(requests > 0, "missing discovery");
            let result = worker
                .join()
                .map_err(|_| anyhow::anyhow!("startup panicked"))?;
            ensure!(result.is_ok() == allowed, "{field}: {result:?}");
            Ok(())
        })?;
    }
    for prefix in ["RSRS", "ONEMEMORY", "RESPIRE"] {
        for suffix in ["RPC_TOKEN", "CLIENT_ONLY", "NO_AUTOSTART"] {
            std::env::remove_var(format!("{prefix}_{suffix}"));
        }
    }
    let token_path = dir.path().join("runtime/token");
    ensure!(!token_path.try_exists()?);
    std::thread::scope(|scope| -> Result<()> {
        let worker = scope.spawn(|| startup.confirm_credentials(&owner));
        let public = server
            .recv_timeout(Duration::from_secs(3))?
            .context("missing public health")?;
        ensure!(public.url() == "/v1/health" && public.header("Authorization").is_none());
        public.reply(
            json!({"status":"ready","pid":42,"instance_id":"offline","generation":7,
            "store_ready":true,"capabilities":["readiness.v1"]})
            .to_string(),
        )?;
        let private = server
            .recv_timeout(Duration::from_secs(3))?
            .context("missing private health")?;
        let token = std::fs::read_to_string(&token_path)?;
        ensure!(
            token.len() == 64
                && private.header("Authorization") == Some(format!("Bearer {token}").as_str())
        );
        private.reply(ready.to_string())?;
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("startup panicked"))?
    })?;
    assert!(!dir.path().join("session.json").try_exists()?);

    // Concurrent first launches must all use the same atomically published file.
    let fresh = tempfile::tempdir()?;
    std::env::set_var("RSRS_DATA_DIR", fresh.path());
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|scope| -> Result<()> {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    respire_commands::net_rpc::load_or_create_token()
                })
            })
            .collect();
        for worker in workers {
            let token = worker
                .join()
                .map_err(|_| anyhow::anyhow!("token worker panicked"))??;
            ensure!(token == std::fs::read_to_string(fresh.path().join("runtime/token"))?);
        }
        Ok(())
    })?;
    ensure!(std::fs::read_dir(fresh.path().join("runtime"))?.count() == 1);
    Ok(())
}
