#[cfg(test)]
mod runtime_mcp_dispatch_tests {
use super::*;
use crate::host_hooks::McpHttpIn;
use crate::runtime_mcp::ToolPolicy;

static GATE_BARRIER: OnceLock<(String, Arc<std::sync::Barrier>)> = OnceLock::new();

struct QueueFixture {
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<Result<()>>>,
    pause: Arc<Mutex<Option<Arc<std::sync::Barrier>>>>,
}

impl QueueFixture {
    fn start() -> Result<Self> {
        let (tx, rx) = mpsc::channel::<Job>();
        JOB_TX.set(Mutex::new(tx)).map_err(|_| anyhow::anyhow!("queue already installed"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let pause = Arc::new(Mutex::new(None::<Arc<std::sync::Barrier>>));
        let paused = Arc::clone(&pause);
        let worker = std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(move || -> Result<()> {
            while !stopped.load(Ordering::Acquire) {
                let Ok(job) = rx.recv_timeout(Duration::from_millis(10)) else { continue; };
                let barrier = paused.lock().map_err(|_| anyhow::anyhow!("queue pause poisoned"))?.take();
                if let Some(barrier) = barrier {
                    barrier.wait();
                    barrier.wait();
                }
                assert!(job.mcp.is_some());
                if command_name(&job.args) == Some("sync") {
                    assert!(job.sync_context.is_some());
                    enqueue_manual(job);
                } else if job.deadline.start() {
                    let result = capture_authorized(&job.scope, job.args, job.mcp.as_ref());
                    job.reply.send(result).map_err(anyhow::Error::msg).context("queued reply")?;
                }
            }
            Ok(())
        })?;
        Ok(Self { stop, worker: Some(worker), pause })
    }
}

impl Drop for QueueFixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let result = worker.join().map_err(|_| anyhow::anyhow!("queue worker panicked"))
                .and_then(|result| result);
            assert!(result.is_ok(), "queue worker failed: {result:?}");
        }
        STOPPING.store(true, Ordering::Release);
        SYNC_CV.notify_all();
        let deadline = Instant::now() + Duration::from_secs(1);
        while FLIGHT_ON.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "sync fixture did not stop");
            std::thread::yield_now();
        }
    }
}

pub(super) fn before_gate(id: &str) {
    if let Some((_, barrier)) = GATE_BARRIER.get().filter(|(expected, _)| expected == id) {
        barrier.wait();
        barrier.wait();
    }
}

