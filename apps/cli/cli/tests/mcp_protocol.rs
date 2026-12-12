//! Stdio MCP protocol integration tests against an ephemeral local HTTP /mcp endpoint.

use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

#[path = "../../test-support/loopback_http.rs"]
mod loopback_http;
use loopback_http::{Request, Server};

const DEFAULT_SAFE: [&str; 21] = [
    "memory_status", "memory_extract", "memory_remember", "memory_recall", "memory_list",
    "memory_show", "memory_update", "memory_attach", "memory_tree", "memory_history",
    "memory_diary_search", "memory_diary_fragment", "memory_diary", "memory_chain",
    "memory_query_log_mark", "memory_taxonomy", "memory_prompt", "memory_candidates",
    "memory_agent_config", "memory_retitle", "memory_sync",
];

fn list_tools(request: &Request) -> Result<Vec<&'static str>> {
    let mut tools = DEFAULT_SAFE.to_vec();
    for (header, allow) in [("X-Respire-Mcp-Allow", true), ("X-Respire-Mcp-Deny", false)] {
        let Some(raw) = request.header(header) else {
            continue;
        };
        let names: Vec<_> = raw.split(',').map(str::trim).collect();
        for name in &names {
            ensure!(
                DEFAULT_SAFE.contains(name)
                    || matches!(*name, "memory_forget" | "memory_restore" | "*" | "all"),
                "{header}: invalid tool {name}"
            );
        }
        let all = names.contains(&"*") || names.contains(&"all");
        tools.retain(|name| (all || names.contains(name)) == allow);
    }
    Ok(tools)
}

