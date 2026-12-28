#![cfg(test)]

use anyhow::{Context, Result};
use respire_app::{
    auth, lock::LibraryLock, service, transport::local::LocalStore, MemoryEngine, SessionKeys,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

#[path = "sync_child_fixture.rs"]
mod fixture;
const TEST: &str = "runtime_http::v1::operations::sync::child_tests::http_bind_targets_only_the_active_migrated_child";
const CHILD: &str = "RSRS_P399_HTTP_CHILD";
const TOKEN: &str = "synthetic-p399-bearer";
const WAIT: Duration = Duration::from_secs(15);

#[test]
fn http_bind_targets_only_the_active_migrated_child() -> Result<()> {
    if std::env::var_os(CHILD).is_none() {
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        #[cfg(windows)]
        let root = {
            let root =
                respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
                    &root,
                )?;
            respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_runtime_parent(
                &root,
            )?;
            root.to_str()
                .and_then(|p| p.strip_prefix(r"\\?\"))
                .map(std::path::PathBuf::from)
                .unwrap_or(root)
        };
        fs::create_dir_all(root.join("home"))?;
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, "1")
            .env("RSRS_CORE_TEST_MODE", "1")
            .env("HOME", root.join("home"))
            .env("USERPROFILE", root.join("home"))
            .env("RSRS_DATA_DIR", &root)
            .env_remove("RSRS_DEFAULT_DATA_DIR")
            .env_remove("RSRS_RPC_TOKEN")
            .env_remove("RSRS_ADDR")
            .env_remove("RSRS_TOKEN")
            .spawn()?;
        let deadline = Instant::now() + 4 * WAIT;
        loop {
            if let Some(status) = child.try_wait()? {
                anyhow::ensure!(status.success(), "child HTTP fixture failed: {status}");
                anyhow::ensure!(
                    fs::read(root.join("finished"))? == b"verified",
                    "fixture did not finish"
                );
                return Ok(());
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("child HTTP fixture timed out");
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    run()
}

fn run() -> Result<()> {
    let root = service::data_dir().canonicalize()?;
    let remote =
        tiny_http::Server::http("127.0.0.1:0").map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let address = format!("http://{}", remote.server_addr());
    let (alpha, beta, password) = fixture::migrate(&root, &address)?;
    let token = crate::net_rpc::token_path();
    fs::create_dir_all(token.parent().context("token parent")?)?;
    fs::write(token, TOKEN)?;
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let (ready, started) = std::sync::mpsc::channel();
    let profile = root.clone();
    let dispatch = thread::spawn(move || -> Result<()> {
        let lock = LibraryLock::acquire(&profile, WAIT)?;
        let (store, _) = service::open_runtime_store(&lock)?;
        let mut dispatcher =
            crate::runtime_http::start_owner_dispatch().context("dispatcher unavailable")?;
        ready.send(())?;
        while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
            stopped.recv_timeout(Duration::from_millis(2))
        {
            dispatcher.tick(Some(&store), &lock);
        }
        Ok(())
    });
    let run = (|| -> Result<()> {
        started.recv_timeout(WAIT)?;
        crate::rpc_serve::mark_http_fixture_ready();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
                let bound = listener.local_addr()?;
                let app = crate::runtime_http::router(bound);
                let server = tokio::spawn(async move {
                    axum::serve(
                        crate::network::Listener(listener),
                        app.into_make_service_with_connect_info::<crate::network::Peer>(),
                    )
                    .await
                });
                let result = tokio::task::spawn_blocking(move || {
                    verify(bound, remote, &alpha, &beta, &password)
                })
                .await;
                server.abort();
                let _ = server.await;
                result?
            })
    })();
    drop(stop);
    dispatch
        .join()
        .map_err(|_| anyhow::anyhow!("dispatcher panicked"))??;
    run?;
    fs::write(root.join("finished"), b"verified")?;
    Ok(())
}

fn verify(
    bound: std::net::SocketAddr,
    remote: tiny_http::Server,
    alpha: &str,
    beta: &str,
    password: &str,
) -> Result<()> {
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .timeout(WAIT)
        .build();
    let base = format!("http://{bound}");
    let post = |body: Value| {
        agent
            .post(&format!("{base}/v1/sync/trigger"))
            .set("Authorization", &format!("Bearer {TOKEN}"))
            .send_json(body)
    };
    let account = format!("{:x}", Sha256::digest(b"alice"));
    let history = fixture::device_history(&service::data_dir(), alpha, beta)?;
    // Beta is selected at conversion. A request naming alpha must not bind beta.
    assert!(matches!(
        post(json!({"space_id":alpha,"bind_account_id":account})),
        Err(ureq::Error::Status(409, _))
    ));
    fixture::activate(bound, alpha)?;
    for body in [
        json!({}),
        json!({"space_id":beta}),
        json!({"space_id":"main"}),
        json!({"bind_account_id":account}),
        json!({"space_id":alpha}),
    ] {
        assert!(matches!(post(body), Err(ureq::Error::Status(409, _))));
    }
    assert!(remote.recv_timeout(Duration::from_millis(50))?.is_none());
    let wait_state = |accepted: Value, expected: &str| -> Result<()> {
        let operation = accepted["operation_id"].as_str().context("operation id")?;
        let deadline = Instant::now() + WAIT;
        loop {
            let status: Value = agent
                .get(&format!("{base}/v1/operations/{operation}"))
                .set("Authorization", &format!("Bearer {TOKEN}"))
                .call()?
                .into_json()?;
            if matches!(
                status["state"].as_str(),
                Some("completed" | "failed" | "cancelled")
            ) {
                assert_eq!(status["state"], expected);
                return Ok(());
            }
            anyhow::ensure!(Instant::now() < deadline, "sync timeout");
            thread::sleep(Duration::from_millis(5));
        }
    };
    let accepted: Value = post(json!({"space_id":alpha,"bind_account_id":account}))?.into_json()?;
    let request = remote.recv_timeout(WAIT)?.context("missing capabilities")?;
    assert_eq!(request.url(), "/sync/capabilities");
    request.respond(tiny_http::Response::empty(404))?;
    let request = remote.recv_timeout(WAIT)?.context("missing initial pull")?;
    assert!(request.url().starts_with("/pull"));
    fixture::activate(bound, beta)?;
    request.respond(tiny_http::Response::from_string(
        json!({"blobs":[],"total":0}).to_string(),
    ))?;
    wait_state(accepted, "cancelled")?;
    assert!(remote.recv_timeout(Duration::from_millis(50))?.is_none());
    fixture::activate(bound, alpha)?;
    for (round, bind) in [true, false, true].into_iter().enumerate() {
        if round == 1 {
            let edited = agent
                .patch(&format!("{base}/v1/memories/alpha"))
                .set("Authorization", &format!("Bearer {TOKEN}"))
                .send_json(json!({"space_id":alpha,"content":"synthetic child edited"}))?;
            assert_eq!(edited.status(), 200);
        }
        let mut body = json!({"space_id":alpha});
        if bind {
            body["bind_account_id"] = json!(account);
        }
        let accepted = post(body)?;
        assert_eq!(accepted.status(), 202);
        let accepted: Value = accepted.into_json()?;
        fixture::serve_sync(&remote, round == 0, round < 2)?;
        wait_state(accepted, "completed")?;
    }
    check_cloud_expiry(&agent, &base, &remote, alpha, password, &wait_state)?;
    fixture::check_queues(&service::data_dir(), alpha, beta)?;
    assert_eq!(
        fixture::device_history(&service::data_dir(), alpha, beta)?,
        history
    );
    println!("Observed HTTP: mismatched/missing child 409; bind/sync/rebind alpha 202 -> completed; parent/beta untouched");
    Ok(())
}

fn check_cloud_expiry(
    agent: &ureq::Agent,
    base: &str,
    remote: &tiny_http::Server,
    alpha: &str,
    password: &str,
    wait_state: impl Fn(Value, &str) -> Result<()>,
) -> Result<()> {
    let post = || {
        agent
            .post(&format!("{base}/v1/sync/trigger"))
            .set("Authorization", &format!("Bearer {TOKEN}"))
            .send_json(json!({"space_id":alpha}))
    };
    let get = |path: &str| {
        agent
            .get(&format!("{base}{path}"))
            .set("Authorization", &format!("Bearer {TOKEN}"))
            .call()
    };
    // The real transport's 401 clears only the matching cloud session.
    for logout in [false, true] {
        if logout {
            fixture::unlock(&service::data_dir(), password)?;
        }
        let accepted = post()?;
        assert_eq!(accepted.status(), 202);
        let accepted: Value = accepted.into_json()?;
        let request = remote
            .recv_timeout(WAIT)?
            .context("missing expiry boundary")?;
        assert_eq!(request.url(), "/sync/capabilities");
        if logout {
            auth::logout(false)?;
            request.respond(tiny_http::Response::empty(404))?;
        } else {
            request.respond(tiny_http::Response::empty(401))?;
        }
        wait_state(accepted.clone(), "cancelled")?;
        assert!(!service::readonly_mode());
        assert!(
            remote.recv_timeout(Duration::from_millis(50))?.is_none(),
            "expired worker sent another request"
        );
        assert_eq!(get("/v1/spaces/main/members")?.status(), 200);
        assert_eq!(get("/v1/memories/alpha")?.status(), 200);
        let operation = accepted["operation_id"].as_str().context("operation id")?;
        assert_eq!(get(&format!("/v1/operations/{operation}"))?.status(), 200);
        let events = get(&format!("/v1/operations/{operation}/events"))?.into_string()?;
        assert!(events.contains("event: cancelled"));
        assert!(matches!(post(), Err(ureq::Error::Status(409, _))));
    }
    println!("Observed cloud expiry/logout: cancelled SSE and receipt 200; members/memory 200; new sync 409; no subsequent cloud request");
    Ok(())
}