#[test]
fn authority_policy_and_receipts_reach_the_command_layer() -> Result<()> {
    const CHILD: &str = "RSRS_MCP_DISPATCH_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let root = tempfile::tempdir()?;
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "rpc_serve::runtime_mcp_dispatch_tests::authority_policy_and_receipts_reach_the_command_layer", "--nocapture"])
            .env_clear()
            .envs(std::env::vars_os().filter(|(key, _)| !key.to_string_lossy().starts_with("RSRS_")))
            .env(CHILD, "1").env("RSRS_DATA_DIR", root.path())
            .env("HOME", root.path()).env("USERPROFILE", root.path())
            .env("RSRS_CORE_TEST_MODE", "1")
            .output()?;
        anyhow::ensure!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "isolated MCP dispatch failed\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(());
    }
    let _serial = crate::TEST_ENV_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("test environment poisoned"))?;
    respire_app::service::install_runtime_profile(respire_app::service::data_dir());
    let ownership = respire_app::lock::LibraryLock::try_acquire(&respire_app::service::data_dir())?;
    respire_app::service::create_local_library(&ownership)?;
    mark_http_fixture_ready();
    let queue = QueueFixture::start()?;
    let mut context = McpHttpIn {
        method: "POST".into(),
        path: "/mcp".into(),
        origin: "http://127.0.0.1:1".into(),
        accept: "application/json".into(),
        body: String::new(),
        lan_fp: None,
        expected_scope: Some(current_scope()),
        policy: ToolPolicy::from_env().map_err(anyhow::Error::msg)?,
    };
    let live = context.expected_scope.clone().context("fixture scope")?;
    let denied_merge = execute_mcp_json(
        "memory_remember",
        &json!({"content":"combined", "merge_ids":"source-a,source-b"}),
        &context,
    ).expect_err("merge without forget permission must be denied");
    assert!(denied_merge.contains("memory_forget permission"), "{denied_merge}");
    for stale in [
        RuntimeRequestScope {
            account_id: "another-account".into(),
            ..live.clone()
        },
        RuntimeRequestScope {
            instance_id: "another-instance".into(),
            ..live.clone()
        },
        RuntimeRequestScope {
            generation: live.generation + 1,
            ..live.clone()
        },
    ] {
        context.expected_scope = Some(stale);
        let error = execute_mcp_json("memory_status", &json!({}), &context)
            .expect_err("stale MCP scope accepted");
        assert_eq!(
            serde_json::from_str::<Value>(&error)?["code"],
            "scope_mismatch"
        );
    }
    context.expected_scope = Some(live.clone());
    context.lan_fp = Some([0; 32]);
    let error = execute_mcp_json("memory_status", &json!({}), &context)
        .expect_err("revoked LAN fingerprint accepted");
    assert_eq!(
        serde_json::from_str::<Value>(&error)?["code"],
        "unauthorized"
    );
    context.lan_fp = None;

    std::env::set_var("RSRS_MCP_ALLOW_TOOLS", "memory_status,memory_prompt");
    std::env::set_var("RSRS_MCP_DENY_TOOLS", "memory_prompt");
    context.policy = ToolPolicy::from_env().map_err(anyhow::Error::msg)?;
    assert!(context
        .policy
        .allowed("memory_status")
        .map_err(anyhow::Error::msg)?);
    assert!(execute_mcp_json("memory_prompt", &json!({}), &context).is_err());
    std::env::set_var("RSRS_MCP_ALLOW", "memory_list");
    std::env::set_var("RSRS_MCP_DENY", "memory_list");
    let canonical = ToolPolicy::from_env().map_err(anyhow::Error::msg)?;
    assert!(!canonical
        .allowed("memory_status")
        .map_err(anyhow::Error::msg)?);
    assert!(canonical.allowed("memory_list").is_err());
    // Later environment changes cannot replace the policy captured for a request.
    assert!(context
        .policy
        .allowed("memory_status")
        .map_err(anyhow::Error::msg)?);
    std::env::set_var("RSRS_MCP_ALLOW", "");
    assert!(ToolPolicy::from_env().is_err());
    for key in [
        "RSRS_MCP_ALLOW",
        "RSRS_MCP_DENY",
        "RSRS_MCP_ALLOW_TOOLS",
        "RSRS_MCP_DENY_TOOLS",
    ] {
        std::env::remove_var(key);
    }
    context.policy = ToolPolicy::from_env().map_err(anyhow::Error::msg)?;
    for config in [json!({"readonly":true}), json!({"memory_off":true})] {
        std::fs::write(
            respire_app::service::data_dir().join("agent.json"),
            config.to_string(),
        )?;
        assert!(execute_mcp_json(
            "memory_remember",
            &json!({"content":"must not be stored"}),
            &context
        )
        .is_err());
    }
    std::fs::remove_file(respire_app::service::data_dir().join("agent.json"))?;

    // Execute real commands through the queue without a host command hook.
    let result =
        execute_mcp_json("memory_prompt", &json!({}), &context).map_err(anyhow::Error::msg)?;
    assert_eq!(result["command"], "prompt");
    assert!(result["request_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
    assert!(result["operation_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
    assert_eq!(result["scope"], json!(context.expected_scope));
    let config = execute_mcp_json("memory_agent_config", &json!({}), &context)
        .map_err(anyhow::Error::msg)?;
    assert_eq!(config["command"], "agent-config");
    let operation_id = config["operation_id"]
        .as_str()
        .context("config operation ID")?;
    let receipt = cached(&scoped_operation_key(&operation_scope(&live), operation_id))
        .context("config operation receipt")?;
    assert_eq!(receipt.operation_id.as_deref(), Some(operation_id));
    assert!(receipt.ok);

    let gate = shared_exclusive();
    let held = gate.acquire(true);
    PROFILE_SWITCH_RUNNING.store(true, Ordering::Release);
    let scope = live.clone();
    let (sent, received) = mpsc::channel();
    let caller = std::thread::spawn(move || -> Result<()> {
        let request = mcp_request(vec!["recall".into(), "query".into()], scope);
        let policy = ToolPolicy::from_env().map_err(anyhow::Error::msg).context("policy")?;
        let response = dispatch_mcp(request, "memory_recall", &policy, None);
        sent.send(response).map_err(|_| anyhow::anyhow!("MCP response receiver dropped"))?;
        Ok(())
    });
    let rejected = received.recv_timeout(Duration::from_secs(1));
    PROFILE_SWITCH_RUNNING.store(false, Ordering::Release);
    drop(held);
    caller
        .join()
        .map_err(|_| anyhow::anyhow!("model switch caller panicked"))??;
    assert_eq!(rejected?.code.as_deref(), Some("model_switch_busy"));

    std::env::set_var("RSRS_RPC_TOKEN", "mcp-test-lan-authentication-0123456789");
    let fingerprint =
        crate::runtime_http::lan_auth::verify_lan_token("mcp-test-lan-authentication-0123456789")
            .context("LAN fixture fingerprint")?;
    let held = gate.acquire(true);
    let request = mcp_request(vec!["prompt".into()], live);
    let barrier = Arc::new(std::sync::Barrier::new(2));
    assert!(GATE_BARRIER
        .set((request.id.clone(), Arc::clone(&barrier)))
        .is_ok());
    let caller = std::thread::spawn(move || -> Result<_> {
        let policy = ToolPolicy::from_env().map_err(anyhow::Error::msg).context("policy")?;
        Ok(dispatch_mcp(request, "memory_prompt", &policy, Some(fingerprint)))
    });
    barrier.wait();
    std::env::set_var(
        "RSRS_RPC_TOKEN",
        "mcp-test-replaced-authentication-0123456789",
    );
    barrier.wait();
    drop(held);
    let refused = caller
        .join()
        .map_err(|_| anyhow::anyhow!("LAN rotation caller panicked"))??;
    assert_eq!(refused.code.as_deref(), Some("unauthorized"));
    std::env::remove_var("RSRS_RPC_TOKEN");

    // Revocation and service mode changes after enqueue must still reject execution.
    for mode in ["token", "readonly", "off", "sync-token", "sync-readonly", "scope"] {
        std::env::set_var("RSRS_RPC_TOKEN", "mcp-test-queued-authentication-0123456789");
        let fingerprint = crate::runtime_http::lan_auth::verify_lan_token(
            "mcp-test-queued-authentication-0123456789"
        ).context("queued LAN fixture fingerprint")?;
        let barrier = Arc::new(std::sync::Barrier::new(2));
        *queue.pause.lock().map_err(|_| anyhow::anyhow!("queue pause poisoned"))? = Some(Arc::clone(&barrier));
        let scope = current_scope();
        let caller = std::thread::spawn(move || -> Result<_> {
            let policy = ToolPolicy::from_env().map_err(anyhow::Error::msg).context("policy")?;
            let (tool, args) = if mode.starts_with("sync-") {
                ("memory_sync", vec!["sync".into()])
            } else {
                ("memory_remember", vec!["remember".into(), "must not be stored".into()])
            };
            Ok(dispatch_mcp(mcp_request(args, scope), tool, &policy, Some(fingerprint)))
        });
        barrier.wait();
        if mode.ends_with("token") {
            std::env::remove_var("RSRS_RPC_TOKEN");
        } else if mode == "scope" {
            GENERATION.fetch_add(1, Ordering::AcqRel);
        } else {
            let config = if mode.ends_with("readonly") { json!({"readonly":true}) } else { json!({"memory_off":true}) };
            std::fs::write(respire_app::service::data_dir().join("agent.json"), config.to_string())?;
        }
        barrier.wait();
        let refused = caller.join().map_err(|_| anyhow::anyhow!("queued caller panicked"))??;
        let expected = if mode.ends_with("token") { "unauthorized" }
            else if mode == "scope" { "scope_mismatch" } else { "tool_denied" };
        assert_eq!(refused.code.as_deref(), Some(expected), "{mode}");
        if mode == "scope" {
            GENERATION.fetch_sub(1, Ordering::AcqRel);
        } else if !mode.ends_with("token") {
            std::fs::remove_file(respire_app::service::data_dir().join("agent.json"))?;
        }
        std::env::remove_var("RSRS_RPC_TOKEN");
    }
    Ok(())
}
}