fn reply(request: Request, status: &str, content_type: &str, body: &str) -> Result<()> {
    write!(
        request.into_stream(),
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    Ok(())
}

fn handle_connection(request: Request) -> Result<()> {
    ensure!(request.url() == "/mcp", "unexpected URL {}", request.url());
    ensure!(
        request.header("Authorization") == Some("Bearer test-mcp-token"),
        "incorrect fixture authorization"
    );
    let rpc: Value = serde_json::from_slice(request.body())?;
    if rpc.is_array() {
        return reply(
            request,
            "500 Internal Server Error",
            "text/plain",
            "batch failure",
        );
    }
    let id = &rpc["id"];
    let tools = match list_tools(&request) {
        Ok(tools) => tools,
        Err(error) => return reply(request, "400 Bad Request", "text/plain", &error.to_string()),
    };
    let result = match rpc["method"].as_str().context("missing method")? {
        "initialize" => json!({"protocolVersion":"2025-03-26", "capabilities":{"tools":{}}}),
        "notifications/initialized" => {
            return reply(request, "202 Accepted", "application/json", "")
        }
        "ping" => json!({}),
        "tools/list" => {
            let tools: Vec<_> = tools.iter().map(|name| json!({"name": name})).collect();
            json!({"tools": tools})
        }
        "tools/call" => {
            let name = rpc["params"]["name"]
                .as_str()
                .context("missing tool name")?;
            if tools.contains(&name) {
                json!({"content":[{"type":"text", "text":"{}"}], "isError":false})
            } else {
                json!({"isError":true, "content":[{"type":"text", "text":format!("MCP tool disabled: {name}")}]})
            }
        }
        "fail" => {
            return reply(
                request,
                "500 Internal Server Error",
                "text/plain",
                "failure",
            )
        }
        "disconnect" => return Ok(()),
        "html" => return reply(request, "200 OK", "text/html", "<html>error</html>"),
        "invalid" => return reply(request, "200 OK", "application/json", "not JSON"),
        "multiline" => {
            return reply(
                request,
                "200 OK",
                "text/event-stream",
                &format!(
                    ": keepalive\n\nevent: message\ndata: {{\"jsonrpc\":\"2.0\",\ndata: \"id\":{id},\ndata: \"result\":{{}}}}\n\n"
                ),
            );
        }
        "events" => {
            let frame = json!({"jsonrpc":"2.0", "id":id, "result":{}});
            return reply(
                request,
                "200 OK",
                "text/event-stream; charset=utf-8",
                &format!(
                    ": keepalive\r\nevent: message\r\ndata: {frame}\r\n\r\ndata: invalid\r\n\r\n"
                ),
            );
        }
        method => anyhow::bail!("unexpected fixture method {method}"),
    };
    let frame = json!({"jsonrpc":"2.0", "id":id, "result":result});
    reply(
        request,
        "200 OK",
        "application/json; charset=utf-8",
        &serde_json::to_string_pretty(&frame)?,
    )
}

fn policy_child(settings: &[(&str, &str)], input: &str) -> Result<Output> {
    runtime_child(settings, input, Runtime::Ready)
}

#[derive(Clone, Copy, PartialEq)]
enum Runtime {
    Ready,
    Locked,
    Stale,
    Legacy,
    Replaced,
    Mismatched,
    Starting,
    Unpublished,
    ClientOnly,
}

fn runtime_child(settings: &[(&str, &str)], input: &str, scenario: Runtime) -> Result<Output> {
    let dir = tempfile::tempdir()?;
    let server = Server::bind()?;
    let runtime = dir.path().join("runtime");
    std::fs::create_dir(&runtime)?;
    let path = runtime.join("endpoint.json");
    let mut endpoint = json!({
        "server":"respire", "bin":"fixture", "pid":std::process::id(), "v":1,
        "url":format!("http://{}", server.addr()), "installation_root":dir.path(),
        "data_dir":dir.path(), "store_ready":scenario != Runtime::Locked,
        "account_id":"account", "instance_id":"fixture", "generation":7
    });
    if scenario == Runtime::Stale {
        let unused = std::net::TcpListener::bind("127.0.0.1:0")?;
        let mut stale = endpoint.clone();
        stale["url"] = json!(format!("http://{}", unused.local_addr()?));
        std::fs::write(&path, stale.to_string())?;
    } else if !matches!(scenario, Runtime::Unpublished | Runtime::ClientOnly) {
        std::fs::write(&path, endpoint.to_string())?;
    }
    std::fs::write(runtime.join("token"), "test-mcp-token")?;
    let mut command = Command::new(env!("CARGO_BIN_EXE_rsrs"));
    if !settings.is_empty() {
        command.arg("--json");
    }
    command
        .arg("mcp")
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .env("RSRS_DATA_DIR", dir.path())
        .env("RSRS_RPC_PORT", server.addr().port().to_string())
        .env("RSRS_BIN_DIR", dir.path().join("bin"));
    for prefix in ["RSRS", "ONEMEMORY", "RESPIRE"] {
        for suffix in [
            "CLIENT_ONLY",
            "NO_AUTOSTART",
            "MCP_ALLOW",
            "MCP_DENY",
            "MCP_ALLOW_TOOLS",
            "MCP_DENY_TOOLS",
            "RPC_TOKEN",
        ] {
            command.env_remove(format!("{prefix}_{suffix}"));
        }
    }
    if scenario == Runtime::ClientOnly {
        command.env("RSRS_CLIENT_ONLY", "1");
    }
    let mut child = command
        .envs(settings.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().context("stdin")?;
    let stop = AtomicBool::new(false);
    let probes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    std::thread::scope(|scope| {
        let stopped = &stop;
        let probes_worker = probes.clone();
        let worker = scope.spawn(move || -> Result<()> {
            let mut checked = false;
            let mut starting = scenario == Runtime::Starting;
            while !stopped.load(Ordering::Relaxed) {
                if let Some(request) = server.recv_timeout(Duration::from_millis(50))? {
                    if request.url() == "/api/health" && matches!(scenario, Runtime::Unpublished | Runtime::Stale | Runtime::ClientOnly) {
                        probes_worker.fetch_add(1, Ordering::Relaxed);
                        let mut health = endpoint.clone();
                        if scenario != Runtime::ClientOnly && !respire_spawn::is_restricted()? {
                            health["generation"] = json!(6);
                        }
                        if scenario != Runtime::ClientOnly {
                            std::fs::write(&path, endpoint.to_string())?;
                        }
                        reply(request, "200 OK", "application/json", &health.to_string())?;
                        continue;
                    }
                    if request.url() == "/v1/health" {
                        if starting {
                            starting = false;
                            reply(request, "503 Service Unavailable", "text/plain", "starting")?;
                            continue;
                        }
                        checked = scenario != Runtime::Legacy && endpoint["instance_id"] == "fixture";
                        let mut capabilities = vec!["openapi.v1"];
                        if checked {
                            capabilities.push("mcp.policy_headers.v1");
                        }
                        let mut health = json!({"status":"ready", "instance_id":endpoint["instance_id"], "capabilities":capabilities});
                        if scenario == Runtime::Locked {
                            health["store_ready"] = json!(false);
                            reply(request, "200 OK", "application/json", &health.to_string())?;
                            continue;
                        }
                        if scenario == Runtime::Mismatched {
                            health["instance_id"] = json!("different");
                            checked = false;
                        }
                        reply(request, "200 OK", "application/json", &health.to_string())?;
                        continue;
                    }
                    ensure!(settings.is_empty() || checked, "unchecked policy request");
                    let scope: Value = serde_json::from_str(
                        request.header("X-Respire-Expected-Scope").context("missing expected scope")?,
                    )?;
                    ensure!(
                        scope == json!({"account_id":"account", "instance_id":endpoint["instance_id"], "generation":7}),
                        "incorrect scope {scope}"
                    );
                    if scenario == Runtime::Replaced {
                        endpoint["instance_id"] = json!("replacement");
                        std::fs::write(&path, endpoint.to_string())?;
                        checked = false;
                    }
                    if serde_json::from_slice::<Value>(request.body())?["method"] == "disconnect" {
                        checked = false;
                    }
                    handle_connection(request)?;
                }
            }
            Ok(())
        });
        let sent = stdin.write_all(input.as_bytes());
        drop(stdin);
        let output = child.wait_with_output();
        stop.store(true, Ordering::Relaxed);
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("MCP fixture panicked"))??;
        sent?;
        if scenario == Runtime::ClientOnly {
            let count = probes.load(Ordering::Relaxed);
            ensure!(
                count == 1,
                "client-only probed /api/health {count} times; stdout={}",
                String::from_utf8_lossy(&output.as_ref().map(|o| o.stdout.as_slice()).unwrap_or(&[]))
            );
        }
        Ok(output?)
    })
}

fn frames(output: &Output) -> Result<Vec<Value>> {
    ensure!(output.status.success(), "{output:?}");
    Ok(std::str::from_utf8(&output.stdout)?
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?)
}

#[test]
fn stdio_initialize_lists_default_safe_tools() -> Result<()> {
    let output = policy_child(
        &[],
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"ping"}
"#,
    )?;
    let frames = frames(&output)?;
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0]["id"], 1);
    assert_eq!(frames[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(frames[1]["id"], 2);
    let names = frames[1]["result"]["tools"]
        .as_array()
        .context("tools")?
        .iter()
        .map(|tool| tool["name"].as_str().context("tool name"))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(names, DEFAULT_SAFE);
    assert_eq!(frames[2], json!({"jsonrpc":"2.0","id":3,"result":{}}));
    Ok(())
}

#[test]
fn stdio_rejects_policy_on_older_runtime() -> Result<()> {
    let input = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}
{"jsonrpc":"2.0","id":2,"method":"ping"}"#;
    for key in ["RSRS_MCP_ALLOW", "RSRS_MCP_DENY"] {
        let output = runtime_child(&[(key, "memory_status")], input, Runtime::Legacy)?;
        let replies = frames(&output)?;
        assert_eq!(replies.len(), 2);
        for (reply, id) in replies.iter().zip([1, 2]) {
            assert_eq!(reply["id"], id);
            assert_eq!(reply["error"]["code"], -32603);
            assert!(reply["error"]["message"]
                .as_str()
                .context("message")?
                .contains("mcp.policy_headers.v1"));
        }
    }
    Ok(())
}

