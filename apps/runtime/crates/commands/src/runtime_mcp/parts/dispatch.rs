// MCP shares queue admission and receipts with RPC without dispatching a legacy method.
fn dispatch_mcp(
    request: RpcRequest,
    tool: &str,
    policy: &crate::runtime_mcp::ToolPolicy,
    lan_fp: Option<[u8; 32]>,
) -> RpcResponse {
    let tx = (|| -> Result<Sender<Job>, String> {
        JOB_TX.get().ok_or("runtime worker is not running")?
            .lock().map_err(|_| "runtime worker lock poisoned".to_owned())
            .map(|tx| tx.clone())
    })();
    let tx = match tx {
        Ok(tx) => tx,
        Err(error) => return error_response(&request, "daemon_unavailable", &error),
    };
    let (send, receive) = mpsc::channel();
    if !dispatch_business_deferred(request.clone(), &tx, lan_fp, Some((tool, policy)), move |response| {
        let _ = send.send(response);
    }) {
        return error_response(&request, "unauthorized", "LAN authentication is no longer current");
    }
    match receive.recv() {
        Ok(response) => response,
        Err(_) => error_response(&request, "daemon_unavailable", "runtime worker dropped the MCP receipt"),
    }
}
