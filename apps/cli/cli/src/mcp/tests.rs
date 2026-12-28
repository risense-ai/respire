use super::*;
use binary::{file_sha256, reader_sha256};

#[test]
fn runtime_command_removes_all_mcp_policy_aliases() {
    let mut command = std::process::Command::new("runtime");
    command.env("RSRS_DATA_DIR", "profile");
    remove_host_policy(&mut command);
    let settings: std::collections::HashMap<_, _> = command.get_envs().collect();
    for prefix in ["RSRS", "ONEMEMORY", "RESPIRE"] {
        for name in ["MCP_ALLOW", "MCP_DENY", "MCP_ALLOW_TOOLS", "MCP_DENY_TOOLS"] {
            let key = format!("{prefix}_{name}");
            assert_eq!(
                settings.get(std::ffi::OsStr::new(&key)),
                Some(&None),
                "{key}"
            );
        }
    }
    assert_eq!(
        settings[std::ffi::OsStr::new("RSRS_DATA_DIR")],
        Some(std::ffi::OsStr::new("profile"))
    );
}

#[test]
fn endpoint_prefers_the_published_loopback_address() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let _env = crate::runtime_fetch::runtime_fetch_tests::env_scope(&["RSRS_DATA_DIR"])?;
    std::env::set_var("RSRS_DATA_DIR", dir.path());
    let path = dir.path().join("endpoint.json");
    assert!(endpoint(&path)?.is_none());
    let mut record = json!({
        "server":"respire", "bin":"fixture", "pid":1, "v":1,
        "url":"http://127.0.0.1:23456", "installation_root":dir.path(),
        "account_id":"account", "instance_id":"fixture", "generation":7
    });
    std::fs::write(&path, record.to_string())?;
    let published = endpoint(&path)?.context("endpoint missing")?;
    assert_eq!(published.address.to_string(), "127.0.0.1:23456");
    assert_eq!(published.scope.generation, 7);
    record["generation"] = json!(0);
    std::fs::write(&path, record.to_string())?;
    assert!(endpoint(&path).is_err());
    record["generation"] = json!(7);
    record["url"] = json!("http://192.0.2.1:23456");
    std::fs::write(&path, record.to_string())?;
    assert!(endpoint(&path).is_err());
    for invalid in ["{", "{}", r#"{"url":"http://127.0.0.1:23456"}"#] {
        std::fs::write(&path, invalid)?;
        assert!(endpoint(&path).is_err());
    }
    Ok(())
}

#[test]
fn bridge_forwards_frames_and_skips_notification_replies() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let server = crate::loopback_http::Server::bind()?;
    let _env = crate::runtime_fetch::runtime_fetch_tests::env_scope(&[
        "RSRS_DATA_DIR",
        "RSRS_CLIENT_ONLY",
        "RSRS_RPC_PORT",
        "RSRS_RPC_TOKEN",
        "RSRS_MCP_ALLOW",
        "RSRS_MCP_ALLOW_TOOLS",
        "ONEMEMORY_MCP_ALLOW",
        "ONEMEMORY_MCP_ALLOW_TOOLS",
        "RESPIRE_MCP_ALLOW",
        "RESPIRE_MCP_ALLOW_TOOLS",
        "RSRS_MCP_DENY",
        "ONEMEMORY_MCP_DENY",
        "RESPIRE_MCP_DENY",
        "RSRS_MCP_DENY_TOOLS",
        "ONEMEMORY_MCP_DENY_TOOLS",
        "RESPIRE_MCP_DENY_TOOLS",
    ])?;
    std::env::set_var("RSRS_DATA_DIR", dir.path());
    std::env::set_var("RSRS_CLIENT_ONLY", "1");
    std::env::set_var("RSRS_RPC_PORT", server.addr().port().to_string());
    std::env::set_var("RSRS_RPC_TOKEN", "fixture");
    std::env::set_var("RSRS_MCP_ALLOW", "memory_status");
    std::env::set_var("RSRS_MCP_ALLOW_TOOLS", "*");
    for key in [
        "ONEMEMORY_MCP_ALLOW", "ONEMEMORY_MCP_ALLOW_TOOLS", "RESPIRE_MCP_ALLOW", "RESPIRE_MCP_ALLOW_TOOLS",
        "RSRS_MCP_DENY", "ONEMEMORY_MCP_DENY", "RESPIRE_MCP_DENY", "ONEMEMORY_MCP_DENY_TOOLS", "RESPIRE_MCP_DENY_TOOLS",
    ] {
        std::env::remove_var(key);
    }
    std::env::set_var("RSRS_MCP_DENY_TOOLS", "memory_list");
    let notification = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let call = r#"{"jsonrpc":"2.0", "id":7,"method":"custom/method"}"#;
    let reply = r#"{"jsonrpc":"2.0","id":7,"result":{"custom":true}}"#;
    let owner = json!({
        "server":"respire", "bin":"fixture", "pid":1, "v":1, "installation_root":dir.path(),
        "account_id":"account", "instance_id":"fixture", "generation":7
    });
    let worker = std::thread::spawn(move || -> anyhow::Result<()> {
        for frame in [notification, call] {
            if frame == notification {
                let discovery = server
                    .recv_timeout(Duration::from_secs(5))?
                    .context("missing client-only discovery")?;
                assert_eq!(discovery.url(), "/api/health");
                discovery.reply(&owner.to_string())?;
                let health = server
                    .recv_timeout(Duration::from_secs(5))?
                    .context("missing health probe")?;
                assert_eq!(health.url(), "/v1/health");
                health.reply(r#"{"status":"ready","instance_id":"fixture","capabilities":["mcp.policy_headers.v1"]}"#)?;
            }
            let request = server
                .recv_timeout(Duration::from_secs(5))?
                .context("missing request")?;
            assert_eq!(request.url(), "/mcp");
            assert_eq!(request.body(), frame.as_bytes());
            assert_eq!(request.header("Authorization"), Some("Bearer fixture"));
            assert_eq!(request.header("X-Respire-Mcp-Allow"), Some("memory_status"));
            assert_eq!(request.header("X-Respire-Mcp-Deny"), Some("memory_list"));
            if frame == notification {
                request
                    .into_stream()
                    .write_all(b"HTTP/1.1 202 Accepted\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")?;
            } else {
                write!(
                    request.into_stream(),
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                )?;
            }
        }
        Ok(())
    });
    let mut output = Vec::new();
    let input = format!("{notification}\n\n{call}\n");
    bridge(input.as_bytes(), &mut output)?;
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("HTTP fixture panicked"))??;
    assert_eq!(
        serde_json::from_slice::<Value>(&output)?,
        serde_json::from_str::<Value>(reply)?
    );
    Ok(())
}