#[test]
fn stdio_rechecks_policy_for_replacement_at_same_url() -> Result<()> {
    let output = runtime_child(
        &[("RSRS_MCP_ALLOW", "memory_status")],
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}
{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
        Runtime::Replaced,
    )?;
    let replies = frames(&output)?;
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["result"], json!({}));
    assert!(replies[1]["error"]["message"]
        .as_str()
        .context("message")?
        .contains("mcp.policy_headers.v1"));
    Ok(())
}

#[test]
fn stdio_refuses_policy_for_a_different_health_instance() -> Result<()> {
    let output = runtime_child(
        &[("RSRS_MCP_ALLOW", "memory_status")],
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        Runtime::Mismatched,
    )?;
    let replies = frames(&output)?;
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["error"]["code"], -32603);
    assert!(replies[0]["error"]["message"]
        .as_str()
        .context("message")?
        .contains("instance changed"));
    Ok(())
}

#[test]
fn stdio_forwards_policy_to_locked_runtime_on_200() -> Result<()> {
    let output = runtime_child(
        &[("RSRS_MCP_ALLOW", "memory_status")],
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        Runtime::Locked,
    )?;
    assert_eq!(
        frames(&output)?[0]["result"]["tools"],
        json!([{"name":"memory_status"}])
    );
    Ok(())
}

