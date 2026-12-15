//! Forward newline-delimited MCP messages to the local Runtime.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{ensure, Context};
use respire_client_host::env::var_os;
use respire_protocol::RuntimeRequestScope;
use respire_runtime_sdk::types::HealthResponse;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use ureq::OrAnyStatus;

use crate::{net_rpc, rpc};

mod binary;
#[allow(unused_imports)]
pub use binary::{bin_dir, bin_needs_refresh, exe_matches_dest, materialize_bin, stable_bin_path};
pub(crate) use binary::{install_binary, same_path};

#[derive(Clone, PartialEq)]
struct Endpoint {
    address: SocketAddr,
    scope: RuntimeRequestScope,
}

fn endpoint(path: &Path) -> anyhow::Result<Option<Endpoint>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("cannot read Runtime endpoint.json"),
    };
    let record: net_rpc::Health =
        serde_json::from_slice(&bytes).context("invalid endpoint.json")?;
    let address: SocketAddr = record
        .url
        .strip_prefix("http://")
        .context("missing Runtime HTTP URL in endpoint.json")?
        .trim_end_matches('/')
        .parse()
        .context("invalid Runtime address in endpoint.json")?;
    ensure!(
        address.ip().is_loopback() && address.port() != 0,
        "expected a loopback Runtime endpoint"
    );
    Ok(Some(Endpoint {
        address,
        scope: net_rpc::request_scope(&record)?,
    }))
}

fn serving_endpoint(verified: &mut Option<Endpoint>) -> anyhow::Result<Endpoint> {
    let path = rpc::endpoint_path();
    if let Some(current) = endpoint(&path)? {
        return Ok(current);
    } else if net_rpc::no_autostart() {
        if let Some(current) = verified.clone() {
            return Ok(current);
        }
        return Ok(Endpoint {
            address: SocketAddr::from(([127, 0, 0, 1], net_rpc::rpc_port())),
            scope: net_rpc::request_scope(&net_rpc::health()?)?,
        });
    }
    ensure_endpoint(verified)
}

fn ensure_endpoint(verified: &mut Option<Endpoint>) -> anyhow::Result<Endpoint> {
    *verified = None;
    rpc::ensure_daemon()?;
    endpoint(&rpc::endpoint_path())?.context("Runtime did not publish endpoint.json")
}

fn verify_policy(agent: &ureq::Agent, base: &str, instance_id: &str) -> anyhow::Result<()> {
    let response = agent
        .get(&format!("{base}/v1/health"))
        .call()
        .or_any_status()?;
    let status = response.status();
    ensure!(status == 200, "Runtime /v1/health HTTP {status}");
    let health: HealthResponse = response
        .into_json()
        .with_context(|| format!("invalid Runtime /v1/health HTTP {status}"))?;
    ensure!(
        !health.instance_id.trim().is_empty() && health.instance_id == instance_id,
        "Runtime instance changed during MCP policy check"
    );
    ensure!(
        health
            .capabilities
            .iter()
            .any(|cap| cap == "mcp.policy_headers.v1"),
        "Runtime does not advertise mcp.policy_headers.v1"
    );
    Ok(())
}

pub(crate) fn remove_host_policy(command: &mut std::process::Command) {
    for prefix in ["RSRS", "ONEMEMORY", "RESPIRE"] {
        for suffix in ["ALLOW", "DENY", "ALLOW_TOOLS", "DENY_TOOLS"] {
            command.env_remove(format!("{prefix}_MCP_{suffix}"));
        }
    }
}

fn policy_setting(name: &str) -> anyhow::Result<Option<String>> {
    var_os(name)
        .or_else(|| var_os(&format!("{name}_TOOLS")))
        .map(|value| {
            let value = value
                .into_string()
                .map_err(|_| anyhow::anyhow!("{name} must be Unicode"))?;
            for (index, item) in value.split(',').enumerate() {
                ensure!(!item.trim().is_empty(), "{name}: empty item {}", index + 1);
            }
            Ok(value)
        })
        .transpose()
}

pub fn serve() -> anyhow::Result<()> {
    bridge(std::io::stdin().lock(), std::io::stdout().lock())
}