#[test]
fn executable_hash_streams_all_bytes_and_preserves_refresh_detection() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let src = dir.path().join("source");
    let dest = dir.path().join("dest");
    for size in [0, 1, 65535, 65536, 65537, 3 * 65536 + 7] {
        let data: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
        std::fs::write(&src, &data).map_err(|error| error.to_string())?;
        let expected: [u8; 32] = Sha256::digest(&data).into();
        assert_eq!(file_sha256(&src)?, expected);
        std::fs::write(&dest, &data).map_err(|error| error.to_string())?;
        assert!(!bin_needs_refresh(&src, &dest)?);
        if size > 0 {
            let mut changed = data;
            changed[size - 1] ^= 1;
            std::fs::write(&dest, changed).map_err(|error| error.to_string())?;
            assert!(bin_needs_refresh(&src, &dest)?);
        }
    }
    std::fs::remove_file(&dest).map_err(|error| error.to_string())?;
    assert!(bin_needs_refresh(&src, &dest)?);
    assert!(file_sha256(&dest).is_err());
    assert!(file_sha256(dir.path()).is_err());
    Ok(())
}

#[test]
fn streamed_hash_retries_interruptions_and_reports_mid_read_errors() -> Result<(), String> {
    struct Reader {
        cursor: std::io::Cursor<Vec<u8>>,
        calls: usize,
        fail: bool,
        grow: bool,
    }
    impl Read for Reader {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            self.calls += 1;
            if self.calls == 1 {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            if self.cursor.position() >= 65536 && self.fail {
                return Err(std::io::Error::other("injected mid-read failure"));
            }
            // Deterministically model a source growing/truncating while read.
            if self.cursor.position() == 65536 {
                if self.grow {
                    self.cursor.get_mut().resize(150000, 7);
                } else {
                    self.cursor.get_mut().truncate(70000);
                }
            }
            let until_boundary = if self.cursor.position() < 65536 {
                65536 - self.cursor.position() as usize
            } else {
                4096
            };
            let limit = out.len().min(4096).min(until_boundary);
            self.cursor.read(&mut out[..limit])
        }
    }
    let make = |fail, grow| Reader {
        cursor: std::io::Cursor::new(vec![3; 100000]),
        calls: 0,
        fail,
        grow,
    };
    for grow in [false, true] {
        let mut reference = Vec::new();
        make(false, grow)
            .read_to_end(&mut reference)
            .map_err(|error| error.to_string())?;
        let expected: [u8; 32] = Sha256::digest(&reference).into();
        assert_eq!(reader_sha256(make(false, grow))?, expected);
    }
    assert_eq!(
        reader_sha256(make(true, false)),
        Err("injected mid-read failure".into())
    );
    Ok(())
}