#[test]
fn stdio_rediscovers_runtime_after_connection_refused() -> Result<()> {
    let output = runtime_child(
        &[],
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        Runtime::Stale,
    )?;
    assert_eq!(frames(&output)?[0]["result"], json!({}));
    Ok(())
}

#[test]
fn stdio_recovers_from_transient_health_and_transport_failures() -> Result<()> {
    let output = runtime_child(
        &[("RSRS_MCP_DENY", "memory_list")],
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}
{"jsonrpc":"2.0","id":2,"method":"ping"}
{"jsonrpc":"2.0","id":3,"method":"disconnect"}
{"jsonrpc":"2.0","id":4,"method":"ping"}"#,
        Runtime::Starting,
    )?;
    let replies = frames(&output)?;
    assert_eq!(replies.len(), 4);
    assert!(replies[0]["error"]["message"]
        .as_str()
        .context("message")?
        .contains("HTTP 503"));
    assert_eq!(replies[1]["result"], json!({}));
    assert_eq!(replies[2]["error"]["code"], -32603);
    assert_eq!(replies[3], json!({"jsonrpc":"2.0","id":4,"result":{}}));
    Ok(())
}

#[test]
fn stdio_discovers_scope_before_first_post_without_endpoint() -> Result<()> {
    let output = runtime_child(
        &[],
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        Runtime::Unpublished,
    )?;
    assert_eq!(
        frames(&output)?,
        [json!({"jsonrpc":"2.0","id":1,"result":{}})]
    );
    Ok(())
}

#[test]
fn stdio_client_only_caches_discovered_endpoint_without_per_message_probe() -> Result<()> {
    let output = runtime_child(
        &[],
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}
{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
        Runtime::ClientOnly,
    )?;
    assert_eq!(
        frames(&output)?,
        [
            json!({"jsonrpc":"2.0","id":1,"result":{}}),
            json!({"jsonrpc":"2.0","id":2,"result":{}}),
        ]
    );
    Ok(())
}