fn bridge(input: impl BufRead, mut out: impl Write) -> anyhow::Result<()> {
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout(Duration::from_secs(120))
        .build();
    let headers = [
        ("X-Respire-Mcp-Allow", policy_setting("RSRS_MCP_ALLOW")?),
        ("X-Respire-Mcp-Deny", policy_setting("RSRS_MCP_DENY")?),
    ];
    crate::mark_emitted();
    let mut verified = None;
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => {
                eprintln!("Invalid MCP input: {error}");
                continue;
            }
        };
        let mut pending: Vec<_> = messages(&request)
            .iter()
            .filter_map(|message| message.get("id"))
            .collect();
        if let Err(error) = forward(
            &agent,
            &headers,
            &mut verified,
            &line,
            &mut pending,
            &mut out,
        ) {
            verified = None;
            if pending.is_empty() {
                eprintln!("MCP notification failed: {error:#}");
                continue;
            }
            let failure = |id: &Value| {
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": {"code": -32603, "message": error.to_string()}
                })
            };
            let frame = if request.is_array() {
                Value::Array(pending.into_iter().map(failure).collect())
            } else {
                failure(pending[0])
            };
            writeln!(out, "{frame}")?;
            out.flush()?;
        }
    }
    Ok(())
}

fn messages(frame: &Value) -> &[Value] {
    match frame {
        Value::Array(batch) => batch,
        _ => std::slice::from_ref(frame),
    }
}

fn frame_has_error(frame: &Value) -> bool {
    messages(frame).iter().any(|message| {
        message.get("error").is_some()
            || message.get("result").and_then(|r| r.get("isError")) == Some(&Value::Bool(true))
    })
}

fn send(
    agent: &ureq::Agent,
    headers: &[(&str, Option<String>)],
    current: &Endpoint,
    verified: Option<&Endpoint>,
    line: &str,
) -> anyhow::Result<ureq::Response> {
    let base = format!("http://{}", current.address);
    if verified != Some(current) && headers.iter().any(|(_, value)| value.is_some()) {
        verify_policy(agent, &base, &current.scope.instance_id)?;
    }
    let mut request = agent
        .post(&format!("{base}/mcp"))
        .set(
            "X-Respire-Expected-Scope",
            &serde_json::to_string(&current.scope)?,
        )
        .set("Content-Type", "application/json")
        .set("Accept", "application/json, text/event-stream");
    if let Some(token) = net_rpc::read_token()? {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    for (name, value) in headers {
        if let Some(value) = value {
            request = request.set(name, value);
        }
    }
    Ok(request.send_bytes(line.as_bytes()).or_any_status()?)
}

fn forward(
    agent: &ureq::Agent,
    headers: &[(&str, Option<String>)],
    verified: &mut Option<Endpoint>,
    line: &str,
    pending: &mut Vec<&Value>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let mut current = serving_endpoint(verified)?;
    let response = match send(agent, headers, &current, verified.as_ref(), line) {
        Err(error)
            if error
                .downcast_ref::<ureq::Transport>()
                .is_some_and(|transport| transport.kind() == ureq::ErrorKind::ConnectionFailed)
                && !net_rpc::no_autostart() =>
        {
            current = ensure_endpoint(verified)?;
            send(agent, headers, &current, None, line)?
        }
        result => result?,
    };
    *verified = Some(current);
    let status = response.status();
    ensure!((200..300).contains(&status), "Runtime /mcp HTTP {status}");
    if matches!(status, 202 | 204) {
        ensure!(
            pending.is_empty(),
            "Runtime /mcp HTTP {status} without a response"
        );
        return Ok(());
    }
    let content_type = response.content_type().trim();
    if content_type.eq_ignore_ascii_case("application/json") {
        let frame: Value = serde_json::from_reader(BufReader::new(response.into_reader()))?;
        if frame_has_error(&frame) {
            *verified = None;
        }
        writeln!(out, "{frame}")?;
        out.flush()?;
    } else if content_type.eq_ignore_ascii_case("text/event-stream") {
        let mut data = String::new();
        for line in BufReader::new(response.into_reader()).lines() {
            let line = line?;
            if let Some(value) = line.strip_prefix("data:") {
                data.push_str(value.strip_prefix(' ').unwrap_or(value));
                data.push('\n');
            }
            if !line.is_empty() || data.is_empty() {
                continue;
            }
            let frame: Value = serde_json::from_str(&data)?;
            data.clear();
            if frame_has_error(&frame) {
                *verified = None;
            }
            writeln!(out, "{frame}")?;
            out.flush()?;
            for message in messages(&frame) {
                if message.get("result").is_some() || message.get("error").is_some() {
                    pending.retain(|id| Some(*id) != message.get("id"));
                }
            }
            if pending.is_empty() {
                return Ok(());
            }
        }
        ensure!(
            pending.is_empty(),
            "Runtime /mcp SSE ended before the response"
        );
    } else {
        anyhow::bail!("Unexpected Runtime /mcp Content-Type: {content_type}");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