fn reply_legacy_health(server: &crate::loopback_http::Server) -> anyhow::Result<()> {
    let health = server.recv_timeout(Duration::from_secs(5))?.context("missing health")?;
    assert_eq!(health.url(), "/v1/health");
    assert_eq!(health.header("Authorization"), Some("Bearer fixture"));
    health.reply(r#"{"status":"ready","instance_id":"fixture","capabilities":[]}"#)?;
    Ok(())
}

#[test]
fn bridge_clears_cached_scope_after_http_200_error_frame() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let server = crate::loopback_http::Server::bind()?;
    let _env = crate::runtime_fetch::runtime_fetch_tests::env_scope(&[
        "RSRS_DATA_DIR", "RSRS_CLIENT_ONLY", "RSRS_RPC_PORT", "RSRS_RPC_TOKEN",
        "RSRS_MCP_ALLOW", "RSRS_MCP_ALLOW_TOOLS", "ONEMEMORY_MCP_ALLOW", "ONEMEMORY_MCP_ALLOW_TOOLS", "RESPIRE_MCP_ALLOW", "RESPIRE_MCP_ALLOW_TOOLS",
        "RSRS_MCP_DENY", "RSRS_MCP_DENY_TOOLS", "ONEMEMORY_MCP_DENY", "ONEMEMORY_MCP_DENY_TOOLS", "RESPIRE_MCP_DENY", "RESPIRE_MCP_DENY_TOOLS",
    ])?;
    std::env::set_var("RSRS_DATA_DIR", dir.path());
    std::env::set_var("RSRS_CLIENT_ONLY", "1");
    std::env::set_var("RSRS_RPC_PORT", server.addr().port().to_string());
    std::env::set_var("RSRS_RPC_TOKEN", "fixture");
    for key in [
        "RSRS_MCP_ALLOW", "RSRS_MCP_ALLOW_TOOLS", "ONEMEMORY_MCP_ALLOW", "ONEMEMORY_MCP_ALLOW_TOOLS", "RESPIRE_MCP_ALLOW", "RESPIRE_MCP_ALLOW_TOOLS",
        "RSRS_MCP_DENY", "RSRS_MCP_DENY_TOOLS", "ONEMEMORY_MCP_DENY", "ONEMEMORY_MCP_DENY_TOOLS", "RESPIRE_MCP_DENY", "RESPIRE_MCP_DENY_TOOLS",
    ] {
        std::env::remove_var(key);
    }
    let owner = json!({
        "server":"respire", "bin":"fixture", "pid":1, "v":1, "installation_root":dir.path(),
        "account_id":"account", "instance_id":"fixture", "generation":7
    });
    let first = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call"}"#;
    let second = r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#;
    let err_reply = r#"{"jsonrpc":"2.0","id":1,"result":{"isError":true,"content":[{"type":"text","text":"stale scope"}]}}"#;
    let ok_reply = r#"{"jsonrpc":"2.0","id":2,"result":{}}"#;
    let worker = std::thread::spawn(move || -> anyhow::Result<()> {
        for (idx, body) in [err_reply, ok_reply].into_iter().enumerate() {
            let discovery = server.recv_timeout(Duration::from_secs(5))?.context("expected rediscovery")?;
            assert_eq!(discovery.url(), "/api/health");
            discovery.reply(&owner.to_string())?;
            reply_legacy_health(&server)?;
            let req = server.recv_timeout(Duration::from_secs(5))?.context("expected /mcp")?;
            assert_eq!(req.url(), "/mcp");
            write!(req.into_stream(), "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())?;
            let _ = idx;
        }
        Ok(())
    });
    let mut output = Vec::new();
    bridge(std::io::Cursor::new(format!("{first}\n{second}\n")), &mut output)?;
    worker.join().map_err(|_| anyhow::anyhow!("worker panicked"))??;
    let replies: Vec<Value> = String::from_utf8(output)?
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?;
    assert_eq!(replies, vec![serde_json::from_str::<Value>(err_reply)?, serde_json::from_str::<Value>(ok_reply)?]);
    Ok(())
}

#[test]
fn bridge_emits_parse_error_for_invalid_json_and_non_utf8() -> anyhow::Result<()> {
    let _env = crate::runtime_fetch::runtime_fetch_tests::env_scope(&[
        "RSRS_MCP_ALLOW", "RSRS_MCP_ALLOW_TOOLS", "ONEMEMORY_MCP_ALLOW", "ONEMEMORY_MCP_ALLOW_TOOLS",
        "RESPIRE_MCP_ALLOW", "RESPIRE_MCP_ALLOW_TOOLS", "RSRS_MCP_DENY", "RSRS_MCP_DENY_TOOLS",
        "ONEMEMORY_MCP_DENY", "ONEMEMORY_MCP_DENY_TOOLS", "RESPIRE_MCP_DENY", "RESPIRE_MCP_DENY_TOOLS",
    ])?;
    for key in [
        "RSRS_MCP_ALLOW", "RSRS_MCP_ALLOW_TOOLS", "ONEMEMORY_MCP_ALLOW", "ONEMEMORY_MCP_ALLOW_TOOLS",
        "RESPIRE_MCP_ALLOW", "RESPIRE_MCP_ALLOW_TOOLS", "RSRS_MCP_DENY", "RSRS_MCP_DENY_TOOLS",
        "ONEMEMORY_MCP_DENY", "ONEMEMORY_MCP_DENY_TOOLS", "RESPIRE_MCP_DENY", "RESPIRE_MCP_DENY_TOOLS",
    ] {
        std::env::remove_var(key);
    }
    let mut input = Vec::new();
    input.extend_from_slice(b"not-json\n");
    input.extend_from_slice(b"\xff\xfe\n");
    let mut output = Vec::new();
    bridge(std::io::Cursor::new(input), &mut output)?;
    let frames: Vec<Value> = String::from_utf8(output)?
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?;
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["error"]["code"], -32700);
    assert_eq!(frames[1]["error"]["code"], -32700);
    Ok(())
}