#[test]
fn stdio_joins_multiline_sse_data() -> Result<()> {
    let output = policy_child(&[], r#"{"jsonrpc":"2.0","id":7,"method":"multiline"}"#)?;
    assert_eq!(
        frames(&output)?,
        [json!({"jsonrpc":"2.0","id":7,"result":{}})]
    );
    Ok(())
}

#[test]
fn stdio_recovers_after_http_500() -> Result<()> {
    let output = policy_child(
        &[],
        r#"{"jsonrpc":"2.0","id":"failed","method":"fail"}
{"jsonrpc":"2.0","id":0,"method":"ping"}
{"jsonrpc":"2.0","method":"fail"}
{"jsonrpc":"2.0","id":null,"method":"fail"}
{"jsonrpc":"2.0","id":1,"method":"disconnect"}
{"jsonrpc":"2.0","id":2,"method":"html"}
{"jsonrpc":"2.0","id":3,"method":"invalid"}
{"jsonrpc":"2.0","id":4,"method":"events"}
[{"jsonrpc":"2.0","id":5,"method":"ping"},{"jsonrpc":"2.0","method":"notify"},{"jsonrpc":"2.0","id":"last","method":"ping"}]
"#,
    )?;
    let frames = frames(&output)?;
    assert_eq!(frames.len(), 8);
    assert!(frames[0]["error"]["message"]
        .as_str()
        .context("message")?
        .contains("HTTP 500"));
    assert_eq!(frames[1], json!({"jsonrpc":"2.0","id":0,"result":{}}));
    for (index, id) in [
        (0, json!("failed")),
        (2, Value::Null),
        (3, json!(1)),
        (4, json!(2)),
        (5, json!(3)),
    ] {
        assert_eq!(frames[index]["jsonrpc"], "2.0");
        assert_eq!(frames[index].get("id"), Some(&id));
        assert_eq!(frames[index]["error"]["code"], -32603);
    }
    assert_eq!(frames[6], json!({"jsonrpc":"2.0","id":4,"result":{}}));
    let batch = frames[7].as_array().context("batch")?;
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0]["id"], 5);
    assert_eq!(batch[1]["id"], "last");
    assert!(batch.iter().all(|reply| reply["error"]["code"] == -32603));
    assert_eq!(
        std::str::from_utf8(&output.stderr)?
            .matches("HTTP 500")
            .count(),
        1
    );
    Ok(())
}

#[test]
fn stdio_policy_restart_compatibility_and_forced_calls() -> Result<()> {
    let input = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"memory_forget","arguments":{"id":"fixture"}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"memory_restore","arguments":{"id":"fixture"}}}
"#;
    for settings in [
        vec![],
        vec![("RSRS_MCP_DENY_TOOLS", "memory_forget")],
        vec![(
            "RSRS_MCP_ALLOW",
            "memory_status,memory_forget,memory_restore",
        )],
    ] {
        let output = policy_child(&settings, input)?;
        let frames = frames(&output)?;
        assert_eq!(frames.len(), 3);
        for frame in &frames[1..] {
            assert_eq!(frame["result"]["isError"], true);
            assert!(frame["result"]["content"][0]["text"]
                .as_str()
                .context("text")?
                .contains("disabled"));
        }
    }
    let list = input.lines().next().context("input")?;
    for key in [
        "RSRS_MCP_ALLOW",
        "ONEMEMORY_MCP_ALLOW",
        "RESPIRE_MCP_ALLOW",
        "RSRS_MCP_ALLOW_TOOLS",
        "ONEMEMORY_MCP_ALLOW_TOOLS",
        "RESPIRE_MCP_ALLOW_TOOLS",
    ] {
        let output = policy_child(&[(key, "memory_status,memory_forget,memory_restore")], list)?;
        assert_eq!(
            frames(&output)?[0]["result"]["tools"],
            json!([{"name":"memory_status"}])
        );
    }
    let output = policy_child(&[("RSRS_MCP_ALLOW", "memory_restore")], list)?;
    assert_eq!(frames(&output)?[0]["result"]["tools"], json!([]));
    let output = policy_child(
        &[
            ("RSRS_MCP_ALLOW", "*"),
            ("RSRS_MCP_DENY_TOOLS", "memory_status"),
        ],
        list,
    )?;
    let replies = frames(&output)?;
    let tools = replies[0]["result"]["tools"].as_array().context("tools")?;
    assert_eq!(tools.len(), 20);
    assert!(!tools.iter().any(|tool| tool["name"] == "memory_status"));
    let output = policy_child(&[("RSRS_MCP_ALLOW_TOOLS", "unknown")], list)?;
    assert_eq!(frames(&output)?[0]["error"]["code"], -32603);
    for (key, value) in [
        ("RSRS_MCP_ALLOW", ""),
        ("RSRS_MCP_DENY", "memory_status, "),
        ("RSRS_MCP_ALLOW_TOOLS", "memory_status,"),
        ("RSRS_MCP_DENY_TOOLS", "memory_list,,memory_status"),
    ] {
        let output = policy_child(&[(key, value)], "")?;
        assert!(!output.status.success(), "{key}={value}");
        let error: Value = serde_json::from_slice(&output.stdout)?;
        assert!(error.get("jsonrpc").is_none());
        assert_eq!(error["status"], "fail");
    }
    Ok(())
}
