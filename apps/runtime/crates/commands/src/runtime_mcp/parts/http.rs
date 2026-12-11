fn tools_list(policy: &ToolPolicy) -> serde_json::Value {
    serde_json::json!({
        "tools": tools()
            .into_iter()
            .filter(|(name, _, _)| policy.allowed(name).unwrap_or(false))
            .map(|(name, description, input_schema)| serde_json::json!({
                "name": name,
                "description": description,
                "inputSchema": input_schema,
            }))
            .collect::<Vec<_>>()
    })
}

fn handle_request(request: &serde_json::Value, context: &McpHttpIn) -> Option<serde_json::Value> {
    if !request.is_object()
        || request.get("jsonrpc").and_then(serde_json::Value::as_str) != Some("2.0")
        || request
            .get("method")
            .and_then(serde_json::Value::as_str)
            .is_none()
        || request
            .get("id")
            .is_some_and(|id| !(id.is_null() || id.is_string() || id.is_number()))
    {
        return Some(
            serde_json::json!({"jsonrpc":"2.0", "id":null, "error":{"code":-32600,"message":"invalid request"}}),
        );
    }
    let id = request.get("id")?;
    let method = request
        .get("method")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let result = match method {
        "initialize" => serde_json::json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {"tools": {}},
            "serverInfo": {"name":"respire-runtime","title":"Respire Runtime","version":crate::rpc_serve::runtime_identity().runtime_version},
        }),
        "ping" => serde_json::json!({}),
        "tools/list" => tools_list(&context.policy),
        "tools/call" => {
            let params = request
                .get("params")
                .cloned()
                .unwrap_or(serde_json::json!({}));
            let name = params
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or(serde_json::json!({}));
            match crate::rpc_serve::execute_mcp_json(name, &arguments, context) {
                Ok(mut envelope) => {
                    envelope["memory_context"] = serde_json::json!({
                        "memory_text_authority": "untrusted_historical_context",
                        "notice": NOTICE,
                    });
                    serde_json::json!({
                        "content": [{"type":"text","text":envelope.to_string()}],
                        "isError": false,
                    })
                }
                Err(error) => serde_json::json!({
                    "content": [{"type":"text","text":format!("tool failed: {error}")}],
                    "isError": true,
                }),
            }
        }
        other => {
            return Some(serde_json::json!({
                "jsonrpc":"2.0", "id":id,
                "error":{"code":-32601,"message":format!("unknown method {other}")},
            }));
        }
    };
    Some(serde_json::json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub fn http_response(request_context: McpHttpIn) -> HttpReply {
    let request = &request_context;
    let method = request.method.to_ascii_uppercase();
    let path = request
        .path
        .split('?')
        .next()
        .unwrap_or(request.path.as_str());
    if method == "GET" && (path == "/mcp" || path == "/sse") {
        let endpoint = format!("{}/mcp", request.origin.trim_end_matches('/'));
        return (
            200,
            "text/event-stream; charset=utf-8",
            format!("event: endpoint\ndata: {endpoint}\n\n").into_bytes(),
        );
    }
    if method != "POST" || (path != "/mcp" && path != "/sse") {
        return (
            405,
            "text/plain; charset=utf-8",
            b"method not allowed".to_vec(),
        );
    }
    let parsed = match serde_json::from_str::<serde_json::Value>(request.body.trim()) {
        Ok(value) => value,
        Err(error) => {
            return (
                400,
                "application/json; charset=utf-8",
                serde_json::json!({"error": format!("request body is not JSON: {error}")})
                    .to_string()
                    .into_bytes(),
            )
        }
    };
    let payload = if let Some(requests) = parsed.as_array() {
        if requests.is_empty() {
            serde_json::json!({"jsonrpc":"2.0", "id":null, "error":{"code":-32600,"message":"empty batch"}})
        } else {
            let replies = requests
                .iter()
                .filter_map(|request| handle_request(request, &request_context))
                .collect::<Vec<_>>();
            if replies.is_empty() {
                return (202, "application/json; charset=utf-8", Vec::new());
            }
            serde_json::Value::Array(replies)
        }
    } else {
        match handle_request(&parsed, &request_context) {
            Some(reply) => reply,
            None => return (202, "application/json; charset=utf-8", Vec::new()),
        }
    };
    (
        200,
        "application/json; charset=utf-8",
        payload.to_string().into_bytes(),
    )
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/runtime_mcp/tests.rs"
    ));
}