#[test]
fn forward_includes_http_error_body_and_flushes_sse_at_eof() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let server = crate::loopback_http::Server::bind()?;
    let _env = crate::runtime_fetch::runtime_fetch_tests::env_scope(&[
        "RSRS_DATA_DIR", "RSRS_CLIENT_ONLY", "RSRS_RPC_PORT", "RSRS_RPC_TOKEN",
        "RSRS_MCP_ALLOW", "RSRS_MCP_ALLOW_TOOLS", "ONEMEMORY_MCP_ALLOW", "ONEMEMORY_MCP_ALLOW_TOOLS",
        "RESPIRE_MCP_ALLOW", "RESPIRE_MCP_ALLOW_TOOLS", "RSRS_MCP_DENY", "RSRS_MCP_DENY_TOOLS",
        "ONEMEMORY_MCP_DENY", "ONEMEMORY_MCP_DENY_TOOLS", "RESPIRE_MCP_DENY", "RESPIRE_MCP_DENY_TOOLS",
    ])?;
    std::env::set_var("RSRS_DATA_DIR", dir.path());
    std::env::set_var("RSRS_CLIENT_ONLY", "1");
    std::env::set_var("RSRS_RPC_PORT", server.addr().port().to_string());
    std::env::set_var("RSRS_RPC_TOKEN", "fixture");
    let owner = json!({
        "server":"respire", "bin":"fixture", "pid":1, "v":1, "installation_root":dir.path(),
        "account_id":"account", "instance_id":"fixture", "generation":7
    });
    let sse_reply = r#"{"jsonrpc":"2.0","id":9,"result":{"ok":true}}"#;
    let worker = std::thread::spawn(move || -> anyhow::Result<()> {
        let discovery = server.recv_timeout(Duration::from_secs(5))?.context("discovery")?;
        discovery.reply(&owner.to_string())?;
        reply_legacy_health(&server)?;
        let req1 = server.recv_timeout(Duration::from_secs(5))?.context("req1")?;
        let err_body = r#"{"error":"scope mismatch"}"#;
        write!(req1.into_stream(), "HTTP/1.1 409 Conflict\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{err_body}", err_body.len())?;
        let discovery2 = server.recv_timeout(Duration::from_secs(5))?.context("discovery2")?;
        discovery2.reply(&owner.to_string())?;
        reply_legacy_health(&server)?;
        let req2 = server.recv_timeout(Duration::from_secs(5))?.context("req2")?;
        let sse_body = format!("data: {sse_reply}\n");
        write!(req2.into_stream(), "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{sse_body}", sse_body.len())?;
        Ok(())
    });
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).redirects(0).timeout(Duration::from_secs(5)).build();
    let mut verified = None;
    let id1 = json!(1);
    let mut pending1 = vec![&id1];
    let mut out1 = Vec::new();
    let err = forward(&agent, &[("X-Respire-Mcp-Allow", None), ("X-Respire-Mcp-Deny", None)], &mut verified, r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#, &mut pending1, &mut out1).unwrap_err();
    assert!(err.to_string().contains("409") && err.to_string().contains("scope mismatch"), "{err}");
    assert!(verified.is_none());

    let id9 = json!(9);
    let mut pending9 = vec![&id9];
    let mut out9 = Vec::new();
    forward(&agent, &[("X-Respire-Mcp-Allow", None), ("X-Respire-Mcp-Deny", None)], &mut verified, r#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#, &mut pending9, &mut out9)?;
    worker.join().map_err(|_| anyhow::anyhow!("worker panicked"))??;
    assert_eq!(serde_json::from_slice::<Value>(&out9)?, serde_json::from_str::<Value>(sse_reply)?);
    Ok(())
}

mod permissions;
